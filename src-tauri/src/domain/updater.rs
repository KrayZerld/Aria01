use std::cmp::Ordering;
use std::time::Duration;

use futures_util::StreamExt;
use serde::Serialize;
use serde_json::Value;

use crate::error::{AppError, ErrorCode};

const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/KrayZerld/Aria01/releases/latest";
const ALLOWED_RELEASE_URL_PREFIX: &str = "https://github.com/KrayZerld/Aria01/releases";
const ALLOWED_RELEASE_PATH_PREFIX: &str = "/KrayZerld/Aria01/releases";
const MAX_RELEASE_RESPONSE_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_url: String,
    pub published_at: Option<String>,
}

/// Parses, normalizes, and strictly validates that a URL points to the official
/// `https://github.com/KrayZerld/Aria01/releases` path (preventing path traversal
/// such as `/releases/../issues`, non-HTTPS schemes, custom ports, or userinfo).
pub fn normalize_allowed_release_url(raw: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(raw.trim()).ok()?;
    if parsed.scheme() != "https" {
        return None;
    }
    if parsed.host_str() != Some("github.com") {
        return None;
    }
    if parsed.port().is_some() || !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let path = parsed.path();
    let path_ok = path == ALLOWED_RELEASE_PATH_PREFIX
        || path.starts_with(&format!("{ALLOWED_RELEASE_PATH_PREFIX}/"));
    if !path_ok {
        return None;
    }
    Some(parsed.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StrictSemver {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<String>,
}

fn parse_semver_num_no_leading_zero(seg: &str) -> Option<u64> {
    if seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if seg.len() > 1 && seg.starts_with('0') {
        return None;
    }
    seg.parse::<u64>().ok()
}

fn is_valid_semver_ident(seg: &str) -> bool {
    !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn parse_strict_semver(raw: &str) -> Option<StrictSemver> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let (without_build, build_meta) = match stripped.split_once('+') {
        Some((rest, build)) => (rest, Some(build)),
        None => (stripped, None),
    };
    if let Some(build) = build_meta {
        if build.is_empty() || !build.split('.').all(is_valid_semver_ident) {
            return None;
        }
    }
    let (core, pre_raw) = match without_build.split_once('-') {
        Some((c, p)) if !p.is_empty() => (c, Some(p)),
        Some(_) => return None,
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parse_semver_num_no_leading_zero(parts.next()?)?;
    let minor = parse_semver_num_no_leading_zero(parts.next()?)?;
    let patch = parse_semver_num_no_leading_zero(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    let prerelease = match pre_raw {
        Some(p) => {
            let mut segs = Vec::new();
            for s in p.split('.') {
                if !is_valid_semver_ident(s) {
                    return None;
                }
                if s.bytes().all(|b| b.is_ascii_digit()) && s.len() > 1 && s.starts_with('0') {
                    return None;
                }
                segs.push(s.to_string());
            }
            segs
        }
        None => Vec::new(),
    };
    Some(StrictSemver {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn cmp_semver_precedence(a: &StrictSemver, b: &StrictSemver) -> Ordering {
    match (a.major, a.minor, a.patch).cmp(&(b.major, b.minor, b.patch)) {
        Ordering::Equal => {}
        ord => return ord,
    }
    match (a.prerelease.is_empty(), b.prerelease.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => {
            for (sa, sb) in a.prerelease.iter().zip(b.prerelease.iter()) {
                let ord = match (sa.parse::<u64>(), sb.parse::<u64>()) {
                    (Ok(na), Ok(nb)) => na.cmp(&nb),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => sa.cmp(sb),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            a.prerelease.len().cmp(&b.prerelease.len())
        }
    }
}

fn is_newer_semver(current: &str, latest: &str) -> bool {
    match (parse_strict_semver(current), parse_strict_semver(latest)) {
        (Some(cur), Some(lat)) => cmp_semver_precedence(&lat, &cur) == Ordering::Greater,
        _ => false,
    }
}

fn check_release_status(status: reqwest::StatusCode) -> Result<(), AppError> {
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err(AppError::new(
            ErrorCode::UpstreamApi,
            "GitHub 暂无公开发行版或无法获取版本信息（HTTP 404）",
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
            AppError::new(
                ErrorCode::Network,
                format!("读取版本响应失败: {}", err.without_url()),
            )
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
    let client = reqwest::Client::builder()
        .user_agent(concat!("Aria01/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|err| AppError::internal("初始化更新检查客户端", err))?;

    let resp = client
        .get(GITHUB_LATEST_RELEASE_API)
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

    if parse_strict_semver(tag).is_none() {
        return Err(AppError::new(
            ErrorCode::UpstreamApi,
            format!("GitHub Release 版本号格式无效: {tag}"),
        ));
    }

    let latest_version = tag
        .strip_prefix('v')
        .or_else(|| tag.strip_prefix('V'))
        .unwrap_or(tag)
        .to_string();

    let raw_url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or(ALLOWED_RELEASE_URL_PREFIX);
    let release_url = normalize_allowed_release_url(raw_url)
        .unwrap_or_else(|| ALLOWED_RELEASE_URL_PREFIX.to_string());
    let published_at = json
        .get("published_at")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let has_update = is_newer_semver(current_version, &latest_version);
    Ok(AppUpdateInfo {
        current_version: current_version.to_string(),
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
        assert!(check_release_status(reqwest::StatusCode::OK).is_ok());
    }

    #[test]
    fn validates_strict_semver_and_precedence() {
        assert!(is_newer_semver("0.5.0", "0.6.0"));
        assert!(is_newer_semver("0.5.0", "v0.5.1"));
        assert!(is_newer_semver("0.5.0-rc.1", "0.5.0"));
        assert!(!is_newer_semver("0.5.0", "0.5.0-rc.1"));
        assert!(!is_newer_semver("0.5.0", "0.5.0"));
        assert!(!is_newer_semver("0.5.0", "0.4.9"));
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
        assert!(
            normalize_allowed_release_url("https://github.com/KrayZerld/Aria01/releases").is_some()
        );
        assert!(normalize_allowed_release_url(
            "https://github.com/KrayZerld/Aria01/releases/../issues"
        )
        .is_none());
        assert!(normalize_allowed_release_url(
            "https://evil.example/KrayZerld/Aria01/releases/tag/v0.5.0"
        )
        .is_none());
        assert!(normalize_allowed_release_url(
            "https://github.com:8443/KrayZerld/Aria01/releases/tag/v0.5.0"
        )
        .is_none());
        assert!(normalize_allowed_release_url(
            "http://github.com/KrayZerld/Aria01/releases/tag/v0.5.0"
        )
        .is_none());
    }
}
