use std::collections::HashMap;

use futures_util::stream::{self, StreamExt};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::commands::AppState;
use crate::infra::hibernate::MAIN_WINDOW_LABEL;
use crate::infra::mcp_bridge::runtime_file::now_unix_ms;
use crate::infra::mcp_bridge::{LivePlaybackState, McpBridgeController};
use crate::infra::state_store::DjPickMeta;
use crate::netease::models::{Track, UserProfile};

const BATCH_RESOLVE_CONCURRENCY: usize = 4;

async fn resolve_profile(state: &AppState) -> (bool, Option<UserProfile>) {
    if !state.netease.has_session().await {
        return (false, None);
    }
    if let Some(cached) = state.hibernate.cached_profile() {
        return (true, Some(cached));
    }
    match state.netease.get_account_info().await {
        Ok(Some(profile)) => {
            state.hibernate.set_cached_profile(Some(profile.clone()));
            (true, Some(profile))
        }
        _ => (false, None),
    }
}

fn build_playback_snapshot_fallback(state: &AppState) -> LivePlaybackState {
    let snap = state.state_store.get_playback_snapshot();
    let settings = state.state_store.get_settings();
    let current_track =
        if snap.current_index >= 0 && (snap.current_index as usize) < snap.queue.len() {
            Some(snap.queue[snap.current_index as usize].clone())
        } else {
            None
        };

    let upcoming_start = if snap.current_index >= 0 {
        (snap.current_index as usize).saturating_add(1)
    } else {
        0
    };
    let upcoming_tracks: Vec<Track> = snap
        .queue
        .iter()
        .skip(upcoming_start)
        .take(8)
        .cloned()
        .collect();
    let next_is_dj_pick = upcoming_tracks
        .first()
        .map(|t| snap.dj_picks.contains_key(&t.id.to_string()))
        .unwrap_or(false);

    LivePlaybackState {
        is_playing: state.hibernate.is_playing(),
        is_fm_mode: false,
        play_mode: snap.play_mode,
        volume: snap.volume,
        muted: snap.muted,
        eq_preset: settings.eq_preset,
        current_index: snap.current_index,
        current_time_sec: 0.0,
        duration_sec: current_track
            .as_ref()
            .map(|t| (t.duration_ms as f64) / 1000.0)
            .unwrap_or(0.0),
        current_track,
        queue_length: snap.queue.len(),
        upcoming_tracks,
        next_is_dj_pick,
        dj_picks: snap.dj_picks,
        updated_at_ms: now_unix_ms(),
    }
}

fn effective_live_state(state: &AppState, controller: &McpBridgeController) -> LivePlaybackState {
    if state.hibernate.is_hibernated() {
        let mut fallback = build_playback_snapshot_fallback(state);
        fallback.is_playing = false;
        return fallback;
    }
    controller
        .get_live_state()
        .unwrap_or_else(|| build_playback_snapshot_fallback(state))
}

async fn validate_track_for_playback(state: &AppState, track_id: u64) -> Result<Track, String> {
    let tracks = state
        .netease
        .get_song_details(&[track_id])
        .await
        .map_err(|e| format!("查询曲目详情失败: {e}"))?;
    let track = tracks
        .into_iter()
        .find(|t| t.id == track_id)
        .ok_or_else(|| format!("未找到曲目 ID={track_id}"))?;
    if !track.playable {
        return Err(format!(
            "TRACK_UNAVAILABLE: 《{}》因版权限制暂不可播",
            track.name
        ));
    }

    let settings = state.state_store.get_settings();
    if settings.skip_trial_tracks {
        match state
            .resolver
            .resolve(&track, settings.preferred_quality)
            .await
        {
            Ok(mut resolved) => {
                if resolved.metadata.is_trial {
                    return Err(format!(
                        "TRIAL_SKIPPED: 《{}》仅为 VIP 30 秒试听片段（已开启跳过试听）",
                        track.name
                    ));
                }
                resolved.metadata.source_name = state.resolver.name().to_string();
                state.cache.register_stream(resolved);
            }
            Err(err) => {
                return Err(format!("TRACK_UNAVAILABLE: 解析音源失败（{err}）"));
            }
        }
    }

    Ok(track)
}

