use std::io::SeekFrom;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{RANGE as REQ_RANGE, REFERER, USER_AGENT};
use tauri::http::{header, HeaderName, HeaderValue, Method, Request, Response, StatusCode};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tracing::warn;

use crate::infra::cache::CacheManager;
use crate::netease::client::NeteaseClient;

/// Max chunk size for both open-ended and explicit HTTP Range requests (2 MiB).
/// Keeps memory usage bounded when streaming lossless/Hi-Res FLAC.
pub const MAX_OPEN_RANGE_CHUNK: u64 = 2 * 1024 * 1024;

/// Hard upper bound for a single cover artwork payload (10 MiB).
pub const MAX_COVER_BYTES: usize = 10 * 1024 * 1024;

/// Trusted origins permitted to consume the custom `aria://` protocol with CORS.
const ALLOWED_ORIGINS: &[&str] = &[
    "http://tauri.localhost",
    "https://tauri.localhost",
    "tauri://localhost",
    "http://localhost:1420",
    "http://127.0.0.1:1420",
];

/// Domain suffixes allowed for cover image proxying (prevents arbitrary SSRF).
const ALLOWED_COVER_HOST_SUFFIXES: &[&str] = &[
    ".music.126.net",
    ".126.net",
    ".163.com",
    ".nosdn.127.net",
];

#[derive(Debug, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

/// Validates that a cover URL uses HTTP(S) and points strictly to a whitelisted Netease CDN host.
pub fn is_allowed_cover_host(host: &str) -> bool {
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    if lower.is_empty() || lower == "localhost" {
        return false;
    }
    ALLOWED_COVER_HOST_SUFFIXES
        .iter()
        .any(|suffix| lower.ends_with(suffix))
}

pub fn validate_cover_url(raw: &str) -> Result<reqwest::Url, &'static str> {
    let parsed = reqwest::Url::parse(raw).map_err(|_| "Invalid cover URL")?;
    let scheme = parsed.scheme();
    if scheme != "https" && scheme != "http" {
        return Err("Unsupported cover URL scheme");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Credentials in cover URL are not allowed");
    }
    match parsed.host_str() {
        Some(host) => {
            // Reject raw IPv4/IPv6 addresses explicitly
            if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') {
                return Err("IP address cover URLs are forbidden");
            }
            if !is_allowed_cover_host(host) {
                return Err("Cover host is not in allowlist");
            }
        }
        None => return Err("Cover URL missing host"),
    }
    Ok(parsed)
}

/// Parse an HTTP `Range: bytes=...` header against `file_size`, bounding every response slice
/// to at most `max_chunk` bytes so huge explicit ranges cannot trigger OOM.
pub fn parse_http_range(header_val: &str, file_size: u64, max_chunk: u64) -> Option<ByteRange> {
    if file_size == 0 || max_chunk == 0 {
        return None;
    }
    let spec = header_val.trim().strip_prefix("bytes=")?;
    let first_range = spec.split(',').next()?.trim();
    let (start_str, end_str) = first_range.split_once('-')?;

    if start_str.is_empty() {
        // Suffix range: bytes=-500 (bounded to max_chunk)
        let suffix: u64 = end_str.trim().parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let capped_suffix = std::cmp::min(suffix, max_chunk);
        let start = file_size.saturating_sub(capped_suffix);
        return Some(ByteRange {
            start,
            end: file_size - 1,
        });
    }

    let start: u64 = start_str.trim().parse().ok()?;
    if start >= file_size {
        return None;
    }

    let max_end = std::cmp::min(
        start.saturating_add(max_chunk.saturating_sub(1)),
        file_size - 1,
    );

    let end = if end_str.trim().is_empty() {
        max_end
    } else {
        let parsed_end: u64 = end_str.trim().parse().ok()?;
        if parsed_end < start {
            return None;
        }
        std::cmp::min(parsed_end, max_end)
    };

    Some(ByteRange { start, end })
}

