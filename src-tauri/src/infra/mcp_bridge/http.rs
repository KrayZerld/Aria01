use std::collections::HashMap;
use std::net::SocketAddr;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::commands::AppState;
use crate::infra::mcp_bridge::rpc::handle_rpc;
use crate::infra::mcp_bridge::McpBridgeController;

pub const MAX_HEADER_BYTES: usize = 16 * 1024;
pub const MAX_BODY_BYTES: usize = 256 * 1024;
pub const IO_TIMEOUT_SECS: u64 = 5;
pub const MAX_CONCURRENT_CONNECTIONS: usize = 16;

pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub(crate) fn is_allowed_host(host: &str, expected_port: u16) -> bool {
    let trimmed = host.trim();
    let expected_ip = format!("127.0.0.1:{expected_port}");
    let expected_local = format!("localhost:{expected_port}");
    trimmed.eq_ignore_ascii_case(&expected_ip)
        || trimmed.eq_ignore_ascii_case(&expected_local)
        || trimmed.eq_ignore_ascii_case("127.0.0.1")
        || trimmed.eq_ignore_ascii_case("localhost")
}

pub(crate) struct ParsedHttpRequest {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

pub(crate) async fn read_http_request<R: AsyncRead + Unpin>(
    stream: &mut R,
) -> Result<ParsedHttpRequest, (u16, String)> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    let header_end = loop {
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() >= MAX_HEADER_BYTES {
            return Err((431, "Request headers too large".to_string()));
        }
        let n = tokio::time::timeout(Duration::from_secs(IO_TIMEOUT_SECS), stream.read(&mut tmp))
            .await
            .map_err(|_| (408, "Request timeout".to_string()))?
            .map_err(|e| (400, format!("Read error: {e}")))?;
        if n == 0 {
            return Err((400, "Empty request".to_string()));
        }
        buf.extend_from_slice(&tmp[..n]);
    };

    let header_bytes = &buf[..header_end];
    let header_str = std::str::from_utf8(header_bytes)
        .map_err(|_| (400, "Invalid UTF-8 headers".to_string()))?;
    let mut lines = header_str.split("\r\n");
    let request_line = lines
        .next()
        .ok_or_else(|| (400, "Missing request line".to_string()))?;
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| (400, "Missing HTTP method".to_string()))?
        .to_string();
    let path = parts
        .next()
        .ok_or_else(|| (400, "Missing HTTP path".to_string()))?
        .to_string();

    let mut headers = HashMap::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_length: usize = match headers.get("content-length") {
        Some(raw) => raw
            .parse::<usize>()
            .map_err(|_| (400, "Invalid Content-Length".to_string()))?,
        None => 0,
    };
    if content_length > MAX_BODY_BYTES {
        return Err((413, "Request body too large".to_string()));
    }

    let body_start = header_end + 4;
    let mut body = Vec::with_capacity(content_length);
    if buf.len() > body_start {
        body.extend_from_slice(&buf[body_start..]);
    }
    while body.len() < content_length {
        let remaining = content_length - body.len();
        let to_read = remaining.min(tmp.len());
        let n = tokio::time::timeout(
            Duration::from_secs(IO_TIMEOUT_SECS),
            stream.read(&mut tmp[..to_read]),
        )
        .await
        .map_err(|_| (408, "Body read timeout".to_string()))?
        .map_err(|e| (400, format!("Body read error: {e}")))?;
        if n == 0 {
            return Err((400, "Unexpected EOF while reading body".to_string()));
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_length);

    Ok(ParsedHttpRequest {
        method,
        path,
        headers,
        body,
    })
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

pub(crate) async fn write_json_response(stream: &mut TcpStream, status: u16, payload: &Value) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    };
    let body = serde_json::to_vec(payload).unwrap_or_else(|_| b"{}".to_vec());
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = tokio::time::timeout(Duration::from_secs(IO_TIMEOUT_SECS), async {
        let _ = stream.write_all(head.as_bytes()).await;
        let _ = stream.write_all(&body).await;
        let _ = stream.flush().await;
    })
    .await;
}

