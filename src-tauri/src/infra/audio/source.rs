//! Blocking media I/O belongs on the backend's audio-decoder thread.
use super::{
    types::{
        AudioErrorCode::{self, *},
        AudioSourceRef,
    },
    MediaSourceOpener,
};
use crate::{
    infra::cache::{
        progressive::*, CacheManager, DownloadError, DownloadPurpose, InFlightAudio,
        IN_FLIGHT_COMMITTING, IN_FLIGHT_COMPLETED, IN_FLIGHT_DOWNLOADING, IN_FLIGHT_FAILED,
        IN_FLIGHT_RANGE_ONLY,
    },
    netease::client::NeteaseClient,
};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    sync::Arc,
    time::Duration,
};
use symphonia::core::io::MediaSource;
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;

const WINDOW: u64 = 1024 * 1024;
const WAIT: Duration = Duration::from_secs(26);
type Result<T> = std::result::Result<T, AudioErrorCode>;

impl From<DownloadError> for AudioErrorCode {
    fn from(e: DownloadError) -> Self {
        match e {
            DownloadError::Expired => SourceExpired,
            DownloadError::Timeout => NetworkTimeout,
            DownloadError::InvalidRange => InvalidRange,
            DownloadError::Corrupt => CacheCorrupted,
            DownloadError::Cancelled => Cancelled,
            DownloadError::Unavailable => SourceUnavailable,
        }
    }
}

#[derive(Debug)]
struct SourceError(AudioErrorCode);
impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.0)
    }
}
impl std::error::Error for SourceError {}
fn io_error(code: AudioErrorCode) -> io::Error {
    let kind = match code {
        NetworkTimeout => io::ErrorKind::TimedOut,
        InvalidRange => io::ErrorKind::InvalidInput,
        CacheCorrupted => io::ErrorKind::InvalidData,
        _ => io::ErrorKind::Other,
    };
    io::Error::new(kind, SourceError(code))
}
pub(super) fn decode_error(
    e: symphonia::core::errors::Error,
    fallback: AudioErrorCode,
) -> AudioErrorCode {
    if let symphonia::core::errors::Error::IoError(e) = e {
        if let Some(err) = e.get_ref().and_then(|e| e.downcast_ref::<SourceError>()) {
            return err.0;
        }
    }
    fallback
}

#[derive(Clone)]
pub struct ProgressiveSourceOpener {
    cache: CacheManager,
    client: NeteaseClient,
    runtime: Handle,
}

impl ProgressiveSourceOpener {
    pub fn new(cache: CacheManager, client: NeteaseClient, runtime: Handle) -> Self {
        Self {
            cache,
            client,
            runtime,
        }
    }
    fn key(source: &AudioSourceRef) -> Result<String> {
        if source.is_trial != source.quality_key.ends_with("_trial") {
            return Err(SourceUnavailable);
        }
        Ok(CacheManager::audio_cache_key(
            source.track_id,
            &source.quality_key,
        ))
    }
    fn start(&self, key: &str, purpose: DownloadPurpose) -> Result<Arc<InFlightAudio>> {
        let stream = self.cache.get_registered_stream(key).ok_or(SourceExpired)?;
        if stream.metadata.is_trial != key.ends_with("_trial") {
            return Err(SourceUnavailable);
        }
        ensure_download(
            &self.runtime,
            self.cache.clone(),
            self.client.clone(),
            key.into(),
            stream.direct_url,
            match stream.metadata.format.as_str() {
                "mp3" => "audio/mpeg".into(),
                format => format!("audio/{format}"),
            },
            purpose,
        )
        .ok_or(SourceUnavailable)
    }
    fn open_sync(
        &self,
        source: &AudioSourceRef,
        cancel: CancellationToken,
    ) -> Result<ProgressiveMediaSource> {
        if cancel.is_cancelled() {
            return Err(Cancelled);
        }
        let key = Self::key(source)?;
        let mut media = ProgressiveMediaSource {
            opener: self.clone(),
            key: key.clone(),
            cancel,
            tracker: None,
            file: None,
            remote_len: None,
            url: self.cache.get_registered_stream(&key).map(|s| s.direct_url),
            len: None,
            pos: 0,
            window: None,
        };
        if media.reopen()? {
            return Ok(media);
        }
        let t = match self.cache.promote_audio(&media.key) {
            Some(t) => t,
            None => self.start(&media.key, DownloadPurpose::Playback)?,
        };
        media.tracker = Some(t.clone());
        media.wait(&t, |t| {
            t.header_ready() || t.status() != IN_FLIGHT_DOWNLOADING
        })?;
        media.len = std::num::NonZeroU64::new(t.total_size()).map(|n| n.get());
        Ok(media)
    }
}

