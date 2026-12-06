use std::io::SeekFrom;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{RANGE as REQ_RANGE, REFERER, USER_AGENT};
use tauri::http::{header, HeaderName, HeaderValue, Method, Request, Response, StatusCode};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tracing::warn;

use crate::infra::cache::{
    CacheManager, CoverFetchSlot, InFlightAudio, IN_FLIGHT_COMMITTING, IN_FLIGHT_COMPLETED,
    IN_FLIGHT_DOWNLOADING, IN_FLIGHT_FAILED,
};
use crate::netease::client::NeteaseClient;

/// Max chunk size for both open-ended and explicit HTTP Range requests (2 MiB).
/// Keeps memory usage bounded when streaming lossless/Hi-Res FLAC.
pub const MAX_OPEN_RANGE_CHUNK: u64 = 2 * 1024 * 1024;

/// Hard upper bound for a non-Range full audio GET response from local cache (16 MiB).
pub const MAX_FULL_AUDIO_GET_BYTES: u64 = 16 * 1024 * 1024;

/// Hard upper bound for progressive background audio caching (256 MiB).
/// Prevents unbounded disk writes on missing/forged Content-Length streams.
pub const MAX_AUDIO_CACHE_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// If a requested Range starts within this distance ahead of the progressive download cursor,
/// wait briefly and serve directly from the in-progress temp file instead of opening a second upstream stream.
pub const PROGRESSIVE_WAIT_WINDOW: u64 = 512 * 1024;

/// Minimum progressive slice to accumulate before flushing a 206 chunk to WebView (128 KiB).
pub const PROGRESSIVE_MIN_SERVE_BYTES: u64 = 128 * 1024;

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

