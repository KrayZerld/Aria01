use async_trait::async_trait;

use crate::netease::client::NeteaseClient;
use crate::netease::models::{NeteaseError, QualityLevel, ResolvedTrackSource, Track};

/// Extensible audio source resolution abstraction.
/// Default implementation resolves directly via official Netease endpoints;
/// additional fallback resolvers can be plugged in cleanly in the future.
#[async_trait]
pub trait TrackResolver: Send + Sync {
    fn name(&self) -> &'static str;

    async fn resolve(
        &self,
        track: &Track,
        preferred_quality: QualityLevel,
    ) -> Result<ResolvedTrackSource, NeteaseError>;
}

pub struct NeteaseTrackResolver {
    client: NeteaseClient,
}

impl NeteaseTrackResolver {
    pub fn new(client: NeteaseClient) -> Self {
        Self { client }
    }
}

#[async_trait]
impl TrackResolver for NeteaseTrackResolver {
    fn name(&self) -> &'static str {
        "netease"
    }

    async fn resolve(
        &self,
        track: &Track,
        preferred_quality: QualityLevel,
    ) -> Result<ResolvedTrackSource, NeteaseError> {
        if !track.playable {
            return Err(NeteaseError::TrackUnavailable);
        }

        // Request preferred quality first; if unavailable, attempt a graceful standard fallback.
        match self
            .client
            .get_song_url_v1(track.id, preferred_quality)
            .await
        {
            Ok(resolved) => Ok(resolved),
            Err(NeteaseError::TrackUnavailable) if preferred_quality != QualityLevel::Standard => {
                self.client
                    .get_song_url_v1(track.id, QualityLevel::Standard)
                    .await
            }
            Err(err) => Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netease::parser::parse_resolved_audio_item;
    use serde_json::json;

    #[test]
    fn detects_trial_and_flac_quality_correctly() {
        let item = json!({
            "id": 1001,
            "url": "http://m8.music.126.net/test.flac",
            "br": 980000,
            "type": "flac",
            "level": "lossless",
            "freeTrialInfo": { "start": 0, "end": 30 }
        });

        let resolved = parse_resolved_audio_item(1001, &item).expect("should parse");
        assert_eq!(resolved.direct_url, "https://m8.music.126.net/test.flac");
        assert_eq!(resolved.metadata.bitrate_kbps, 980);
        assert_eq!(resolved.metadata.format, "flac");
        assert_eq!(resolved.metadata.quality_level, QualityLevel::Lossless);
        assert_eq!(resolved.metadata.quality_label, "FLAC 980kbps");
        assert!(resolved.metadata.is_trial);
        assert_eq!(resolved.metadata.trial_start_ms, Some(0));
        assert_eq!(resolved.metadata.trial_end_ms, Some(30_000));
    }

    #[test]
    fn rejects_empty_url_as_unavailable() {
        let item = json!({
            "id": 1002,
            "url": null,
            "br": 0
        });
        let err = parse_resolved_audio_item(1002, &item).unwrap_err();
        assert!(matches!(err, NeteaseError::TrackUnavailable));
    }
}
