use super::{
    decoder::{self, Info, Sink},
    output::{Controls, Device, Renderer, Stats, NO_FADE},
    *,
};
use ringbuf::{traits::Split, HeapRb};
use std::{
    io::Cursor,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering::*},
        mpsc as channel, Arc,
    },
    thread,
    time::{Duration, Instant},
};
use symphonia::core::io::MediaSource;

pub trait MediaSourceOpener: Send + Sync + 'static {
    fn preload(&self, _source: &AudioSourceRef, _cancel: CancellationToken) {}
    fn promote(&self, _source: &AudioSourceRef) {}
    /// Called on the decoder thread. Blocking sources must wake reads and seeks on cancellation.
    fn open(
        &self,
        source: &AudioSourceRef,
        cancel: CancellationToken,
    ) -> Result<Box<dyn MediaSource>, AudioErrorCode>;
}
impl MediaSourceOpener for PathBuf {
    fn open(
        &self,
        _: &AudioSourceRef,
        _: CancellationToken,
    ) -> Result<Box<dyn MediaSource>, AudioErrorCode> {
        std::fs::File::open(self)
            .map(|f| Box::new(f) as Box<dyn MediaSource>)
            .map_err(|_| AudioErrorCode::SourceUnavailable)
    }
}
impl MediaSourceOpener for Arc<[u8]> {
    fn open(
        &self,
        _: &AudioSourceRef,
        _: CancellationToken,
    ) -> Result<Box<dyn MediaSource>, AudioErrorCode> {
        Ok(Box::new(Cursor::new(self.clone())))
    }
}

#[cfg(test)]
pub(super) type MockOutput = mpsc::UnboundedSender<(u64, Arc<Stats>)>;

pub struct NativeAudioBackend {
    opener: Arc<dyn MediaSourceOpener>,
    current: Option<Arc<Controls>>,
    #[cfg(test)]
    pub(super) mock: Option<MockOutput>,
}
impl NativeAudioBackend {
    pub fn new(opener: impl MediaSourceOpener) -> Self {
        Self {
            opener: Arc::new(opener),
            current: None,
            #[cfg(test)]
            mock: None,
        }
    }
}
impl AudioBackend for NativeAudioBackend {
    fn start(
        &mut self,
        source: AudioSourceRef,
        start_ms: u64,
        pipeline: Pipeline,
        s: &AudioSnapshot,
    ) {
        self.opener.promote(&source);
        let controls = Arc::new(Controls::new(s));
        self.current = Some(controls.clone());
        let job = Job {
            source,
            opener: self.opener.clone(),
            controls,
            pipeline: pipeline.clone(),
            #[cfg(test)]
            mock: self.mock.clone(),
        };
        if thread::Builder::new()
            .name("audio-output".into())
            .spawn(move || job.run(start_ms))
            .is_err()
        {
            tokio::spawn(async move {
                pipeline
                    .report(BackendEvent::Failed(
                        AudioErrorCode::DeviceUnavailable,
                        "Output worker unavailable".into(),
                    ))
                    .await;
            });
        }
    }
    fn update(&mut self, s: &AudioSnapshot) {
        if let Some(c) = &self.current {
            c.update(s);
        }
    }
    fn fade_out(&mut self, ms: u64) {
        if let Some(c) = &self.current {
            c.fade_ms.store(ms.min(NO_FADE - 1), Release);
        }
    }
    fn retire(&mut self, switching: bool) {
        if let Some(c) = self.current.take() {
            if switching && c.playing.load(Acquire) {
                c.fade_ms.store(5, Release);
                c.switch_fade.store(true, Release);
            } else {
                c.retired.store(true, Release);
            }
        }
    }
    fn preload(&mut self, source: AudioSourceRef, cancel: CancellationToken) {
        self.opener.preload(&source, cancel);
    }
}

struct Job {
    source: AudioSourceRef,
    opener: Arc<dyn MediaSourceOpener>,
    controls: Arc<Controls>,
    pipeline: Pipeline,
    #[cfg(test)]
    mock: Option<MockOutput>,
}
enum Notice {
    Ready(Info),
    Finished(Result<u64, AudioErrorCode>),
}

static NEXT_DEVICE: AtomicU64 = AtomicU64::new(1);
fn with_device_recovery(
    mut play: impl FnMut() -> Result<(), AudioErrorCode>,
    buffering: impl FnOnce(),
) -> Result<(), AudioErrorCode> {
    match play() {
        Err(AudioErrorCode::DeviceLost) => {
            buffering();
            play()
        }
        result => result,
    }
}

#[test]
fn device_recovery_preserves_source_error() {
    let mut errors = [AudioErrorCode::DeviceLost, AudioErrorCode::SourceExpired].into_iter();
    let result = with_device_recovery(|| Err(errors.next().unwrap()), || {});
    assert_eq!(result, Err(AudioErrorCode::SourceExpired));
}