async fn validate_tracks_batch(
    state: &AppState,
    track_ids: &[u64],
) -> Result<Vec<(usize, Track)>, String> {
    let fetched = state
        .netease
        .get_song_details(track_ids)
        .await
        .map_err(|e| format!("批量查询曲目详情失败: {e}"))?;
    let by_id: HashMap<u64, Track> = fetched.into_iter().map(|t| (t.id, t)).collect();

    let candidates: Vec<(usize, Track)> = track_ids
        .iter()
        .enumerate()
        .filter_map(|(orig_idx, tid)| {
            let track = by_id.get(tid)?;
            track.playable.then(|| (orig_idx, track.clone()))
        })
        .collect();

    let settings = state.state_store.get_settings();
    if !settings.skip_trial_tracks {
        return Ok(candidates);
    }

    let preferred = settings.preferred_quality;
    let resolved_list = stream::iter(candidates.into_iter().map(|(orig_idx, track)| {
        let resolver = state.resolver.clone();
        let cache = state.cache.clone();
        async move {
            match resolver.resolve(&track, preferred).await {
                Ok(mut resolved) if !resolved.metadata.is_trial => {
                    resolved.metadata.source_name = resolver.name().to_string();
                    cache.register_stream(resolved);
                    Some((orig_idx, track))
                }
                _ => None,
            }
        }
    }))
    .buffered(BATCH_RESOLVE_CONCURRENCY)
    .collect::<Vec<_>>()
    .await;

    Ok(resolved_list.into_iter().flatten().collect())
}

pub(crate) fn resolve_filtered_start_index(
    validated_orig_indices: &[usize],
    requested_start_index: usize,
) -> usize {
    if validated_orig_indices.is_empty() {
        return 0;
    }
    if let Some(exact) = validated_orig_indices
        .iter()
        .position(|&orig| orig == requested_start_index)
    {
        return exact;
    }
    if let Some(next_after) = validated_orig_indices
        .iter()
        .position(|&orig| orig > requested_start_index)
    {
        return next_after;
    }
    0
}