pub(crate) async fn handle_connection(
    mut stream: TcpStream,
    addr: SocketAddr,
    expected_port: u16,
    app: AppHandle,
    controller: McpBridgeController,
) {
    if !addr.ip().is_loopback() {
        write_json_response(
            &mut stream,
            403,
            &json!({ "ok": false, "error": "Loopback access only" }),
        )
        .await;
        return;
    }

    let req = match read_http_request(&mut stream).await {
        Ok(req) => req,
        Err((status, msg)) => {
            write_json_response(&mut stream, status, &json!({ "ok": false, "error": msg })).await;
            return;
        }
    };

    // Reject browser cross-origin requests unconditionally (anti-CSRF)
    if req.headers.contains_key("origin") {
        write_json_response(
            &mut stream,
            403,
            &json!({ "ok": false, "error": "Cross-origin requests are forbidden" }),
        )
        .await;
        return;
    }

    // Validate Host header against DNS rebinding
    let host = req.headers.get("host").map(String::as_str).unwrap_or("");
    if !is_allowed_host(host, expected_port) {
        write_json_response(
            &mut stream,
            403,
            &json!({ "ok": false, "error": "Invalid Host header" }),
        )
        .await;
        return;
    }

    // Validate Bearer token using constant-time comparison
    let expected_token = controller.current_token();
    let auth_header = req
        .headers
        .get("authorization")
        .map(String::as_str)
        .unwrap_or("");
    let provided = auth_header
        .strip_prefix("Bearer ")
        .or_else(|| auth_header.strip_prefix("bearer "))
        .unwrap_or("");
    if expected_token.is_empty()
        || !constant_time_eq(provided.as_bytes(), expected_token.as_bytes())
    {
        write_json_response(
            &mut stream,
            401,
            &json!({ "ok": false, "error": "Unauthorized" }),
        )
        .await;
        return;
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/health") => {
            let hibernated = app
                .try_state::<AppState>()
                .map(|s| s.hibernate.is_hibernated())
                .unwrap_or(false);
            write_json_response(
                &mut stream,
                200,
                &json!({
                    "ok": true,
                    "data": {
                        "app": "Aria01",
                        "version": env!("CARGO_PKG_VERSION"),
                        "pid": std::process::id(),
                        "hibernated": hibernated
                    }
                }),
            )
            .await;
        }
        ("POST", "/rpc") => {
            let parsed: Value = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(err) => {
                    write_json_response(
                        &mut stream,
                        400,
                        &json!({ "ok": false, "error": format!("Invalid JSON body: {err}") }),
                    )
                    .await;
                    return;
                }
            };
            let method = parsed
                .get("method")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let params = parsed.get("params").cloned().unwrap_or_else(|| json!({}));
            if method.is_empty() {
                write_json_response(
                    &mut stream,
                    400,
                    &json!({ "ok": false, "error": "Missing RPC method" }),
                )
                .await;
                return;
            }
            match handle_rpc(&app, &controller, method, params).await {
                Ok(data) => {
                    write_json_response(&mut stream, 200, &json!({ "ok": true, "data": data }))
                        .await;
                }
                Err(err) => {
                    write_json_response(&mut stream, 200, &json!({ "ok": false, "error": err }))
                        .await;
                }
            }
        }
        (_, "/health" | "/rpc") => {
            write_json_response(
                &mut stream,
                405,
                &json!({ "ok": false, "error": "Method not allowed" }),
            )
            .await;
        }
        _ => {
            write_json_response(
                &mut stream,
                404,
                &json!({ "ok": false, "error": "Not found" }),
            )
            .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_eq_compares_accurately() {
        assert!(constant_time_eq(b"secret-token-123", b"secret-token-123"));
        assert!(!constant_time_eq(b"secret-token-123", b"secret-token-124"));
        assert!(!constant_time_eq(b"short", b"longer"));
    }

    #[test]
    fn host_validation_blocks_dns_rebinding() {
        assert!(is_allowed_host("127.0.0.1:41234", 41234));
        assert!(is_allowed_host("localhost:41234", 41234));
        assert!(is_allowed_host("127.0.0.1", 41234));
        assert!(is_allowed_host("LOCALHOST:41234", 41234));
        assert!(!is_allowed_host("evil.com:41234", 41234));
        assert!(!is_allowed_host("127.0.0.1.evil.com:41234", 41234));
        assert!(!is_allowed_host("127.0.0.1:9999", 41234));
        assert!(!is_allowed_host("", 41234));
    }

    #[tokio::test]
    async fn http_parser_rejects_oversized_body_and_accepts_valid_post() {
        let (mut client, mut server) = tokio::io::duplex(4096);
        let body = r#"{"method":"get_now_playing","params":{}}"#;
        let req = format!(
            "POST /rpc HTTP/1.1\r\nHost: 127.0.0.1:41234\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        client.write_all(req.as_bytes()).await.unwrap();
        client.shutdown().await.unwrap();

        let parsed = read_http_request(&mut server).await.unwrap();
        assert_eq!(parsed.method, "POST");
        assert_eq!(parsed.path, "/rpc");
        assert_eq!(String::from_utf8(parsed.body).unwrap(), body);

        let (mut bad_client, mut bad_server) = tokio::io::duplex(4096);
        let oversized = format!(
            "POST /rpc HTTP/1.1\r\nHost: 127.0.0.1:41234\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY_BYTES + 1
        );
        bad_client.write_all(oversized.as_bytes()).await.unwrap();
        bad_client.shutdown().await.unwrap();

        let err = read_http_request(&mut bad_server).await.err().unwrap();
        assert_eq!(err.0, 413);
    }
}
