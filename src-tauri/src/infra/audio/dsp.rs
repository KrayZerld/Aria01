use super::EqPreset;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct GainRamp {
    gain: f32,
    target: f32,
    left: u64,
}

impl GainRamp {
    pub fn set(&mut self, target: f32, frames: u64) {
        if self.target != target {
            self.restart(target, frames);
        }
    }
    fn restart(&mut self, target: f32, frames: u64) {
        self.target = target;
        self.left = if self.gain == target { 0 } else { frames };
        if self.left == 0 {
            self.gain = target;
        }
    }
    pub fn silent(&self) -> bool {
        self.left == 0 && self.gain == 0.0
    }
    pub fn next(&mut self) -> f32 {
        if self.left > 0 {
            self.gain += (self.target - self.gain) / self.left as f32;
            self.left -= 1;
            if self.left == 0 {
                self.gain = self.target;
            }
        }
        self.gain
    }
}

// Keep the recursive sections in f64 for the 90 Hz shelf at high device rates.
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    delay: [[f64; 2]; 2],
}

impl Biquad {
    fn normalized(b: [f64; 3], [a0, a1, a2]: [f64; 3]) -> Self {
        Self {
            b: b.map(|v| v / a0),
            a: [a1 / a0, a2 / a0],
            delay: [[0.; 2]; 2],
        }
    }

    fn peak(rate: f64, freq: f64, db: f64, q: f64) -> Self {
        let (sin, cos) = angle(rate, freq).sin_cos();
        let alpha = sin / (2. * q);
        let a = 10_f64.powf(db / 40.);
        Self::normalized(
            [1. + alpha * a, -2. * cos, 1. - alpha * a],
            [1. + alpha / a, -2. * cos, 1. - alpha / a],
        )
    }

    fn shelf(rate: f64, freq: f64, db: f64, high: bool) -> Self {
        let (sin, cos) = angle(rate, freq).sin_cos();
        let a = 10_f64.powf(db / 40.);
        let beta = (2. * a).sqrt() * sin; // 2 sqrt(A) alpha at S = 1
        let p = a + 1.;
        let m = a - 1.;
        if high {
            Self::normalized(
                [
                    a * (p + m * cos + beta),
                    -2. * a * (m + p * cos),
                    a * (p + m * cos - beta),
                ],
                [p - m * cos + beta, 2. * (m - p * cos), p - m * cos - beta],
            )
        } else {
            Self::normalized(
                [
                    a * (p - m * cos + beta),
                    2. * a * (m - p * cos),
                    a * (p - m * cos - beta),
                ],
                [p + m * cos + beta, -2. * (m + p * cos), p + m * cos - beta],
            )
        }
    }

    fn process(&mut self, frame: &mut [f64; 2]) -> bool {
        let [b0, b1, b2] = self.b;
        let [a1, a2] = self.a;
        for (x, [z1, z2]) in frame.iter_mut().zip(&mut self.delay) {
            let y = b0 * *x + *z1;
            *z1 = b1 * *x - a1 * y + *z2;
            *z2 = b2 * *x - a2 * y;
            *x = y;
            if !(y.abs() <= 32. && z1.abs() <= 32. && z2.abs() <= 32.) {
                return false;
            }
        }
        true
    }
}

fn angle(rate: f64, freq: f64) -> f64 {
    std::f64::consts::TAU * (freq / rate).min(0.49)
}

struct Equalizer {
    bands: Option<[Biquad; 4]>,
    trim: f32,
    mix: GainRamp,
}

impl Equalizer {
    fn new(rate: f64, preset: EqPreset) -> Self {
        let (gains, trim) = match preset {
            EqPreset::Flat => ([0.; 4], 1.),
            EqPreset::Vocal => ([-1.5, 2.5, 2., 0.5], 0.92),
            EqPreset::Bass => ([4., 1.2, 0., 0.5], 0.84),
            EqPreset::LateNight => ([-3., 1., 0.5, -2.5], 0.96),
        };
        let bands = (preset != EqPreset::Flat).then(|| {
            [
                Biquad::shelf(rate, 90., gains[0], false),
                Biquad::peak(rate, 1500., gains[1], 1.1),
                Biquad::peak(rate, 3500., gains[2], 1.2),
                Biquad::shelf(rate, 8000., gains[3], true),
            ]
        });
        Self {
            bands,
            trim,
            mix: GainRamp::default(),
        }
    }

    fn reset(&mut self) {
        if let Some(bands) = &mut self.bands {
            for band in bands {
                band.delay = [[0.; 2]; 2];
            }
        }
    }
}

struct Compressor {
    attack: f32,
    release: f32,
    envelope: f32,
    wet: GainRamp,
}