pub(crate) async fn handle_rpc(
    app: &AppHandle,
    controller: &McpBridgeController,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    let state = app
        .try_state::<AppState>()
        .ok_or_else(|| "Aria01 后端尚未就绪".to_string())?;

    match method {
        "get_now_playing" => {
            let (authenticated, profile) = resolve_profile(&state).await;
            let settings = state.state_store.get_settings();
            let playback = effective_live_state(&state, controller);
            Ok(json!({
                "running": true,
                "authenticated": authenticated,
                "profile": profile,
                "hibernated": state.hibernate.is_hibernated(),
                "settings": {
                    "eqPreset": settings.eq_preset,
                    "skipTrialTracks": settings.skip_trial_tracks,
                    "preferredQuality": settings.preferred_quality
                },
                "playback": playback
            }))
        }

        "get_lyrics" => {
            let track_id = params
                .get("trackId")
                .and_then(|v| v.as_u64())
                .or_else(|| {
                    effective_live_state(&state, controller)
                        .current_track
                        .map(|t| t.id)
                })
                .ok_or_else(|| "请提供 trackId，或先播放一首曲目".to_string())?;
            let lyrics = state
                .netease
                .get_lyric(track_id)
                .await
                .map_err(|e| format!("获取歌词失败: {e}"))?;
            Ok(json!({
                "trackId": track_id,
                "lines": lyrics
            }))
        }

        "search_music" => {
            let keywords = params
                .get("keywords")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            if keywords.is_empty() {
                return Err("搜索关键词不能为空".to_string());
            }
            let search_type = params
                .get("searchType")
                .and_then(|v| v.as_u64())
                .unwrap_or(1) as u32;
            let limit = params
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(15)
                .clamp(1, 50) as u32;
            let offset = params.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as u32;

            let result = state
                .netease
                .search(keywords, search_type, limit, offset)
                .await
                .map_err(|e| format!("搜索失败: {e}"))?;
            serde_json::to_value(result).map_err(|e| e.to_string())
        }

        "get_daily_recommend" => {
            let limit = params
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(30)
                .clamp(1, 60) as usize;
            let mut songs = state
                .netease
                .get_daily_songs()
                .await
                .map_err(|e| format!("获取每日推荐失败: {e}"))?;
            songs.truncate(limit);
            Ok(json!({ "tracks": songs }))
        }

        "get_user_playlists" => {
            let (authenticated, profile) = resolve_profile(&state).await;
            let Some(profile) = profile.filter(|_| authenticated) else {
                return Err("AUTH_REQUIRED: 请先在 Aria01 中登录网易云音乐账号".to_string());
            };
            let playlists = state
                .netease
                .get_user_playlists(profile.user_id)
                .await
                .map_err(|e| format!("获取用户歌单失败: {e}"))?;
            Ok(json!({
                "userId": profile.user_id,
                "playlists": playlists
            }))
        }

        "get_playlist_tracks" => {
            let playlist_id = params
                .get("playlistId")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| "playlistId 不能为空".to_string())?;
            let offset = params.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let limit = params
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(40)
                .clamp(1, 100) as usize;

            let detail = state
                .netease
                .get_playlist_detail(playlist_id)
                .await
                .map_err(|e| format!("获取歌单详情失败: {e}"))?;
            let total_loaded = detail.tracks.len();
            let slice: Vec<Track> = detail.tracks.into_iter().skip(offset).take(limit).collect();
            Ok(json!({
                "id": detail.id,
                "name": detail.name,
                "description": detail.description,
                "trackCount": detail.track_count,
                "totalLoaded": total_loaded,
                "offset": offset,
                "tracks": slice
            }))
        }

        "get_recent_tracks" => {
            let limit = params
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(30)
                .clamp(1, 100) as usize;
            let mut tracks = state
                .local_history
                .snapshot()
                .map_err(|e| format!("获取最近播放失败: {e}"))?;
            tracks.truncate(limit);
            Ok(json!({ "tracks": tracks }))
        }

        "queue_insert_next" => {
            let track_id = params
                .get("trackId")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| "trackId 不能为空".to_string())?;
            let is_auto_dj = params
                .get("isAutoDj")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let wake_and_play = params
                .get("wakeAndPlay")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let break_loop_one = params
                .get("breakLoopOne")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let reason = params
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("星霓喵为你挑的下一首")
                .trim()
                .chars()
                .take(200)
                .collect::<String>();
            let source = params
                .get("source")
                .and_then(|v| v.as_str())
                .unwrap_or(if is_auto_dj { "auto-dj" } else { "dj" })
                .trim()
                .chars()
                .take(40)
                .collect::<String>();

            if is_auto_dj {
                let current_live = effective_live_state(&state, controller);
                if current_live.next_is_dj_pick {
                    return Ok(json!({
                        "skipped": true,
                        "skipReason": "next_already_dj_pick",
                        "message": "下一首已是未播出的 DJ 选曲，本轮自动顺延"
                    }));
                }
            }

            let track = validate_track_for_playback(&state, track_id).await?;
            let dj_meta = DjPickMeta {
                reason,
                picked_at: now_unix_ms(),
                source,
            };

            controller
                .dispatch_to_frontend(
                    app,
                    "queue_insert_next",
                    json!({
                        "track": track,
                        "djMeta": dj_meta,
                        "wakeAndPlay": wake_and_play,
                        "breakLoopOne": break_loop_one,
                        "isAutoDj": is_auto_dj
                    }),
                )
                .await
        }

        "queue_append" => {
            let track_ids: Vec<u64> = params
                .get("trackIds")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_u64()).take(20).collect())
                .unwrap_or_default();
            if track_ids.is_empty() {
                return Err("trackIds 不能为空".to_string());
            }
            let reason = params
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .chars()
                .take(200)
                .collect::<String>();
            let validated_pairs = validate_tracks_batch(&state, &track_ids).await?;
            let validated: Vec<Track> = validated_pairs.into_iter().map(|(_, t)| t).collect();
            if validated.is_empty() {
                return Err("TRACK_UNAVAILABLE: 所选曲目均不可播".to_string());
            }
            let dj_meta = if reason.is_empty() {
                None
            } else {
                Some(DjPickMeta {
                    reason,
                    picked_at: now_unix_ms(),
                    source: "dj".to_string(),
                })
            };
            controller
                .dispatch_to_frontend(
                    app,
                    "queue_append",
                    json!({
                        "tracks": validated,
                        "djMeta": dj_meta
                    }),
                )
                .await
        }

        "play_tracks" => {
            let track_ids: Vec<u64> = params
                .get("trackIds")
                .and_then(|v| v.as_array())
                .map(|arr| arr.iter().filter_map(|x| x.as_u64()).take(50).collect())
                .unwrap_or_default();
            if track_ids.is_empty() {
                return Err("trackIds 不能为空".to_string());
            }
            let start_index = params
                .get("startIndex")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            let reason = params
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .chars()
                .take(200)
                .collect::<String>();

            let validated_pairs = validate_tracks_batch(&state, &track_ids).await?;
            if validated_pairs.is_empty() {
                return Err("TRACK_UNAVAILABLE: 所选曲目均不可播".to_string());
            }
            let orig_indices: Vec<usize> = validated_pairs.iter().map(|(i, _)| *i).collect();
            let safe_index = resolve_filtered_start_index(&orig_indices, start_index);
            let validated: Vec<Track> = validated_pairs.into_iter().map(|(_, t)| t).collect();
            let dj_meta = if reason.is_empty() {
                None
            } else {
                Some(DjPickMeta {
                    reason,
                    picked_at: now_unix_ms(),
                    source: "dj".to_string(),
                })
            };
            controller
                .dispatch_to_frontend(
                    app,
                    "play_tracks",
                    json!({
                        "tracks": validated,
                        "startIndex": safe_index,
                        "djMeta": dj_meta
                    }),
                )
                .await
        }

        "playback_control" => {
            let action = params
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            match action {
                "play" | "pause" | "toggle" | "next" | "previous" | "seek" | "set_volume"
                | "set_muted" | "set_play_mode" | "set_eq_preset" => {}
                _ => {
                    return Err(format!("不支持的播放控制动作: {action}"));
                }
            }

            if action == "set_eq_preset" {
                let preset = params
                    .get("value")
                    .and_then(|v| v.as_str())
                    .unwrap_or("flat");
                if !matches!(preset, "flat" | "vocal" | "bass" | "lateNight") {
                    return Err(format!("无效的 EQ 预设: {preset}"));
                }
            }

            controller
                .dispatch_to_frontend(app, "playback_control", params)
                .await
        }

        "fm_control" => {
            let action = params
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            match action {
                "start" => {
                    let tracks = state
                        .netease
                        .get_personal_fm()
                        .await
                        .map_err(|e| format!("获取私人 FM 失败: {e}"))?;
                    if tracks.is_empty() {
                        return Err("私人 FM 返回曲目为空".to_string());
                    }
                    controller
                        .dispatch_to_frontend(
                            app,
                            "fm_control",
                            json!({ "action": "start", "tracks": tracks }),
                        )
                        .await
                }
                "trash" => {
                    controller
                        .dispatch_to_frontend(app, "fm_control", json!({ "action": "trash" }))
                        .await
                }
                _ => Err(format!("不支持的 FM 动作: {action}")),
            }
        }

        "like_track" => {
            let track_id = params
                .get("trackId")
                .and_then(|v| v.as_u64())
                .or_else(|| {
                    effective_live_state(&state, controller)
                        .current_track
                        .map(|t| t.id)
                })
                .ok_or_else(|| "请提供 trackId，或先播放一首曲目".to_string())?;
            let like = params.get("like").and_then(|v| v.as_bool()).unwrap_or(true);
            let (_, profile) = resolve_profile(&state).await;
            let liked_playlist_id = if let Some(p) = profile {
                state
                    .netease
                    .get_user_playlists(p.user_id)
                    .await
                    .ok()
                    .and_then(|pls| {
                        pls.into_iter()
                            .find(|pl| pl.is_liked_playlist)
                            .map(|pl| pl.id)
                    })
            } else {
                None
            };
            state
                .netease
                .like_track(track_id, like, liked_playlist_id)
                .await
                .map_err(|e| format!("红心操作失败: {e}"))?;
            if app.get_webview_window(MAIN_WINDOW_LABEL).is_some()
                && state.hibernate.is_main_ready()
            {
                let _ = app.emit(
                    "aria://liked-changed",
                    json!({ "trackId": track_id, "like": like }),
                );
            }
            Ok(json!({
                "trackId": track_id,
                "like": like
            }))
        }

        _ => Err(format!("未知 RPC 方法: {method}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_filtered_start_index_tracks_original_song_after_filtering() {
        // Original indices [0, 1, 2, 3]; tracks 0 and 1 were unavailable -> remaining [2, 3]
        assert_eq!(resolve_filtered_start_index(&[2, 3], 2), 0);
        assert_eq!(resolve_filtered_start_index(&[2, 3], 3), 1);
        // Requested index 1 was filtered out -> advances to next playable track (orig 2 -> idx 0)
        assert_eq!(resolve_filtered_start_index(&[2, 3], 1), 0);
        // Requested index past all remaining -> wraps cleanly to 0
        assert_eq!(resolve_filtered_start_index(&[0, 2], 5), 0);
        assert_eq!(resolve_filtered_start_index(&[], 0), 0);
    }
}
