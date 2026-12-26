use super::{
    decoder::{self, Info, Sink},
    output::{Controls, Device, FadePurpose, Renderer, Stats, NO_FADE},
    *,
};
use ringbuf::{
    traits::{Consumer, Producer, Split},
    HeapRb,
};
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

// A single CAS orders the last sample against cancellation on the
// controller. Metadata is published before the decoder pushes any PCM.
pub struct Ticket {
    pub boundary: AtomicU64,
    pub id: u64,
    pub source: AudioSourceRef,
    pub cancel: CancellationToken,
    state: std::sync::atomic::AtomicU8,
    meta: std::sync::OnceLock<(Info, SignalPath)>,
}
impl Ticket {
    pub fn new(id: u64, source: AudioSourceRef, cancel: CancellationToken) -> Arc<Self> {
        Arc::new(Self {
            boundary: Default::default(),
            id,
            source,
            cancel,
            state: Default::default(),
            meta: Default::default(),
        })
    }
    pub fn pending(&self) -> bool {
        self.state.load(Acquire) == 0
    }
    pub fn committed(&self) -> bool {
        self.state.load(Acquire) == 1
    }
    pub fn commit(&self) -> bool {
        self.state.compare_exchange(0, 1, AcqRel, Acquire).is_ok()
    }
    pub fn revoke(&self) {
        if self.state.compare_exchange(0, 2, AcqRel, Acquire).is_ok() {
            self.cancel.cancel();
        }
    }
    pub fn event(&self) -> Option<BackendEvent> {
        let (info, path) = self.meta.get()?;
        Some(BackendEvent::TrackTransitioned {
            prepare_id: self.id,
            info: *info,
            signal_path: info.path(path),
        })
    }
}

struct Prepared {
    ticket: Arc<Ticket>,
    rx: channel::Receiver<Notice>,
}

pub struct NativeAudioBackend {
    position: Option<FinalPosition>,
    sleep_end: Arc<std::sync::Mutex<Option<Instant>>>,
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
            position: None,
            sleep_end: Arc::new(std::sync::Mutex::new(None)),
            #[cfg(test)]
            mock: None,
        }
    }
}
impl AudioBackend for NativeAudioBackend {
    fn prepare(&mut self, ticket: Arc<Ticket>) {
        if let Some(c) = &self.current {
            *c.next.lock().unwrap_or_else(|e| e.into_inner()) = Some(ticket);
        }
    }

