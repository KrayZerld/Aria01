//! Only the audio controller mutates this state, including at the Drained boundary.
use crate::error::AppError;
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use tokio_util::sync::{CancellationToken, DropGuard};

/// Only keep a weak sender while asleep so an alarm cannot keep the engine alive.
pub(crate) fn schedule_alarm<T: Send + 'static>(
    delay_ms: u64,
    tx: mpsc::WeakSender<T>,
    message: T,
) -> DropGuard {
    let token = CancellationToken::new();
    let guard = token.clone().drop_guard();
    let until = tokio::time::Instant::now() + Duration::from_millis(delay_ms);
    tokio::spawn(async move {
        tokio::select! {
            _ = token.cancelled() => {},
            _ = async {
                tokio::time::sleep_until(until).await;
                if let Some(tx) = tx.upgrade() {
                    let _ = tx.send(message).await;
                }
            } => {}
        }
    });
    guard
}

pub(crate) const FADE_MS: u64 = 3000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SleepTimerMode {
    #[default]
    Off,
    Countdown,
    AfterCurrentTrack,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SleepTimerSnapshot {
    pub revision: u64,
    pub mode: SleepTimerMode,
    pub deadline_unix_ms: Option<u64>,
    pub remaining_sec: Option<u64>,
    pub bound_generation: Option<u64>,
    pub fading: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SleepTimerSetRequest {
    pub mode: SleepTimerMode,
    pub minutes: Option<u32>,
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

impl SleepTimerSetRequest {
    pub(crate) fn validate(self, generation: Option<u64>) -> Result<SleepTimerSnapshot, AppError> {
        let mut next = SleepTimerSnapshot {
            mode: self.mode,
            ..Default::default()
        };
        match self.mode {
            SleepTimerMode::Off => {}
            SleepTimerMode::Countdown => {
                let minutes = self
                    .minutes
                    .filter(|m| (1..=480).contains(m))
                    .ok_or_else(|| AppError::invalid_input("倒计时须为 1 至 480 分钟"))?;
                next.deadline_unix_ms = Some(now_ms() + u64::from(minutes) * 60_000);
            }
            SleepTimerMode::AfterCurrentTrack => {
                next.bound_generation = Some(
                    generation.ok_or_else(|| AppError::invalid_input("当前没有正在播放的曲目"))?,
                );
            }
        }
        Ok(next)
    }
}

impl SleepTimerSnapshot {
    pub(crate) fn current(&self) -> Self {
        let mut snapshot = self.clone();
        snapshot.remaining_sec = self.deadline_unix_ms.map(|end| {
            if self.fading {
                0
            } else {
                end.saturating_sub(now_ms()).div_ceil(1000)
            }
        });
        snapshot
    }
}
