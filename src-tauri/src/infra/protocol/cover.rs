use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{REFERER, USER_AGENT};
use tauri::http::{header, HeaderName, Response, StatusCode};
use tracing::warn;

use crate::infra::cache::{CacheManager, CoverFetchSlot};
use crate::infra::protocol::security::validate_cover_url;
use crate::infra::protocol::{build_safe_response, error_response};
use crate::netease::client::NeteaseClient;

/// Hard upper bound for a single cover artwork payload (10 MiB).
pub const MAX_COVER_BYTES: usize = 10 * 1024 * 1024;

async fn try_serve_cached_cover(
    cache: &CacheManager,
    canonical_url: &str,
    is_head: bool,
    cors_origin: &'static str,
) -> Option<Response<Vec<u8>>> {
    let (path, content_type) = cache.get_cover(canonical_url)?;
    if is_head {
        match tokio::fs::metadata(&path).await {
            Ok(meta) => {
                let len_str = meta.len().to_string();
                return Some(build_safe_response(
                    StatusCode::OK,
                    cors_origin,
                    &[
                        (&header::CONTENT_TYPE, content_type.as_str()),
                        (&header::CACHE_CONTROL, "public, max-age=31536000"),
                        (&header::CONTENT_LENGTH, len_str.as_str()),
                    ],
                    Vec::new(),
                ));
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                cache.remove_cover(canonical_url);
            }
            Err(_) => {}
        }
    } else {
        match tokio::fs::read(&path).await {
            Ok(bytes) => {
                let len_str = bytes.len().to_string();
                return Some(build_safe_response(
                    StatusCode::OK,
                    cors_origin,
                    &[
                        (&header::CONTENT_TYPE, content_type.as_str()),
                        (&header::CACHE_CONTROL, "public, max-age=31536000"),
                        (&header::CONTENT_LENGTH, len_str.as_str()),
                    ],
                    bytes,
                ));
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                cache.remove_cover(canonical_url);
            }
            Err(_) => {}
        }
    }
    None
}

