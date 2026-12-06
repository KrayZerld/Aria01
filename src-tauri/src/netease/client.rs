use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::stream::{self, StreamExt};
use reqwest::header::{HeaderMap, HeaderValue, COOKIE, REFERER, USER_AGENT};
use reqwest::redirect::Policy;
use serde_json::{json, Value};
use tokio::sync::RwLock;

use crate::infra::protocol::{validate_audio_url, validate_cover_url};
use crate::netease::crypto::{eapi_decrypt, eapi_encrypt, generate_device_id, weapi_encrypt};
use crate::netease::lyric::parse_lrc;
use crate::netease::models::{
    AlbumDetail, AlbumSummary, ArtistDetail, ArtistRef, LyricLine, NeteaseError, PlaylistDetail,
    PlaylistSummary, QualityLevel, ResolvedTrackSource, SearchResult, Track, UserProfile,
};
use crate::netease::parser::{
    ensure_api_ok, extract_user_profile, format_cookie_map, normalize_https, parse_album_summary,
    parse_artist_ref, parse_artist_summary, parse_cookie_header, parse_playlist_summary,
    parse_resolved_audio_item, parse_track,
};

const WEB_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const EAPI_UA: &str = "Mozilla/5.0 (Linux; Android 13; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";

struct ClientState {
    api_http: reqwest::Client,
    stream_http: reqwest::Client,
    audio_proxy_http: reqwest::Client,
    cover_http: reqwest::Client,
    follow_system_proxy: bool,
    cookies: HashMap<String, String>,
    device_id: String,
}

#[derive(Clone)]
pub struct NeteaseClient {
    state: Arc<RwLock<ClientState>>,
}

impl NeteaseClient {
    pub fn new(
        follow_system_proxy: bool,
        initial_cookie: Option<String>,
    ) -> Result<Self, NeteaseError> {
        let (api_http, stream_http, audio_proxy_http, cover_http) =
            build_http_clients(follow_system_proxy)?;
        let cookies = initial_cookie
            .map(|c| parse_cookie_header(&c))
            .unwrap_or_default();

        Ok(Self {
            state: Arc::new(RwLock::new(ClientState {
                api_http,
                stream_http,
                audio_proxy_http,
                cover_http,
                follow_system_proxy,
                cookies,
                device_id: generate_device_id(),
            })),
        })
    }

    pub async fn set_follow_system_proxy(&self, follow: bool) -> Result<(), NeteaseError> {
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

    fn parse_and_validate_cookie(raw: &str) -> Result<HashMap<String, String>, NeteaseError> {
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
        let formatted = format_cookie_map(&parsed, false);
        HeaderValue::from_str(&formatted).map_err(|_| {
            NeteaseError::InvalidInput("Cookie 包含非 ASCII 或非法控制字符，无法发送".into())
        })?;
        Ok(parsed)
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

        let weapi_data = self
            .post_weapi_with_cookies("/weapi/w/nuser/account/get", json!({}), &parsed)
            .await;

        if let Ok(ref data) = weapi_data {
            if let Some(profile) = extract_user_profile(data) {
                return Ok(Some((profile, parsed)));
            }
        }

        let eapi_data = self
            .post_eapi_with_cookies(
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
        let exported = format_cookie_map(&cookies, false);
        let mut guard = self.state.write().await;
        guard.cookies = cookies;
        exported
    }

    pub async fn clear_cookies(&self) {
        let mut guard = self.state.write().await;
        guard.cookies.clear();
    }

    pub async fn has_session(&self) -> bool {
        let guard = self.state.read().await;
        guard
            .cookies
            .get("MUSIC_U")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
    }

    async fn post_weapi(&self, path: &str, payload: Value) -> Result<Value, NeteaseError> {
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

        let json_str = serde_json::to_string(&payload)
            .map_err(|e| NeteaseError::Parse(e.to_string()))?;
        let encrypted = weapi_encrypt(&json_str);

        let separator = if path.contains('?') { "&" } else { "?" };
        let url = format!(
            "https://music.163.com{}{separator}csrf_token={}",
            path,
            urlencoding::encode(&csrf)
        );

        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(WEB_UA));
        headers.insert(
            REFERER,
            HeaderValue::from_static("https://music.163.com/"),
        );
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

        let text = resp.text().await?;
        serde_json::from_str(&text)
            .map_err(|e| NeteaseError::Parse(format!("weapi json error: {e}")))
    }

    async fn post_eapi(
        &self,
        eapi_path: &str,
        sign_path: &str,
        payload: Value,
    ) -> Result<Value, NeteaseError> {
        let cookies = {
            let guard = self.state.read().await;
            guard.cookies.clone()
        };
        self.post_eapi_with_cookies(eapi_path, sign_path, payload, &cookies)
            .await
    }

    async fn post_eapi_with_cookies(
        &self,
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
            "requestId": format!("{}_0123", now_ms),
        });