/// Validates that an audio stream URL is safe to fetch (prevents SSRF against localhost/LAN/raw IPs
/// and non-standard ports while remaining compatible with regional/ISP music CDN redirects).
pub fn validate_audio_url(raw: &str) -> Result<reqwest::Url, &'static str> {
    let parsed = reqwest::Url::parse(raw).map_err(|_| "Invalid audio URL")?;
    let scheme = parsed.scheme();
    if scheme != "https" && scheme != "http" {
        return Err("Unsupported audio URL scheme");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Credentials in audio URL are not allowed");
    }
    if !matches!(parsed.port(), None | Some(80) | Some(443)) {
        return Err("Non-standard port in audio URL is forbidden");
    }
    match parsed.host_str() {
        Some(host) => {
            let lower = host.trim_end_matches('.').to_ascii_lowercase();
            if lower.is_empty()
                || lower == "localhost"
                || lower.ends_with(".localhost")
                || lower.ends_with(".local")
                || lower.ends_with(".internal")
                || lower.ends_with(".arpa")
                || !lower.contains('.')
            {
                return Err("Internal or invalid audio host is forbidden");
            }
            if lower.parse::<std::net::IpAddr>().is_ok() || lower.starts_with('[') {
                return Err("IP address audio URLs are forbidden");
            }
        }
        None => return Err("Audio URL missing host"),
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

    let method = request.method();
    if method != Method::GET && method != Method::HEAD {
        return error_response(
            StatusCode::METHOD_NOT_ALLOWED,
            cors_origin,
            "Method not allowed",
        );
    }
    let is_head = method == Method::HEAD;

    let uri = request.uri();
    let path = uri.path();

    if path == "/cover" {
        return handle_cover_request(uri.query(), is_head, cors_origin, netease, cache).await;
    }

    if let Some(rest) = path.strip_prefix("/audio/") {
        let range_header = request
            .headers()
            .get(header::RANGE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        return handle_audio_request(rest, range_header, is_head, cors_origin, netease, cache)
            .await;
    }

    error_response(
        StatusCode::NOT_FOUND,
        cors_origin,
        "Unknown aria protocol path",
    )
}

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

async fn handle_cover_request(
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

    // Singleflight deduplication for concurrent GET misses of the exact same artwork URL
    let mut cover_guard = None;
    if !is_head {
        if let Some(slot) = cache.begin_or_wait_cover(&canonical_url) {
            match slot {
                CoverFetchSlot::Owner(guard) => {
                    cover_guard = Some(guard);
                }
                CoverFetchSlot::Follower(notify) => {
                    let notified = notify.notified();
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

    // Fire-and-forget persistence on blocking pool so image delivery is never stalled by fsync.
    // Move singleflight guard into the persistence task so waiting followers hit local cache immediately after.
    let cache_clone = cache.clone();
    let url_clone = canonical_url.clone();
    let ct_clone = content_type.clone();
    let bytes_clone = bytes.clone();
    drop(tokio::task::spawn_blocking(move || {
        let _guard = cover_guard;
        if let Err(err) = cache_clone.put_cover(&url_clone, &bytes_clone, &ct_clone) {
            warn!("Failed to cache cover image: {err}");
        }
    }));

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
    is_head: bool,
    cors_origin: &'static str,
    netease: NeteaseClient,
    cache: CacheManager,
) -> Response<Vec<u8>> {
    // Expected path: /audio/{track_id}/{quality_key}[?r=...]
    let path_only = rest.split('?').next().unwrap_or(rest);
    let mut parts = path_only.split('/');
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
    let is_trial_key = quality_key.ends_with("_trial");

    // 1. Serve directly from disk LRU cache if complete non-trial audio file is cached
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

    // 3. Never persist 30-second VIP trial streams into permanent disk cache,
    // and never trigger full background downloads for HEAD probes.
    if !source.metadata.is_trial && !is_head {
        if let Some(tracker) = ensure_background_audio_cache(
            cache_key.clone(),
            source.direct_url.clone(),
            default_ct.clone(),
            netease.clone(),
            cache.clone(),
        ) {
            // Progressive 206 slices are strictly valid only when client sent a Range header
            if range_header.is_some() {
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

/// Decides whether a requested byte offset is close enough to the progressive download cursor
/// to wait and read locally instead of opening a second upstream connection.
pub fn should_wait_for_progressive(start: u64, downloaded: u64) -> bool {
    start <= downloaded.saturating_add(PROGRESSIVE_WAIT_WINDOW)
}

async fn try_serve_progressive_audio(
    cache_key: &str,
    tracker: &Arc<InFlightAudio>,
    range_header: Option<&str>,
    cors_origin: &'static str,
    cache: &CacheManager,
) -> Option<Response<Vec<u8>>> {
    let hdr = range_header?;

    // Wait briefly for upstream headers (Content-Length) or completion/failure
    tracker
        .wait_until(Duration::from_secs(4), |t| {
            t.total_size() > 0 || t.status() != IN_FLIGHT_DOWNLOADING
        })
        .await;

    if tracker.status() == IN_FLIGHT_COMMITTING {
        tracker
            .wait_until(Duration::from_secs(2), |t| {
                t.status() != IN_FLIGHT_COMMITTING
            })
            .await;
    }

    if tracker.status() == IN_FLIGHT_COMPLETED {
        if let Some((path, ct)) = cache.get_audio(cache_key) {
            return serve_local_audio_file(&path, &ct, Some(hdr), false, cors_origin).await;
        }
    }

    if tracker.status() == IN_FLIGHT_FAILED || tracker.is_cancelled() {
        return None;
    }

    let total_size = tracker.total_size();
    if total_size == 0 {
        return None;
    }

    let range = match parse_http_range(hdr, total_size, MAX_OPEN_RANGE_CHUNK) {
        Some(r) => r,
        None => {
            let cr = format!("bytes */{}", total_size);
            return Some(build_safe_response(
                StatusCode::RANGE_NOT_SATISFIABLE,
                cors_origin,
                &[(&header::CONTENT_RANGE, cr.as_str())],
                Vec::new(),
            ));
        }
    };

    // Far-ahead seek -> immediately fall back to upstream Range proxy for instant seek
    if !should_wait_for_progressive(range.start, tracker.downloaded_bytes()) {
        return None;
    }

    let min_ready = std::cmp::min(
        range.end.saturating_add(1),
        range.start.saturating_add(PROGRESSIVE_MIN_SERVE_BYTES),
    );

    tracker
        .wait_until(Duration::from_millis(3500), |t| {
            t.downloaded_bytes() >= min_ready || t.status() != IN_FLIGHT_DOWNLOADING
        })
        .await;

    if tracker.status() == IN_FLIGHT_COMMITTING {
        tracker
            .wait_until(Duration::from_secs(2), |t| {
                t.status() != IN_FLIGHT_COMMITTING
            })
            .await;
    }

    if tracker.status() == IN_FLIGHT_COMPLETED {
        if let Some((path, ct)) = cache.get_audio(cache_key) {
            return serve_local_audio_file(&path, &ct, Some(hdr), false, cors_origin).await;
        }
    }

    let available = tracker.downloaded_bytes();
    if available <= range.start {
        return None;
    }

    let actual_end = std::cmp::min(range.end, available - 1);
    let len = (actual_end - range.start + 1) as usize;

    let read_res: Result<Vec<u8>, std::io::Error> = {
        let _reader_guard = tracker.acquire_reader();
        let st = tracker.status();
        if st == IN_FLIGHT_COMMITTING {
            drop(_reader_guard);
            tracker
                .wait_until(Duration::from_secs(2), |t| {
                    t.status() != IN_FLIGHT_COMMITTING
                })
                .await;
            if tracker.status() == IN_FLIGHT_COMPLETED {
                if let Some((path, ct)) = cache.get_audio(cache_key) {
                    return serve_local_audio_file(&path, &ct, Some(hdr), false, cors_origin).await;
                }
            }
            return None;
        }
        if st == IN_FLIGHT_COMPLETED {
            drop(_reader_guard);
            if let Some((path, ct)) = cache.get_audio(cache_key) {
                return serve_local_audio_file(&path, &ct, Some(hdr), false, cors_origin).await;
            }
            return None;
        }
        if st == IN_FLIGHT_FAILED || tracker.is_cancelled() {
            return None;
        }

        async {
            let mut file = tokio::fs::File::open(&tracker.temp_path).await?;
            let mut buf = vec![0u8; len];
            file.seek(SeekFrom::Start(range.start)).await?;
            file.read_exact(&mut buf).await?;
            Ok(buf)
        }
        .await
    };

    match read_res {
        Ok(buf) => {
            let ct = tracker.content_type();
            let len_str = buf.len().to_string();
            let cr = format!("bytes {}-{}/{}", range.start, actual_end, total_size);
            Some(build_safe_response(
                StatusCode::PARTIAL_CONTENT,
                cors_origin,
                &[
                    (&header::CONTENT_TYPE, ct.as_str()),
                    (&header::ACCEPT_RANGES, "bytes"),
                    (&header::CONTENT_LENGTH, len_str.as_str()),
                    (&header::CONTENT_RANGE, cr.as_str()),
                ],
                buf,
            ))
        }
        Err(_) => {
            // If writer just committed the file to final cache, serve from there
            if let Some((path, ct)) = cache.get_audio(cache_key) {
                return serve_local_audio_file(&path, &ct, Some(hdr), false, cors_origin).await;
            }
            None
        }
    }
}

/// Reconciles status & Content-Range when an oversized upstream body had to be truncated to prevent OOM.
/// Returns `Some((status, content_range))` if a valid partial response can be formed, or `None` if inconsistent.
pub fn reconcile_truncated_response(
    upstream_status: StatusCode,
    upstream_content_range: Option<&str>,
    upstream_content_length: Option<u64>,
    truncated_len: usize,
) -> Option<(StatusCode, String)> {
    if truncated_len == 0 {
        return None;
    }
    let body_len = truncated_len as u64;

    if let Some(cr) = upstream_content_range {
        // Expected format: "bytes <start>-<end>/<total>"
        let spec = cr.trim().strip_prefix("bytes ")?;
        let (range_part, total_part) = spec.split_once('/')?;
        let (start_str, _) = range_part.split_once('-')?;
        let start: u64 = start_str.trim().parse().ok()?;
        let new_end = start.checked_add(body_len - 1)?;
        return Some((
            StatusCode::PARTIAL_CONTENT,
            format!("bytes {}-{}/{}", start, new_end, total_part.trim()),
        ));
    }

    if upstream_status == StatusCode::OK {
        if let Some(total) = upstream_content_length {
            if body_len < total {
                return Some((
                    StatusCode::PARTIAL_CONTENT,
                    format!("bytes 0-{}/{}", body_len - 1, total),
                ));
            }
        }
    }

    None
}

async fn proxy_upstream_audio_range(
    direct_url: &str,
    default_ct: &str,
    range_header: Option<&str>,
    is_head: bool,
    cors_origin: &'static str,
    netease: &NeteaseClient,
) -> Response<Vec<u8>> {
    let validated_url = match validate_audio_url(direct_url) {
        Ok(u) => u,
        Err(reason) => return error_response(StatusCode::BAD_REQUEST, cors_origin, reason),
    };
    let http = netease.audio_proxy_http_client().await;
    if is_head {
        let upstream = match http
            .head(validated_url)
            .header(REFERER, "https://music.163.com/")
            .header(
                USER_AGENT,
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
            )
            .send()
            .await
        {
            Ok(r) if r.status().is_success() || r.status() == reqwest::StatusCode::PARTIAL_CONTENT => r,
            Ok(r) => {
                return error_response(
                    StatusCode::BAD_GATEWAY,
                    cors_origin,
                    &format!("Upstream audio status {}", r.status()),
                );
            }
            Err(err) => {
                warn!("Upstream audio HEAD error: {err}");
                return error_response(StatusCode::BAD_GATEWAY, cors_origin, "Audio HEAD failed");
            }
        };
        let status = StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::OK);
        let content_type = upstream
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string())
            .unwrap_or_else(|| default_ct.to_string());
        let cl_str = upstream.content_length().map(|n| n.to_string());
        let mut hdrs: Vec<(&HeaderName, &str)> = vec![
            (&header::CONTENT_TYPE, content_type.as_str()),
            (&header::ACCEPT_RANGES, "bytes"),
        ];
        if let Some(ref cl) = cl_str {
            hdrs.push((&header::CONTENT_LENGTH, cl.as_str()));
        }
        return build_safe_response(status, cors_origin, &hdrs, Vec::new());
    }

    let outbound_range = range_header.and_then(|hdr| normalize_outbound_range(Some(hdr)));

    let mut req_builder = http
        .get(validated_url)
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

    let mut status = StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::OK);
    let upstream_cl = upstream.content_length();
    let content_type = upstream
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| default_ct.to_string());
    let mut content_range = upstream
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    // Bounded read so misbehaving upstream ignoring Range cannot OOM the app
    let max_body = (MAX_OPEN_RANGE_CHUNK as usize).saturating_mul(2);
    let mut body = Vec::new();
    let mut truncated = false;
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
            truncated = true;
            break;
        }
        body.extend_from_slice(&chunk);
    }

    if truncated {
        if range_header.is_some() {
            match reconcile_truncated_response(status, content_range.as_deref(), upstream_cl, body.len())
            {
                Some((fixed_status, fixed_cr)) => {
                    status = fixed_status;
                    content_range = Some(fixed_cr);
                }
                None => {
                    return error_response(
                        StatusCode::BAD_GATEWAY,
                        cors_origin,
                        "Upstream ignored Range limit with incompatible headers",
                    );
                }
            }
        } else {
            return error_response(
                StatusCode::BAD_GATEWAY,
                cors_origin,
                "Audio stream exceeds non-Range response limit; send Range header",
            );
        }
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
    is_head: bool,
    cors_origin: &'static str,
) -> Option<Response<Vec<u8>>> {
    let mut file = match tokio::fs::File::open(path).await {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(err) => {
            warn!("Failed opening cached audio file: {err}");
            return Some(error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                cors_origin,
                "Failed opening cached audio file",
            ));
        }
    };

    let file_size = match file.metadata().await {
        Ok(m) => m.len(),
        Err(err) => {
            warn!("Failed reading cached audio metadata: {err}");
            return Some(error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                cors_origin,
                "Failed reading cached audio metadata",
            ));
        }
    };

    if file_size == 0 {
        return Some(error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            cors_origin,
            "Cached audio file is empty",
        ));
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
            // Never return 206 Partial Content to a non-Range GET (RFC 9110 §15.3.7)
            if file_size <= MAX_FULL_AUDIO_GET_BYTES {
                (
                    ByteRange {
                        start: 0,
                        end: file_size - 1,
                    },
                    false,
                )
            } else {
                let cr = format!("bytes */{}", file_size);
                return Some(build_safe_response(
                    StatusCode::RANGE_NOT_SATISFIABLE,
                    cors_origin,
                    &[
                        (&header::ACCEPT_RANGES, "bytes"),
                        (&header::CONTENT_RANGE, cr.as_str()),
                    ],
                    Vec::new(),
                ));
            }
        }
    };

    let len = (range.end - range.start + 1) as usize;
    let mut buf = vec![0u8; len];
    if file.seek(SeekFrom::Start(range.start)).await.is_err()
        || file.read_exact(&mut buf).await.is_err()
    {
        return Some(error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            cors_origin,
            "Failed reading cached audio range",
        ));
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

fn ensure_background_audio_cache(
    cache_key: String,
    direct_url: String,
    content_type: String,
    netease: NeteaseClient,
    cache: CacheManager,
) -> Option<Arc<InFlightAudio>> {
    let (tracker, is_owner) = cache.get_or_begin_audio_download(&cache_key, &content_type)?;
    if !is_owner {
        return Some(tracker);
    }

    let tracker_for_task = Arc::clone(&tracker);
    tauri::async_runtime::spawn(async move {
        let temp_path = tracker_for_task.temp_path.clone();
        let result: Result<(), String> = async {
            let validated_url = validate_audio_url(&direct_url).map_err(|e| e.to_string())?;
            // Dedicated streaming client without a short whole-body timeout (with SSRF redirect policy)
            let http = netease.stream_http_client().await;
            let resp = http
                .get(validated_url)
                .header(REFERER, "https://music.163.com/")
                .send()
                .await
                .map_err(|e| e.to_string())?;

            if !resp.status().is_success() {
                return Err(format!("background cache status {}", resp.status()));
            }

            let expected_len = resp.content_length().unwrap_or(0);
            if expected_len > MAX_AUDIO_CACHE_FILE_BYTES {
                return Err(format!(
                    "audio stream exceeds max cache size ({expected_len} > {MAX_AUDIO_CACHE_FILE_BYTES})"
                ));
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
            tracker_for_task.set_header(expected_len, actual_ct.clone());

            let mut written: u64 = 0;
            let mut stream = resp.bytes_stream();
            while let Some(chunk_res) =
                tokio::time::timeout(Duration::from_secs(25), stream.next())
                    .await
                    .map_err(|_| "background audio chunk timeout".to_string())?
            {
                if tracker_for_task.is_cancelled() {
                    return Err("cancelled by cache clear".to_string());
                }
                let bytes = chunk_res.map_err(|e| e.to_string())?;
                let next_written = written.saturating_add(bytes.len() as u64);
                if next_written > MAX_AUDIO_CACHE_FILE_BYTES {
                    return Err(format!(
                        "audio stream exceeded max cache size ({next_written} > {MAX_AUDIO_CACHE_FILE_BYTES})"
                    ));
                }
                file.write_all(&bytes).await.map_err(|e| e.to_string())?;
                written = next_written;
                tracker_for_task.advance(written);
            }
            file.flush().await.map_err(|e| e.to_string())?;
            drop(file);

            if tracker_for_task.is_cancelled() {
                return Err("cancelled by cache clear".to_string());
            }

            if written == 0 || (expected_len > 0 && written < expected_len) {
                return Err(format!(
                    "incomplete progressive audio download ({written}/{expected_len} bytes)"
                ));
            }
            if expected_len == 0 {
                tracker_for_task.set_header(written, actual_ct.clone());
            }

            // Transition to COMMITTING BEFORE waiting for active readers so no new reader
            // can open temp_path while Windows renames it.
            if !tracker_for_task.begin_commit() {
                return Err("failed transitioning in-flight tracker to committing".to_string());
            }

            tracker_for_task
                .wait_until(Duration::from_millis(2500), |t| t.active_readers() == 0)
                .await;

            const RETRY_DELAYS_MS: [u64; 4] = [60, 120, 240, 400];
            let mut last_err = None;
            for (attempt, delay_ms) in RETRY_DELAYS_MS.iter().enumerate() {
                let cache_for_commit = cache.clone();
                let key_for_commit = cache_key.clone();
                let tmp_for_commit = temp_path.clone();
                let ct_for_commit = actual_ct.clone();
                let commit_res = tokio::task::spawn_blocking(move || {
                    cache_for_commit.commit_audio_file(&key_for_commit, &tmp_for_commit, &ct_for_commit)
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);

                match commit_res {
                    Ok(_) => {
                        last_err = None;
                        break;
                    }
                    Err(err) => {
                        last_err = Some(err);
                        if attempt + 1 < RETRY_DELAYS_MS.len() {
                            tokio::time::sleep(Duration::from_millis(*delay_ms)).await;
                        }
                    }
                }
            }
            if let Some(err) = last_err {
                return Err(err);
            }
            Ok(())
        }
        .await;

        match result {
            Ok(()) => tracker_for_task.mark_completed(),
            Err(err) => {
                tracker_for_task.mark_failed();
                let _ = tokio::fs::remove_file(&temp_path).await;
                warn!("Background audio cache skipped for {cache_key}: {err}");
            }
        }
        cache.finish_audio_download(&cache_key, &tracker_for_task);
    });

    Some(tracker)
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
    fn validates_audio_url_against_ssrf_and_allows_cdn_hosts() {
        assert!(validate_audio_url("https://m801.music.126.net/abc/track.flac").is_ok());
        assert!(validate_audio_url("https://cdn.example-isp.com/audio/stream.mp3").is_ok());
        assert!(validate_audio_url("http://m7.music.126.net:80/track.mp3").is_ok());

        // Reject SSRF, raw IPs, local domains, credentials, and non-standard ports
        assert!(validate_audio_url("http://127.0.0.1/track.mp3").is_err());
        assert!(validate_audio_url("http://169.254.169.254/latest/meta-data/").is_err());
        assert!(validate_audio_url("http://[::1]/track.mp3").is_err());
        assert!(validate_audio_url("http://localhost/track.mp3").is_err());
        assert!(validate_audio_url("https://router.local/track.mp3").is_err());
        assert!(validate_audio_url("https://intranet/track.mp3").is_err());
        assert!(validate_audio_url("https://user:pass@m8.music.126.net/track.mp3").is_err());
        assert!(validate_audio_url("https://m8.music.126.net:8443/track.mp3").is_err());
        assert!(validate_audio_url("file:///C:/Windows/win.ini").is_err());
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

    #[test]
    fn progressive_window_waits_for_sequential_and_skips_far_seek() {
        assert!(should_wait_for_progressive(0, 0));
        assert!(should_wait_for_progressive(
            PROGRESSIVE_WAIT_WINDOW,
            0
        ));
        assert!(!should_wait_for_progressive(
            PROGRESSIVE_WAIT_WINDOW + 1,
            0
        ));
        assert!(should_wait_for_progressive(
            1_000_000,
            900_000
        ));
    }

    #[tokio::test]
    async fn in_flight_audio_wakes_readers_and_tracks_reader_guards() {
        let tracker = Arc::new(InFlightAudio::new(
            std::env::temp_dir().join("aria01_inflight_dummy.part"),
            "audio/flac".into(),
        ));

        let writer = Arc::clone(&tracker);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(15)).await;
            writer.set_header(1_000_000, "audio/flac".into());
            writer.advance(256_000);
        });

        let ready = tracker
            .wait_until(Duration::from_secs(1), |t| t.downloaded_bytes() >= 128_000)
            .await;
        assert!(ready);
        assert_eq!(tracker.total_size(), 1_000_000);

        {
            let _g1 = tracker.acquire_reader();
            let _g2 = tracker.acquire_reader();
            assert_eq!(tracker.active_readers(), 2);
        }
        assert_eq!(tracker.active_readers(), 0);
    }

    #[test]
    fn reconciles_truncated_upstream_headers_accurately() {
        let fixed_200 =
            reconcile_truncated_response(StatusCode::OK, None, Some(10_000_000), 4_194_304)
                .unwrap();
        assert_eq!(fixed_200.0, StatusCode::PARTIAL_CONTENT);
        assert_eq!(fixed_200.1, "bytes 0-4194303/10000000");

        let fixed_206 = reconcile_truncated_response(
            StatusCode::PARTIAL_CONTENT,
            Some("bytes 1000-9999999/10000000"),
            None,
            2048,
        )
        .unwrap();
        assert_eq!(fixed_206.0, StatusCode::PARTIAL_CONTENT);
        assert_eq!(fixed_206.1, "bytes 1000-3047/10000000");

        // Without total size on 200 OK, refuse to emit broken headers
        assert!(reconcile_truncated_response(StatusCode::OK, None, None, 1024).is_none());
    }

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
}
