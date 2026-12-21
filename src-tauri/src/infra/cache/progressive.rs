//! Shared sequential download. Only flushed prefixes are visible to readers.
use super::{CacheManager, DownloadError as Error, DownloadPurpose, InFlightAudio};
use crate::{infra::protocol::security::validate_audio_url, netease::client::NeteaseClient};
use reqwest::{header, StatusCode};
use std::{
    sync::{atomic::Ordering, Arc},
    time::Duration,
};
use tokio::{io::AsyncWriteExt, runtime::Handle, time::timeout};

pub const MAX_AUDIO_CACHE_FILE_BYTES: u64 = 256 * 1024 * 1024;
pub const PROGRESSIVE_WAIT_WINDOW: u64 = 512 * 1024;
pub fn should_wait_for_progressive(start: u64, readable: u64) -> bool {
    start <= readable.saturating_add(PROGRESSIVE_WAIT_WINDOW)
}

pub fn http_error(status: StatusCode) -> Error {
    match status.as_u16() {
        401 | 403 | 404 | 410 => Error::Expired,
        408 | 504 => Error::Timeout,
        200 | 206 | 416 => Error::InvalidRange,
        _ => Error::Unavailable,
    }
}

pub fn network_error(e: reqwest::Error) -> Error {
    if e.is_timeout() {
        Error::Timeout
    } else if e.is_body() || e.is_decode() {
        Error::Corrupt
    } else {
        Error::Unavailable
    }
}

pub fn request(client: &reqwest::Client, url: &str) -> Result<reqwest::RequestBuilder, Error> {
    Ok(client
        .get(validate_audio_url(url).map_err(|_| Error::Unavailable)?)
        .header(header::REFERER, "https://music.163.com/")
        .header(header::ACCEPT_ENCODING, "identity"))
}

pub fn ensure_download(
    runtime: &Handle,
    cache: CacheManager,
    client: NeteaseClient,
    key: String,
    url: String,
    ct: String,
    purpose: DownloadPurpose,
) -> Option<Arc<InFlightAudio>> {
    let (tracker, owner) = cache.begin_download(&key, &ct, purpose)?;
    if owner {
        let t = tracker.clone();
        runtime.spawn(async move {
            let result = download(&cache, &client, &key, &url, ct, &t).await;
            match result {
                Ok(()) if t.status() == super::IN_FLIGHT_RANGE_ONLY => {}
                Ok(()) => t.mark_completed(),
                Err(e) => {
                    t.mark_failed(e);
                    let _ = tokio::fs::remove_file(&t.temp_path).await;
                }
            }
            cache.finish_audio_download(&key, &t);
        });
    }
    Some(tracker)
}

async fn download(
    cache: &CacheManager,
    client: &NeteaseClient,
    key: &str,
    url: &str,
    ct: String,
    t: &Arc<InFlightAudio>,
) -> Result<(), Error> {
    let headers = async {
        request(&client.stream_http_client().await, url)?
            .send()
            .await
            .map_err(network_error)
    };
    let response = tokio::select! {
        biased;
        _ = t.wait_cancelled() => return Err(Error::Cancelled),
        r = timeout(Duration::from_secs(20), headers) => r.map_err(|_| Error::Timeout)??,
    };
    write_response(cache, key, ct, t, response).await
}

pub(crate) async fn write_response(
    cache: &CacheManager,
    key: &str,
    ct: String,
    t: &Arc<InFlightAudio>,
    mut response: reqwest::Response,
) -> Result<(), Error> {
    if response.status() != StatusCode::OK {
        return Err(http_error(response.status()));
    }
    let len = response
        .headers()
        .get(header::CONTENT_LENGTH)
        .map(|v| {
            v.to_str()
                .ok()
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or(Error::Corrupt)
        })
        .transpose()?
        .or_else(|| response.content_length())
        .unwrap_or(0);
    let ct = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
        .unwrap_or(ct);
    if len > MAX_AUDIO_CACHE_FILE_BYTES {
        // Metadata only. Native playback uses bounded range requests.
        t.set_header(len, ct);
        t.mark_range_only();
        return Ok(());
    }
    let mut file = tokio::fs::File::create(&t.temp_path)
        .await
        .map_err(|_| Error::Corrupt)?;
    t.set_header(len, ct.clone());
    let mut written = 0;
    let mut flush_at = tokio::time::Instant::now();
    loop {
        let chunk = tokio::select! {
            biased;
            _ = t.wait_cancelled() => return Err(Error::Cancelled),
            _ = tokio::time::sleep_until(flush_at), if written > t.readable_bytes() => {
                flush(&mut file, t, written).await?;
                continue;
            }
            r = timeout(Duration::from_secs(25), response.chunk()) => {
                r.map_err(|_| Error::Timeout)?.map_err(network_error)?
            }
        };
        let Some(bytes) = chunk else { break };
        if written == t.readable_bytes() {
            flush_at = tokio::time::Instant::now() + Duration::from_millis(40);
        }
        written += bytes.len() as u64;
        t.receive(written);
        if written > MAX_AUDIO_CACHE_FILE_BYTES && len == 0 {
            // A chunked stream crossed the disk cap. The next range supplies
            // its true size without changing the decoder's seekability.
            drop(file);
            drain(t).await?;
            let _ = tokio::fs::remove_file(&t.temp_path).await;
            t.mark_range_only();
            return Ok(());
        }
        if len != 0 && written > len {
            return Err(Error::Corrupt);
        }
        file.write_all(&bytes).await.map_err(|_| Error::Corrupt)?;
        if t.readable_bytes() == 0 || written - t.readable_bytes() >= 64 * 1024 {
            flush(&mut file, t, written).await?;
        }
    }
    if written == 0 || (len != 0 && written != len) {
        return Err(Error::Corrupt);
    }
    flush(&mut file, t, written).await?;
    drop(file);
    if key.ends_with("_trial") {
        t.transient.store(true, Ordering::Release);
        return Ok(());
    }
    drain(t).await?;
    for delay in [0, 60, 120, 240] {
        tokio::select! {
            biased;
            _ = t.wait_cancelled() => return Err(Error::Cancelled),
            _ = tokio::time::sleep(Duration::from_millis(delay)) => {}
        }
        let (cache, key, t, ct) = (cache.clone(), key.to_owned(), t.clone(), ct.clone());
        if tokio::task::spawn_blocking(move || {
            cache.commit_audio_file(&key, &t.temp_path, &ct, Some(&t))
        })
        .await
        .map_err(|_| Error::Corrupt)?
        .is_ok()
        {
            return Ok(());
        }
    }
    Err(Error::Corrupt)
}

async fn flush(file: &mut tokio::fs::File, t: &InFlightAudio, n: u64) -> Result<(), Error> {
    file.flush().await.map_err(|_| Error::Corrupt)?;
    t.publish(n);
    Ok(())
}

async fn drain(t: &InFlightAudio) -> Result<(), Error> {
    if !t.begin_commit() {
        return Err(Error::Corrupt);
    }
    if !t
        .wait_until(Duration::from_secs(3), |t| {
            t.active_readers() == 0 || t.is_cancelled()
        })
        .await
    {
        return Err(Error::Timeout);
    }

    if t.is_cancelled() {
        return Err(Error::Cancelled);
    }
    Ok(())
}