    fn start(
        &mut self,
        source: AudioSourceRef,
        start_ms: u64,
        pipeline: Pipeline,
        s: &AudioSnapshot,
    ) {
        self.opener.promote(&source);
        let controls = Arc::new(Controls::new(s));
        if let Some(end) = *self.sleep_end.lock().unwrap_or_else(|e| e.into_inner()) {
            controls.sleep_ms.store(
                end.saturating_duration_since(Instant::now()).as_millis() as u64,
                Release,
            );
        }
        self.current = Some(controls.clone());
        let (finished, position) = oneshot::channel();
        self.position = Some(position);
        let job = Job {
            preferred: s.output_device_id.clone(),
            source,
            opener: self.opener.clone(),
            controls,
            sleep_end: Arc::clone(&self.sleep_end),
            pipeline: pipeline.clone(),
            #[cfg(test)]
            mock: self.mock.clone(),
        };
        if thread::Builder::new()
            .name("audio-output".into())
            .spawn(move || {
                let _ = finished.send(job.run(start_ms));
            })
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
    fn sleep_fade(&mut self, remaining_ms: Option<u64>) {
        *self.sleep_end.lock().unwrap_or_else(|e| e.into_inner()) =
            remaining_ms.map(|ms| Instant::now() + Duration::from_millis(ms));
        if let Some(c) = &self.current {
            c.sleep_ms.store(remaining_ms.unwrap_or(NO_FADE), Release);
        }
    }
    fn fade_out(&mut self, ms: u64) {
        if let Some(c) = &self.current {
            c.fade(FadePurpose::Stop, ms);
        }
    }
    fn retire_for_switch(&mut self) -> Option<FinalPosition> {
        let position = self.position.take();
        self.retire(true);
        position
    }
    fn retire(&mut self, switching: bool) {
        self.position = None;
        if let Some(c) = self.current.take() {
            if switching && c.playing.load(Acquire) {
                c.fade(FadePurpose::Retire, 5);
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
    preferred: Option<String>,
    source: AudioSourceRef,
    opener: Arc<dyn MediaSourceOpener>,
    controls: Arc<Controls>,
    sleep_end: Arc<std::sync::Mutex<Option<Instant>>>,
    pipeline: Pipeline,
    #[cfg(test)]
    mock: Option<MockOutput>,
}
enum Notice {
    Ready(Info),
    Finished(Result<u64, AudioErrorCode>),
}

static NEXT_DEVICE: AtomicU64 = AtomicU64::new(1);
struct OutputDeviceResolver<'a> {
    preferred: Option<&'a str>,
}

impl OutputDeviceResolver<'_> {
    // At most one fallback or default-stream rebuild per pipeline, even on hotplug storms.
    fn run(
        &self,
        mut play: impl FnMut(Option<&str>) -> Result<(), AudioErrorCode>,
        reconnecting: impl FnOnce(),
    ) -> Result<(), AudioErrorCode> {
        use AudioErrorCode::*;
        match play(self.preferred) {
            Err(DeviceLost) => (),
            Err(DeviceUnavailable) if self.preferred.is_some() => (),
            result => return result,
        }
        reconnecting();
        match play(None) {
            Err(DeviceLost) => Err(DeviceUnavailable),
            result => result,
        }
    }
}

#[test]
fn device_recovery_preserves_source_error() {
    let mut errors = [AudioErrorCode::DeviceLost, AudioErrorCode::SourceExpired].into_iter();
    let result =
        OutputDeviceResolver { preferred: None }.run(|_| Err(errors.next().unwrap()), || {});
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
    fn run(mut self, mut anchor: u64) -> Result<u64, AudioErrorCode> {
        let preference = self.preferred.clone();
        let mut retry = false;
        let result = OutputDeviceResolver {
            preferred: preference.as_deref(),
        }
        .run(
            |preferred| {
                if self.pipeline.cancel.is_cancelled() {
                    return Ok(());
                }
                if retry {
                    if let Some(end) = *self.sleep_end.lock().unwrap_or_else(|e| e.into_inner()) {
                        self.controls.sleep_ms.store(
                            end.saturating_duration_since(Instant::now()).as_millis() as u64,
                            Release,
                        );
                    }
                    self.report(BackendEvent::Reconnecting);
                }
                retry = true;
                self.play(&mut anchor, preferred)
            },
            || {},
        );
        if let Err(err) = result {
            self.report(BackendEvent::Failed(
                err,
                format!("Audio pipeline failed ({err:?})"),
            ));
        }
        // Cancellation can race a decoder notice between the loop check and try_recv.
        if self.pipeline.cancel.is_cancelled()
            && matches!(
                result,
                Err(AudioErrorCode::Cancelled | AudioErrorCode::DeviceUnavailable)
            )
        {
            return Ok(anchor);
        }
        result.map(|_| anchor)
    }

    fn spawn_next(
        &self,
        ticket: Arc<Ticket>,
        rate: u32,
        path: &SignalPath,
        exchange: &mut output::Exchange,
    ) -> Option<Prepared> {
        let (prod, pcm) = HeapRb::new(64).split();
        let sink = Sink::new(prod, 0, ticket.cancel.clone());
        let (tx, notices) = channel::channel();
        let t = ticket.clone();
        let output = path.clone();
        let opener = self.opener.clone();
        let spawned = thread::Builder::new()
            .name("audio-next".into())
            .spawn(move || {
                let result = decoder::decode(&*opener, &t.source, 0, rate, sink, |meta| {
                    let _ = t.meta.set((meta, output));
                });
                if result.is_err() {
                    t.revoke();
                }
                let _ = tx.send(Notice::Finished(result));
            });
        if spawned.is_err()
            || exchange
                .incoming
                .try_push(output::Slot {
                    ticket: ticket.clone(),
                    pcm,
                })
                .is_err()
        {
            ticket.revoke();
            return None;
        }
        Some(Prepared {
            ticket,
            rx: notices,
        })
    }
    fn play(&mut self, anchor: &mut u64, preferred: Option<&str>) -> Result<(), AudioErrorCode> {
        let output_session_id = NEXT_DEVICE.fetch_add(1, Relaxed);
        let stats = Arc::new(Stats::default());
        #[cfg(test)]
        let device = if let Some(tx) = &self.mock {
            let _ = tx.send((output_session_id, stats.clone()));
            None
        } else {
            Some(Device::open(preferred)?)
        };
        #[cfg(not(test))]
        let device = Some(Device::open(preferred)?);
        let mut path = match &device {
            Some(device) => device.signal_path(),
            #[cfg(test)]
            None => SignalPath {
                output_sample_rate: Some(48000),
                output_channels: Some(2),
                actual_device_id: Some(preferred.unwrap_or("default").into()),
                actual_device_name: Some("Mock output".into()),
                ..Default::default()
            },
            #[cfg(not(test))]
            None => unreachable!(),
        };
        path.using_fallback = preferred.is_none() && self.preferred.is_some();
        let rate = path
            .output_sample_rate
            .ok_or(AudioErrorCode::DeviceUnavailable)?;
        let (prod, cons) = HeapRb::new(64).split();
        let (mut renderer, mut waveform) = Renderer::new(
            cons,
            self.pipeline.epoch,
            rate,
            self.controls.clone(),
            stats.clone(),
            self.pipeline.waveform.clone(),
        );
        let mut exchange = renderer.connect();
        let mut base = 0;
        let mut credits = 2;
        let mut prepared: Option<Prepared> = None;
        #[cfg(test)]
        let mut mock = None;
        let stream = match device {
            Some(device) => Some(device.start(renderer, output_session_id)?),
            #[cfg(test)]
            None => {
                mock = Some(renderer);
                None
            }
            #[cfg(not(test))]
            None => unreachable!(),
        };
        let mut cancel = self.pipeline.cancel.child_token();
        let sink = Sink::new(prod, self.pipeline.epoch, cancel.clone());
        let (tx, mut rx) = channel::channel();
        let opener = self.opener.clone();
        let source = self.source.clone();
        let mut start = *anchor;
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
                if c.fade_purpose() == FadePurpose::Retire {
                    let until = Instant::now() + Duration::from_millis(40);
                    while !stats.faded.load(Acquire) && Instant::now() < until {
                        thread::sleep(Duration::from_millis(2));
                    }
                }
                break Ok(());
            }

            while exchange.retired.try_pop().is_some() {
                credits += 1;
            }
            let total = stats.consumed.load(Acquire);
            if prepared.as_ref().is_some_and(|p| p.ticket.committed()) {
                if let Some(p) = prepared.take() {
                    if let Some(ev) = p.ticket.event() {
                        self.report(ev);
                    }
                    self.pipeline.generation += 1;
                    self.pipeline.epoch = 0;
                    cancel.cancel();
                    cancel = p.ticket.cancel.clone();
                    self.source = p.ticket.source.clone();
                    rx = p.rx;
                    info = p.ticket.meta.get().map(|(i, _)| *i);
                    eof = None;
                    buffering = false;
                    start = 0;
                    last = 0;
                    stats.eof_reported.store(false, Release);
                    base = p.ticket.boundary.load(Acquire);
                }
            }
            if prepared
                .as_ref()
                .is_some_and(|p| !p.ticket.pending() && !p.ticket.committed())
            {
                prepared = None;
            }
            if prepared.is_none() && credits > 0 {
                let next = c.next.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(ticket) = next.filter(|t| t.pending()) {
                    if let Some(next) = self.spawn_next(ticket, rate, &path, &mut exchange) {
                        credits -= 1;
                        prepared = Some(next);
                    }
                }
            }

            let frames = total.saturating_sub(base);
            let position = start as f64 / 1000. + frames as f64 / rate as f64;
            let fade = c.fade_ms.load(Acquire);
            if fade != NO_FADE {
                // Stop may have observed a just-committed ticket. Rebase before reporting Faded.
                if prepared.as_ref().is_some_and(|p| p.ticket.committed()) {
                    continue;
                }
                let elapsed = fade_started.get_or_insert_with(Instant::now).elapsed();
                if stats.faded.load(Acquire)
                    || frames == 0
                    || elapsed.as_millis() > fade as u128 + 100
                {
                    if c.fade_purpose() == FadePurpose::Stop {
                        self.report(BackendEvent::Faded);
                    }
                    break Ok(());
                }
            }
            if stats.lost_id.load(Acquire) == output_session_id {
                if let Some(p) = &prepared {
                    p.ticket.revoke();
                    if p.ticket.committed() {
                        continue;
                    }
                }
                break Err(AudioErrorCode::DeviceLost);
            }
            if eof.is_none() {
                match rx.try_recv() {
                    Ok(Notice::Ready(meta)) => {
                        info = Some(meta);
                        self.report(meta.event(&path));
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
                            meta.event(&path)
                        });
                    }
                }
                if frames != last
                    && (last == 0
                        || !c.playing.load(Acquire)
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
                if prepared.as_ref().is_some_and(|p| p.ticket.committed()) {
                    continue;
                }
                self.report(BackendEvent::Drained);
                break Ok(());
            }
            thread::sleep(Duration::from_millis(4));
        };