impl MediaSourceOpener for ProgressiveSourceOpener {
    fn open(
        &self,
        source: &AudioSourceRef,
        cancel: CancellationToken,
    ) -> Result<Box<dyn MediaSource>> {
        Ok(Box::new(self.open_sync(source, cancel)?))
    }
    fn promote(&self, source: &AudioSourceRef) {
        if let Ok(key) = Self::key(source) {
            self.cache.promote_audio(&key);
        }
    }
    fn preload(&self, source: &AudioSourceRef, cancel: CancellationToken) {
        let Ok(key) = Self::key(source) else { return };
        if source.is_trial || cancel.is_cancelled() || self.cache.get_audio(&key).is_some() {
            return;
        }
        let Ok(t) = self.start(&key, DownloadPurpose::Preload) else {
            return;
        };
        let generation = t
            .preload_generation
            .load(std::sync::atomic::Ordering::Acquire);
        let cache = self.cache.clone();
        self.runtime.spawn(async move {
            let finished = t.wait_for(|t| {
                t.is_cancelled()
                    || !matches!(t.status(), IN_FLIGHT_DOWNLOADING | IN_FLIGHT_COMMITTING)
            });
            tokio::select! {
                _ = cancel.cancelled() => cache.cancel_preload(&t, generation),
                _ = finished => {}
            }
        });
    }
}

pub struct ProgressiveMediaSource {
    opener: ProgressiveSourceOpener,
    key: String,
    cancel: CancellationToken,
    tracker: Option<Arc<InFlightAudio>>,
    file: Option<File>,
    remote_len: Option<u64>,
    url: Option<String>,
    len: Option<u64>,
    pos: u64,
    window: Option<RangeWindow>,
}

impl ProgressiveMediaSource {
    fn check(&self) -> Result<()> {
        if self.cancel.is_cancelled() {
            return Err(Cancelled);
        }
        if let Some(t) = &self.tracker {
            if t.is_cancelled() {
                return Err(Cancelled);
            }
            if t.status() == IN_FLIGHT_FAILED {
                return Err(t.failure().into());
            }
        }
        Ok(())
    }
    fn block<T>(&self, f: impl std::future::Future<Output = Result<T>>) -> Result<T> {
        self.check()?;
        if Handle::try_current().is_ok() {
            return Err(SourceUnavailable);
        }
        let tracker = self.tracker.as_ref().ok_or(CacheCorrupted)?;
        self.opener.runtime.block_on(async {
            let stopped = tracker.wait_for(|t| t.is_cancelled() || t.status() == IN_FLIGHT_FAILED);
            tokio::select! {
                biased;
                _ = self.cancel.cancelled() => Err(Cancelled),
                _ = stopped => Err(if tracker.is_cancelled() { Cancelled } else { tracker.failure().into() }),
                r = tokio::time::timeout(WAIT, f) => r.map_err(|_| NetworkTimeout)?,
            }
        })
    }

    fn wait(&self, t: &InFlightAudio, ready: impl Fn(&InFlightAudio) -> bool) -> Result<()> {
        self.block(async {
            t.wait_for(ready).await;
            self.check()
        })
    }

