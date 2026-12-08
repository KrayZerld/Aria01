pub mod audio;
pub mod cover;
pub mod security;

use tauri::http::{header, HeaderName, HeaderValue, Method, Request, Response, StatusCode};

use crate::infra::cache::CacheManager;
use crate::netease::client::NeteaseClient;

pub use security::{validate_audio_url, validate_cover_url};

/// Trusted origins permitted to consume the custom `aria://` protocol with CORS.
#[cfg(debug_assertions)]
const ALLOWED_ORIGINS: &[&str] = &[
    "http://tauri.localhost",
    "https://tauri.localhost",
    "tauri://localhost",
    "http://localhost:1420",
    "http://127.0.0.1:1420",
];

#[cfg(not(debug_assertions))]
const ALLOWED_ORIGINS: &[&str] = &[
    "http://tauri.localhost",
    "https://tauri.localhost",
    "tauri://localhost",
];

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

pub(crate) fn build_safe_response(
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

pub(crate) fn error_response(
    status: StatusCode,
    cors_origin: &'static str,
    msg: &str,
) -> Response<Vec<u8>> {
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
        return cover::handle_cover_request(uri.query(), is_head, cors_origin, netease, cache)
            .await;
    }

    if let Some(rest) = path.strip_prefix("/audio/") {
        let range_header = request
            .headers()
            .get(header::RANGE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        return audio::handle_audio_request(
            rest,
            range_header,
            is_head,
            cors_origin,
            netease,
            cache,
        )
        .await;
    }

    error_response(
        StatusCode::NOT_FOUND,
        cors_origin,
        "Unknown aria protocol path",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
