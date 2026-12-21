use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::Notify;

pub const IN_FLIGHT_DOWNLOADING: u8 = 0;
pub const IN_FLIGHT_COMPLETED: u8 = 1;
pub const IN_FLIGHT_FAILED: u8 = 2;
pub const IN_FLIGHT_COMMITTING: u8 = 3;
pub const IN_FLIGHT_RANGE_ONLY: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum DownloadPurpose {
    Background,
    Preload,
    Playback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadError {
    Expired,
    Timeout,
    InvalidRange,
    Corrupt,
    Cancelled,
    Unavailable,
}

pub struct InFlightAudio {
    pub(super) transient: AtomicBool,
    pub temp_path: PathBuf,
    started_seq: u64,
    content_type: Mutex<String>,
    total_size: AtomicU64,
    pub(crate) preload_generation: AtomicU64,
    purpose: AtomicU8,
    received_bytes: AtomicU64,
    readable_bytes: AtomicU64,
    header_ready: AtomicBool,
    failure: Mutex<DownloadError>,
    status: AtomicU8,
    cancelled: AtomicBool,
    active_readers: AtomicUsize,
    notify: Notify,
}

pub struct InFlightReaderGuard {
    inner: Arc<InFlightAudio>,
}

impl Drop for InFlightReaderGuard {
    fn drop(&mut self) {
        self.inner.active_readers.fetch_sub(1, Ordering::SeqCst);
        self.inner.notify.notify_waiters();
    }
}

impl InFlightAudio {
    pub fn new(temp_path: PathBuf, default_content_type: String, started_seq: u64) -> Self {
        Self {
            transient: AtomicBool::new(false),
            temp_path,
            started_seq,
            content_type: Mutex::new(default_content_type),
            total_size: AtomicU64::new(0),
            preload_generation: AtomicU64::new(0),
            purpose: AtomicU8::new(DownloadPurpose::Background as u8),
            received_bytes: AtomicU64::new(0),
            readable_bytes: AtomicU64::new(0),
            header_ready: AtomicBool::new(false),
            failure: Mutex::new(DownloadError::Corrupt),
            status: AtomicU8::new(IN_FLIGHT_DOWNLOADING),
            cancelled: AtomicBool::new(false),
            active_readers: AtomicUsize::new(0),
            notify: Notify::new(),
        }
    }

    pub fn started_seq(&self) -> u64 {
        self.started_seq
    }

    pub fn set_header(&self, total_size: u64, content_type: String) {
        if let Ok(mut ct) = self.content_type.lock() {
            *ct = content_type;
        }
        self.total_size.store(total_size, Ordering::Release);
        self.header_ready.store(true, Ordering::Release);
        self.notify.notify_waiters();
    }

    pub fn header_ready(&self) -> bool {
        self.header_ready.load(Ordering::Acquire)
    }
    pub fn purpose(&self) -> DownloadPurpose {
        match self.purpose.load(Ordering::Acquire) {
            0 => DownloadPurpose::Background,
            1 => DownloadPurpose::Preload,
            _ => DownloadPurpose::Playback,
        }
    }
    pub(super) fn promote(&self, purpose: DownloadPurpose) {
        self.purpose.fetch_max(purpose as u8, Ordering::AcqRel);
    }
    pub fn received_bytes(&self) -> u64 {
        self.received_bytes.load(Ordering::Acquire)
    }
    pub fn receive(&self, n: u64) {
        self.received_bytes.store(n, Ordering::Release);
    }
    pub fn publish(&self, downloaded: u64) {
        debug_assert!(downloaded <= self.received_bytes());
        self.readable_bytes.store(downloaded, Ordering::Release);
        self.notify.notify_waiters();
    }

    /// Transitions DOWNLOADING -> COMMITTING atomically so no new readers open `temp_path` during rename.
    pub fn begin_commit(&self) -> bool {
        let transitioned = self
            .status
            .compare_exchange(
                IN_FLIGHT_DOWNLOADING,
                IN_FLIGHT_COMMITTING,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .is_ok();
        if transitioned {
            self.notify.notify_waiters();
        }
        transitioned
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Resolves immediately once this tracker is marked cancelled (race-free Notify loop).
    pub async fn wait_cancelled(&self) {
        self.wait_for(Self::is_cancelled).await;
    }

    /// Register before checking so publication cannot race past a waiter.
    pub async fn wait_for(&self, mut ready: impl FnMut(&Self) -> bool) {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if ready(self) {
                return;
            }
            notified.await;
        }
    }

    pub fn mark_range_only(&self) {
        self.status.store(IN_FLIGHT_RANGE_ONLY, Ordering::SeqCst);
        self.notify.notify_waiters();
    }
    pub fn mark_completed(&self) {
        self.status.store(IN_FLIGHT_COMPLETED, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn failure(&self) -> DownloadError {
        *self.failure.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn mark_failed(&self, err: DownloadError) {
        *self.failure.lock().unwrap_or_else(|e| e.into_inner()) = err;
        self.status.store(IN_FLIGHT_FAILED, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn total_size(&self) -> u64 {
        self.total_size.load(Ordering::Acquire)
    }

    pub fn readable_bytes(&self) -> u64 {
        self.readable_bytes.load(Ordering::Acquire)
    }

    pub fn status(&self) -> u8 {
        self.status.load(Ordering::SeqCst)
    }

    pub fn acquire_reader(self: &Arc<Self>) -> InFlightReaderGuard {
        self.active_readers.fetch_add(1, Ordering::SeqCst);
        InFlightReaderGuard {
            inner: Arc::clone(self),
        }
    }

    pub fn active_readers(&self) -> usize {
        self.active_readers.load(Ordering::SeqCst)
    }

    /// Wait until either the predicate returns true or the deadline expires (race-free Notify loop).
    pub async fn wait_until<F>(&self, timeout: Duration, mut pred: F) -> bool
    where
        F: FnMut(&Self) -> bool,
    {
        tokio::time::timeout(timeout, self.wait_for(&mut pred))
            .await
            .is_ok()
            || pred(self)
    }
}

impl Drop for InFlightAudio {
    fn drop(&mut self) {
        if *self.transient.get_mut() {
            let _ = std::fs::remove_file(&self.temp_path);
        }
    }
}