fn select_cors_origin(req_origin: Option<&str>) -> &'static str {
    if let Some(origin) = req_origin {
        for &allowed in ALLOWED_ORIGINS {
            if origin.eq_ignore_ascii_case(allowed) {
                return allowed;
            }
        }
    }
    "http://tauri.localhost"
}

fn build_safe_response(
    status: StatusCode,
    cors_origin: &'static str,
    headers: &[(&HeaderName, &str)],
    body: Vec<u8>,
) -> Response<Vec<u8>> {
    let mut builder = Response::builder()
        .status(status)
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, cors_origin)
        .header(header::VARY, "Origin")
        .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, HEAD, OPTIONS")
        .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "Range, Content-Type")
        .header(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            "Content-Range, Content-Length, Accept-Ranges, Content-Type",
        );

    for (name, value) in headers {
        if let Ok(hv) = HeaderValue::from_str(value) {
            builder = builder.header((*name).clone(), hv);
        }
    }

    builder.body(body).unwrap_or_else(|_| {
        let mut fallback = Response::new(b"Internal response build error".to_vec());
        *fallback.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
        fallback
    })
}

fn error_response(status: StatusCode, cors_origin: &'static str, msg: &str) -> Response<Vec<u8>> {
    build_safe_response(
        status,
        cors_origin,
        &[(&header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        msg.as_bytes().to_vec(),
    )
}

pub async fn handle_aria_request(
    request: Request<Vec<u8>>,
    netease: NeteaseClient,
    cache: CacheManager,
) -> Response<Vec<u8>> {
    let req_origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let cors_origin = select_cors_origin(req_origin.as_deref());

    if request.method() == Method::OPTIONS {
        return build_safe_response(StatusCode::NO_CONTENT, cors_origin, &[], Vec::new());
    }

    let uri = request.uri();
    let path = uri.path();

    if path == "/cover" {
        return handle_cover_request(uri.query(), cors_origin, netease, cache).await;
    }

    if let Some(rest) = path.strip_prefix("/audio/") {
        let range_header = request
            .headers()
            .get(header::RANGE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        return handle_audio_request(rest, range_header, cors_origin, netease, cache).await;
    }

    error_response(
        StatusCode::NOT_FOUND,
        cors_origin,
        "Unknown aria protocol path",
    )
}

async fn handle_cover_request(
    query: Option<&str>,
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
    if let Some((path, content_type)) = cache.get_cover(&canonical_url) {
        if let Ok(bytes) = tokio::fs::read(&path).await {
            let len_str = bytes.len().to_string();
            return build_safe_response(
                StatusCode::OK,
                cors_origin,
                &[
                    (&header::CONTENT_TYPE, content_type.as_str()),
                    (&header::CACHE_CONTROL, "public, max-age=31536000"),
                    (&header::CONTENT_LENGTH, len_str.as_str()),
                ],
                bytes,
            );
        }
    }

    // 2. Fetch upstream cover image using restricted cover HTTP client (SSRF redirect policy)
    let http = netease.cover_http_client().await;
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
                return error_response(
                    StatusCode::BAD_GATEWAY,
                    cors_origin,
                    "Cover read failed",
                );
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

    // Persist to disk cache on blocking pool without stalling the response
    let cache_clone = cache.clone();
    let url_clone = canonical_url.clone();
    let ct_clone = content_type.clone();
    let bytes_clone = bytes.clone();
    let _ = tokio::task::spawn_blocking(move || {
        if let Err(err) = cache_clone.put_cover(&url_clone, &bytes_clone, &ct_clone) {
            warn!("Failed to cache cover image: {err}");
        }
    })
    .await;

    let len_str = bytes.len().to_string();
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

async fn handle_audio_request(
    rest: &str,
    range_header: Option<String>,
    cors_origin: &'static str,
    netease: NeteaseClient,
    cache: CacheManager,
) -> Response<Vec<u8>> {
    // Expected path: /audio/{track_id}/{quality_key}
    let mut parts = rest.split('/');
    let track_id_str = parts.next().unwrap_or("");
    let quality_key = parts.next().unwrap_or("");

    let track_id: u64 = match track_id_str.parse() {
        Ok(id) => id,
        Err(_) => return error_response(StatusCode::BAD_REQUEST, cors_origin, "Invalid track ID"),
    };
    if quality_key.is_empty() {
        return error_response(StatusCode::BAD_REQUEST, cors_origin, "Missing quality key");
    }

    let cache_key = CacheManager::audio_cache_key(track_id, quality_key);

    // 1. Serve directly from disk LRU cache if complete audio file is cached
    if let Some((path, content_type)) = cache.get_audio(&cache_key) {
        return serve_local_audio_file(&path, &content_type, range_header.as_deref(), cors_origin)
            .await;
    }

    // 2. Otherwise stream bounded Range slice from registered Netease direct URL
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

    // Trigger deduplicated background full-track download into disk LRU cache
    spawn_background_audio_cache(
        cache_key.clone(),
        source.direct_url.clone(),
        guess_audio_mime(&source.metadata.format).to_string(),
        netease.clone(),
        cache.clone(),
    );

    // Proxy a bounded Range slice immediately for fast playback start & seeking
    let http = netease.http_client().await;
    let outbound_range = normalize_outbound_range(range_header.as_deref());

    let mut req_builder = http
        .get(&source.direct_url)
        .header(REFERER, "https://music.163.com/")
        .header(
            USER_AGENT,
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
        );

    if let Some(ref rng) = outbound_range {
        req_builder = req_builder.header(REQ_RANGE, rng.as_str());
    }

    let upstream = match req_builder.send().await {
        Ok(r) if r.status().is_success() || r.status() == reqwest::StatusCode::PARTIAL_CONTENT => r,
        Ok(r) => {
            return error_response(
                StatusCode::BAD_GATEWAY,
                cors_origin,
                &format!("Upstream audio status {}", r.status()),
            );
        }
        Err(err) => {
            warn!("Upstream audio fetch error: {err}");
            return error_response(StatusCode::BAD_GATEWAY, cors_origin, "Audio fetch failed");
        }
    };

    let status = StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::OK);
    let content_type = upstream
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| guess_audio_mime(&source.metadata.format).to_string());
    let content_range = upstream
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    // Bounded read so misbehaving upstream ignoring Range cannot OOM the app
    let max_body = (MAX_OPEN_RANGE_CHUNK as usize).saturating_mul(2);
    let mut body = Vec::new();
    let mut stream = upstream.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(err) => {
                warn!("Audio chunk read error: {err}");
                return error_response(
                    StatusCode::BAD_GATEWAY,
                    cors_origin,
                    "Audio chunk read failed",
                );
            }
        };
        if body.len().saturating_add(chunk.len()) > max_body {
            let remaining = max_body.saturating_sub(body.len());
            body.extend_from_slice(&chunk[..remaining]);
            break;
        }
        body.extend_from_slice(&chunk);
    }

    let len_str = body.len().to_string();
    let mut hdrs: Vec<(&HeaderName, &str)> = vec![
        (&header::CONTENT_TYPE, content_type.as_str()),
        (&header::ACCEPT_RANGES, "bytes"),
        (&header::CONTENT_LENGTH, len_str.as_str()),
    ];
    if let Some(ref cr) = content_range {
        hdrs.push((&header::CONTENT_RANGE, cr.as_str()));
    }

    build_safe_response(status, cors_origin, &hdrs, body)
}