    fn reopen(&mut self) -> Result<bool> {
        if self.key.ends_with("_trial") {
            return Ok(false);
        }
        let Some((path, _, expected)) = self.opener.cache.audio_entry(&self.key) else {
            return Ok(false);
        };
        let mut file = match File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.opener
                    .cache
                    .invalidate_audio_if_current(&self.key, &path);
                return Ok(false);
            }
            Err(_) => {
                self.opener
                    .cache
                    .invalidate_audio_if_current(&self.key, &path);
                return Ok(false);
            }
        };
        let len = match file.metadata() {
            Ok(m) => m.len(),
            Err(_) => {
                drop(file);
                self.opener
                    .cache
                    .invalidate_audio_if_current(&self.key, &path);
                return Ok(false);
            }
        };
        if len != expected || len == 0 || self.len.is_some_and(|n| n != len) {
            drop(file);
            self.opener
                .cache
                .invalidate_audio_if_current(&self.key, &path);
            return Ok(false);
        }
        if self.tracker.is_none() {
            self.len = Some(len)
        }
        if file.seek(SeekFrom::Start(self.pos)).is_err() {
            drop(file);
            self.opener
                .cache
                .invalidate_audio_if_current(&self.key, &path);
            return Ok(false);
        }
        self.window = None;
        self.url = None;
        self.file = Some(file);
        self.tracker = None;
        Ok(true)
    }
    fn read_some(&mut self, buf: &mut [u8]) -> Result<usize> {
        self.check()?;
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            self.check()?;
            if let Some(file) = &mut self.file {
                let n = file.read(buf).map_err(|_| CacheCorrupted)?;
                if n == 0 && self.len.is_some_and(|len| self.pos < len) {
                    return Err(CacheCorrupted);
                }
                return Ok(n);
            }
            let t = self.tracker.clone().ok_or(CacheCorrupted)?;
            let state = t.status();
            if state == IN_FLIGHT_COMMITTING {
                self.wait(&t, |t| t.status() != IN_FLIGHT_COMMITTING)?;
                continue;
            }
            if state == IN_FLIGHT_FAILED {
                return Err(t.failure().into());
            }
            let complete = state == IN_FLIGHT_COMPLETED;
            let range_only = state == IN_FLIGHT_RANGE_ONLY;
            let transient =
                self.key.ends_with("_trial") && t.total_size() <= MAX_AUDIO_CACHE_FILE_BYTES;
            if complete && !transient && self.reopen()? {
                continue;
            }
            let readable = t.readable_bytes();
            if !range_only && (!complete || transient) && self.pos < readable {
                // No wait, HTTP, or persistent file handle inside this lease.
                let _lease = t.acquire_reader();
                if t.status() != state {
                    continue;
                }
                self.check()?;
                let mut file = File::open(&t.temp_path).map_err(|_| CacheCorrupted)?;
                file.seek(SeekFrom::Start(self.pos))
                    .map_err(|_| CacheCorrupted)?;
                let limit = (readable - self.pos).min(buf.len() as u64) as usize;
                let n = file.read(&mut buf[..limit]).map_err(|_| CacheCorrupted)?;
                return if n == 0 { Err(CacheCorrupted) } else { Ok(n) };
            }
            let total = self
                .len
                .or(self.remote_len)
                .or(complete.then_some(readable));
            if (complete || range_only) && total.is_some_and(|size| self.pos >= size) {
                return Ok(0);
            }
            if let Some(window) = &self.window {
                if (window.start..window.end_exclusive).contains(&self.pos) {
                    let bytes = &window.bytes[(self.pos - window.start) as usize..];
                    let n = bytes.len().min(buf.len());
                    buf[..n].copy_from_slice(&bytes[..n]);
                    return Ok(n);
                }
            }
            if !complete
                && !range_only
                && (should_wait_for_progressive(self.pos, readable) || self.len == Some(self.pos))
            {
                self.wait(&t, |t| t.status() != state || t.readable_bytes() > self.pos)?;
                continue;
            }
            // LRU eviction and oversized files both fall back to the registered CDN source.
            let url = self.url.as_deref().ok_or(SourceExpired)?;
            self.window = None;
            let window = self.block(async {
                let client = self.opener.client.stream_http_client().await;
                RangeWindow::fetch(request(&client, url)?, self.pos, total).await
            })?;
            self.remote_len = Some(window.total);
            self.window = Some(window);
        }
    }
}
impl Read for ProgressiveMediaSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.read_some(buf).map_err(io_error)?;
        self.pos += n as u64;
        Ok(n)
    }
}
impl Seek for ProgressiveMediaSource {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.check().map_err(io_error)?;
        if from == SeekFrom::Current(0) {
            return Ok(self.pos);
        }
        let len = self.len.ok_or_else(|| io_error(SeekUnsupported))?;
        let pos = match from {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::End(d) => len.checked_add_signed(d),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
        }
        .filter(|p| *p <= len)
        .ok_or_else(|| io_error(InvalidRange))?;
        if let Some(file) = &mut self.file {
            file.seek(SeekFrom::Start(pos))
                .map_err(|_| io_error(CacheCorrupted))?;
        }
        self.pos = pos;
        Ok(pos)
    }
}
impl MediaSource for ProgressiveMediaSource {
    fn is_seekable(&self) -> bool {
        self.len.is_some()
    }
    fn byte_len(&self) -> Option<u64> {
        self.len
    }
}

