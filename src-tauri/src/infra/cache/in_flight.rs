use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::Notify;

pub const IN_FLIGHT_DOWNLOADING: u8 = 0;
pub const IN_FLIGHT_COMPLETED: u8 = 1;
pub const IN_FLIGHT_FAILED: u8 = 2;
pub const IN_FLIGHT_COMMITTING: u8 = 3;

/// Shared single-writer / multi-reader progress tracker for progressive audio caching.
pub struct InFlightAudio {
    pub temp_path: PathBuf,
    started_seq: u64,
    content_type: Mutex<String>,
    total_size: AtomicU64,
    downloaded_bytes: AtomicU64,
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
            temp_path,
            started_seq,
            content_type: Mutex::new(default_content_type),
            total_size: AtomicU64::new(0),
            downloaded_bytes: AtomicU64::new(0),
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
        self.notify.notify_waiters();
    }

    pub fn advance(&self, downloaded: u64) {
        self.downloaded_bytes.store(downloaded, Ordering::Release);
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
        if self.is_cancelled() {
            return;
        }
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }

    pub fn mark_completed(&self) {
        self.status.store(IN_FLIGHT_COMPLETED, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn mark_failed(&self) {
        self.status.store(IN_FLIGHT_FAILED, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn total_size(&self) -> u64 {
        self.total_size.load(Ordering::Acquire)
    }

    pub fn downloaded_bytes(&self) -> u64 {
        self.downloaded_bytes.load(Ordering::Acquire)
    }

    pub fn status(&self) -> u8 {
        self.status.load(Ordering::SeqCst)
    }

    pub fn content_type(&self) -> String {
        self.content_type
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "audio/mpeg".to_string())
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
        if pred(self) {
            return true;
        }
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if pred(self) {
                return true;
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return pred(self);
            }
            let remaining = deadline.saturating_duration_since(now);
            if tokio::time::timeout(remaining, notified).await.is_err() {
                return pred(self);
            }
        }
    }
}
