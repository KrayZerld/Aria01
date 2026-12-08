pub mod progressive;
pub mod proxy;
pub mod range;

use std::io::SeekFrom;

use tauri::http::{header, Response, StatusCode};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tracing::warn;

use crate::infra::cache::CacheManager;
use crate::infra::protocol::audio::progressive::{
    ensure_background_audio_cache, try_serve_progressive_audio,
};
use crate::infra::protocol::audio::proxy::proxy_upstream_audio_range;
use crate::infra::protocol::audio::range::{
    parse_http_range, ByteRange, MAX_FULL_AUDIO_GET_BYTES, MAX_OPEN_RANGE_CHUNK,
};
use crate::infra::protocol::{build_safe_response, error_response};
use crate::netease::client::NeteaseClient;

fn is_valid_quality_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

pub(crate) async fn handle_audio_request(
    rest: &str,
    range_header: Option<String>,
    is_head: bool,
    cors_origin: &'static str,
    netease: NeteaseClient,
    cache: CacheManager,
) -> Response<Vec<u8>> {
    let path_only = rest.split('?').next().unwrap_or(rest);
    let mut parts = path_only.split('/');
    let track_id_str = parts.next().unwrap_or("");
    let raw_quality_key = parts.next().unwrap_or("");

    let track_id: u64 = match track_id_str.parse() {
        Ok(id) => id,
        Err(_) => return error_response(StatusCode::BAD_REQUEST, cors_origin, "Invalid track ID"),
    };
    let quality_key = match urlencoding::decode(raw_quality_key) {
        Ok(decoded) => decoded.into_owned(),
        Err(_) => {
            return error_response(
                StatusCode::BAD_REQUEST,
                cors_origin,
                "Malformed quality key",
            );
        }
    };
    if !is_valid_quality_key(&quality_key) {
        return error_response(StatusCode::BAD_REQUEST, cors_origin, "Invalid quality key");
    }

    let cache_key = CacheManager::audio_cache_key(track_id, &quality_key);
    let is_trial_key = quality_key.ends_with("_trial");

    // 1. Serve directly from disk LRU cache if complete non-trial audio file is cached.
    // If local file is missing, empty (0 bytes), or unreadable/corrupted, self-heal by removing
    // the broken cache entry and falling back to upstream.
    if !is_trial_key {
        if let Some((path, content_type)) = cache.get_audio(&cache_key) {
            if let Some(resp) = serve_local_audio_file(
                &path,
                &content_type,
                range_header.as_deref(),
                is_head,
                cors_origin,
            )
            .await
            {
                return resp;
            }
            cache.remove_audio(&cache_key);
        }
    }

    // 2. Look up registered upstream Netease direct URL
    let source = match cache.get_registered_stream(&cache_key) {
        Some(s) => s,
        None => {
            return error_response(
                StatusCode::NOT_FOUND,
                cors_origin,
                "Audio stream not registered; resolve track first",
            );
        }
    };

    let default_ct = guess_audio_mime(&source.metadata.format).to_string();

    // 3. Progressive background caching for non-trial Range GETs
    if !source.metadata.is_trial && !is_head && range_header.is_some() {
        if let Some(tracker) = ensure_background_audio_cache(
            cache_key.clone(),
            source.direct_url.clone(),
            default_ct.clone(),
            netease.clone(),
            cache.clone(),
        ) {
            if let Some(resp) = try_serve_progressive_audio(
                &cache_key,
                &tracker,
                range_header.as_deref(),
                cors_origin,
                &cache,
            )
            .await
            {
                return resp;
            }
        }
    }

    // 4. Fallback for trial streams, HEAD probes, far-ahead seeks, or non-Range requests
    proxy_upstream_audio_range(
        &source.direct_url,
        &default_ct,
        range_header.as_deref(),
        is_head,
        cors_origin,
        &netease,
    )
    .await
}

