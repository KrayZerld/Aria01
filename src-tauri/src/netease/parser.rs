use std::collections::HashMap;

use serde_json::Value;

use crate::netease::models::{
    AlbumRef, AlbumSummary, ArtistRef, NeteaseError, PlaylistSummary, QualityLevel, ResolvedAudio,
    ResolvedTrackSource, Track, UserProfile,
};

pub fn ensure_api_ok(data: &Value, fallback_msg: &str) -> Result<(), NeteaseError> {
    let code = data.get("code").and_then(|v| v.as_i64()).unwrap_or(200);
    if code == 200 {
        return Ok(());
    }
    if code == 301 {
        return Err(NeteaseError::AuthRequired);
    }
    let message = data
        .get("message")
        .or_else(|| data.get("msg"))
        .and_then(|v| v.as_str())
        .unwrap_or(fallback_msg)
        .to_string();
    Err(NeteaseError::Api { code, message })
}

pub fn normalize_https(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("http://") {
        format!("https://{}", rest)
    } else {
        url.to_string()
    }
}

pub fn parse_cookie_header(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for segment in raw.split(';') {
        let trimmed = segment.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if !key.is_empty() && !val.is_empty() {
                map.insert(key.to_string(), val.to_string());
            }
        }
    }
    map
}

pub fn parse_single_set_cookie(raw: &str) -> Option<(String, String)> {
    let lower = raw.to_ascii_lowercase();
    // Ignore cookie-deletion headers (e.g. Max-Age=0) so they never clobber valid session cookies
    if lower.contains("max-age=0") || lower.contains("1970") {
        return None;
    }
    let first = raw.split(';').next()?.trim();
    let (k, v) = first.split_once('=')?;
    let key = k.trim();
    let val = v.trim();
    if key.is_empty() || val.is_empty() {
        return None;
    }
    Some((key.to_string(), val.to_string()))
}

pub fn format_cookie_map(map: &HashMap<String, String>, for_eapi: bool) -> String {
    let mut pairs: Vec<(&str, &str)> = map
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    if for_eapi {
        pairs.retain(|(k, _)| *k != "os" && *k != "appver");
        pairs.push(("os", "android"));
        pairs.push(("appver", "8.10.90"));
    }
    let mut out = String::new();
    for (idx, (k, v)) in pairs.into_iter().enumerate() {
        if idx > 0 {
            out.push_str("; ");
        }
        out.push_str(k);
        out.push('=');
        out.push_str(v);
    }
    out
}

pub fn parse_resolved_audio_item(
    track_id: u64,
    item: &Value,
) -> Result<ResolvedTrackSource, NeteaseError> {
    let raw_url = item
        .get("url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(NeteaseError::TrackUnavailable)?;

    let direct_url = normalize_https(raw_url);
    let br_bps = item.get("br").and_then(|v| v.as_u64()).unwrap_or(128_000);
    let bitrate_kbps = (br_bps / 1000) as u32;
    let format = item
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("mp3")
        .to_ascii_lowercase();
    let level_str = item
        .get("level")
        .and_then(|v| v.as_str())
        .unwrap_or("standard");
    let quality_level = QualityLevel::from_str_loose(level_str);

    let trial_obj = item
        .get("freeTrialInfo")
        .filter(|v| v.is_object() && !v.is_null());
    let is_trial = trial_obj.is_some();
    let trial_start_ms = trial_obj
        .and_then(|t| t.get("start"))
        .and_then(|v| v.as_u64())
        .map(|s| s.saturating_mul(1000));
    let trial_end_ms = trial_obj
        .and_then(|t| t.get("end"))
        .and_then(|v| v.as_u64())
        .map(|s| s.saturating_mul(1000));

    let quality_label = format!("{} {}kbps", format.to_uppercase(), bitrate_kbps);
    let quality_key = format!("{}_{}", quality_level.as_netease_level(), format);

    Ok(ResolvedTrackSource {
        direct_url,
        metadata: ResolvedAudio {
            track_id,
            quality_key,
            bitrate_kbps,
            format,
            quality_level,
            quality_label,
            is_trial,
            trial_start_ms,
            trial_end_ms,
            source_name: "netease".to_string(),
        },
    })
}

pub fn extract_user_profile(data: &Value) -> Option<UserProfile> {
    let profile = data.get("profile").filter(|v| v.is_object())?;
    let user_id = profile
        .get("userId")
        .and_then(|v| v.as_u64())
        .or_else(|| data.pointer("/account/id").and_then(|v| v.as_u64()))
        .unwrap_or(0);
    if user_id == 0 {
        return None;
    }

    let profile_vip = profile.get("vipType").and_then(|v| v.as_i64()).unwrap_or(0);
    let account_vip = data
        .pointer("/account/vipType")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);

    Some(UserProfile {
        user_id,
        nickname: profile
            .get("nickname")
            .and_then(|v| v.as_str())
            .unwrap_or("网易云用户")
            .to_string(),
        avatar_url: normalize_https(
            profile
                .get("avatarUrl")
                .and_then(|v| v.as_str())
                .unwrap_or(""),
        ),
        vip_type: if profile_vip > 0 {
            profile_vip
        } else {
            account_vip
        },
    })
}

pub fn parse_artist_ref(v: &Value) -> Option<ArtistRef> {
    let id = v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
    let name = v.get("name").and_then(|x| x.as_str())?.to_string();
    Some(ArtistRef { id, name })
}

