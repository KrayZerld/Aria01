use std::collections::{HashMap, HashSet};

use futures_util::stream::{self, StreamExt};
use serde_json::{json, Value};

use crate::netease::client::NeteaseClient;
use crate::netease::models::{AlbumSummary, NeteaseError, PlaylistDetail, PlaylistSummary, Track};
use crate::netease::parser::{
    ensure_api_ok, normalize_https, parse_album_summary, parse_playlist_summary, parse_track,
};

pub struct PagedResult<T> {
    pub items: Vec<T>,
    pub complete: bool,
}

// 只有明确到达末页且没有丢失条目，才能用于同步。
// None 表示继续翻页。到达页数上限时，complete 保持初始值 false。
fn page_status(data: &Value, full: bool, received: usize, unique: usize) -> Option<bool> {
    let more = data
        .get("hasMore")
        .or_else(|| data.get("more"))
        .and_then(Value::as_bool);
    if more == Some(true) && full {
        return None;
    }
    Some(
        more == Some(false)
            && received == unique
            && data
                .get("count")
                .and_then(Value::as_u64)
                .map_or(true, |count| count == unique as u64),
    )
}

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
        Ok(self.get_user_playlists_paged(uid).await?.items)
    }

    pub async fn get_user_playlists_paged(
        &self,
        uid: u64,
    ) -> Result<PagedResult<PlaylistSummary>, NeteaseError> {
        let mut complete = false;
        let mut received = 0;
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
            received += items.len();
            for (idx, v) in items.iter().enumerate() {
                let is_first = page == 0 && idx == 0;
                if let Some(pl) = parse_playlist_summary(v, uid, is_first) {
                    if seen_ids.insert(pl.id) {
                        all_playlists.push(pl);
                    }
                }
            }

            if let Some(done) = page_status(
                &data,
                items.len() == limit as usize,
                received,
                all_playlists.len(),
            ) {
                complete = done;
                break;
            }
        }

        Ok(PagedResult {
            items: all_playlists,
            complete,
        })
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
        let mut partial = false;
        let tracks = if track_ids.len() > initial_tracks.len() && !track_ids.is_empty() {
            let truncated_by_cap = track_ids.len() > 2000;
            let capped: Vec<u64> = track_ids.into_iter().take(2000).collect();
            match self.get_song_details(&capped).await {
                Ok(full) if !full.is_empty() => {
                    if truncated_by_cap {
                        partial = true;
                    }
                    full
                }
                Ok(_) => {
                    partial = true;
                    initial_tracks
                }
                Err(err) => {
                    tracing::warn!("Failed fetching full playlist track details for {id}: {err}");
                    partial = true;
                    initial_tracks
                }
            }
        } else {
            initial_tracks
        };

        let creator_id = [playlist.pointer("/creator/userId"), playlist.get("userId")]
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))
            .find(|id| *id != 0)
            .unwrap_or(0);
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
            subscribed: playlist
                .get("subscribed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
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
        Ok(self.get_subscribed_albums_paged().await?.items)
    }

    pub async fn get_subscribed_albums_paged(
        &self,
    ) -> Result<PagedResult<AlbumSummary>, NeteaseError> {
        let mut complete = false;
        let mut received = 0;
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
            received += items.len();
            for item in items {
                if let Some(album) = parse_album_summary(item) {
                    if seen_ids.insert(album.id) {
                        all_albums.push(album);
                    }
                }
            }

            if let Some(done) = page_status(
                &data,
                items.len() == limit as usize,
                received,
                all_albums.len(),
            ) {
                complete = done;
                break;
            }
        }

        Ok(PagedResult {
            items: all_albums,
            complete,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pagination_requires_an_explicit_consistent_end() {
        assert_eq!(page_status(&json!({"hasMore":true}), true, 500, 500), None);
        assert_eq!(
            page_status(&json!({"more":true}), false, 102, 102),
            Some(false)
        );
        assert_eq!(page_status(&json!({}), false, 0, 0), Some(false));
        assert_eq!(
            page_status(&json!({"hasMore":false,"count":4}), false, 3, 3),
            Some(false)
        );
        assert_eq!(
            page_status(&json!({"hasMore":false}), false, 3, 2),
            Some(false)
        );
        assert_eq!(
            page_status(&json!({"hasMore":false,"count":0}), false, 0, 0),
            Some(true)
        );
        assert_eq!(
            page_status(&json!({"more":false}), true, 100, 100),
            Some(true)
        );
    }
}
