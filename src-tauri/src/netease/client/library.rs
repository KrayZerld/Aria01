use std::collections::{HashMap, HashSet};

use futures_util::stream::{self, StreamExt};
use serde_json::{json, Value};

use crate::netease::client::NeteaseClient;
use crate::netease::models::{AlbumSummary, NeteaseError, PlaylistDetail, PlaylistSummary, Track};
use crate::netease::parser::{
    ensure_api_ok, normalize_https, parse_album_summary, parse_playlist_summary, parse_track,
};

impl NeteaseClient {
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
            let data = self.post_weapi("/weapi/v1/radio/get", json!({})).await?;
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
        let mut all_playlists = Vec::new();
        let mut seen_ids = HashSet::new();
        let limit: u32 = 100;

        for page in 0..10u32 {
            let offset = page * limit;
            let data = self
                .post_weapi(
                    "/weapi/user/playlist",
                    json!({
                        "uid": uid,
                        "limit": limit,
                        "offset": offset,
                        "includeVideo": false
                    }),
                )
                .await?;

            ensure_api_ok(&data, "获取用户歌单失败")?;

            let Some(items) = data.get("playlist").and_then(Value::as_array) else {
                break;
            };
            for (idx, v) in items.iter().enumerate() {
                let is_first = page == 0 && idx == 0;
                if let Some(pl) = parse_playlist_summary(v, uid, is_first) {
                    if seen_ids.insert(pl.id) {
                        all_playlists.push(pl);
                    }
                }
            }

            let has_more = data
                .get("more")
                .or_else(|| data.get("hasMore"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !has_more || items.len() < limit as usize {
                break;
            }
        }

        Ok(all_playlists)
    }

    pub async fn get_playlist_detail(
        &self,
        id: u64,
        current_uid: Option<u64>,
        liked_playlist_id: Option<u64>,
    ) -> Result<PlaylistDetail, NeteaseError> {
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

        let resolved_id = playlist.get("id").and_then(|v| v.as_u64()).unwrap_or(id);
        let creator_id = [playlist.pointer("/creator/userId"), playlist.get("userId")]
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))
            .find(|id| *id != 0)
            .unwrap_or(0);
        let special_type = playlist
            .get("specialType")
            .and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse().ok()))
            .unwrap_or(0);
        let reverse = should_reverse_playlist_tracks(
            resolved_id,
            special_type,
            creator_id,
            current_uid,
            liked_playlist_id,
        );

        let mut priv_map: HashMap<u64, &Value> = HashMap::new();
        if let Some(privs) = data.get("privileges").and_then(|v| v.as_array()) {
            for p in privs {
                if let Some(tid) = p.get("id").and_then(|v| v.as_u64()) {
                    priv_map.insert(tid, p);
                }
            }
        }

        let mut initial_tracks: Vec<Track> = playlist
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
        let mut partial = false;
        let tracks = if track_ids.len() > initial_tracks.len() && !track_ids.is_empty() {
            let (capped, truncated_by_cap) = select_playlist_track_ids(&track_ids, reverse, 2000);
            match self.get_song_details(&capped).await {
                Ok(full) if !full.is_empty() => {
                    partial = truncated_by_cap || full.len() != capped.len();
                    full
                }
                Ok(_) => {
                    partial = true;
                    if reverse {
                        initial_tracks.reverse();
                    }
                    initial_tracks
                }
                Err(err) => {
                    tracing::warn!("Failed fetching full playlist track details for {id}: {err}");
                    partial = true;
                    if reverse {
                        initial_tracks.reverse();
                    }
                    initial_tracks
                }
            }
        } else {
            if reverse {
                initial_tracks.reverse();
            }
            initial_tracks
        };

        Ok(PlaylistDetail {
            id: resolved_id,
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
            creator_id,
            creator_name: playlist
                .pointer("/creator/nickname")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            track_count: playlist
                .get("trackCount")
                .and_then(|v| v.as_u64())
                .unwrap_or(tracks.len() as u64),
            tracks,
            partial,
        })
    }

    pub async fn get_song_details(&self, ids: &[u64]) -> Result<Vec<Track>, NeteaseError> {
        let chunks: Vec<Vec<u64>> = ids.chunks(250).map(|c| c.to_vec()).collect();
        let mut results = stream::iter(chunks.into_iter().map(|chunk| async move {
            let c_param: Vec<Value> = chunk.iter().map(|id| json!({ "id": id })).collect();
            let c_str =
                serde_json::to_string(&c_param).map_err(|e| NeteaseError::Parse(e.to_string()))?;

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

            let Some(items) = data.get("data").and_then(Value::as_array) else {
                break;
            };
            for item in items {
                if let Some(album) = parse_album_summary(item) {
                    if seen_ids.insert(album.id) {
                        all_albums.push(album);
                    }
                }
            }

            let has_more = data
                .get("hasMore")
                .or_else(|| data.get("more"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !has_more || items.len() < limit as usize {
                break;
            }
        }

        Ok(all_albums)
    }
}

/// Only reverse track order for playlists created by the signed-in user,
/// excluding the default "Liked Music" playlist (`specialType == 5` or cached liked playlist ID).
fn should_reverse_playlist_tracks(
    playlist_id: u64,
    special_type: i64,
    creator_id: u64,
    current_uid: Option<u64>,
    liked_playlist_id: Option<u64>,
) -> bool {
    let Some(uid) = current_uid.filter(|&uid| uid > 0) else {
        return false;
    };
    if liked_playlist_id.is_some_and(|pid| pid == playlist_id) {
        return false;
    }
    special_type != 5 && creator_id == uid
}

fn select_playlist_track_ids(track_ids: &[u64], reverse: bool, cap: usize) -> (Vec<u64>, bool) {
    let truncated_by_cap = track_ids.len() > cap;
    let selected = if reverse {
        track_ids.iter().rev().take(cap).copied().collect()
    } else {
        track_ids.iter().take(cap).copied().collect()
    };
    (selected, truncated_by_cap)
}

#[cfg(test)]
mod tests {
    use super::{select_playlist_track_ids, should_reverse_playlist_tracks};

    #[test]
    fn reverses_user_created_non_liked_playlists_only() {
        // User's own custom playlist -> reverse
        assert!(should_reverse_playlist_tracks(
            9001,
            0,
            1001,
            Some(1001),
            Some(8888)
        ));
        // User's "Liked Music" playlist via specialType == 5 -> keep original order
        assert!(!should_reverse_playlist_tracks(
            8888,
            5,
            1001,
            Some(1001),
            None
        ));
        // User's "Liked Music" playlist via cached liked_playlist_id fallback -> keep original order
        assert!(!should_reverse_playlist_tracks(
            8888,
            0,
            1001,
            Some(1001),
            Some(8888)
        ));
        // Subscribed playlist created by someone else -> keep original order
        assert!(!should_reverse_playlist_tracks(
            9002,
            0,
            2002,
            Some(1001),
            Some(8888)
        ));
        // Unauthenticated or invalid uid -> keep original order
        assert!(!should_reverse_playlist_tracks(9001, 0, 1001, None, None));
        assert!(!should_reverse_playlist_tracks(9001, 0, 0, Some(0), None));
    }

    #[test]
    fn selects_reversed_track_ids_before_cap_truncation() {
        let ids_2000: Vec<u64> = (1..=2000).collect();
        let (sel_2000, trunc_2000) = select_playlist_track_ids(&ids_2000, true, 2000);
        assert!(!trunc_2000);
        assert_eq!(sel_2000.len(), 2000);
        assert_eq!(sel_2000.first(), Some(&2000));
        assert_eq!(sel_2000.last(), Some(&1));

        let ids_2001: Vec<u64> = (1..=2001).collect();
        let (sel_2001, trunc_2001) = select_playlist_track_ids(&ids_2001, true, 2000);
        assert!(trunc_2001);
        assert_eq!(sel_2001.len(), 2000);
        assert_eq!(sel_2001.first(), Some(&2001));
        assert_eq!(sel_2001.last(), Some(&2));

        let ids_2500: Vec<u64> = (1..=2500).collect();
        let (sel_2500_rev, trunc_2500_rev) = select_playlist_track_ids(&ids_2500, true, 2000);
        assert!(trunc_2500_rev);
        assert_eq!(sel_2500_rev.first(), Some(&2500));
        assert_eq!(sel_2500_rev.last(), Some(&501));

        let (sel_2500_fwd, trunc_2500_fwd) = select_playlist_track_ids(&ids_2500, false, 2000);
        assert!(trunc_2500_fwd);
        assert_eq!(sel_2500_fwd.first(), Some(&1));
        assert_eq!(sel_2500_fwd.last(), Some(&2000));
    }
}
