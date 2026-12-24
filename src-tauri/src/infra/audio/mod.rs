//! Native playback controller and audio pipeline.
#![allow(dead_code)]

mod backend;
pub mod background;
mod controller;
mod decoder;
mod dsp;
mod output;
pub(crate) use output::list_output_devices;
pub mod source;
#[allow(unused_imports)]
pub use source::ProgressiveSourceOpener;
#[cfg(test)]
mod pipeline_tests;
#[allow(unused_imports)]
pub use backend::{MediaSourceOpener, NativeAudioBackend};
#[cfg(test)]
mod tests;
pub mod types;
mod waveform;

use crate::{error::AppError, infra::sleep_timer::*};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use types::*;

type TimerReply = Result<(AudioSnapshot, SleepTimerSnapshot), AppError>;
type TimerSink = Box<dyn FnMut(&SleepTimerSnapshot) + Send>;

pub struct SleepTimerHandle(mpsc::Sender<Message>);
impl SleepTimerHandle {
    pub(crate) async fn request(&self, request: Option<SleepTimerSetRequest>) -> TimerReply {
        let (tx, rx) = oneshot::channel();
        self.0
            .send(Message::Timer(request, tx))
            .await
            .map_err(|_| AppError::internal("睡眠定时器", "controller closed"))?;
        rx.await.map_err(|e| AppError::internal("睡眠定时器", e))?
    }
}

pub type FinalPosition = oneshot::Receiver<Result<u64, AudioErrorCode>>;
type Reply = Result<AudioSnapshot, AudioErrorCode>;

enum Message {
    Prepare(AudioCommand, Box<TransitionPlan>, oneshot::Sender<Reply>),
    Timer(Option<SleepTimerSetRequest>, oneshot::Sender<TimerReply>),
    Deadline(u64),
    FadeComplete(u64, u64),
    Command(AudioCommand, oneshot::Sender<Reply>),
    Report(u64, u64, BackendEvent, u64),
}

/// Backend operations must only dispatch work. Keep I/O, joins and device setup off the controller.
pub trait AudioBackend: Send + 'static {
    fn prepare(&mut self, _ticket: std::sync::Arc<backend::Ticket>) {}
    fn start(
        &mut self,
        source: AudioSourceRef,
        start_ms: u64,
        pipeline: Pipeline,
        settings: &AudioSnapshot,
    );
    fn update(&mut self, settings: &AudioSnapshot);
    fn retire(&mut self, _switching: bool) {}
    /// Final media position in milliseconds after the output callback has stopped.
    fn retire_for_switch(&mut self) -> Option<FinalPosition> {
        None
    }
    /// Complete with Faded, including when there is no audible output to ramp.
    fn fade_out(&mut self, duration_ms: u64);
    fn sleep_fade(&mut self, _remaining_ms: Option<u64>) {}
    fn preload(&mut self, source: AudioSourceRef, cancel: CancellationToken);
}

pub enum BackendEvent {
    TrackTransitioned {
        prepare_id: u64,
        info: decoder::Info,
        signal_path: SignalPath,
    },
    Ready {
        duration_sec: Option<f64>,
        seekable: bool,
        signal_path: SignalPath,
    },
    Reconnecting,
    ResumeOutput(u64),
    Buffering,
    Progress(f64),
    Waveform(AudioWaveformEvent),
    /// Real source EOF after decoder and resampler flush. Enqueue before Drained.
    Eof,
    /// Final valid PCM consumed after Eof. Underruns are Buffering.
    Drained,
    Faded,
    Failed(AudioErrorCode, String),
}

/// One per load/seek. Workers must observe cancel during reads and backpressure.
/// The weak sender lets dropping the last engine handle terminate the controller.
#[derive(Clone)]
pub struct Pipeline {
    waveform: waveform::Gate,
    pub cancel: CancellationToken,
    generation: u64,
    epoch: u64,
    tx: mpsc::WeakSender<Message>,
}

impl Pipeline {
    /// Report from a worker, never from the real-time callback. Throttle progress upstream.
    pub async fn report(&self, event: BackendEvent) {
        if let Some(tx) = self.tx.upgrade() {
            let _ = tx
                .send(Message::Report(
                    self.generation,
                    self.epoch,
                    event,
                    self.waveform.session(),
                ))
                .await;
        }
    }
}

#[derive(Clone)]
pub struct NativeAudioEngine {
    tx: mpsc::Sender<Message>,
}

impl NativeAudioEngine {
    pub(crate) async fn prepare(&self, command: AudioCommand, plan: TransitionPlan) -> Reply {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Message::Prepare(command, Box::new(plan), reply))
            .await
            .map_err(|_| AudioErrorCode::Cancelled)?;
        rx.await.unwrap_or(Err(AudioErrorCode::Cancelled))
    }

    /// Call inside a Tokio runtime. The event sink must be nonblocking.
    pub fn new(backend: impl AudioBackend, sink: impl FnMut(AudioEvent) + Send + 'static) -> Self {
        Self::with_timer(backend, sink, |_| {})
    }
    pub fn sleep_timer(&self) -> SleepTimerHandle {
        SleepTimerHandle(self.tx.clone())
    }

    pub fn with_timer(
        backend: impl AudioBackend,
        sink: impl FnMut(AudioEvent) + Send + 'static,
        timer_sink: impl FnMut(&SleepTimerSnapshot) + Send + 'static,
    ) -> Self {
        let (tx, rx) = mpsc::channel(128);
        let controller =
            controller::AudioController::new(backend, sink, tx.downgrade(), Box::new(timer_sink));
        tokio::spawn(controller.run(rx));
        Self { tx }
    }

    // The GUI thread must never wait for the audio controller.
    pub(crate) fn disable_waveform(&self) -> bool {
        self.tx
            .try_send(Message::Command(
                AudioCommand::SetWaveformEnabled(false),
                oneshot::channel().0,
            ))
            .is_ok()
    }

    /// Acknowledges the serialized transition. Load and Seek finish asynchronously via events.
    pub async fn execute(&self, command: AudioCommand) -> Reply {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Message::Command(command, reply))
            .await
            .map_err(|_| AudioErrorCode::Cancelled)?;
        rx.await.unwrap_or(Err(AudioErrorCode::Cancelled))
    }
}
