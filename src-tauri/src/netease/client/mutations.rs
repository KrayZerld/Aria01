use super::NeteaseClient;
use crate::netease::{models::NeteaseError, parser::ensure_api_ok};
use serde_json::json;
impl NeteaseClient {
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
            }) => {
                let Some(pid) = liked_playlist_id else {
                    return ensure_api_ok(&data, "红心操作失败");
                };
                let op = if like { "add" } else { "del" };
                self.manipulate_playlist_tracks(pid, op, &[track_id]).await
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

    pub async fn manipulate_playlist_tracks(
        &self,
        playlist_id: u64,
        op: &str,
        track_ids: &[u64],
    ) -> Result<(), NeteaseError> {
        if !matches!(op, "add" | "del") {
            return Err(NeteaseError::InvalidInput("无效的歌单操作".into()));
        }
        if track_ids.is_empty() {
            return Ok(());
        }
        if !self.has_session().await {
            return Err(NeteaseError::AuthRequired);
        }
        let ids =
            serde_json::to_string(track_ids).map_err(|e| NeteaseError::Parse(e.to_string()))?;
        let data = self
            .post_eapi(
                "/eapi/playlist/manipulate/tracks",
                "/api/playlist/manipulate/tracks",
                json!({"op":op,"pid":playlist_id.to_string(),"trackIds":ids,"imme":"true"}),
            )
            .await?;
        ensure_api_ok(&data, "更新歌单曲目失败")
    }
}
