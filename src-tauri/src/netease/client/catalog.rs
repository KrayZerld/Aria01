use serde_json::{json, Value};

use crate::netease::client::NeteaseClient;
use crate::netease::lyric::parse_lrc;
use crate::netease::models::{
    AlbumDetail, AlbumSummary, ArtistDetail, ArtistRef, LyricLine, NeteaseError, PlaylistSummary,
    QualityLevel, ResolvedTrackSource, SearchResult, Track,
};
use crate::netease::parser::{
    ensure_api_ok, normalize_https, parse_album_summary, parse_artist_ref, parse_artist_summary,
    parse_playlist_summary, parse_resolved_audio_item, parse_track,
};

impl NeteaseClient {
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
        let clamped_limit = limit.clamp(1, 100);
        let data = self
            .post_weapi(
                "/weapi/cloudsearch/pc",
                json!({
                    "s": keywords,
                    "type": search_type,
                    "limit": clamped_limit,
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