/// Serves a locally cached audio file.
/// Returns `None` if the file is missing, empty, or corrupted/unreadable so callers can evict & recover.
pub(crate) async fn serve_local_audio_file(
    path: &std::path::Path,
    content_type: &str,
    range_header: Option<&str>,
    is_head: bool,
    cors_origin: &'static str,
) -> Option<Response<Vec<u8>>> {
    let mut file = match tokio::fs::File::open(path).await {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            warn!(
                "Failed opening cached audio file {:?} (will evict & refetch): {err}",
                path
            );
            let _ = tokio::fs::remove_file(path).await;
            return None;
        }
    };

    let file_size = match file.metadata().await {
        Ok(m) => m.len(),
        Err(err) => {
            warn!(
                "Failed reading cached audio metadata {:?} (will evict & refetch): {err}",
                path
            );
            drop(file);
            let _ = tokio::fs::remove_file(path).await;
            return None;
        }
    };

    if file_size == 0 {
        warn!(
            "Cached audio file {:?} is empty (0 bytes); removing for self-healing refetch",
            path
        );
        drop(file);
        let _ = tokio::fs::remove_file(path).await;
        return None;
    }

    if is_head {
        let len_str = file_size.to_string();
        return Some(build_safe_response(
            StatusCode::OK,
            cors_origin,
            &[
                (&header::CONTENT_TYPE, content_type),
                (&header::ACCEPT_RANGES, "bytes"),
                (&header::CONTENT_LENGTH, len_str.as_str()),
            ],
            Vec::new(),
        ));
    }

    let (range, is_partial) = match range_header {
        Some(range_str) => match parse_http_range(range_str, file_size, MAX_OPEN_RANGE_CHUNK) {
            Some(r) => (r, true),
            None => {
                let cr = format!("bytes */{}", file_size);
                return Some(build_safe_response(
                    StatusCode::RANGE_NOT_SATISFIABLE,
                    cors_origin,
                    &[(&header::CONTENT_RANGE, cr.as_str())],
                    Vec::new(),
                ));
            }
        },
        None => {
            if file_size <= MAX_FULL_AUDIO_GET_BYTES {
                (
                    ByteRange {
                        start: 0,
                        end: file_size - 1,
                    },
                    false,
                )
            } else {
                return Some(build_safe_response(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    cors_origin,
                    &[
                        (&header::ACCEPT_RANGES, "bytes"),
                        (&header::CONTENT_TYPE, "text/plain; charset=utf-8"),
                    ],
                    b"Cached audio exceeds non-Range GET limit; send Range header".to_vec(),
                ));
            }
        }
    };

    let len = (range.end - range.start + 1) as usize;
    let mut buf = vec![0u8; len];
    if file.seek(SeekFrom::Start(range.start)).await.is_err()
        || file.read_exact(&mut buf).await.is_err()
    {
        warn!(
            "Failed reading cached audio range from {:?} (will evict & refetch)",
            path
        );
        drop(file);
        let _ = tokio::fs::remove_file(path).await;
        return None;
    }

    let len_str = len.to_string();
    if is_partial {
        let cr = format!("bytes {}-{}/{}", range.start, range.end, file_size);
        Some(build_safe_response(
            StatusCode::PARTIAL_CONTENT,
            cors_origin,
            &[
                (&header::CONTENT_TYPE, content_type),
                (&header::ACCEPT_RANGES, "bytes"),
                (&header::CONTENT_LENGTH, len_str.as_str()),
                (&header::CONTENT_RANGE, cr.as_str()),
            ],
            buf,
        ))
    } else {
        Some(build_safe_response(
            StatusCode::OK,
            cors_origin,
            &[
                (&header::CONTENT_TYPE, content_type),
                (&header::ACCEPT_RANGES, "bytes"),
                (&header::CONTENT_LENGTH, len_str.as_str()),
            ],
            buf,
        ))
    }
}

fn guess_audio_mime(format: &str) -> &'static str {
    match format {
        "flac" => "audio/flac",
        "m4a" | "aac" => "audio/mp4",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        _ => "audio/mpeg",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_audio_serves_200_for_non_range_and_empty_body_for_head() {
        let tmp = std::env::temp_dir().join(format!(
            "aria01_local_audio_test_{}.bin",
            std::process::id()
        ));
        let payload = vec![0xABu8; (MAX_OPEN_RANGE_CHUNK as usize) + 1024];
        tokio::fs::write(&tmp, &payload).await.unwrap();

        let full_resp =
            serve_local_audio_file(&tmp, "audio/flac", None, false, "http://tauri.localhost")
                .await
                .unwrap();
        assert_eq!(full_resp.status(), StatusCode::OK);
        assert_eq!(full_resp.body().len(), payload.len());

        let head_resp =
            serve_local_audio_file(&tmp, "audio/flac", None, true, "http://tauri.localhost")
                .await
                .unwrap();
        assert_eq!(head_resp.status(), StatusCode::OK);
        assert!(head_resp.body().is_empty());
        assert_eq!(
            head_resp
                .headers()
                .get(header::CONTENT_LENGTH)
                .unwrap()
                .to_str()
                .unwrap(),
            payload.len().to_string()
        );

        let _ = tokio::fs::remove_file(&tmp).await;
    }

    #[tokio::test]
    async fn local_audio_self_heals_empty_zero_byte_cache_file() {
        let tmp = std::env::temp_dir().join(format!(
            "aria01_empty_audio_test_{}.bin",
            std::process::id()
        ));
        tokio::fs::write(&tmp, b"").await.unwrap();
        assert!(tmp.exists());

        let resp = serve_local_audio_file(
            &tmp,
            "audio/flac",
            Some("bytes=0-1023"),
            false,
            "http://tauri.localhost",
        )
        .await;

        assert!(
            resp.is_none(),
            "empty cached file should return None to trigger refetch"
        );
        assert!(
            !tmp.exists(),
            "corrupt 0-byte cached file should be deleted"
        );
    }
}