struct RangeWindow {
    total: u64,
    start: u64,
    end_exclusive: u64,
    bytes: Vec<u8>,
}
impl RangeWindow {
    async fn fetch(req: reqwest::RequestBuilder, start: u64, total: Option<u64>) -> Result<Self> {
        use reqwest::{header, StatusCode};
        if start == u64::MAX || total.is_some_and(|n| start >= n) {
            return Err(InvalidRange);
        }
        let limit = start.saturating_add(WINDOW).min(total.unwrap_or(u64::MAX));
        let mut resp = req
            .header(header::RANGE, format!("bytes={start}-{}", limit - 1))
            .send()
            .await
            .map_err(network_error)?;
        if resp.status() != StatusCode::PARTIAL_CONTENT {
            return Err(http_error(resp.status()).into());
        }
        let (span, size) = resp
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("bytes "))
            .and_then(|s| s.split_once('/'))
            .ok_or(InvalidRange)?;
        let (first, last) = span.split_once('-').ok_or(InvalidRange)?;
        let end_exclusive = last
            .parse::<u64>()
            .ok()
            .and_then(|n| n.checked_add(1))
            .ok_or(InvalidRange)?;
        let size = size.parse::<u64>().map_err(|_| InvalidRange)?;
        if first.parse() != Ok(start)
            || total.is_some_and(|n| n != size)
            || end_exclusive > size
            || end_exclusive <= start
            || end_exclusive > limit
        {
            return Err(InvalidRange);
        }
        let expected = end_exclusive - start;
        if resp.content_length().is_some_and(|n| n != expected) {
            return Err(InvalidRange);
        }
        let mut bytes = Vec::with_capacity(expected as usize);
        while let Some(chunk) = resp.chunk().await.map_err(network_error)? {
            if chunk.len() > expected as usize - bytes.len() {
                return Err(InvalidRange);
            }
            bytes.extend_from_slice(&chunk);
        }
        if bytes.len() != expected as usize {
            return Err(CacheCorrupted);
        }
        Ok(Self {
            total: size,
            start,
            end_exclusive,
            bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::audio::{
        pipeline_tests::{source, wav},
        types::{
            AudioCommand::{Load, Seek as SeekCommand, Shutdown},
            AudioEvent,
            AudioPlaybackState::*,
        },
        NativeAudioBackend, NativeAudioEngine,
    };
    use std::{fs, io::Write, thread};
    use tokio::sync::{mpsc, oneshot};

    const KEY: &str = "1_wav";
    struct Fixture {
        root: std::path::PathBuf,
        opener: ProgressiveSourceOpener,
    }
    impl Fixture {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("aria-source-{:032x}", rand::random::<u128>()));
            let cache = CacheManager::new(root.clone(), 64, 64);
            let opener = ProgressiveSourceOpener::new(
                cache,
                NeteaseClient::new(false, None, None).unwrap(),
                Handle::current(),
            );
            Self { root, opener }
        }
        fn begin(&self) -> Arc<InFlightAudio> {
            self.opener
                .cache
                .begin_download(KEY, "audio/wav", DownloadPurpose::Playback)
                .unwrap()
                .0
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[tokio::test]
    async fn unpublished_prefix_and_commit_never_hold_a_waiting_lease() {
        let f = Fixture::new();
        let t = f.begin();
        let mut file = File::create(&t.temp_path).unwrap();
        t.set_header(6, "audio/wav".into());
        file.write_all(b"abcdef").unwrap();
        t.receive(6);
        let opener = f.opener.clone();
        let (opened, ready) = oneshot::channel();
        let (first, mut prefix) = oneshot::channel();
        let (resume, go) = std::sync::mpsc::channel();
        let (done, mut result) = oneshot::channel();
        let worker = thread::spawn(move || {
            let mut s = opener
                .open_sync(&source(), CancellationToken::new())
                .unwrap();
            opened.send(()).unwrap();
            let mut buf = [0; 6];
            let n = s.read(&mut buf).unwrap();
            first.send(buf[..n].to_vec()).unwrap();
            go.recv().unwrap();
            assert_eq!(s.seek(SeekFrom::Current(1)).unwrap(), 4);
            let mut tail = Vec::new();
            s.read_to_end(&mut tail).unwrap();
            done.send(tail).unwrap();
        });
        ready.await.unwrap();
        assert!(tokio::time::timeout(Duration::from_millis(30), &mut prefix)
            .await
            .is_err());
        assert_eq!(t.active_readers(), 0);
        file.flush().unwrap();
        t.publish(3);
        assert_eq!(prefix.await.unwrap(), b"abc");
        drop(file);
        t.publish(6);
        assert!(t.begin_commit());
        resume.send(()).unwrap();
        assert!(tokio::time::timeout(Duration::from_millis(30), &mut result)
            .await
            .is_err());
        assert_eq!(t.active_readers(), 0);
        f.opener
            .cache
            .commit_audio_file(KEY, &t.temp_path, "audio/wav", Some(&t))
            .unwrap();
        t.mark_completed();
        assert_eq!(result.await.unwrap(), b"ef");
        worker.join().unwrap();
    }

    #[tokio::test]
    async fn unknown_length_stalls_until_cancel_or_failure() {
        for failure in [false, true] {
            let f = Fixture::new();
            let t = f.begin();
            t.set_header(0, "audio/wav".into());
            let cancel = CancellationToken::new();
            let token = cancel.clone();
            let opener = f.opener.clone();
            let (tx, mut rx) = oneshot::channel();
            let (ready, opened) = oneshot::channel();
            let worker = thread::spawn(move || {
                let mut s = opener.open_sync(&source(), token).unwrap();
                assert_eq!(s.byte_len(), None);
                assert!(!s.is_seekable());
                assert!(s.seek(SeekFrom::Start(1)).is_err());
                ready.send(()).unwrap();
                let e = s.read(&mut [0; 1]).unwrap_err();
                tx.send(decode_error(e.into(), DecodeFailed)).unwrap();
            });
            opened.await.unwrap();
            assert!(tokio::time::timeout(Duration::from_millis(30), &mut rx)
                .await
                .is_err());
            assert_eq!(t.active_readers(), 0);
            if failure {
                t.mark_failed(DownloadError::Corrupt)
            } else {
                cancel.cancel()
            }
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(1), rx)
                    .await
                    .unwrap()
                    .unwrap(),
                if failure { CacheCorrupted } else { Cancelled }
            );
            worker.join().unwrap();
        }
    }

