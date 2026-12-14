mod catalog;
mod library;
pub(crate) use library::PagedResult;
mod mutations;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::header::{HeaderMap, HeaderValue, COOKIE, REFERER, USER_AGENT};
use reqwest::redirect::Policy;
use serde_json::{json, Value};
use tokio::sync::{Mutex as AsyncMutex, RwLock};

use crate::infra::protocol::{validate_audio_url, validate_cover_url};
use crate::netease::crypto::{eapi_decrypt, eapi_encrypt, generate_device_id, weapi_encrypt};
use crate::netease::models::{NeteaseError, UserProfile};
use crate::netease::parser::{
    extract_user_profile, filter_essential_cookies, format_cookie_map, parse_cookie_header,
};

const WEB_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const EAPI_UA: &str = "Mozilla/5.0 (Linux; Android 13; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";

#[derive(Clone)]
struct ClientState {
    api_http: reqwest::Client,
    stream_http: reqwest::Client,
    audio_proxy_http: reqwest::Client,
    cover_http: reqwest::Client,
    follow_system_proxy: bool,
    cookies: HashMap<String, String>,
    device_id: String,
}

static EAPI_REQ_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
pub struct NeteaseClient {
    state: Arc<RwLock<ClientState>>,
    proxy_update_lock: Arc<AsyncMutex<()>>,
}

impl NeteaseClient {
    pub fn new(
        follow_system_proxy: bool,
        initial_cookie: Option<String>,
        device_id: Option<String>,
    ) -> Result<Self, NeteaseError> {
        let (api_http, stream_http, audio_proxy_http, cover_http) =
            build_http_clients(follow_system_proxy)?;
        let cookies = initial_cookie
            .map(|c| filter_essential_cookies(&parse_cookie_header(&c)))
            .unwrap_or_default();
        let resolved_device_id = device_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(generate_device_id);

        Ok(Self {
            state: Arc::new(RwLock::new(ClientState {
                api_http,
                stream_http,
                audio_proxy_http,
                cover_http,
                follow_system_proxy,
                cookies,
                device_id: resolved_device_id,
            })),
            proxy_update_lock: Arc::new(AsyncMutex::new(())),
        })
    }

    pub async fn set_follow_system_proxy(&self, follow: bool) -> Result<(), NeteaseError> {
        let _proxy_guard = self.proxy_update_lock.lock().await;
        let need_rebuild = {
            let guard = self.state.read().await;
            guard.follow_system_proxy != follow
        };
        if !need_rebuild {
            return Ok(());
        }
        let (api_http, stream_http, audio_proxy_http, cover_http) = build_http_clients(follow)?;
        let mut guard = self.state.write().await;
        guard.follow_system_proxy = follow;
        guard.api_http = api_http;
        guard.stream_http = stream_http;
        guard.audio_proxy_http = audio_proxy_http;
        guard.cover_http = cover_http;
        Ok(())
    }

    pub async fn http_client(&self) -> reqwest::Client {
        self.state.read().await.api_http.clone()
    }

    pub async fn stream_http_client(&self) -> reqwest::Client {
        self.state.read().await.stream_http.clone()
    }

    pub async fn audio_proxy_http_client(&self) -> reqwest::Client {
        self.state.read().await.audio_proxy_http.clone()
    }

    pub async fn cover_http_client(&self) -> reqwest::Client {
        self.state.read().await.cover_http.clone()
    }

    pub(crate) fn parse_and_validate_cookie(
        raw: &str,
    ) -> Result<HashMap<String, String>, NeteaseError> {
        if raw.contains('\r') || raw.contains('\n') {
            return Err(NeteaseError::InvalidInput(
                "Cookie 包含非法换行符，请粘贴单行 Cookie 字符串".into(),
            ));
        }
        let parsed = parse_cookie_header(raw);
        if parsed.is_empty() {
            return Err(NeteaseError::InvalidInput(
                "未能解析出有效的键值对，请检查 Cookie 格式".into(),
            ));
        }
        let filtered = filter_essential_cookies(&parsed);
        if filtered.is_empty() {
            return Err(NeteaseError::InvalidInput(
                "Cookie 中未包含有效的核心登录字段（如 MUSIC_U）或包含非法字符".into(),
            ));
        }
        let formatted = format_cookie_map(&filtered, false);
        HeaderValue::from_str(&formatted).map_err(|_| {
            NeteaseError::InvalidInput("Cookie 包含非 ASCII 或非法控制字符，无法发送".into())
        })?;
        Ok(filtered)
    }