impl Compressor {
    fn gain(&mut self, peak: f32) -> f32 {
        if self.wet.silent() {
            return 1.;
        }
        let wet = self.wet.next();
        if self.wet.silent() {
            self.envelope = 0.;
            return 1.;
        }
        let speed = if peak > self.envelope {
            self.attack
        } else {
            self.release
        };
        self.envelope += speed * (peak - self.envelope);
        const THRESHOLD: f32 = -18.;
        const KNEE: f32 = 14.;
        const SLOPE: f32 = 1. / 3.2 - 1.;
        let over = 20. * self.envelope.max(1e-12).log10() - THRESHOLD;
        let reduction = if over <= -KNEE / 2. {
            0.
        } else if over >= KNEE / 2. {
            SLOPE * over
        } else {
            SLOPE * (over + KNEE / 2.).powi(2) / (2. * KNEE)
        };
        1. + wet * (1.26 * 10_f32.powf(reduction / 20.) - 1.)
    }
}

pub(super) struct DspChain {
    eq: [Equalizer; 4],
    preset: EqPreset,
    compressor: Compressor,
    transition: u64,
}

impl DspChain {
    pub fn new(rate: u32, preset: EqPreset, normalize: bool) -> Self {
        let mut chain = Self {
            eq: EqPreset::ALL.map(|p| Equalizer::new(rate as f64, p)),
            preset,
            compressor: Compressor {
                attack: 1. - (-1. / (0.012 * rate as f32)).exp(),
                release: 1. - (-1. / (0.220 * rate as f32)).exp(),
                envelope: 0.,
                wet: GainRamp::default(),
            },
            transition: (rate as u64 * 18 / 1000).max(1),
        };
        chain.eq[preset as usize].mix.set(1., 0);
        chain.compressor.wet.set(u8::from(normalize) as f32, 0);
        chain
    }

    pub fn set(&mut self, preset: EqPreset, normalize: bool) {
        if preset != self.preset {
            // Restart all weights from the current blend, even on rapid retargets.
            for (eq, p) in self.eq.iter_mut().zip(EqPreset::ALL) {
                let target = u8::from(p == preset) as f32;
                eq.mix.restart(target, self.transition);
            }
            self.preset = preset;
        }
        self.compressor
            .wet
            .set(u8::from(normalize) as f32, self.transition);
    }

    fn recover(&mut self) -> [f32; 2] {
        for eq in &mut self.eq {
            eq.reset();
        }
        self.compressor.envelope = 0.;
        [0.; 2]
    }

    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        if !input.iter().all(|x| x.abs() <= 16.) {
            return self.recover();
        }
        let mut mixed = [0_f32; 2];
        for eq in &mut self.eq {
            if eq.mix.silent() {
                continue;
            }
            let weight = eq.mix.next() * eq.trim;
            if eq.mix.silent() {
                eq.reset();
                continue;
            }
            let mut frame = input.map(f64::from);
            if let Some(bands) = &mut eq.bands {
                for band in bands {
                    if !band.process(&mut frame) {
                        return self.recover();
                    }
                }
            }
            mixed[0] += frame[0] as f32 * weight;
            mixed[1] += frame[1] as f32 * weight;
        }
        let gain = self.compressor.gain(mixed[0].abs().max(mixed[1].abs()));
        let output = mixed.map(|x| x * gain);
        if output.iter().all(|x| x.is_finite()) {
            output
        } else {
            self.recover()
        }
    }
}

pub(super) fn stereo(input: &[f32]) -> [f32; 2] {
    match input {
        [] => [0.; 2],
        [mono] => [*mono; 2],
        [l, r] => [*l, *r],
        // Preserve the front pair, share remaining channels at half weight.
        [l, r, rest @ ..] => {
            let shared = rest.iter().sum::<f32>() * 0.5;
            let norm = 1. + rest.len() as f32 * 0.5;
            [(*l + shared) / norm, (*r + shared) / norm]
        }
    }
}

pub(super) trait Sample: cpal::SizedSample {
    fn pcm(x: f32) -> Self;
}
impl Sample for f32 {
    fn pcm(x: f32) -> Self {
        if x.is_finite() {
            x.clamp(-1., 1.)
        } else {
            0.
        }
    }
}
impl Sample for i16 {
    fn pcm(x: f32) -> Self {
        (f32::pcm(x) * 32768.).round() as i16
    }
}
impl Sample for u16 {
    fn pcm(x: f32) -> Self {
        (i16::pcm(x) as i32 + 32768) as u16
    }
}

pub(super) fn write<T: Sample>(out: &mut [T], [l, r]: [f32; 2], gain: f32) {
    if out.len() == 1 {
        out[0] = T::pcm((l + r) * 0.5 * gain);
    } else {
        out[0] = T::pcm(l * gain);
        out[1] = T::pcm(r * gain);
        out[2..].fill(T::pcm(0.));
    }
}
