use super::{
    dsp::{self, DspChain, GainRamp, Sample},
    waveform, AudioErrorCode, AudioSnapshot, EqPreset, OutputDeviceInfo, SignalPath,
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::{
    traits::{Consumer, Observer, Producer, Split},
    HeapCons, HeapProd, HeapRb,
};
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering::*},
    Arc,
};

pub(super) const BLOCK: usize = 256;
pub(super) struct PcmBlock {
    pub epoch: u64,
    pub frames: [[f32; 2]; BLOCK],
    pub len: usize,
    pub last: bool,
}
impl PcmBlock {
    pub fn new(epoch: u64) -> Self {
        Self {
            epoch,
            frames: [[0.; 2]; BLOCK],
            len: 0,
            last: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FadePurpose {
    Stop,
    Retire,
}

use super::backend::Ticket;

// Only move ownership in the callback. The worker reclaims both cancelled
// consumers and the exhausted A ring after a successful swap.
pub(super) struct Slot {
    pub ticket: Arc<Ticket>,
    pub pcm: HeapCons<PcmBlock>,
}
pub(super) struct Exchange {
    pub incoming: HeapProd<Slot>,
    pub retired: HeapCons<Slot>,
}
struct Slots {
    incoming: HeapCons<Slot>,
    retired: HeapProd<Slot>,
}
impl Slots {
    fn switch(&mut self, active: &mut HeapCons<PcmBlock>, allowed: bool, boundary: u64) -> bool {
        // One retirement credit per publication, reserved by the worker.
        while !self.retired.is_full() {
            let Some(slot) = self.incoming.first() else {
                break;
            };
            if slot.ticket.pending() && !allowed {
                break;
            }
            let Some(mut slot) = self.incoming.try_pop() else {
                break;
            };
            slot.ticket.boundary.store(boundary, Relaxed);
            let won = allowed && !slot.pcm.is_empty() && slot.ticket.commit();
            if won {
                std::mem::swap(active, &mut slot.pcm);
            }
            let result = self.retired.try_push(slot);
            debug_assert!(result.is_ok());
            if won {
                return true;
            }
        }
        false
    }
}
pub(super) struct Controls {
    pub next: std::sync::Mutex<Option<Arc<Ticket>>>,
    pub playing: AtomicBool,
    pub volume: AtomicU32,
    eq: AtomicU8,
    normalize: AtomicBool,
    pub fade_ms: AtomicU64,
    pub sleep_ms: AtomicU64,
    pub retired: AtomicBool,
    retiring: AtomicBool,
}
pub(super) const NO_FADE: u64 = u64::MAX;
impl Controls {
    pub fn new(settings: &AudioSnapshot) -> Self {
        Self {
            next: Default::default(),
            playing: AtomicBool::new(settings.desired_playing),
            volume: AtomicU32::new(volume(settings)),
            eq: AtomicU8::new(settings.eq_preset as u8),
            normalize: AtomicBool::new(settings.loudness_normalization),
            fade_ms: AtomicU64::new(NO_FADE),
            sleep_ms: AtomicU64::new(NO_FADE),
            retired: AtomicBool::new(false),
            retiring: AtomicBool::new(false),
        }
    }
    pub fn fade(&self, purpose: FadePurpose, ms: u64) {
        self.retiring.store(purpose == FadePurpose::Retire, Release);
        self.fade_ms.store(ms.min(NO_FADE - 1), Release);
    }
    pub fn fade_purpose(&self) -> FadePurpose {
        if self.retiring.load(Acquire) {
            FadePurpose::Retire
        } else {
            FadePurpose::Stop
        }
    }
    fn preset(&self) -> EqPreset {
        EqPreset::ALL[self.eq.load(Relaxed) as usize]
    }
    pub fn update(&self, s: &AudioSnapshot) {
        self.volume.store(volume(s), Relaxed);
        self.eq.store(s.eq_preset as u8, Relaxed);
        self.normalize.store(s.loudness_normalization, Relaxed);
        if self.fade_ms.load(Acquire) == NO_FADE {
            self.playing.store(s.desired_playing, Release);
        }
    }
}
fn volume(s: &AudioSnapshot) -> u32 {
    if s.muted {
        0
    } else {
        s.volume.to_bits()
    }
}

// Each new device owns fresh counters. A late error can only touch its own instance.
#[derive(Default)]
pub(super) struct Stats {
    #[cfg(test)]
    pub next_ready: AtomicBool,
    pub eof_reported: AtomicBool,
    pub consumed: AtomicU64,
    pub faded: AtomicBool,
    pub lost_id: AtomicU64,
    pub starving: AtomicBool,
}

pub(super) struct Renderer {
    slots: Option<Slots>,
    gate: waveform::Gate,
    probe: waveform::Probe,
    queue: HeapCons<PcmBlock>,
    block: PcmBlock,
    offset: usize,
    epoch: u64,
    rate: u32,
    ramp: GainRamp,
    sleep_gain: GainRamp,
    dsp: DspChain,
    last: [f32; 2],
    controls: Arc<Controls>,
    stats: Arc<Stats>,
}
impl Renderer {
    pub fn connect(&mut self) -> Exchange {
        let (tx, incoming) = HeapRb::new(2).split();
        let (retired, rx) = HeapRb::new(2).split();
        self.slots = Some(Slots { incoming, retired });
        Exchange {
            incoming: tx,
            retired: rx,
        }
    }

    pub fn new(
        queue: HeapCons<PcmBlock>,
        epoch: u64,
        rate: u32,
        controls: Arc<Controls>,
        stats: Arc<Stats>,
        gate: waveform::Gate,
    ) -> (Self, waveform::Reader) {
        let (probe, reader) = waveform::channel(rate);
        (
            Self {
                slots: None,
                gate,
                probe,
                queue,
                epoch,
                rate,
                dsp: DspChain::new(rate, controls.preset(), controls.normalize.load(Relaxed)),
                controls,
                stats,
                block: PcmBlock::new(epoch),
                offset: 0,
                ramp: GainRamp::default(),
                sleep_gain: {
                    let mut gain = GainRamp::default();
                    gain.set(1., 0);
                    gain
                },
                last: [0.; 2],
            },
            reader,
        )
    }

    pub fn render<T: Sample>(&mut self, data: &mut [T], channels: usize) {
        data.fill(T::pcm(0.));
        let c = &self.controls;
        if c.retired.load(Acquire) || self.stats.faded.load(Acquire) {
            return;
        }
        let fade = c.fade_ms.load(Acquire);
        let stopping = fade != NO_FADE;
        // Pause publishes playing=false before clearing the sleep envelope.
        let sleep = c.sleep_ms.load(Acquire);
        let playing = c.playing.load(Acquire);
        let session = self.gate.session();
        let volume = f32::from_bits(c.volume.load(Relaxed));
        self.dsp.set(c.preset(), c.normalize.load(Relaxed));
        let ms = if stopping { fade } else { 5 };
        self.ramp.set(
            if playing && !stopping { 1. } else { 0. },
            ms.saturating_mul(self.rate as u64) / 1000,
        );
        // Sleep never sets stats.faded (terminal stop/retirement only).
        // A replacement device inherits the remaining part of the envelope.
        if sleep != NO_FADE {
            if self.stats.consumed.load(Relaxed) == 0 {
                self.sleep_gain.set(sleep as f32 / super::FADE_MS as f32, 0);
            }
            self.sleep_gain.set(0., sleep * self.rate as u64 / 1000);
        } else if playing {
            self.sleep_gain.set(1., self.rate as u64 / 200);
        }

        if let Some(slots) = &mut self.slots {
            slots.switch(&mut self.queue, false, 0);
            #[cfg(test)]
            self.stats.next_ready.store(
                slots
                    .incoming
                    .first()
                    .is_some_and(|slot| !slot.pcm.is_empty()),
                Release,
            );
        }
        let mut consumed = 0;
        let mut stale_budget = 4;
        let mut starving = false;
        'frames: for out in data.chunks_exact_mut(channels) {
            if self.ramp.silent() || self.sleep_gain.silent() {
                break;
            }
            // Pause decays the held sample without advancing the media clock.
            if playing {
                while self.offset == self.block.len {
                    if stale_budget == 0 {
                        break 'frames;
                    }
                    let Some(next) = self.queue.try_pop() else {
                        starving = true;
                        break 'frames;
                    };
                    if next.epoch != self.epoch || next.len == 0 {
                        stale_budget -= 1;
                        continue;
                    }
                    self.block = next;
                    self.offset = 0;
                }
                // A connected session trusts the decoder's last-block marker.
                // Its worker still orders Eof before Drained, even for short clips.
                // Standalone consumers require an explicit EOF acknowledgement.
                if self.slots.is_none()
                    && self.block.last
                    && self.offset == 0
                    && !self.stats.eof_reported.load(Acquire)
                {
                    break;
                }
                self.last = self.dsp.process(self.block.frames[self.offset]);
                if session != 0 && !stopping {
                    self.probe.push(session, self.last);
                }
                self.offset += 1;
                consumed += 1;
                if self.block.last
                    && self.offset == self.block.len
                    && !stopping
                    && sleep == NO_FADE
                    && self.slots.as_mut().is_some_and(|slots| {
                        slots.switch(
                            &mut self.queue,
                            true,
                            self.stats.consumed.load(Relaxed) + consumed,
                        )
                    })
                {
                    self.epoch = 0;
                }
            }
            dsp::write(
                out,
                self.last,
                self.ramp.next() * self.sleep_gain.next() * volume,
            );
        }
        self.stats.consumed.fetch_add(consumed, Release);
        self.stats.starving.store(starving, Release);
        if stopping && (self.ramp.silent() || self.sleep_gain.silent() || starving) {
            self.stats.faded.store(true, Release);
        }
    }
}

pub(crate) fn list_output_devices() -> Result<Vec<OutputDeviceInfo>, cpal::Error> {
    let host = cpal::default_host();
    let default = host.default_output_device().and_then(|d| d.id().ok());
    let mut devices: Vec<_> = host
        .output_devices()?
        .filter_map(|dev| {
            let id = dev.id().ok()?;
            Some(OutputDeviceInfo {
                is_default: default.as_ref() == Some(&id),
                id: id.to_string(),
                name: dev.description().ok()?.name().to_owned(),
                sample_rate: Some(dev.default_output_config().ok()?.sample_rate()),
            })
        })
        .collect();
    devices.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then(a.name.cmp(&b.name))
            .then(a.id.cmp(&b.id))
    });
    Ok(devices)
}