pub fn parse_track(v: &Value, external_priv: Option<&Value>) -> Option<Track> {
    let id = v.get("id").and_then(|x| x.as_u64())?;
    let name = v.get("name").and_then(|x| x.as_str())?.to_string();

    let artists_arr = v
        .get("ar")
        .or_else(|| v.get("artists"))
        .and_then(|x| x.as_array());
    let artists: Vec<ArtistRef> = artists_arr
        .map(|arr| arr.iter().filter_map(parse_artist_ref).collect())
        .unwrap_or_default();

    let album_val = v.get("al").or_else(|| v.get("album"));
    let album_cover = normalize_https(
        album_val
            .and_then(|a| a.get("picUrl"))
            .and_then(|x| x.as_str())
            .unwrap_or(""),
    );
    let album = AlbumRef {
        id: album_val
            .and_then(|a| a.get("id"))
            .and_then(|x| x.as_u64())
            .unwrap_or(0),
        name: album_val
            .and_then(|a| a.get("name"))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        cover_url: album_cover.clone(),
    };

    let duration_ms = v
        .get("dt")
        .or_else(|| v.get("duration"))
        .and_then(|x| x.as_u64())
        .unwrap_or(0);

    let priv_obj = external_priv.or_else(|| v.get("privilege"));
    let st = priv_obj
        .and_then(|p| p.get("st"))
        .and_then(|x| x.as_i64())
        .or_else(|| v.get("st").and_then(|x| x.as_i64()))
        .unwrap_or(0);
    let no_copyright = v
        .get("noCopyrightRcmd")
        .map(|x| !x.is_null())
        .unwrap_or(false);
    let fee = priv_obj
        .and_then(|p| p.get("fee"))
        .and_then(|x| x.as_i64())
        .or_else(|| v.get("fee").and_then(|x| x.as_i64()))
        .unwrap_or(0);

    let playable = st >= 0 && !no_copyright;
    let is_vip = fee == 1;

    let max_quality = if let Some(lvl) = priv_obj
        .and_then(|p| p.get("maxBrLevel"))
        .and_then(|x| x.as_str())
    {
        QualityLevel::from_str_loose(lvl)
    } else if v.get("hr").map(|x| !x.is_null()).unwrap_or(false) {
        QualityLevel::Hires
    } else if v.get("sq").map(|x| !x.is_null()).unwrap_or(false) {
        QualityLevel::Lossless
    } else if v.get("h").map(|x| !x.is_null()).unwrap_or(false) {
        QualityLevel::Exhigh
    } else {
        QualityLevel::Standard
    };

    Some(Track {
        id,
        name,
        artists,
        album,
        duration_ms,
        cover_url: album_cover,
        playable,
        is_vip,
        max_quality,
    })
}

pub fn parse_playlist_summary(
    v: &Value,
    current_uid: u64,
    is_first: bool,
) -> Option<PlaylistSummary> {
    let id = v.get("id").and_then(|x| x.as_u64())?;
    let name = v.get("name").and_then(|x| x.as_str())?.to_string();
    let creator_id = v
        .pointer("/creator/userId")
        .and_then(|x| x.as_u64())
        .unwrap_or(0);
    let special_type = v.get("specialType").and_then(|x| x.as_i64()).unwrap_or(0);
    let is_liked_playlist =
        special_type == 5 || (is_first && current_uid > 0 && creator_id == current_uid);

    Some(PlaylistSummary {
        id,
        name,
        cover_url: normalize_https(
            v.get("coverImgUrl")
                .and_then(|x| x.as_str())
                .unwrap_or(""),
        ),
        track_count: v.get("trackCount").and_then(|x| x.as_u64()).unwrap_or(0),
        creator_id,
        creator_name: v
            .pointer("/creator/nickname")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string(),
        subscribed: v.get("subscribed").and_then(|x| x.as_bool()).unwrap_or(false),
        is_liked_playlist,
    })
}

pub fn parse_album_summary(v: &Value) -> Option<AlbumSummary> {
    let id = v.get("id").and_then(|x| x.as_u64())?;
    let name = v.get("name").and_then(|x| x.as_str())?.to_string();
    let artist_name = v
        .pointer("/artist/name")
        .and_then(|x| x.as_str())
        .or_else(|| {
            v.get("artists")
                .and_then(|a| a.as_array())
                .and_then(|arr| arr.first())
                .and_then(|first| first.get("name"))
                .and_then(|x| x.as_str())
        })
        .unwrap_or("")
        .to_string();

    Some(AlbumSummary {
        id,
        name,
        cover_url: normalize_https(v.get("picUrl").and_then(|x| x.as_str()).unwrap_or("")),
        artist_name,
        publish_time: v.get("publishTime").and_then(|x| x.as_i64()).unwrap_or(0),
        size: v.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ensure_api_ok_maps_auth_and_risk_control_codes() {
        assert!(ensure_api_ok(&json!({"code": 200}), "err").is_ok());

        let auth_err = ensure_api_ok(&json!({"code": 301, "msg": "Need login"}), "err").unwrap_err();
        assert!(matches!(auth_err, NeteaseError::AuthRequired));

        let risk_err = ensure_api_ok(&json!({"code": -460, "message": "Cheating"}), "err").unwrap_err();
        assert!(matches!(risk_err, NeteaseError::Api { code: -460, .. }));
    }
}