        if let Some(obj) = payload.as_object_mut() {
            obj.insert(
                "header".to_string(),
                Value::String(header_obj.to_string()),
            );
            obj.entry("e_r".to_string()).or_insert(Value::Bool(false));
        }

        let json_str = serde_json::to_string(&payload)
            .map_err(|e| NeteaseError::Parse(e.to_string()))?;
        let encrypted_params = eapi_encrypt(sign_path, &json_str);
        let url = format!("https://interface3.music.163.com{}", eapi_path);

        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(EAPI_UA));
        headers.insert(
            REFERER,
            HeaderValue::from_static("https://music.163.com/"),
        );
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

        let raw_bytes = resp.bytes().await?;
        if let Ok(parsed) = serde_json::from_slice::<Value>(&raw_bytes) {
            return Ok(parsed);
        }

        // Fallback: decrypt AES-128-ECB EAPI ciphertext response when server enforces encrypted body
        if let Some(decrypted) = eapi_decrypt(&raw_bytes) {
            return serde_json::from_slice::<Value>(&decrypted)
                .map_err(|e| NeteaseError::Parse(format!("eapi decrypted json error: {e}")));
        }

        Err(NeteaseError::Parse("eapi json error: invalid response body".into()))
    }

    // -------------------------------------------------------------------------
    // Authentication
    // -------------------------------------------------------------------------

    pub async fn get_account_info(&self) -> Result<Option<UserProfile>, NeteaseError> {
        if !self.has_session().await {
            return Ok(None);
        }

        let weapi_data = self
            .post_weapi("/weapi/w/nuser/account/get", json!({}))
            .await;

        if let Ok(ref data) = weapi_data {
            if let Some(profile) = extract_user_profile(data) {
                return Ok(Some(profile));
            }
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

    // -------------------------------------------------------------------------
    // Discovery (Daily Recommendations & Personal FM)
    // -------------------------------------------------------------------------

    pub async fn get_daily_songs(&self) -> Result<Vec<Track>, NeteaseError> {
        if !self.has_session().await {
            return Err(NeteaseError::AuthRequired);
        }
        let data = self
            .post_weapi("/weapi/v3/discovery/recommend/songs", json!({}))
            .await?;

        ensure_api_ok(&data, "获取每日推荐失败")?;

        let items = data
            .pointer("/data/dailySongs")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        Ok(items.iter().filter_map(|v| parse_track(v, None)).collect())
    }

    pub async fn get_personal_fm(&self) -> Result<Vec<Track>, NeteaseError> {
        if !self.has_session().await {
            return Err(NeteaseError::AuthRequired);
        }

        let mut tracks = Vec::new();
        let mut seen = HashSet::new();

        for _ in 0..3 {
            let data = self
                .post_weapi("/weapi/v1/radio/get", json!({}))
                .await?;
            ensure_api_ok(&data, "获取私人 FM 失败")?;
            if let Some(arr) = data.get("data").and_then(|v| v.as_array()) {
                for item in arr {
                    if let Some(track) = parse_track(item, None) {
                        if seen.insert(track.id) {
                            tracks.push(track);
                        }
                    }
                }
            }
        }

        Ok(tracks)
    }

    // -------------------------------------------------------------------------
    // User Library & Playlists
    // -------------------------------------------------------------------------

    pub async fn get_user_playlists(&self, uid: u64) -> Result<Vec<PlaylistSummary>, NeteaseError> {
        let data = self
            .post_weapi(
                "/weapi/user/playlist",
                json!({
                    "uid": uid,
                    "limit": 100,
                    "offset": 0,
                    "includeVideo": false
                }),
            )
            .await?;

        ensure_api_ok(&data, "获取用户歌单失败")?;

        let items = data
            .get("playlist")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        Ok(items
            .iter()
            .enumerate()
            .filter_map(|(idx, v)| parse_playlist_summary(v, uid, idx == 0))
            .collect())
    }

    pub async fn get_playlist_detail(&self, id: u64) -> Result<PlaylistDetail, NeteaseError> {
        let data = self
            .post_weapi(
                "/weapi/v6/playlist/detail",
                json!({ "id": id, "n": 1000, "s": 0 }),
            )
            .await?;

        ensure_api_ok(&data, "获取歌单详情失败")?;

        let playlist = data
            .get("playlist")
            .ok_or_else(|| NeteaseError::Parse("missing playlist object".into()))?;

        let mut priv_map: HashMap<u64, &Value> = HashMap::new();
        if let Some(privs) = data.get("privileges").and_then(|v| v.as_array()) {
            for p in privs {
                if let Some(tid) = p.get("id").and_then(|v| v.as_u64()) {
                    priv_map.insert(tid, p);
                }
            }
        }

        let initial_tracks: Vec<Track> = playlist
            .get("tracks")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| {
                        let tid = t.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
                        parse_track(t, priv_map.get(&tid).copied())
                    })
                    .collect()
            })
            .unwrap_or_default();

        let track_ids: Vec<u64> = playlist
            .get("trackIds")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.get("id").and_then(|v| v.as_u64()))
                    .collect()
            })
            .unwrap_or_default();

        // Fetch full track details if Netease truncated `tracks` (up to 2000 tracks with bounded concurrency)
        let tracks = if track_ids.len() > initial_tracks.len() && !track_ids.is_empty() {
            let capped: Vec<u64> = track_ids.into_iter().take(2000).collect();
            match self.get_song_details(&capped).await {
                Ok(full) if !full.is_empty() => full,
                Ok(_) => initial_tracks,
                Err(err) => {
                    tracing::warn!("Failed fetching full playlist track details for {id}: {err}");
                    initial_tracks
                }
            }
        } else {
            initial_tracks
        };

        Ok(PlaylistDetail {
            id: playlist.get("id").and_then(|v| v.as_u64()).unwrap_or(id),
            name: playlist
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            description: playlist
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            cover_url: normalize_https(
                playlist
                    .get("coverImgUrl")
                    .and_then(|v| v.as_str())
                    .unwrap_or(""),
            ),
            creator_id: playlist
                .pointer("/creator/userId")
                .and_then(|v| v.as_u64())
                .unwrap_or(0),
            creator_name: playlist
                .pointer("/creator/nickname")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            track_count: playlist
                .get("trackCount")
                .and_then(|v| v.as_u64())
                .unwrap_or(tracks.len() as u64),
            subscribed: playlist
                .get("subscribed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            tracks,
        })
    }

    pub async fn get_song_details(&self, ids: &[u64]) -> Result<Vec<Track>, NeteaseError> {
        let chunks: Vec<Vec<u64>> = ids.chunks(250).map(|c| c.to_vec()).collect();
        let mut results = stream::iter(chunks.into_iter().map(|chunk| async move {
            let c_param: Vec<Value> = chunk.iter().map(|id| json!({ "id": id })).collect();
            let c_str = serde_json::to_string(&c_param)
                .map_err(|e| NeteaseError::Parse(e.to_string()))?;

            let data = self
                .post_weapi("/weapi/v3/song/detail", json!({ "c": c_str }))
                .await?;
            ensure_api_ok(&data, "获取曲目详情失败")?;

            let mut priv_map: HashMap<u64, &Value> = HashMap::new();
            if let Some(privs) = data.get("privileges").and_then(|v| v.as_array()) {
                for p in privs {
                    if let Some(tid) = p.get("id").and_then(|v| v.as_u64()) {
                        priv_map.insert(tid, p);
                    }
                }
            }

            let mut batch = Vec::with_capacity(chunk.len());
            if let Some(songs) = data.get("songs").and_then(|v| v.as_array()) {
                for s in songs {
                    let tid = s.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
                    if let Some(track) = parse_track(s, priv_map.get(&tid).copied()) {
                        batch.push(track);
                    }
                }
            }
            Ok::<Vec<Track>, NeteaseError>(batch)
        }))
        .buffered(4);

        let mut all_tracks = Vec::with_capacity(ids.len());
        while let Some(batch_res) = results.next().await {
            all_tracks.extend(batch_res?);
        }

        Ok(all_tracks)
    }

    pub async fn get_liked_ids(&self, uid: u64) -> Result<Vec<u64>, NeteaseError> {
        let data = self
            .post_weapi("/weapi/song/like/get", json!({ "uid": uid }))
            .await?;
        ensure_api_ok(&data, "获取红心曲目列表失败")?;

        let ids = data
            .get("ids")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|x| x.as_u64()).collect())
            .unwrap_or_default();
        Ok(ids)
    }

    pub async fn like_track(
        &self,
        track_id: u64,
        like: bool,
        liked_playlist_id: Option<u64>,
    ) -> Result<(), NeteaseError> {
        if !self.has_session().await {
            return Err(NeteaseError::AuthRequired);
        }
        let data = self
            .post_eapi(
                "/eapi/radio/like",
                "/api/radio/like",
                json!({
                    "alg": "itembased",
                    "trackId": track_id.to_string(),
                    "like": like.to_string(),
                    "time": "3"
                }),
            )
            .await?;

        match ensure_api_ok(&data, "红心操作失败") {
            Ok(()) => Ok(()),
            Err(NeteaseError::Api {
                code: -460 | -462 | 250 | 400,
                ..
            }) if liked_playlist_id.is_some() => {
                let pid = liked_playlist_id.unwrap_or(0);
                let op = if like { "add" } else { "del" };
                let fallback = self
                    .post_eapi(
                        "/eapi/playlist/manipulate/tracks",
                        "/api/playlist/manipulate/tracks",
                        json!({
                            "op": op,
                            "pid": pid.to_string(),
                            "trackIds": format!("[{}]", track_id),
                            "imme": "true"
                        }),
                    )
                    .await?;
                ensure_api_ok(&fallback, "红心操作失败")
            }
            Err(err) => Err(err),
        }
    }

    pub async fn fm_trash(&self, track_id: u64) -> Result<(), NeteaseError> {
        if !self.has_session().await {
            return Err(NeteaseError::AuthRequired);
        }
        let data = self
            .post_eapi(
                "/eapi/radio/trash/add",
                "/api/radio/trash/add",
                json!({
                    "alg": "RT",
                    "songId": track_id.to_string(),
                    "time": "25"
                }),
            )
            .await?;
        ensure_api_ok(&data, "私人 FM 移出失败")
    }

    pub async fn scrobble(
        &self,
        track_id: u64,
        source_id: u64,
        played_secs: u64,
    ) -> Result<(), NeteaseError> {
        if !self.has_session().await {
            return Err(NeteaseError::AuthRequired);
        }
        let logs = json!([{
            "action": "play",
            "json": {
                "download": 0,
                "end": "playend",
                "id": track_id,
                "sourceId": source_id,
                "time": played_secs,
                "type": "song",
                "wifi": 0,
                "source": "list"
            }
        }]);
        let logs_str =
            serde_json::to_string(&logs).map_err(|e| NeteaseError::Parse(e.to_string()))?;
        let data = self
            .post_eapi(
                "/eapi/feedback/weblog",
                "/api/feedback/weblog",
                json!({ "logs": logs_str }),
            )
            .await?;
        ensure_api_ok(&data, "听歌打卡上报失败")
    }

    pub async fn subscribe_playlist(
        &self,
        playlist_id: u64,
        subscribe: bool,
    ) -> Result<(), NeteaseError> {
        if !self.has_session().await {
            return Err(NeteaseError::AuthRequired);
        }
        let (eapi_path, sign_path) = if subscribe {
            ("/eapi/playlist/subscribe", "/api/playlist/subscribe")
        } else {
            ("/eapi/playlist/unsubscribe", "/api/playlist/unsubscribe")
        };
        let data = self
            .post_eapi(
                eapi_path,
                sign_path,
                json!({ "id": playlist_id.to_string() }),
            )
            .await?;

        ensure_api_ok(&data, "收藏歌单失败")
    }

    pub async fn get_subscribed_albums(&self) -> Result<Vec<AlbumSummary>, NeteaseError> {
        if !self.has_session().await {
            return Err(NeteaseError::AuthRequired);
        }

        let mut all_albums = Vec::new();
        let mut seen_ids = HashSet::new();
        let limit: u32 = 100;

        for page in 0..5u32 {
            let offset = page * limit;
            let data = self
                .post_weapi(
                    "/weapi/album/sublist",
                    json!({
                        "limit": limit,
                        "offset": offset,
                        "total": true
                    }),
                )
                .await?;

            ensure_api_ok(&data, "获取已收藏专辑失败")?;

            let items = data
                .get("data")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();

            if items.is_empty() {
                break;
            }

            for item in &items {
                if let Some(album) = parse_album_summary(item) {
                    if seen_ids.insert(album.id) {
                        all_albums.push(album);
                    }
                }
            }

            let has_more = data
                .get("hasMore")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if !has_more || (items.len() as u32) < limit {
                break;
            }
        }

        Ok(all_albums)
    }

    pub async fn subscribe_album(
        &self,
        album_id: u64,
        subscribe: bool,
    ) -> Result<(), NeteaseError> {
        if !self.has_session().await {
            return Err(NeteaseError::AuthRequired);
        }
        let (eapi_path, sign_path) = if subscribe {
            ("/eapi/album/sub", "/api/album/sub")
        } else {
            ("/eapi/album/unsub", "/api/album/unsub")
        };
        let data = self
            .post_eapi(
                eapi_path,
                sign_path,
                json!({ "id": album_id.to_string() }),
            )
            .await?;

        ensure_api_ok(&data, "收藏专辑失败")
    }

    pub async fn get_recent_songs(&self, limit: u32) -> Result<Vec<Track>, NeteaseError> {
        if !self.has_session().await {
            return Err(NeteaseError::AuthRequired);
        }
        let data = self
            .post_weapi("/weapi/play-record/song/list", json!({ "limit": limit }))
            .await?;

        ensure_api_ok(&data, "获取最近播放失败")?;

        let list = data
            .pointer("/data/list")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let tracks: Vec<Track> = list
            .iter()
            .filter_map(|entry| entry.get("data").and_then(|d| parse_track(d, None)))
            .collect();

        Ok(tracks)
    }

    // -------------------------------------------------------------------------
    // Search, Album Detail & Artist Detail
    // -------------------------------------------------------------------------

    pub async fn search(
        &self,
        keywords: &str,
        search_type: u32,
        limit: u32,
        offset: u32,
    ) -> Result<SearchResult, NeteaseError> {
        let data = self
            .post_weapi(
                "/weapi/cloudsearch/pc",
                json!({
                    "s": keywords,
                    "type": search_type,
                    "limit": limit,
                    "offset": offset,
                    "total": true
                }),
            )
            .await?;

        ensure_api_ok(&data, "搜索请求被拒绝")?;

        let result = data.get("result").cloned().unwrap_or(Value::Null);

        let tracks: Vec<Track> = result
            .get("songs")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|s| parse_track(s, None)).collect())
            .unwrap_or_default();

        let playlists: Vec<PlaylistSummary> = result
            .get("playlists")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|p| parse_playlist_summary(p, 0, false))
                    .collect()
            })
            .unwrap_or_default();

        let albums: Vec<AlbumSummary> = result
            .get("albums")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(parse_album_summary).collect())
            .unwrap_or_default();

        let artists: Vec<_> = result
            .get("artists")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(parse_artist_summary).collect())
            .unwrap_or_default();

        let (returned_count, total) = match search_type {
            1000 => (
                playlists.len() as u64,
                result
                    .get("playlistCount")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(playlists.len() as u64),
            ),
            10 => (
                albums.len() as u64,
                result
                    .get("albumCount")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(albums.len() as u64),
            ),
            100 => (
                artists.len() as u64,
                result
                    .get("artistCount")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(artists.len() as u64),
            ),
            _ => (
                tracks.len() as u64,
                result
                    .get("songCount")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(tracks.len() as u64),
            ),
        };

        let explicit_has_more = result.get("hasMore").and_then(|v| v.as_bool());
        let has_more = returned_count > 0
            && explicit_has_more
                .unwrap_or_else(|| (offset as u64).saturating_add(returned_count) < total);

        Ok(SearchResult {
            tracks,
            playlists,
            albums,
            artists,
            has_more,
            total,
        })
    }

    pub async fn get_album_detail(&self, id: u64) -> Result<AlbumDetail, NeteaseError> {
        let path = format!("/weapi/v1/album/{}", id);
        let data = self.post_weapi(&path, json!({})).await?;

        ensure_api_ok(&data, "获取专辑详情失败")?;

        let album = data
            .get("album")
            .ok_or_else(|| NeteaseError::Parse("missing album object".into()))?;

        let cover_url = normalize_https(album.get("picUrl").and_then(|v| v.as_str()).unwrap_or(""));
        let album_name = album
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let artists: Vec<ArtistRef> = album
            .get("artists")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(parse_artist_ref).collect())
            .unwrap_or_default();

        let tracks: Vec<Track> = data
            .get("songs")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|s| {
                        let mut track = parse_track(s, None)?;
                        if track.cover_url.is_empty() {
                            track.cover_url = cover_url.clone();
                        }
                        if track.album.cover_url.is_empty() {
                            track.album.cover_url = cover_url.clone();
                        }
                        if track.album.name.is_empty() {
                            track.album.name = album_name.clone();
                        }
                        Some(track)
                    })
                    .collect()
            })
            .unwrap_or_default();

        Ok(AlbumDetail {
            id: album.get("id").and_then(|v| v.as_u64()).unwrap_or(id),
            name: album_name,
            description: album
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            cover_url,
            artists,
            publish_time: album
                .get("publishTime")
                .and_then(|v| v.as_i64())
                .unwrap_or(0),
            tracks,
        })
    }

    pub async fn get_artist_detail(&self, id: u64) -> Result<ArtistDetail, NeteaseError> {
        let artist_path = format!("/weapi/v1/artist/{}", id);
        let albums_path = format!("/weapi/artist/albums/{}", id);

        let (artist_res, albums_res) = tokio::join!(
            self.post_weapi(&artist_path, json!({})),
            self.post_weapi(
                &albums_path,
                json!({ "limit": 24, "offset": 0, "total": true }),
            )
        );

        let artist_data = artist_res?;
        ensure_api_ok(&artist_data, "获取歌手信息失败")?;

        let artist = artist_data
            .get("artist")
            .ok_or_else(|| NeteaseError::Parse("missing artist object".into()))?;

        let hot_tracks: Vec<Track> = artist_data
            .get("hotSongs")
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|s| parse_track(s, None)).collect())
            .unwrap_or_default();

        let albums: Vec<AlbumSummary> = match albums_res {
            Ok(d) => match ensure_api_ok(&d, "获取歌手专辑失败") {
                Ok(()) => d
                    .get("hotAlbums")
                    .and_then(|v| v.as_array())
                    .map(|arr| arr.iter().filter_map(parse_album_summary).collect())
                    .unwrap_or_default(),
                Err(err) => {
                    tracing::warn!("Failed fetching artist {id} albums API response: {err}");
                    Vec::new()
                }
            },
            Err(err) => {
                tracing::warn!("Failed fetching artist {id} albums: {err}");
                Vec::new()
            }
        };

        Ok(ArtistDetail {
            id: artist.get("id").and_then(|v| v.as_u64()).unwrap_or(id),
            name: artist
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            avatar_url: normalize_https(
                artist
                    .get("img1v1Url")
                    .or_else(|| artist.get("picUrl"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(""),
            ),
            brief_desc: artist
                .get("briefDesc")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            hot_tracks,
            albums,
        })
    }

    // -------------------------------------------------------------------------
    // Audio Stream URL (EAPI) & Lyrics
    // -------------------------------------------------------------------------

    pub async fn get_song_url_v1(
        &self,
        track_id: u64,
        level: QualityLevel,
    ) -> Result<ResolvedTrackSource, NeteaseError> {
        let encode_type = match level {
            QualityLevel::Lossless | QualityLevel::Hires => "flac",
            QualityLevel::Exhigh | QualityLevel::Standard => "mp3",
        };

        let payload = json!({
            "ids": format!("[{}]", track_id),
            "level": level.as_netease_level(),
            "encodeType": encode_type
        });

        let data = self
            .post_eapi(
                "/eapi/song/enhance/player/url/v1",
                "/api/song/enhance/player/url/v1",
                payload,
            )
            .await?;

        ensure_api_ok(&data, "获取音频播放地址失败")?;

        let item = data
            .get("data")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
            .ok_or(NeteaseError::TrackUnavailable)?;

        parse_resolved_audio_item(track_id, item)
    }

    pub async fn get_lyric(&self, track_id: u64) -> Result<Vec<LyricLine>, NeteaseError> {
        let data = self
            .post_weapi(
                "/weapi/song/lyric",
                json!({
                    "id": track_id,
                    "lv": -1,
                    "kv": -1,
                    "tv": -1
                }),
            )
            .await?;

        ensure_api_ok(&data, "获取歌词失败")?;

        let raw_lrc = data
            .pointer("/lrc/lyric")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        Ok(parse_lrc(raw_lrc))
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
) -> Result<(reqwest::Client, reqwest::Client, reqwest::Client, reqwest::Client), NeteaseError> {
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
