use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QualityLevel {
    Standard,
    Exhigh,
    #[default]
    Lossless,
    Hires,
}

impl QualityLevel {
    pub fn as_netease_level(&self) -> &'static str {
        match self {
            QualityLevel::Standard => "standard",
            QualityLevel::Exhigh => "exhigh",
            QualityLevel::Lossless => "lossless",
            QualityLevel::Hires => "hires",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "hires" | "jyeffect" | "sky" | "jymaster" => Self::Hires,
            "lossless" | "sq" => Self::Lossless,
            "exhigh" | "hq" => Self::Exhigh,
            _ => Self::Standard,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistRef {
    pub id: u64,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumRef {
    pub id: u64,
    pub name: String,
    pub cover_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub id: u64,
    pub name: String,
    pub artists: Vec<ArtistRef>,
    pub album: AlbumRef,
    pub duration_ms: u64,
    pub cover_url: String,
    pub playable: bool,
    pub is_vip: bool,
    pub max_quality: QualityLevel,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserProfile {
    pub user_id: u64,
    pub nickname: String,
    pub avatar_url: String,
    pub vip_type: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistSummary {
    pub id: u64,
    pub name: String,
    pub cover_url: String,
    pub track_count: u64,
    pub creator_id: u64,
    pub creator_name: String,
    pub is_liked_playlist: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistDetail {
    pub id: u64,
    pub name: String,
    pub description: String,
    pub cover_url: String,
    pub creator_id: u64,
    pub creator_name: String,
    pub track_count: u64,
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub partial: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumSummary {
    pub id: u64,
    pub name: String,
    pub cover_url: String,
    pub artist_name: String,
    pub publish_time: i64,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumDetail {
    pub id: u64,
    pub name: String,
    pub description: String,
    pub cover_url: String,
    pub artists: Vec<ArtistRef>,
    pub publish_time: i64,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistDetail {
    pub id: u64,
    pub name: String,
    pub avatar_url: String,
    pub brief_desc: String,
    pub hot_tracks: Vec<Track>,
    pub albums: Vec<AlbumSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistSummary {
    pub id: u64,
    pub name: String,
    pub avatar_url: String,
    pub album_size: u64,
    pub music_size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub tracks: Vec<Track>,
    pub playlists: Vec<PlaylistSummary>,
    pub albums: Vec<AlbumSummary>,
    pub artists: Vec<ArtistSummary>,
    pub has_more: bool,
    pub total: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthImportResult {
    pub profile: UserProfile,
    pub persist_warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebLoginCheckResult {
    /// "pending" | "closed" | "authenticated"
    pub status: String,
    pub result: Option<AuthImportResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLine {
    pub time_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedAudio {
    pub track_id: u64,
    pub quality_key: String,
    pub bitrate_kbps: u32,
    pub format: String,
    pub quality_level: QualityLevel,
    pub quality_label: String,
    pub is_trial: bool,
    pub trial_start_ms: Option<u64>,
    pub trial_end_ms: Option<u64>,
    pub source_name: String,
}

#[derive(Debug, Clone)]
pub struct ResolvedTrackSource {
    pub direct_url: String,
    pub metadata: ResolvedAudio,
}

#[derive(Debug, thiserror::Error)]
pub enum NeteaseError {
    #[error("Network request failed: {0}")]
    Http(#[source] reqwest::Error),
    #[error("Invalid API response: {0}")]
    Parse(String),
    #[error("Authentication required")]
    AuthRequired,
    #[error("Track unavailable due to copyright or missing audio stream")]
    TrackUnavailable,
    #[error("API returned error code {code}: {message}")]
    Api { code: i64, message: String },
    #[error("Invalid input: {0}")]
    InvalidInput(String),
}

impl From<reqwest::Error> for NeteaseError {
    fn from(error: reqwest::Error) -> Self {
        Self::Http(error.without_url())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn http_error_strips_sensitive_url() {
        // Unsupported scheme fails locally, with the full URL attached.
        let url = "ftp://example.invalid/api?csrf_token=secret_token";
        let error = reqwest::Client::new().get(url).send().await.unwrap_err();
        assert_eq!(error.url().unwrap().as_str(), url);
        let converted = NeteaseError::from(error);
        let message = converted.to_string();
        assert!(!message.contains("csrf_token"));
        assert!(!message.contains("secret_token"));
        assert!(!message.contains("example.invalid"));
        assert!(matches!(converted, NeteaseError::Http(e) if e.url().is_none() && e.is_builder()));
    }
}