impl Job {
    fn report(&self, event: BackendEvent) {
        let p = &self.pipeline;
        if !p.cancel.is_cancelled() {
            if let Some(tx) = p.tx.upgrade() {
                let _ = tx.blocking_send(Message::Report(p.generation, p.epoch, event, 0));
            }
        }
    }
    fn run(self, mut anchor: u64) {
        let result = with_device_recovery(
            || {
                if self.pipeline.cancel.is_cancelled() {
                    return Ok(());
                }
                self.play(&mut anchor)
            },
            || self.report(BackendEvent::Buffering),
        );
        if let Err(err) = result {
            self.report(BackendEvent::Failed(
                err,
                format!("Audio pipeline failed ({err:?})"),
            ));
        }
    }
    fn play(&self, anchor: &mut u64) -> Result<(), AudioErrorCode> {
        let id = NEXT_DEVICE.fetch_add(1, Relaxed);
        let stats = Arc::new(Stats::default());
        #[cfg(test)]
        let device = if let Some(tx) = &self.mock {
            let _ = tx.send((id, stats.clone()));
            None
        } else {
            Some(Device::open()?)
        };
        #[cfg(not(test))]
        let device = Some(Device::open()?);
        let rate = device.as_ref().map_or(48000, Device::rate);
        let (prod, cons) = HeapRb::new(64).split();
        let (renderer, mut waveform) = Renderer::new(
            cons,
            self.pipeline.epoch,
            rate,
            self.controls.clone(),
            stats.clone(),
            self.pipeline.waveform.clone(),
        );
        #[cfg(test)]
        let mut mock = None;
        let stream = match device {
            Some(device) => Some(device.start(renderer, id)?),
            #[cfg(test)]
            None => {
                mock = Some(renderer);
                None
            }
            #[cfg(not(test))]
            None => unreachable!(),
        };
        let cancel = self.pipeline.cancel.child_token();
        let sink = Sink::new(prod, self.pipeline.epoch, cancel.clone());
        let (tx, rx) = channel::channel();
        let opener = self.opener.clone();
        let source = self.source.clone();
        let start = *anchor;
        let worker = thread::Builder::new()
            .name("audio-decoder".into())
            .spawn(move || {
                let result = decoder::decode(&*opener, &source, start, rate, sink, |info| {
                    let _ = tx.send(Notice::Ready(info));
                });
                let _ = tx.send(Notice::Finished(result));
            })
            .map_err(|_| AudioErrorCode::DecodeFailed)?;
        let mut info = None;
        let mut eof = None;
        let mut buffering = false;
        let mut last = 0;
        let mut tick = Instant::now();
        let mut fade_started = None;
        let mut next_waveform = Instant::now();
        let result = loop {
            #[cfg(test)]
            if let Some(render) = &mut mock {
                render.render(&mut [0f32; 960], 2);
            }
            let c = &self.controls;
            if self.pipeline.cancel.is_cancelled() {
                if c.switch_fade.load(Acquire) {
                    let until = Instant::now() + Duration::from_millis(40);
                    while !stats.faded.load(Acquire) && Instant::now() < until {
                        thread::sleep(Duration::from_millis(2));
                    }
                }
                break Ok(());
            }
            let frames = stats.consumed.load(Acquire);
            let position = start as f64 / 1000. + frames as f64 / rate as f64;
            let fade = c.fade_ms.load(Acquire);
            if fade != NO_FADE {
                let elapsed = fade_started.get_or_insert_with(Instant::now).elapsed();
                if stats.faded.load(Acquire)
                    || frames == 0
                    || elapsed.as_millis() > fade as u128 + 100
                {
                    self.report(BackendEvent::Faded);
                    break Ok(());
                }
            }
            if stats.lost_id.load(Acquire) == id {
                *anchor = (position * 1000.).round() as u64;
                break Err(AudioErrorCode::DeviceLost);
            }
            if eof.is_none() {
                match rx.try_recv() {
                    Ok(Notice::Ready(meta)) => {
                        info = Some(meta);
                        self.report(meta.event());
                    }
                    Ok(Notice::Finished(Ok(total))) => {
                        eof = Some(total);
                        self.report(BackendEvent::Eof);
                        stats.eof_reported.store(true, Release);
                    }
                    Ok(Notice::Finished(Err(e))) => break Err(e),
                    Err(channel::TryRecvError::Disconnected) => {
                        break Err(AudioErrorCode::DecodeFailed)
                    }
                    _ => {}
                }
            }
            if let Some(meta) = info {
                if eof.is_none() && frames > 0 {
                    let starving = stats.starving.load(Acquire) && c.playing.load(Acquire);
                    if starving != buffering {
                        buffering = starving;
                        self.report(if starving {
                            BackendEvent::Buffering
                        } else {
                            meta.event()
                        });
                    }
                }
                if frames != last
                    && (last == 0
                        || tick.elapsed() >= Duration::from_millis(100)
                        || eof == Some(frames))
                {
                    self.report(BackendEvent::Progress(position));
                    last = frames;
                    tick = Instant::now();
                }
            }
            let p = &self.pipeline;
            let session = p.waveform.session();
            if session != 0 && Instant::now() >= next_waveform {
                if let Some(frame) = waveform.latest(session) {
                    next_waveform = Instant::now() + Duration::from_millis(17);
                    if let Some(tx) = p.tx.upgrade() {
                        let _ = tx.try_send(Message::Report(
                            p.generation,
                            p.epoch,
                            BackendEvent::Waveform(frame),
                            session,
                        ));
                    }
                }
            }
            if eof == Some(frames) {
                self.report(BackendEvent::Drained);
                break Ok(());
            }
            thread::sleep(Duration::from_millis(4));
        };
        cancel.cancel();
        drop(stream);
        let _ = worker.join();
        result
    }
}
impl Info {
    fn event(self) -> BackendEvent {
        BackendEvent::Ready {
            duration_sec: self.duration,
            seekable: self.seekable,
        }
    }
}
