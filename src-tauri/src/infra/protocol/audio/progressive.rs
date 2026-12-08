use std::io::SeekFrom;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::REFERER;
use tauri::http::{header, Response, StatusCode};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tracing::warn;

use crate::infra::cache::{
    CacheManager, InFlightAudio, IN_FLIGHT_COMMITTING, IN_FLIGHT_COMPLETED, IN_FLIGHT_DOWNLOADING,
    IN_FLIGHT_FAILED,
};
use crate::infra::protocol::audio::range::{parse_http_range, MAX_OPEN_RANGE_CHUNK};
use crate::infra::protocol::audio::serve_local_audio_file;
use crate::infra::protocol::build_safe_response;
use crate::infra::protocol::security::validate_audio_url;
use crate::netease::client::NeteaseClient;

/// Hard upper bound for progressive background audio caching (256 MiB).
pub const MAX_AUDIO_CACHE_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// If a requested Range starts within this distance ahead of the progressive download cursor,
/// wait briefly and serve directly from the in-progress temp file instead of opening a second upstream stream.
pub const PROGRESSIVE_WAIT_WINDOW: u64 = 512 * 1024;

/// Minimum progressive slice to accumulate before flushing a 206 chunk to WebView (128 KiB).
pub const PROGRESSIVE_MIN_SERVE_BYTES: u64 = 128 * 1024;

/// Maximum time to wait for upstream response headers during background progressive caching.
const PROGRESSIVE_HEADER_TIMEOUT_SECS: u64 = 20;

/// Maximum time to wait for each body chunk during background progressive caching.
const PROGRESSIVE_CHUNK_TIMEOUT_SECS: u64 = 25;

/// Decides whether a requested byte offset is close enough to the progressive download cursor
/// to wait and read locally instead of opening a second upstream connection.
pub fn should_wait_for_progressive(start: u64, downloaded: u64) -> bool {
    start <= downloaded.saturating_add(PROGRESSIVE_WAIT_WINDOW)
}

pub(crate) async fn try_serve_progressive_audio(
    cache_key: &str,
    tracker: &Arc<InFlightAudio>,
    range_header: Option<&str>,
    cors_origin: &'static str,
    cache: &CacheManager,
) -> Option<Response<Vec<u8>>> {
    let hdr = range_header?;

    tracker
        .wait_until(Duration::from_secs(4), |t| {
            t.total_size() > 0 || t.status() != IN_FLIGHT_DOWNLOADING || t.is_cancelled()
        })
        .await;

    if tracker.status() == IN_FLIGHT_COMMITTING {
        tracker
            .wait_until(Duration::from_secs(2), |t| {
                t.status() != IN_FLIGHT_COMMITTING
            })
            .await;
    }

    if tracker.status() == IN_FLIGHT_COMPLETED {
        if let Some((path, ct)) = cache.get_audio(cache_key) {
            return serve_local_audio_file(&path, &ct, Some(hdr), false, cors_origin).await;
        }
    }

    if tracker.status() == IN_FLIGHT_FAILED || tracker.is_cancelled() {
        return None;
    }

    let total_size = tracker.total_size();
    if total_size == 0 {
        return None;
    }

    let range = match parse_http_range(hdr, total_size, MAX_OPEN_RANGE_CHUNK) {
        Some(r) => r,
        None => {
            let cr = format!("bytes */{}", total_size);
            return Some(build_safe_response(
                StatusCode::RANGE_NOT_SATISFIABLE,
                cors_origin,
                &[(&header::CONTENT_RANGE, cr.as_str())],
                Vec::new(),
            ));
        }
    };

    if !should_wait_for_progressive(range.start, tracker.downloaded_bytes()) {
        return None;
    }

    let min_ready = std::cmp::min(
        range.end.saturating_add(1),
        range.start.saturating_add(PROGRESSIVE_MIN_SERVE_BYTES),
    );

    tracker
        .wait_until(Duration::from_millis(3500), |t| {
            t.downloaded_bytes() >= min_ready
                || t.status() != IN_FLIGHT_DOWNLOADING
                || t.is_cancelled()
        })
        .await;

    if tracker.status() == IN_FLIGHT_COMMITTING {
        tracker
            .wait_until(Duration::from_secs(2), |t| {
                t.status() != IN_FLIGHT_COMMITTING
            })
            .await;
    }

    if tracker.status() == IN_FLIGHT_COMPLETED {
        if let Some((path, ct)) = cache.get_audio(cache_key) {
            return serve_local_audio_file(&path, &ct, Some(hdr), false, cors_origin).await;
        }
    }

    let available = tracker.downloaded_bytes();
    if available <= range.start {
        return None;
    }

    let actual_end = std::cmp::min(range.end, available - 1);
    let len = (actual_end - range.start + 1) as usize;

    let read_res: Result<Vec<u8>, std::io::Error> = {
        let _reader_guard = tracker.acquire_reader();
        let st = tracker.status();
        if st == IN_FLIGHT_COMMITTING {
            drop(_reader_guard);
            tracker
                .wait_until(Duration::from_secs(2), |t| {
                    t.status() != IN_FLIGHT_COMMITTING
                })
                .await;
            if tracker.status() == IN_FLIGHT_COMPLETED {
                if let Some((path, ct)) = cache.get_audio(cache_key) {
                    return serve_local_audio_file(&path, &ct, Some(hdr), false, cors_origin).await;
                }
            }
            return None;
        }
        if st == IN_FLIGHT_COMPLETED {
            drop(_reader_guard);
            if let Some((path, ct)) = cache.get_audio(cache_key) {
                return serve_local_audio_file(&path, &ct, Some(hdr), false, cors_origin).await;
            }
            return None;
        }
        if st == IN_FLIGHT_FAILED || tracker.is_cancelled() {
            return None;
        }

        async {
            let mut file = tokio::fs::File::open(&tracker.temp_path).await?;
            let mut buf = vec![0u8; len];
            file.seek(SeekFrom::Start(range.start)).await?;
            file.read_exact(&mut buf).await?;
            Ok(buf)
        }
        .await
    };

    match read_res {
        Ok(buf) => {
            let ct = tracker.content_type();
            let len_str = buf.len().to_string();
            let cr = format!("bytes {}-{}/{}", range.start, actual_end, total_size);
            Some(build_safe_response(
                StatusCode::PARTIAL_CONTENT,
                cors_origin,
                &[
                    (&header::CONTENT_TYPE, ct.as_str()),
                    (&header::ACCEPT_RANGES, "bytes"),
                    (&header::CONTENT_LENGTH, len_str.as_str()),
                    (&header::CONTENT_RANGE, cr.as_str()),
                ],
                buf,
            ))
        }
        Err(_) => {
            if let Some((path, ct)) = cache.get_audio(cache_key) {
                return serve_local_audio_file(&path, &ct, Some(hdr), false, cors_origin).await;
            }
            None
        }
    }
}