pub fn normalize_outbound_range(range_header: Option<&str>) -> Option<String> {
    let Some(raw) = range_header else {
        return Some(format!("bytes=0-{}", MAX_OPEN_RANGE_CHUNK - 1));
    };
    let spec = match raw.trim().strip_prefix("bytes=") {
        Some(s) => s,
        None => return Some(format!("bytes=0-{}", MAX_OPEN_RANGE_CHUNK - 1)),
    };
    let first = spec.split(',').next().unwrap_or("").trim();
    let (start_str, end_str) = match first.split_once('-') {
        Some(pair) => pair,
        None => return Some(format!("bytes=0-{}", MAX_OPEN_RANGE_CHUNK - 1)),
    };

    if let Ok(start) = start_str.trim().parse::<u64>() {
        let max_end = start.saturating_add(MAX_OPEN_RANGE_CHUNK - 1);
        if end_str.trim().is_empty() {
            return Some(format!("bytes={}-{}", start, max_end));
        }
        if let Ok(end) = end_str.trim().parse::<u64>() {
            let capped_end = std::cmp::min(end, max_end);
            if capped_end >= start {
                return Some(format!("bytes={}-{}", start, capped_end));
            }
        }
    }
    Some(raw.to_string())
}

async fn serve_local_audio_file(
    path: &std::path::Path,
    content_type: &str,
    range_header: Option<&str>,
    cors_origin: &'static str,
) -> Response<Vec<u8>> {
    let mut file = match tokio::fs::File::open(path).await {
        Ok(f) => f,
        Err(err) => {
            warn!("Failed opening cached audio file: {err}");
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                cors_origin,
                "Failed opening cached audio file",
            );
        }
    };

    let file_size = match file.metadata().await {
        Ok(m) => m.len(),
        Err(err) => {
            warn!("Failed reading cached audio metadata: {err}");
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                cors_origin,
                "Failed reading cached audio metadata",
            );
        }
    };

    if file_size == 0 {
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            cors_origin,
            "Cached audio file is empty",
        );
    }

    let (range, is_partial) = match range_header {
        Some(range_str) => match parse_http_range(range_str, file_size, MAX_OPEN_RANGE_CHUNK) {
            Some(r) => (r, true),
            None => {
                let cr = format!("bytes */{}", file_size);
                return build_safe_response(
                    StatusCode::RANGE_NOT_SATISFIABLE,
                    cors_origin,
                    &[(&header::CONTENT_RANGE, cr.as_str())],
                    Vec::new(),
                );
            }
        },
        None => {
            // Even without a Range header, cap in-memory read to MAX_OPEN_RANGE_CHUNK
            if file_size <= MAX_OPEN_RANGE_CHUNK {
                (
                    ByteRange {
                        start: 0,
                        end: file_size - 1,
                    },
                    false,
                )
            } else {
                (
                    ByteRange {
                        start: 0,
                        end: MAX_OPEN_RANGE_CHUNK - 1,
                    },
                    true,
                )
            }
        }
    };

    let len = (range.end - range.start + 1) as usize;
    let mut buf = vec![0u8; len];
    if file.seek(SeekFrom::Start(range.start)).await.is_err()
        || file.read_exact(&mut buf).await.is_err()
    {
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            cors_origin,
            "Failed reading cached audio range",
        );
    }

    let len_str = len.to_string();
    if is_partial {
        let cr = format!("bytes {}-{}/{}", range.start, range.end, file_size);
        build_safe_response(
            StatusCode::PARTIAL_CONTENT,
            cors_origin,
            &[
                (&header::CONTENT_TYPE, content_type),
                (&header::ACCEPT_RANGES, "bytes"),
                (&header::CONTENT_LENGTH, len_str.as_str()),
                (&header::CONTENT_RANGE, cr.as_str()),
            ],
            buf,
        )
    } else {
        build_safe_response(
            StatusCode::OK,
            cors_origin,
            &[
                (&header::CONTENT_TYPE, content_type),
                (&header::ACCEPT_RANGES, "bytes"),
                (&header::CONTENT_LENGTH, len_str.as_str()),
            ],
            buf,
        )
    }
}