    #[tokio::test]
    async fn preloads_cannot_evict_playback_and_upgrade_in_place() {
        use DownloadPurpose::*;
        let f = Fixture::new();
        let cache = &f.opener.cache;
        let begin = |key, p| cache.begin_download(key, "audio/wav", p).map(|r| r.0);
        let a = begin("A", Playback).unwrap();
        let b = begin("B", Preload).unwrap();
        let c = begin("C", Preload).unwrap();
        let d = begin("D", Preload).unwrap();
        assert!(b.is_cancelled() && c.is_cancelled());
        assert!(begin("E", Background).is_none());
        assert!(Arc::ptr_eq(&d, &begin("D", Playback).unwrap()));
        cache.cancel_preload(&d, 0);
        assert_eq!(d.purpose(), Playback);
        assert!(begin("E", Preload).is_none());
        assert!(!a.is_cancelled() && !d.is_cancelled());
    }

    #[tokio::test]
    async fn clear_preload_cancels_only_the_current_unpromoted_download() {
        use crate::netease::models::{QualityLevel, ResolvedAudio, ResolvedTrackSource};
        let f = Fixture::new();
        let cache = &f.opener.cache;
        cache.register_stream(ResolvedTrackSource {
            direct_url: "https://m8.music.126.net/mock.wav".into(),
            metadata: ResolvedAudio {
                track_id: 1,
                quality_key: "wav".into(),
                bitrate_kbps: 128,
                format: "wav".into(),
                quality_level: QualityLevel::Standard,
                quality_label: "wav".into(),
                is_trial: false,
                trial_start_ms: None,
                trial_end_ms: None,
                source_name: "netease".into(),
            },
        });
        let t = cache
            .begin_download(KEY, "audio/wav", DownloadPurpose::Background)
            .unwrap()
            .0;
        let engine = NativeAudioEngine::new(NativeAudioBackend::new(f.opener.clone()), |_| {});
        use crate::infra::audio::types::AudioCommand::{ClearPreload, Preload};
        engine.execute(Preload(source())).await.unwrap();
        assert_eq!(t.purpose(), DownloadPurpose::Preload);
        engine.execute(Preload(source())).await.unwrap();
        tokio::task::yield_now().await;
        assert!(!t.is_cancelled());
        engine.execute(ClearPreload).await.unwrap();
        tokio::time::timeout(Duration::from_secs(1), t.wait_cancelled())
            .await
            .unwrap();
        engine.execute(Shutdown).await.unwrap();
    }