pub(crate) fn ensure_background_audio_cache(
    cache_key: String,
    direct_url: String,
    content_type: String,
    netease: NeteaseClient,
    cache: CacheManager,
) -> Option<Arc<InFlightAudio>> {
    let (tracker, is_owner) = cache.get_or_begin_audio_download(&cache_key, &content_type)?;
    if !is_owner {
        return Some(tracker);
    }

    let tracker_for_task = Arc::clone(&tracker);
    tauri::async_runtime::spawn(async move {
        let temp_path = tracker_for_task.temp_path.clone();
        let result: Result<(), String> = async {
            let validated_url = validate_audio_url(&direct_url).map_err(|e| e.to_string())?;
            let http = netease.stream_http_client().await;
            let resp = tokio::select! {
                biased;
                _ = tracker_for_task.wait_cancelled() => {
                    return Err("cancelled while awaiting audio headers".to_string());
                }
                res = tokio::time::timeout(
                    Duration::from_secs(PROGRESSIVE_HEADER_TIMEOUT_SECS),
                    http.get(validated_url)
                        .header(REFERER, "https://music.163.com/")
                        .send(),
                ) => {
                    res.map_err(|_| "background audio response header timeout".to_string())?
                        .map_err(|e| e.to_string())?
                }
            };

            if tracker_for_task.is_cancelled() {
                return Err("cancelled by active window or cache clear".to_string());
            }

            if !resp.status().is_success() {
                return Err(format!("background cache status {}", resp.status()));
            }

            let expected_len = resp.content_length().unwrap_or(0);
            if expected_len > MAX_AUDIO_CACHE_FILE_BYTES {
                return Err(format!(
                    "audio stream exceeds max cache size ({expected_len} > {MAX_AUDIO_CACHE_FILE_BYTES})"
                ));
            }
            let actual_ct = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string())
                .unwrap_or(content_type);

            let mut file = tokio::fs::File::create(&temp_path)
                .await
                .map_err(|e| e.to_string())?;
            tracker_for_task.set_header(expected_len, actual_ct.clone());

            let mut written: u64 = 0;
            let mut stream = resp.bytes_stream();
            loop {
                let next_item = tokio::select! {
                    biased;
                    _ = tracker_for_task.wait_cancelled() => {
                        return Err("cancelled by active window or cache clear".to_string());
                    }
                    chunk_opt = tokio::time::timeout(
                        Duration::from_secs(PROGRESSIVE_CHUNK_TIMEOUT_SECS),
                        stream.next(),
                    ) => {
                        chunk_opt.map_err(|_| "background audio chunk timeout".to_string())?
                    }
                };
                let Some(chunk_res) = next_item else {
                    break;
                };
                let bytes = chunk_res.map_err(|e| e.to_string())?;
                let next_written = written.saturating_add(bytes.len() as u64);
                if next_written > MAX_AUDIO_CACHE_FILE_BYTES {
                    return Err(format!(
                        "audio stream exceeded max cache size ({next_written} > {MAX_AUDIO_CACHE_FILE_BYTES})"
                    ));
                }
                file.write_all(&bytes).await.map_err(|e| e.to_string())?;
                written = next_written;
                tracker_for_task.advance(written);
            }
            file.flush().await.map_err(|e| e.to_string())?;
            drop(file);

            if tracker_for_task.is_cancelled() {
                return Err("cancelled by active window or cache clear".to_string());
            }

            if written == 0 || (expected_len > 0 && written < expected_len) {
                return Err(format!(
                    "incomplete progressive audio download ({written}/{expected_len} bytes)"
                ));
            }
            if expected_len == 0 {
                tracker_for_task.set_header(written, actual_ct.clone());
            }

            if !tracker_for_task.begin_commit() {
                return Err("failed transitioning in-flight tracker to committing".to_string());
            }

            let readers_drained = tracker_for_task
                .wait_until(Duration::from_millis(2500), |t| {
                    t.active_readers() == 0 || t.is_cancelled()
                })
                .await;
            if tracker_for_task.is_cancelled() {
                return Err("cancelled before audio commit".to_string());
            }
            if !readers_drained {
                warn!("Timed out waiting for progressive readers to drain for {cache_key}");
            }

            const RETRY_DELAYS_MS: [u64; 4] = [60, 120, 240, 400];
            let mut last_err = None;
            for (attempt, delay_ms) in RETRY_DELAYS_MS.iter().enumerate() {
                if tracker_for_task.is_cancelled() {
                    return Err("cancelled during audio commit retry".to_string());
                }
                let cache_for_commit = cache.clone();
                let key_for_commit = cache_key.clone();
                let tmp_for_commit = temp_path.clone();
                let ct_for_commit = actual_ct.clone();
                let tracker_for_commit = Arc::clone(&tracker_for_task);
                let commit_res = tokio::task::spawn_blocking(move || {
                    cache_for_commit.commit_audio_file(
                        &key_for_commit,
                        &tmp_for_commit,
                        &ct_for_commit,
                        Some(&tracker_for_commit),
                    )
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);

                match commit_res {
                    Ok(_) => {
                        last_err = None;
                        break;
                    }
                    Err(err) => {
                        if tracker_for_task.is_cancelled() {
                            return Err(err);
                        }
                        last_err = Some(err);
                        if attempt + 1 < RETRY_DELAYS_MS.len() {
                            tokio::time::sleep(Duration::from_millis(*delay_ms)).await;
                        }
                    }
                }
            }
            if let Some(err) = last_err {
                return Err(err);
            }
            Ok(())
        }
        .await;

        match result {
            Ok(()) => tracker_for_task.mark_completed(),
            Err(err) => {
                tracker_for_task.mark_failed();
                let _ = tokio::fs::remove_file(&temp_path).await;
                warn!("Background audio cache skipped for {cache_key}: {err}");
            }
        }
        cache.finish_audio_download(&cache_key, &tracker_for_task);
    });

    Some(tracker)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progressive_window_waits_for_sequential_and_skips_far_seek() {
        assert!(should_wait_for_progressive(0, 0));
        assert!(should_wait_for_progressive(PROGRESSIVE_WAIT_WINDOW, 0));
        assert!(!should_wait_for_progressive(PROGRESSIVE_WAIT_WINDOW + 1, 0));
        assert!(should_wait_for_progressive(1_000_000, 900_000));
    }

    #[tokio::test]
    async fn in_flight_audio_wakes_readers_and_tracks_reader_guards() {
        let tracker = Arc::new(InFlightAudio::new(
            std::env::temp_dir().join("aria01_inflight_dummy.part"),
            "audio/flac".into(),
            1,
        ));

        let writer = Arc::clone(&tracker);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(15)).await;
            writer.set_header(1_000_000, "audio/flac".into());
            writer.advance(256_000);
        });

        let ready = tracker
            .wait_until(Duration::from_secs(1), |t| t.downloaded_bytes() >= 128_000)
            .await;
        assert!(ready);
        assert_eq!(tracker.total_size(), 1_000_000);

        {
            let _g1 = tracker.acquire_reader();
            let _g2 = tracker.acquire_reader();
            assert_eq!(tracker.active_readers(), 2);
        }
        assert_eq!(tracker.active_readers(), 0);
    }

    #[tokio::test]
    async fn wait_cancelled_wakes_immediately_on_cancel() {
        let tracker = Arc::new(InFlightAudio::new(
            std::env::temp_dir().join("aria01_inflight_cancel_wait.part"),
            "audio/flac".into(),
            1,
        ));
        let canceller = Arc::clone(&tracker);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            canceller.cancel();
        });

        let res = tokio::time::timeout(Duration::from_secs(1), tracker.wait_cancelled()).await;
        assert!(
            res.is_ok(),
            "wait_cancelled should resolve promptly on cancel"
        );
        assert!(tracker.is_cancelled());

        // Already-cancelled tracker must resolve immediately without blocking
        let immediate =
            tokio::time::timeout(Duration::from_millis(50), tracker.wait_cancelled()).await;
        assert!(immediate.is_ok());
    }
}