    /// Validates a candidate cookie string without mutating active session cookies.
    pub async fn verify_cookie_string(
        &self,
        raw: &str,
    ) -> Result<Option<(UserProfile, HashMap<String, String>)>, NeteaseError> {
        let parsed = Self::parse_and_validate_cookie(raw)?;
        let has_music_u = parsed
            .get("MUSIC_U")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);
        if !has_music_u {
            return Ok(None);
        }

        match self
            .post_weapi_with_cookies("/weapi/w/nuser/account/get", json!({}), &parsed)
            .await
        {
            Ok(data) => {
                if let Some(profile) = extract_user_profile(&data) {
                    return Ok(Some((profile, parsed)));
                }
            }
            // Do not double-wait 36s on network transport failures by retrying EAPI blindly
            Err(err @ NeteaseError::Http(_)) => return Err(err),
            Err(_) => {}
        }

        let eapi_data = self
            .post_eapi_with_cookies(
                "https://interface3.music.163.com",
                "/eapi/w/nuser/account/get",
                "/api/w/nuser/account/get",
                json!({}),
                &parsed,
            )
            .await?;

        Ok(extract_user_profile(&eapi_data).map(|profile| (profile, parsed)))
    }

    /// Atomically applies already-verified session cookies and returns the serialized string.
    pub async fn apply_verified_cookies(&self, cookies: HashMap<String, String>) -> String {
        let filtered = filter_essential_cookies(&cookies);
        let exported = format_cookie_map(&filtered, false);
        let mut guard = self.state.write().await;
        guard.cookies = filtered;
        exported
    }

    pub async fn clear_cookies(&self) {
        let mut guard = self.state.write().await;
        guard.cookies.clear();
    }

    // Keep every request in a multi-step operation on the account we verified.
    pub(crate) async fn library_session(&self, uid: u64) -> Result<Self, NeteaseError> {
        let client = Self {
            state: Arc::new(RwLock::new(self.state.read().await.clone())),
            proxy_update_lock: Arc::new(AsyncMutex::new(())),
        };
        if uid == 0 || client.get_account_info().await?.map(|p| p.user_id) != Some(uid) {
            return Err(NeteaseError::AuthRequired);
        }
        Ok(client)
    }

    pub async fn has_session(&self) -> bool {
        let guard = self.state.read().await;
        guard
            .cookies
            .get("MUSIC_U")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
    }

    pub(crate) async fn post_weapi(
        &self,
        path: &str,
        payload: Value,
    ) -> Result<Value, NeteaseError> {
        let cookies = {
            let guard = self.state.read().await;
            guard.cookies.clone()
        };
        self.post_weapi_with_cookies(path, payload, &cookies).await
    }

    async fn post_weapi_with_cookies(
        &self,
        path: &str,
        mut payload: Value,
        cookies: &HashMap<String, String>,
    ) -> Result<Value, NeteaseError> {
        let http = self.http_client().await;
        let csrf = cookies.get("__csrf").cloned().unwrap_or_default();
        let cookie_header = format_cookie_map(cookies, false);

        if let Some(obj) = payload.as_object_mut() {
            obj.entry("csrf_token".to_string())
                .or_insert_with(|| Value::String(csrf.clone()));
        }

        let json_str =
            serde_json::to_string(&payload).map_err(|e| NeteaseError::Parse(e.to_string()))?;
        let encrypted = weapi_encrypt(&json_str)?;

        let separator = if path.contains('?') { "&" } else { "?" };
        let url = format!(
            "https://music.163.com{}{separator}csrf_token={}",
            path,
            urlencoding::encode(&csrf)
        );

        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(WEB_UA));
        headers.insert(REFERER, HeaderValue::from_static("https://music.163.com/"));
        if !cookie_header.is_empty() {
            let val = HeaderValue::from_str(&cookie_header).map_err(|_| {
                NeteaseError::InvalidInput("当前登录 Cookie 包含非法字符，请重新登录".into())
            })?;
            headers.insert(COOKIE, val);
        }

        let resp = http
            .post(&url)
            .headers(headers)
            .form(&[
                ("params", encrypted.params.as_str()),
                ("encSecKey", encrypted.enc_sec_key.as_str()),
            ])
            .send()
            .await?;

        let status = resp.status();
        if !status.is_success() {
            return Err(NeteaseError::Api {
                code: status.as_u16() as i64,
                message: format!("上游接口返回 HTTP {status}"),
            });
        }

        let text = resp.text().await?;
        serde_json::from_str(&text)
            .map_err(|e| NeteaseError::Parse(format!("weapi json error: {e}")))
    }

    pub(crate) async fn post_eapi(
        &self,
        eapi_path: &str,
        sign_path: &str,
        payload: Value,
    ) -> Result<Value, NeteaseError> {
        let cookies = {
            let guard = self.state.read().await;
            guard.cookies.clone()
        };
        self.post_eapi_with_cookies(
            "https://interface3.music.163.com",
            eapi_path,
            sign_path,
            payload,
            &cookies,
        )
        .await
    }

    async fn post_eapi_with_cookies(
        &self,
        host: &str,
        eapi_path: &str,
        sign_path: &str,
        mut payload: Value,
        cookies: &HashMap<String, String>,
    ) -> Result<Value, NeteaseError> {
        let (http, device_id) = {
            let guard = self.state.read().await;
            (guard.api_http.clone(), guard.device_id.clone())
        };
        let csrf = cookies.get("__csrf").cloned().unwrap_or_default();
        let cookie_header = format_cookie_map(cookies, true);

        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();

        let req_seq = EAPI_REQ_SEQ.fetch_add(1, Ordering::Relaxed) % 10_000;
        let header_obj = json!({
            "osver": "14",
            "deviceId": device_id,
            "appver": "8.10.90",
            "versioncode": "140",
            "mobilename": "",
            "buildver": (now_ms / 1000).to_string(),
            "resolution": "1920x1080",
            "__csrf": csrf,
            "os": "android",
            "channel": "",
            "requestId": format!("{}_{:04}", now_ms, req_seq),
        });

        if let Some(obj) = payload.as_object_mut() {
            obj.insert("header".to_string(), Value::String(header_obj.to_string()));
            obj.entry("e_r".to_string()).or_insert(Value::Bool(false));
        }

        let json_str =
            serde_json::to_string(&payload).map_err(|e| NeteaseError::Parse(e.to_string()))?;
        let encrypted_params = eapi_encrypt(sign_path, &json_str)?;
        let url = format!("{}{}", host, eapi_path);

        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(EAPI_UA));
        headers.insert(REFERER, HeaderValue::from_static("https://music.163.com/"));
        if !cookie_header.is_empty() {
            let val = HeaderValue::from_str(&cookie_header).map_err(|_| {
                NeteaseError::InvalidInput("当前登录 Cookie 包含非法字符，请重新登录".into())
            })?;
            headers.insert(COOKIE, val);
        }

        let resp = http
            .post(&url)
            .headers(headers)
            .form(&[("params", encrypted_params.as_str())])
            .send()
            .await?;

        let status = resp.status();
        if !status.is_success() {
            return Err(NeteaseError::Api {
                code: status.as_u16() as i64,
                message: format!("上游接口返回 HTTP {status}"),
            });
        }

        let raw_bytes = resp.bytes().await?;
        if let Ok(parsed) = serde_json::from_slice::<Value>(&raw_bytes) {
            return Ok(parsed);
        }

        // Fallback: decrypt AES-128-ECB EAPI ciphertext response when server enforces encrypted body
        if let Some(decrypted) = eapi_decrypt(&raw_bytes) {
            return serde_json::from_slice::<Value>(&decrypted)
                .map_err(|e| NeteaseError::Parse(format!("eapi decrypted json error: {e}")));
        }

        Err(NeteaseError::Parse(
            "eapi json error: invalid response body".into(),
        ))
    }

    pub async fn get_account_info(&self) -> Result<Option<UserProfile>, NeteaseError> {
        if !self.has_session().await {
            return Ok(None);
        }

        match self
            .post_weapi("/weapi/w/nuser/account/get", json!({}))
            .await
        {
            Ok(data) => {
                if let Some(profile) = extract_user_profile(&data) {
                    return Ok(Some(profile));
                }
            }
            // Fail fast on network errors instead of waiting another 18s on EAPI
            Err(err @ NeteaseError::Http(_)) => return Err(err),
            Err(_) => {}
        }

        // Fallback to EAPI account endpoint in case WEAPI returns null profile
        let eapi_data = self
            .post_eapi(
                "/eapi/w/nuser/account/get",
                "/api/w/nuser/account/get",
                json!({}),
            )
            .await?;

        Ok(extract_user_profile(&eapi_data))
    }
}