pub(crate) async fn handle_cover_request(
    query: Option<&str>,
    is_head: bool,
    cors_origin: &'static str,
    netease: NeteaseClient,
    cache: CacheManager,
) -> Response<Vec<u8>> {
    let encoded_url = query
        .and_then(|q| q.split('&').find_map(|pair| pair.strip_prefix("url=")))
        .unwrap_or("");

    let decoded_url = urlencoding::decode(encoded_url)
        .map(|cow| cow.into_owned())
        .unwrap_or_default();

    let validated_url = match validate_cover_url(&decoded_url) {
        Ok(u) => u,
        Err(reason) => return error_response(StatusCode::BAD_REQUEST, cors_origin, reason),
    };
    let canonical_url = validated_url.as_str().to_string();

    // 1. Check disk LRU cover cache
    if let Some(resp) = try_serve_cached_cover(&cache, &canonical_url, is_head, cors_origin).await {
        return resp;
    }

    // Singleflight deduplication for concurrent GET misses of the exact same artwork URL.
    // Register Notify BEFORE re-checking disk cache so owner completion can never be missed.
    let mut cover_guard = None;
    if !is_head {
        if let Some(slot) = cache.begin_or_wait_cover(&canonical_url) {
            match slot {
                CoverFetchSlot::Owner(guard) => {
                    cover_guard = Some(guard);
                }
                CoverFetchSlot::Follower(notify) => {
                    let notified = notify.notified();
                    tokio::pin!(notified);
                    notified.as_mut().enable();
                    if let Some(resp) =
                        try_serve_cached_cover(&cache, &canonical_url, false, cors_origin).await
                    {
                        return resp;
                    }
                    let _ = tokio::time::timeout(Duration::from_secs(10), notified).await;
                    if let Some(resp) =
                        try_serve_cached_cover(&cache, &canonical_url, false, cors_origin).await
                    {
                        return resp;
                    }
                }
            }
        }
    }

    // 2. Fetch upstream cover image using restricted cover HTTP client (SSRF redirect policy)
    let http = netease.cover_http_client().await;
    if is_head {
        let resp = match http
            .head(validated_url)
            .header(REFERER, "https://music.163.com/")
            .header(
                USER_AGENT,
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
            )
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                return error_response(
                    StatusCode::BAD_GATEWAY,
                    cors_origin,
                    &format!("Cover upstream returned {}", r.status()),
                );
            }
            Err(err) => {
                warn!("Cover HEAD error: {err}");
                return error_response(StatusCode::BAD_GATEWAY, cors_origin, "Cover fetch failed");
            }
        };
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .filter(|ct| ct.starts_with("image/"))
            .unwrap_or("image/jpeg")
            .to_string();
        let cl_str = resp.content_length().map(|n| n.to_string());
        let mut hdrs: Vec<(&HeaderName, &str)> = vec![
            (&header::CONTENT_TYPE, content_type.as_str()),
            (&header::CACHE_CONTROL, "public, max-age=31536000"),
        ];
        if let Some(ref cl) = cl_str {
            hdrs.push((&header::CONTENT_LENGTH, cl.as_str()));
        }
        return build_safe_response(StatusCode::OK, cors_origin, &hdrs, Vec::new());
    }

    let cover_gen = cache.cover_generation();
    let resp = match http
        .get(validated_url)
        .header(REFERER, "https://music.163.com/")
        .header(
            USER_AGENT,
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
        )
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            return error_response(
                StatusCode::BAD_GATEWAY,
                cors_origin,
                &format!("Cover upstream returned {}", r.status()),
            );
        }
        Err(err) => {
            warn!("Cover fetch error: {err}");
            return error_response(StatusCode::BAD_GATEWAY, cors_origin, "Cover fetch failed");
        }
    };

    if let Some(cl) = resp.content_length() {
        if cl > MAX_COVER_BYTES as u64 {
            return error_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                cors_origin,
                "Cover image exceeds size limit",
            );
        }
    }

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .filter(|ct| ct.starts_with("image/"))
        .unwrap_or("image/jpeg")
        .to_string();

    let mut bytes = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(err) => {
                warn!("Cover stream read error: {err}");
                return error_response(StatusCode::BAD_GATEWAY, cors_origin, "Cover read failed");
            }
        };
        if bytes.len().saturating_add(chunk.len()) > MAX_COVER_BYTES {
            return error_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                cors_origin,
                "Cover image exceeds size limit",
            );
        }
        bytes.extend_from_slice(&chunk);
    }

    // Persist artwork on bounded blocking semaphore so scrolling large grids never spikes memory or IO.
    // Move singleflight guard into the persistence task so waiting followers hit local cache immediately after.
    let len_str = bytes.len().to_string();
    let cache_clone = cache.clone();
    let url_clone = canonical_url.clone();
    let ct_clone = content_type.clone();
    let sem = cache.cover_write_semaphore();
    if let Ok(permit) = sem.try_acquire_owned() {
        let bytes_for_disk = bytes.clone();
        drop(tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let _guard = cover_guard;
            if let Err(err) = cache_clone.put_cover_if_generation(
                &url_clone,
                &bytes_for_disk,
                &ct_clone,
                cover_gen,
            ) {
                warn!("Failed to cache cover image: {err}");
            }
        }));
    } else {
        // Under heavy burst, still deliver the image immediately; next miss will cache it cleanly.
        drop(cover_guard);
    }

    build_safe_response(
        StatusCode::OK,
        cors_origin,
        &[
            (&header::CONTENT_TYPE, content_type.as_str()),
            (&header::CACHE_CONTROL, "public, max-age=31536000"),
            (&header::CONTENT_LENGTH, len_str.as_str()),
        ],
        bytes,
    )
}
