use std::time::Duration;

use futures_util::StreamExt;
use semver::Version;
use serde::Serialize;
use serde_json::Value;

use crate::error::{AppError, ErrorCode};

const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/KrayZerld/Aria01/releases/latest";
const ALLOWED_RELEASE_URL_PREFIX: &str = "https://github.com/KrayZerld/Aria01/releases";
const ALLOWED_RELEASE_PATH_PREFIX: &str = "/KrayZerld/Aria01/releases";
const MAX_RELEASE_RESPONSE_BYTES: usize = 256 * 1024;
const DEFAULT_TIMEOUT_SECS: u64 = 10;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    pub published_at: Option<String>,
}

fn parse_strict_semver(raw: &str) -> Option<Version> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    Version::parse(stripped).ok()
}

#[cfg(test)]
fn is_newer_semver(current: &str, latest: &str) -> bool {
    match (parse_strict_semver(current), parse_strict_semver(latest)) {
        (Some(cur), Some(lat)) => lat.cmp_precedence(&cur).is_gt(),
        _ => false,
    }
}

fn is_valid_release_tag(tag: &str) -> bool {
    !tag.is_empty()
        && !tag.contains('/')
        && !tag.contains('\\')
        && !tag.contains("..")
        && parse_strict_semver(tag).is_some()
}

/// Strictly validates that a URL points to one of the official Aria01 GitHub Releases pages:
/// - `https://github.com/KrayZerld/Aria01/releases`
/// - `https://github.com/KrayZerld/Aria01/releases/latest`
/// - `https://github.com/KrayZerld/Aria01/releases/tag/{valid_semver_tag}`
///
/// Rejects download asset paths (`/releases/download/...`), query strings, fragments,
/// custom ports, userinfo, backslashes, or encoded path separators.
pub fn normalize_allowed_release_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.contains('\\') {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("%2f") || lower.contains("%5c") {
        return None;
    }

    let parsed = reqwest::Url::parse(trimmed).ok()?;
    if parsed.scheme() != "https" {
        return None;
    }
    if parsed.host_str() != Some("github.com") {
        return None;
    }
    if parsed.port().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return None;
    }

    let path = parsed.path().trim_end_matches('/');
    if path == ALLOWED_RELEASE_PATH_PREFIX {
        return Some(ALLOWED_RELEASE_URL_PREFIX.to_string());
    }
    if path == format!("{ALLOWED_RELEASE_PATH_PREFIX}/latest") {
        return Some(format!("{ALLOWED_RELEASE_URL_PREFIX}/latest"));
    }
    if let Some(tag) = path.strip_prefix(&format!("{ALLOWED_RELEASE_PATH_PREFIX}/tag/")) {
        if is_valid_release_tag(tag) {
            return Some(format!("{ALLOWED_RELEASE_URL_PREFIX}/tag/{tag}"));
        }
    }
    None
}

fn check_release_status(status: reqwest::StatusCode) -> Result<(), AppError> {
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err(AppError::new(
            ErrorCode::UpstreamApi,
            "GitHub 暂无公开发行版或无法获取版本信息（HTTP 404）",
        ));
    }
    if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::TOO_MANY_REQUESTS
    {
        return Err(AppError::new(
            ErrorCode::UpstreamApi,
            format!(
                "GitHub API 访问受限，请稍后重试（HTTP {}）",
                status.as_u16()
            ),
        ));
    }
    if !status.is_success() {
        return Err(AppError::new(
            ErrorCode::UpstreamApi,
            format!("检查更新失败: GitHub 返回 HTTP {}", status.as_u16()),
        ));
    }
    Ok(())
}