fn spawn_background_audio_cache(
    cache_key: String,
    direct_url: String,
    content_type: String,
    netease: NeteaseClient,
    cache: CacheManager,
) {
    if !cache.try_begin_audio_download(&cache_key) {
        return;
    }

    tauri::async_runtime::spawn(async move {
        let temp_path = cache.audio_temp_path(&cache_key);
        let result: Result<(), String> = async {
            // Dedicated streaming client without a short whole-body timeout
            let http = netease.stream_http_client().await;
            let resp = http
                .get(&direct_url)
                .header(REFERER, "https://music.163.com/")
                .send()
                .await
                .map_err(|e| e.to_string())?;

            if !resp.status().is_success() {
                return Err(format!("background cache status {}", resp.status()));
            }

            let actual_ct = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string())
                .unwrap_or(content_type);

            let mut file = tokio::fs::File::create(&temp_path)
                .await
                .map_err(|e| e.to_string())?;
            let mut stream = resp.bytes_stream();
            while let Some(chunk_res) =
                tokio::time::timeout(Duration::from_secs(25), stream.next())
                    .await
                    .map_err(|_| "background audio chunk timeout".to_string())?
            {
                let bytes = chunk_res.map_err(|e| e.to_string())?;
                file.write_all(&bytes).await.map_err(|e| e.to_string())?;
            }
            file.flush().await.map_err(|e| e.to_string())?;
            drop(file);

            let cache_for_commit = cache.clone();
            let key_for_commit = cache_key.clone();
            let tmp_for_commit = temp_path.clone();
            tokio::task::spawn_blocking(move || {
                cache_for_commit.commit_audio_file(&key_for_commit, &tmp_for_commit, &actual_ct)
            })
            .await
            .map_err(|e| e.to_string())??;
            Ok(())
        }
        .await;

        if let Err(err) = result {
            let _ = tokio::fs::remove_file(&temp_path).await;
            warn!("Background audio cache skipped for {cache_key}: {err}");
        }
        cache.finish_audio_download(&cache_key);
    });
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

    #[test]
    fn parses_open_ended_range_with_chunk_cap() {
        let range = parse_http_range("bytes=0-", 10_000_000, 1_048_576).unwrap();
        assert_eq!(
            range,
            ByteRange {
                start: 0,
                end: 1_048_575
            }
        );
    }

    #[test]
    fn caps_huge_explicit_closed_range_to_prevent_oom() {
        let range = parse_http_range("bytes=0-99999999", 50_000_000, 1_048_576).unwrap();
        assert_eq!(
            range,
            ByteRange {
                start: 0,
                end: 1_048_575
            }
        );
    }

    #[test]
    fn parses_explicit_and_suffix_ranges() {
        let explicit = parse_http_range("bytes=500-999", 5000, 1024).unwrap();
        assert_eq!(explicit, ByteRange { start: 500, end: 999 });

        let suffix = parse_http_range("bytes=-200", 5000, 1024).unwrap();
        assert_eq!(
            suffix,
            ByteRange {
                start: 4800,
                end: 4999
            }
        );
    }

    #[test]
    fn rejects_out_of_bounds_range() {
        assert!(parse_http_range("bytes=5000-", 5000, 1024).is_none());
        assert!(parse_http_range("bytes=600-500", 5000, 1024).is_none());
    }

    #[test]
    fn validates_cover_url_against_ssrf_and_allows_netease_cdn() {
        assert!(validate_cover_url("https://p1.music.126.net/abc/123.jpg?param=400y400").is_ok());
        assert!(validate_cover_url("https://p2.music.126.net/xyz.png").is_ok());

        // Reject SSRF targets
        assert!(validate_cover_url("http://127.0.0.1:1420/").is_err());
        assert!(validate_cover_url("http://localhost:8080/secret").is_err());
        assert!(validate_cover_url("http://169.254.169.254/latest/meta-data/").is_err());
        assert!(validate_cover_url("https://evil.example.com/music.126.net.jpg").is_err());
        assert!(validate_cover_url("file:///C:/Windows/win.ini").is_err());
    }

    #[test]
    fn builds_safe_response_even_with_invalid_header_chars() {
        let resp = build_safe_response(
            StatusCode::OK,
            "http://tauri.localhost",
            &[(&header::CONTENT_TYPE, "bad\r\nheader")],
            b"ok".to_vec(),
        );
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(resp.headers().get(header::CONTENT_TYPE).is_none());
    }
}