        if let Some(p) = prepared {
            p.ticket.revoke();
            // Switching output may cancel the pipeline after the CAS but
            // before the worker has rebased the media clock.
            if p.ticket.committed() {
                base = p.ticket.boundary.load(Acquire);
                start = 0;
                info = p.ticket.meta.get().map(|(i, _)| *i);
                p.ticket.cancel.cancel();
            }
        }

        cancel.cancel();
        drop(stream);
        // Freeze the clock after the final callback, including frames consumed during retirement.
        let frames = stats.consumed.load(Acquire).saturating_sub(base);
        let elapsed_ms = (frames as f64 * 1000.0 / rate as f64).round() as u64;
        *anchor = start.saturating_add(elapsed_ms);
        if let Some(duration) = info.and_then(|i| i.duration) {
            *anchor = (*anchor).min((duration * 1000.0) as u64);
        }
        let _ = worker.join();
        result
    }
}
impl Info {
    fn path(self, output: &SignalPath) -> SignalPath {
        SignalPath {
            source_format: Some(self.source_format.to_ascii_uppercase()),
            source_sample_rate: self.source_sample_rate,
            source_channels: self.source_channels,
            ..output.clone()
        }
    }
    fn event(self, output: &SignalPath) -> BackendEvent {
        BackendEvent::Ready {
            signal_path: self.path(output),
            duration_sec: self.duration,
            seekable: self.seekable,
        }
    }
}

#[test]
fn unavailable_preference_tries_default_only_once() {
    use AudioErrorCode::*;
    let mut attempts = Vec::new();
    let result = OutputDeviceResolver {
        preferred: Some("missing"),
    }
    .run(
        |device| {
            attempts.push(device.map(str::to_owned));
            Err(if device.is_some() {
                DeviceUnavailable
            } else {
                DeviceLost
            })
        },
        || {},
    );
    assert_eq!(attempts, [Some("missing".into()), None]);
    assert_eq!(result, Err(DeviceUnavailable));
}