pub(super) struct Device(cpal::Device, cpal::SupportedStreamConfig);
impl Device {
    pub fn open(preferred: Option<&str>) -> Result<Self, AudioErrorCode> {
        let err = AudioErrorCode::DeviceUnavailable;
        let host = cpal::default_host();
        let dev = match preferred {
            Some(id) => host.device_by_id(&id.parse::<cpal::DeviceId>().map_err(|_| err)?),
            // WASAPI attaches the default endpoint listener only on this path.
            None => host.default_output_device(),
        }
        .ok_or(err)?;
        let config = dev.default_output_config().map_err(|_| err)?;
        if config.channels() == 0 || config.sample_rate() == 0 {
            return Err(err);
        }
        Ok(Self(dev, config))
    }
    pub fn signal_path(&self) -> SignalPath {
        SignalPath {
            output_sample_rate: Some(self.1.sample_rate()),
            output_channels: Some(self.1.channels()),
            actual_device_id: self.0.id().ok().map(|id| id.to_string()),
            actual_device_name: self.0.description().ok().map(|d| d.name().to_owned()),
            ..Default::default()
        }
    }
    pub fn start(
        self,
        renderer: Renderer,
        output_session_id: u64,
    ) -> Result<cpal::Stream, AudioErrorCode> {
        match self.1.sample_format() {
            cpal::SampleFormat::F32 => self.build::<f32>(renderer, output_session_id),
            cpal::SampleFormat::I16 => self.build::<i16>(renderer, output_session_id),
            cpal::SampleFormat::U16 => self.build::<u16>(renderer, output_session_id),
            _ => Err(AudioErrorCode::DeviceUnavailable),
        }
    }
    fn build<T: Sample>(
        self,
        mut renderer: Renderer,
        output_session_id: u64,
    ) -> Result<cpal::Stream, AudioErrorCode> {
        let stats = renderer.stats.clone();
        let channels = self.1.channels() as usize;
        let stream = self
            .0
            .build_output_stream(
                self.1.config(),
                move |data: &mut [T], _| renderer.render(data, channels),
                move |err| {
                    // DeviceChanged requires rebuilding the default stream too.
                    if err.kind() != cpal::ErrorKind::Xrun {
                        stats.lost_id.store(output_session_id, Release);
                    }
                },
                None,
            )
            .map_err(|_| AudioErrorCode::DeviceUnavailable)?;
        stream
            .play()
            .map_err(|_| AudioErrorCode::DeviceUnavailable)?;
        Ok(stream)
    }
}
