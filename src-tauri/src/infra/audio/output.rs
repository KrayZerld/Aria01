use super::{
    dsp::{self, DspChain, GainRamp, Sample},
    waveform, AudioErrorCode, AudioSnapshot, EqPreset,
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::{traits::Consumer, HeapCons};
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

pub(super) struct Controls {
    pub playing: AtomicBool,
    pub volume: AtomicU32,
    eq: AtomicU8,
    normalize: AtomicBool,
    pub fade_ms: AtomicU64,
    pub retired: AtomicBool,
    pub switch_fade: AtomicBool,
}
pub(super) const NO_FADE: u64 = u64::MAX;
impl Controls {
    pub fn new(settings: &AudioSnapshot) -> Self {
        Self {
            playing: AtomicBool::new(settings.desired_playing),
            volume: AtomicU32::new(volume(settings)),
            eq: AtomicU8::new(settings.eq_preset as u8),
            normalize: AtomicBool::new(settings.loudness_normalization),
            fade_ms: AtomicU64::new(NO_FADE),
            retired: AtomicBool::new(false),
            switch_fade: AtomicBool::new(false),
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
    pub eof_reported: AtomicBool,
    pub consumed: AtomicU64,
    pub faded: AtomicBool,
    pub lost_id: AtomicU64,
    pub starving: AtomicBool,
}

pub(super) struct Renderer {
    gate: waveform::Gate,
    probe: waveform::Probe,
    queue: HeapCons<PcmBlock>,
    block: PcmBlock,
    offset: usize,
    epoch: u64,
    rate: u32,
    ramp: GainRamp,
    dsp: DspChain,
    last: [f32; 2],
    controls: Arc<Controls>,
    stats: Arc<Stats>,
}
impl Renderer {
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
        let playing = c.playing.load(Acquire);
        let session = self.gate.session();
        let volume = f32::from_bits(c.volume.load(Relaxed));
        self.dsp.set(c.preset(), c.normalize.load(Relaxed));
        let ms = if stopping { fade } else { 5 };
        self.ramp.set(
            if playing && !stopping { 1. } else { 0. },
            ms.saturating_mul(self.rate as u64) / 1000,
        );
        let mut consumed = 0;
        let mut stale_budget = 4;
        let mut starving = false;
        'frames: for out in data.chunks_exact_mut(channels) {
            if self.ramp.silent() {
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
                // Even a one-block clip must not drain before EOF is enqueued.
                if self.block.last && self.offset == 0 && !self.stats.eof_reported.load(Acquire) {
                    break;
                }
                self.last = self.dsp.process(self.block.frames[self.offset]);
                if session != 0 && !stopping {
                    self.probe.push(session, self.last);
                }
                self.offset += 1;
                consumed += 1;
            }
            dsp::write(out, self.last, self.ramp.next() * volume);
        }
        self.stats.consumed.fetch_add(consumed, Release);
        self.stats.starving.store(starving, Release);
        if stopping && (self.ramp.silent() || starving) {
            self.stats.faded.store(true, Release);
        }
    }
}

pub(super) struct Device(cpal::Device, cpal::SupportedStreamConfig);
impl Device {
    pub fn open() -> Result<Self, AudioErrorCode> {
        let err = AudioErrorCode::DeviceUnavailable;
        let dev = cpal::default_host().default_output_device().ok_or(err)?;
        let config = dev.default_output_config().map_err(|_| err)?;
        if config.channels() == 0 || config.sample_rate() == 0 {
            return Err(err);
        }
        Ok(Self(dev, config))
    }
    pub fn rate(&self) -> u32 {
        self.1.sample_rate()
    }
    pub fn start(self, renderer: Renderer, id: u64) -> Result<cpal::Stream, AudioErrorCode> {
        match self.1.sample_format() {
            cpal::SampleFormat::F32 => self.build::<f32>(renderer, id),
            cpal::SampleFormat::I16 => self.build::<i16>(renderer, id),
            cpal::SampleFormat::U16 => self.build::<u16>(renderer, id),
            _ => Err(AudioErrorCode::DeviceUnavailable),
        }
    }
    fn build<T: Sample>(
        self,
        mut renderer: Renderer,
        id: u64,
    ) -> Result<cpal::Stream, AudioErrorCode> {
        let stats = renderer.stats.clone();
        let channels = self.1.channels() as usize;
        let stream = self
            .0
            .build_output_stream(
                self.1.config(),
                move |data: &mut [T], _| renderer.render(data, channels),
                move |err| {
                    if !matches!(
                        err.kind(),
                        cpal::ErrorKind::Xrun | cpal::ErrorKind::DeviceChanged
                    ) {
                        stats.lost_id.store(id, Release);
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