fn audio_redirect_policy() -> Policy {
    Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("Too many audio redirects");
        }
        if validate_audio_url(attempt.url().as_str()).is_ok() {
            attempt.follow()
        } else {
            attempt.error("Blocked redirect to unsafe audio host")
        }
    })
}

fn build_http_clients(
    follow_system_proxy: bool,
) -> Result<
    (
        reqwest::Client,
        reqwest::Client,
        reqwest::Client,
        reqwest::Client,
    ),
    NeteaseError,
> {
    let mut api_builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(18))
        .connect_timeout(Duration::from_secs(10));

    let mut stream_builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .redirect(audio_redirect_policy());

    let mut audio_proxy_builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(25))
        .connect_timeout(Duration::from_secs(10))
        .redirect(audio_redirect_policy());

    let mut cover_builder = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .connect_timeout(Duration::from_secs(10))
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                return attempt.error("Too many cover redirects");
            }
            if validate_cover_url(attempt.url().as_str()).is_ok() {
                attempt.follow()
            } else {
                attempt.error("Blocked redirect to non-allowlisted cover host")
            }
        }));

    if !follow_system_proxy {
        api_builder = api_builder.no_proxy();
        stream_builder = stream_builder.no_proxy();
        audio_proxy_builder = audio_proxy_builder.no_proxy();
        cover_builder = cover_builder.no_proxy();
    }

    Ok((
        api_builder.build()?,
        stream_builder.build()?,
        audio_proxy_builder.build()?,
        cover_builder.build()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_validation_strips_tracking_and_dirty_cookies_and_keeps_core_keys() {
        let huge_tracking = "A".repeat(2000);
        let raw = format!(
            "WM_NI={huge_tracking}; dirty_key=中文\x07值; MUSIC_U=abc123def; __csrf=csrf999; NMTID=nmt42; __remember_me=true"
        );
        let filtered = NeteaseClient::parse_and_validate_cookie(&raw).unwrap();
        assert_eq!(
            filtered.get("MUSIC_U").map(String::as_str),
            Some("abc123def")
        );
        assert_eq!(filtered.get("__csrf").map(String::as_str), Some("csrf999"));
        assert_eq!(filtered.get("NMTID").map(String::as_str), Some("nmt42"));
        assert_eq!(
            filtered.get("__remember_me").map(String::as_str),
            Some("true")
        );
        assert!(!filtered.contains_key("WM_NI"));
        assert!(!filtered.contains_key("dirty_key"));

        let exported = format_cookie_map(&filtered, false);
        assert!(exported.len() < 256);
    }

    #[test]
    fn cookie_validation_rejects_missing_core_keys() {
        let err = NeteaseClient::parse_and_validate_cookie("WM_NI=12345; foo=bar").unwrap_err();
        assert!(matches!(err, NeteaseError::InvalidInput(_)));
    }
}