    #[tokio::test]
    async fn oversized_and_trial_streams_bypass_lru() {
        let f = Fixture::new();
        let cache = &f.opener.cache;
        let t = f.begin();
        let len = MAX_AUDIO_CACHE_FILE_BYTES + 1;
        let response = tauri::http::Response::builder()
            .header("Content-Length", len)
            .body(Vec::<u8>::new())
            .unwrap();
        write_response(cache, KEY, "audio/wav".into(), &t, response.into())
            .await
            .unwrap();
        assert_eq!(t.status(), IN_FLIGHT_RANGE_ONLY);
        assert_eq!(t.total_size(), len);
        assert!(!t.temp_path.exists());
        assert!(cache.get_audio(KEY).is_none());
        let key = "1_wav_trial";
        let trial = cache
            .begin_download(key, "audio/wav", DownloadPurpose::Playback)
            .unwrap()
            .0;
        let response = tauri::http::Response::new(b"preview".to_vec());
        write_response(cache, key, "audio/wav".into(), &trial, response.into())
            .await
            .unwrap();
        trial.mark_completed();
        cache.finish_audio_download(key, &trial);
        assert!(cache.get_audio(key).is_none());
        let path = trial.temp_path.clone();
        assert_eq!(fs::read(&path).unwrap(), b"preview");
        drop(trial);
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn stale_commit_cannot_delete_new_version() {
        let f = Fixture::new();
        let cache = &f.opener.cache;
        let old = f.begin();
        fs::write(&old.temp_path, b"old").unwrap();
        old.cancel();
        let new = f.begin();
        fs::write(&new.temp_path, b"new").unwrap();
        let path = cache
            .commit_audio_file(KEY, &new.temp_path, "audio/wav", Some(&new))
            .unwrap();
        assert!(cache
            .commit_audio_file(KEY, &old.temp_path, "audio/wav", Some(&old))
            .is_err());
        cache.finish_audio_download(KEY, &old);
        assert_eq!(fs::read(&path).unwrap(), b"new");
        let tmp = cache.audio_temp_path(KEY);
        fs::write(&tmp, b"last").unwrap();
        let last = cache
            .commit_audio_file(KEY, &tmp, "audio/wav", None)
            .unwrap();
        assert_ne!(path, last);
        assert!(!path.exists());
        assert_eq!(cache.get_audio(KEY).unwrap().0, last);
    }

    async fn mock_range(start: u64, status: u16, span: &str, body: &str) -> Result<RangeWindow> {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy =
            reqwest::Proxy::http(format!("http://{}", server.local_addr().unwrap())).unwrap();
        let client = reqwest::Client::builder().proxy(proxy).build().unwrap();
        let response=format!("HTTP/1.1 {status} Test\r\nContent-Range: bytes {span}\r\nConnection: close\r\n\r\n{body}");
        let worker = thread::spawn(move || {
            use std::io::BufRead;
            let (mut conn, _) = server.accept().unwrap();
            let lines = io::BufReader::new(&conn)
                .lines()
                .map_while(std::result::Result::ok)
                .take_while(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
                .to_lowercase();
            assert!(lines.contains("accept-encoding: identity"));
            assert!(lines.contains(&format!("range: bytes={start}-{}", start + WINDOW - 1)));
            conn.write_all(response.as_bytes()).unwrap();
        });
        let req = request(&client, "http://m8.music.126.net/mock.wav").unwrap();
        let result = RangeWindow::fetch(req, start, Some(300000000)).await;
        worker.join().unwrap();
        result
    }

    #[tokio::test]
    async fn range_windows_continue_and_reject_misaligned_or_excess_bodies() {
        let first = mock_range(123, 206, "123-125/300000000", "abc")
            .await
            .unwrap();
        let next = mock_range(first.end_exclusive, 206, "126-127/300000000", "de")
            .await
            .unwrap();
        assert_eq!(first.bytes, b"abc");
        assert_eq!(next.bytes, b"de");
        for (status, span, body, expected) in [
            (200, "123-125/300000000", "abc", InvalidRange),
            (416, "*/300000000", "", InvalidRange),
            (206, "0-2/300000000", "abc", InvalidRange),
            (206, "123-125/300000000", "abcd", InvalidRange),
            (206, "123-125/300000000", "ab", CacheCorrupted),
            (206, "123-2000000/300000000", "", InvalidRange),
            (403, "*/300000000", "", SourceExpired),
        ] {
            assert_eq!(
                mock_range(123, status, span, body).await.err(),
                Some(expected)
            );
        }
    }

    #[tokio::test]
    async fn progressive_then_cached_wav_plays_seeks_and_drains() {
        let f = Fixture::new();
        let t = f.begin();
        let bytes = wav(48000, 48000, 2);
        let (send, rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let chunks = futures_util::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|v| (Ok::<_, io::Error>(v), rx))
        });
        let response = tauri::http::Response::builder()
            .header("Content-Length", bytes.len())
            .body(reqwest::Body::wrap_stream(chunks))
            .unwrap();
        let cache = f.opener.cache.clone();
        let writer = t.clone();
        let task = tokio::spawn(async move {
            write_response(&cache, KEY, "audio/wav".into(), &writer, response.into())
                .await
                .unwrap();
            writer.mark_completed();
            cache.finish_audio_download(KEY, &writer);
        });
        send.send(bytes[..96000].to_vec()).unwrap();
        let mut backend = NativeAudioBackend::new(f.opener.clone());
        backend.mock = Some(mpsc::unbounded_channel().0);
        let (tx, mut events) = mpsc::unbounded_channel();
        let engine = NativeAudioEngine::new(backend, move |e| {
            let _ = tx.send(e);
        });
        let loaded = engine
            .execute(Load {
                request_id: 1,
                source: source(),
                auto_play: true,
                start_ms: 0,
            })
            .await
            .unwrap();
        let wait = |state, mut events: mpsc::UnboundedReceiver<AudioEvent>| async move {
            tokio::time::timeout(Duration::from_secs(4), async {
                while let Some(e) = events.recv().await {
                    if let AudioEvent::State(e) = e {
                        assert_ne!(e.state, Error, "{:?}", e.error_code);
                        if e.state == state {
                            return;
                        }
                    }
                }
                panic!("engine stopped early");
            })
            .await
            .unwrap();
            events
        };
        events = wait(Playing, events).await;
        assert_eq!(t.status(), IN_FLIGHT_DOWNLOADING);
        send.send(bytes[96000..].to_vec()).unwrap();
        drop(send);
        task.await.unwrap();
        assert!(f.opener.cache.get_audio(KEY).is_some());
        engine
            .execute(SeekCommand {
                expected_generation: loaded.generation,
                position_ms: 500,
            })
            .await
            .unwrap();
        events = wait(Seeking, events).await;
        events = wait(Playing, events).await;
        wait(Ended, events).await;
        engine.execute(Shutdown).await.unwrap();
    }
}