async fn read_bounded_bytes(resp: reqwest::Response, limit: usize) -> Result<Vec<u8>, AppError> {
    let mut stream = resp.bytes_stream();
    let mut buf = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|err| {
            let msg = if err.is_timeout() {
                "读取版本响应超时，请稍后重试".to_string()
            } else {
                format!("读取版本响应失败: {}", err.without_url())
            };
            AppError::new(ErrorCode::Network, msg)
        })?;
        if buf.len().saturating_add(chunk.len()) > limit {
            return Err(AppError::new(
                ErrorCode::UpstreamApi,
                "版本响应体积超出安全上限",
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

/// Manually checks GitHub Releases for a newer Aria01 version (never auto-runs
/// in background and never self-replaces binaries).
pub async fn check_app_update(current_version: &str) -> Result<AppUpdateInfo, AppError> {
    let current_parsed = parse_strict_semver(current_version).ok_or_else(|| {
        AppError::new(
            ErrorCode::InvalidInput,
            format!("当前版本号格式无效: {current_version}"),
        )
    })?;

    let client = reqwest::Client::builder()
        .user_agent(concat!("Aria01/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(DEFAULT_TIMEOUT_SECS))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|err| AppError::internal("初始化更新检查客户端", err))?;

    let resp = client
        .get(GITHUB_LATEST_RELEASE_API)
        .timeout(Duration::from_secs(DEFAULT_TIMEOUT_SECS))
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|err| {
            let msg = if err.is_timeout() {
                "检查更新超时，请检查网络连接或代理设置".to_string()
            } else {
                format!("检查更新失败: {}", err.without_url())
            };
            AppError::new(ErrorCode::Network, msg)
        })?;

    check_release_status(resp.status())?;

    let body = read_bounded_bytes(resp, MAX_RELEASE_RESPONSE_BYTES).await?;
    let json: Value = serde_json::from_slice(&body)
        .map_err(|err| AppError::new(ErrorCode::UpstreamApi, format!("解析版本响应失败: {err}")))?;

    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::new(ErrorCode::UpstreamApi, "GitHub Release 缺少 tag_name 字段")
        })?;

    let latest_parsed = parse_strict_semver(tag).ok_or_else(|| {
        AppError::new(
            ErrorCode::UpstreamApi,
            format!("GitHub Release 版本号格式无效: {tag}"),
        )
    })?;
    let latest_version = latest_parsed.to_string();

    let raw_url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    let release_url = normalize_allowed_release_url(raw_url)
        .unwrap_or_else(|| ALLOWED_RELEASE_URL_PREFIX.to_string());
    let published_at = json
        .get("published_at")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let has_update = latest_parsed.cmp_precedence(&current_parsed).is_gt();
    Ok(AppUpdateInfo {
        current_version: current_parsed.to_string(),
        latest_version,
        has_update,
        release_url,
        published_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_release_is_not_up_to_date() {
        assert!(check_release_status(reqwest::StatusCode::NOT_FOUND)
            .unwrap_err()
            .message
            .contains("暂无公开发行版"));
        assert!(check_release_status(reqwest::StatusCode::TOO_MANY_REQUESTS)
            .unwrap_err()
            .message
            .contains("访问受限"));
        assert!(check_release_status(reqwest::StatusCode::OK).is_ok());
    }

    #[test]
    fn validates_strict_semver_and_precedence() {
        assert!(is_newer_semver("0.5.0", "0.6.0"));
        assert!(is_newer_semver("0.5.0", "v0.5.1"));
        assert!(is_newer_semver("0.5.0-rc.1", "0.5.0"));
        assert!(is_newer_semver("1.0.0-rc.2", "1.0.0-rc.10"));
        assert!(!is_newer_semver("0.5.0", "0.5.0-rc.1"));
        assert!(!is_newer_semver("0.5.0", "0.5.0"));
        assert!(!is_newer_semver("0.5.0", "0.4.9"));
        assert!(!is_newer_semver("1.0.0+abc", "1.0.0+xyz"));
        assert!(!is_newer_semver("0.5.0", "1.2"));
        assert!(!is_newer_semver("0.5.0", "1.2.3.4"));
        assert!(!is_newer_semver("0.5.0", "vv0.6.0"));
        assert!(parse_strict_semver("01.2.3").is_none());
        assert!(parse_strict_semver("1.2.3-01").is_none());
        assert!(parse_strict_semver("1.2.3+").is_none());
        assert!(parse_strict_semver("1.2.3-alpha!").is_none());
        assert!(parse_strict_semver("v0.5.0+build.1").is_some());
    }

    #[test]
    fn strictly_validates_official_release_urls() {
        assert!(normalize_allowed_release_url(
            "https://github.com/KrayZerld/Aria01/releases/tag/v0.5.0"
        )
        .is_some());
        assert!(normalize_allowed_release_url(
            "https://github.com/KrayZerld/Aria01/releases/latest"
        )
        .is_some());
        assert!(
            normalize_allowed_release_url("https://github.com/KrayZerld/Aria01/releases").is_some()
        );
        for bad in [
            "https://github.com/KrayZerld/Aria01/releases/download/v0.5.0/Aria01.zip",
            "https://github.com/KrayZerld/Aria01/releases/../issues",
            "https://github.com/KrayZerld/Aria01/releases?foo=bar",
            "https://evil.example/KrayZerld/Aria01/releases/tag/v0.5.0",
            "https://github.com:8443/KrayZerld/Aria01/releases/tag/v0.5.0",
            "http://github.com/KrayZerld/Aria01/releases/tag/v0.5.0",
        ] {
            assert!(
                normalize_allowed_release_url(bad).is_none(),
                "expected rejection for {bad}"
            );
        }
    }
}
