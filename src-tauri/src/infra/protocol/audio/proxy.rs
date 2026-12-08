use futures_util::StreamExt;
use reqwest::header::{RANGE as REQ_RANGE, REFERER, USER_AGENT};
use tauri::http::{header, HeaderName, Response, StatusCode};
use tracing::warn;

use crate::infra::protocol::audio::range::{
    normalize_outbound_range, reconcile_truncated_response, MAX_FULL_AUDIO_GET_BYTES,
    MAX_OPEN_RANGE_CHUNK,
};
use crate::infra::protocol::security::validate_audio_url;
use crate::infra::protocol::{build_safe_response, error_response};
use crate::netease::client::NeteaseClient;

pub(crate) async fn proxy_upstream_audio_range(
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
            Ok(r)
                if r.status().is_success()
                    || r.status() == reqwest::StatusCode::PARTIAL_CONTENT =>
            {
                r
            }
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

    let max_body = if range_header.is_some() {
        (MAX_OPEN_RANGE_CHUNK as usize).saturating_mul(2)
    } else {
        MAX_FULL_AUDIO_GET_BYTES as usize
    };
    if range_header.is_none() {
        if let Some(cl) = upstream_cl {
            if cl > MAX_FULL_AUDIO_GET_BYTES {
                return build_safe_response(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    cors_origin,
                    &[
                        (&header::ACCEPT_RANGES, "bytes"),
                        (&header::CONTENT_TYPE, "text/plain; charset=utf-8"),
                    ],
                    b"Audio stream exceeds non-Range response limit; send Range header".to_vec(),
                );
            }
        }
    }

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
            match reconcile_truncated_response(
                status,
                content_range.as_deref(),
                upstream_cl,
                body.len(),
            ) {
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
            return build_safe_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                cors_origin,
                &[
                    (&header::ACCEPT_RANGES, "bytes"),
                    (&header::CONTENT_TYPE, "text/plain; charset=utf-8"),
                ],
                b"Audio stream exceeds non-Range response limit; send Range header".to_vec(),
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
