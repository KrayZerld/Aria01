//! Native playback controller and audio pipeline.
#![allow(dead_code)]

mod backend;
pub mod background;
mod controller;
mod decoder;
mod dsp;
mod output;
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

use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use types::*;

type Reply = Result<AudioSnapshot, AudioErrorCode>;

enum Message {
    Command(AudioCommand, oneshot::Sender<Reply>),
    Report(u64, u64, BackendEvent, u64),
}

/// Backend operations must only dispatch work. Keep I/O, joins and device setup off the controller.
pub trait AudioBackend: Send + 'static {
    fn start(
        &mut self,
        source: AudioSourceRef,
        start_ms: u64,
        pipeline: Pipeline,
        settings: &AudioSnapshot,
    );
    fn update(&mut self, settings: &AudioSnapshot);
    fn retire(&mut self, _switching: bool) {}
    /// Complete with Faded, including when there is no audible output to ramp.
    fn fade_out(&mut self, duration_ms: u64);
    fn preload(&mut self, source: AudioSourceRef, cancel: CancellationToken);
}

pub enum BackendEvent {
    Ready {
        duration_sec: Option<f64>,
        seekable: bool,
    },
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
    /// Call inside a Tokio runtime. The event sink must be nonblocking.
    pub fn new(backend: impl AudioBackend, sink: impl FnMut(AudioEvent) + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel(128);
        let controller = controller::AudioController::new(backend, sink, tx.downgrade());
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
