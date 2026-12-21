use super::{dsp::Sample, AudioWaveformEvent};
use ringbuf::{
    traits::{Consumer, Producer, Split},
    HeapCons, HeapProd, HeapRb,
};
use std::sync::{
    atomic::{AtomicU64, Ordering::Relaxed},
    Arc,
};

const POINTS: usize = 128;
const CAPACITY: usize = 4;

// Only the controller writes this counter. Odd sessions capture, even ones
// are idle. No payload is synchronized through it (the SPSC queue owns that).
#[derive(Clone, Default)]
pub(super) struct Gate(Arc<AtomicU64>);

impl Gate {
    pub fn session(&self) -> u64 {
        let current = self.0.load(Relaxed);
        if current & 1 == 0 {
            0
        } else {
            current
        }
    }

    pub fn set(&self, enabled: bool) {
        let current = self.0.load(Relaxed);
        if (current & 1 != 0) != enabled {
            self.0.store(current.wrapping_add(1), Relaxed);
        }
    }
}

#[derive(Clone, Copy)]
struct Frame {
    session: u64,
    samples: [f32; POINTS],
    peak: f32,
    energy: f32,
}

pub(super) struct Probe {
    tx: HeapProd<Frame>,
    frame: Frame,
    window: u32,
    count: u32,
    phase: u32,
    index: usize,
}

pub(super) struct Reader {
    rx: HeapCons<Frame>,
    window: u32,
}

pub(super) fn channel(rate: u32) -> (Probe, Reader) {
    let (tx, rx) = HeapRb::new(CAPACITY).split();
    let window = (rate / 50).max(POINTS as u32);
    (
        Probe {
            tx,
            frame: Frame {
                session: 0,
                samples: [0.; POINTS],
                peak: 0.,
                energy: 0.,
            },
            window,
            count: 0,
            phase: 0,
            index: 0,
        },
        Reader { rx, window },
    )
}

impl Probe {
    fn reset(&mut self, session: u64) {
        self.frame.session = session;
        self.frame.peak = 0.;
        self.frame.energy = 0.;
        self.count = 0;
        self.phase = 0;
        self.index = 0;
    }

    pub fn push(&mut self, session: u64, [l, r]: [f32; 2]) {
        if self.frame.session != session {
            self.reset(session);
        }
        let x = f32::pcm((l + r) * 0.5);
        self.frame.peak = self.frame.peak.max(x.abs());
        self.frame.energy += x * x;
        // Fractional stride gives exactly 128 points even at 44.1 kHz.
        self.phase += POINTS as u32;
        if self.phase >= self.window {
            self.phase -= self.window;
            self.frame.samples[self.index] = x;
            self.index += 1;
        }
        self.count += 1;
        if self.count == self.window {
            // Drop on saturation. Never wait for the monitor.
            let _ = self.tx.try_push(self.frame);
            self.reset(session);
        }
    }
}

impl Reader {
    pub fn latest(&mut self, session: u64) -> Option<AudioWaveformEvent> {
        let mut latest = None;
        for _ in 0..CAPACITY {
            let Some(frame) = self.rx.try_pop() else {
                break;
            };
            if frame.session == session {
                latest = Some(frame);
            }
        }
        latest.map(|frame| AudioWaveformEvent {
            active: true,
            peak: frame.peak,
            rms: (frame.energy / self.window as f32).sqrt(),
            samples: frame.samples.to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waveform_restart_discards_queued_and_partial_windows() {
        let gate = Gate::default();
        let (mut probe, mut reader) = channel(48000);
        gate.set(true);
        for _ in 0..1440 {
            probe.push(gate.session(), [1.; 2]);
        }
        gate.set(false);
        gate.set(true);
        let session = gate.session();
        for _ in 0..959 {
            probe.push(session, [0.5, -0.5]);
        }
        assert!(reader.latest(session).is_none());
        probe.push(session, [0.5, -0.5]);
        let frame = reader.latest(session).unwrap();
        assert_eq!(frame.samples, [0.; POINTS]);
        assert_eq!((frame.peak, frame.rms), (0., 0.));
    }
}
