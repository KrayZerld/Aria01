use serde::Serialize;
use tracing::warn;

use crate::netease::models::NeteaseError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    AuthRequired,
    TrackUnavailable,
    Network,
    UpstreamApi,
    InvalidInput,
    Storage,
    Internal,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppError {
    pub code: ErrorCode,
    pub message: String,
}

impl AppError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid_input(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidInput, message)
    }

    pub fn storage(context: &str, detail: impl std::fmt::Display) -> Self {
        warn!("{context}: {detail}");
        Self::new(
            ErrorCode::Storage,
            format!("{context}失败，请检查本地存储权限"),
        )
    }

    pub fn internal(context: &str, detail: impl std::fmt::Display) -> Self {
        warn!("{context}: {detail}");
        Self::new(ErrorCode::Internal, format!("{context}失败，请稍后重试"))
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{:?}] {}", self.code, self.message)
    }
}

impl From<NeteaseError> for AppError {
    fn from(err: NeteaseError) -> Self {
        match err {
            NeteaseError::AuthRequired => {
                Self::new(ErrorCode::AuthRequired, "请先登录网易云音乐账号")
            }
            NeteaseError::TrackUnavailable => Self::new(
                ErrorCode::TrackUnavailable,
                "该曲目因版权或音源限制暂不可播放",
            ),
            NeteaseError::Http(e) => {
                warn!("Upstream HTTP request failed: {e}");
                let message = if e.is_timeout() {
                    "网络请求超时，请检查网络连接或代理设置"
                } else if e.is_connect() {
                    "无法连接到音乐服务，请检查网络或代理设置"
                } else {
                    "网络请求失败，请稍后重试"
                };
                Self::new(ErrorCode::Network, message)
            }
            NeteaseError::Parse(detail) => {
                warn!("Upstream response parse error: {detail}");
                Self::new(ErrorCode::UpstreamApi, "音乐服务返回了异常数据，请稍后重试")
            }
            NeteaseError::Api { code, message } => {
                warn!("Upstream API returned code={code}: {message}");
                if code == 301 {
                    return Self::new(ErrorCode::AuthRequired, "登录状态已失效，请重新登录");
                }
                let trimmed = message.trim();
                let safe_msg = if !trimmed.is_empty() && trimmed.chars().count() <= 80 {
                    format!("{trimmed} (code={code})")
                } else {
                    format!("音乐服务拒绝了本次请求 (code={code})")
                };
                Self::new(ErrorCode::UpstreamApi, safe_msg)
            }
            NeteaseError::InvalidInput(msg) => Self::new(ErrorCode::InvalidInput, msg),
        }
    }
}
