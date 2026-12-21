use super::{DspChain, EqPreset::*};
use std::f32::consts::TAU;

#[test]
fn stereo_eq_response_includes_trim() {
    for rate in [44100, 48000, 96000] {
        let response = |preset, hz: f32| {
            let mut dsp = DspChain::new(rate, preset, false);
            let mut energy = 0.;
            let mut reference = 0.;
            for i in 0..rate / 5 {
                let x = (TAU * hz * i as f32 / rate as f32).sin() * 0.25;
                let [y, right] = dsp.process([x, 0.]);
                assert_eq!(right, 0.);
                if preset == Flat {
                    assert_eq!(y, x);
                }
                if i >= rate / 10 {
                    energy += y * y;
                    reference += x * x;
                }
            }
            (energy / reference).sqrt()
        };
        assert_eq!(response(Flat, 1000.), 1.);
        assert!(response(Bass, 80.) > 1.09);
        assert!(response(Vocal, 1500.) > 1.2);
        assert!(response(Vocal, 3500.) > 1.15);
        assert!(response(LateNight, 60.) < 0.8);
        assert!(response(LateNight, 14000.) < 0.8);
    }
}

#[test]
fn compressor_tracks_the_louder_channel_and_soft_knee() {
    for (level_db, reduction_db) in [(-40_f32, 0.), (-18., -1.203125), (-2., -11.)] {
        let x = 10_f32.powf(level_db / 20.);
        let expected = 1.26 * 10_f32.powf(reduction_db / 20.);
        for frame in [[x, -x / 8.], [-x / 8., x]] {
            let mut dsp = DspChain::new(48000, Flat, true);
            let mut y = [0.; 2];
            for _ in 0..12000 {
                y = dsp.process(frame);
            }
            for channel in 0..2 {
                assert!((y[channel] / frame[channel] - expected).abs() < 0.001);
            }
        }
    }
}

#[test]
fn retargeting_during_crossfades_stays_continuous() {
    for period in [137, 1200] {
        let mut dsp = DspChain::new(48000, Flat, false);
        let mut last = [0_f32; 2];
        for i in 0..period * 32 {
            let step = i / period;
            dsp.set([Flat, Bass, Vocal, LateNight][step % 4], step % 2 == 1);
            let x = (TAU * 80. * i as f32 / 48000.).sin() * 0.5;
            let frame = dsp.process([x, -0.4 * x]);
            for (sample, prev) in frame.into_iter().zip(last) {
                assert!(sample.is_finite() && (sample - prev).abs() < 0.012);
            }
            last = frame;
        }
        dsp.set(Flat, false);
        for _ in 0..864 {
            dsp.process([0.2; 2]);
        }
        assert_eq!(dsp.process([0.2; 2]), [0.2; 2]);
        assert!(dsp.compressor.wet.silent());
    }
}

#[test]
fn invalid_input_and_corrupt_delays_reset_the_chain() {
    let mut dsp = DspChain::new(8000, Vocal, true);
    let frame = [0.5, -0.2];
    let first = dsp.process(frame);
    assert!(first[0] > 0.);
    for bad in [f32::NAN, f32::INFINITY, f32::MAX] {
        assert_eq!(dsp.process([0., bad]), [0.; 2]);
        assert_eq!(dsp.process(frame), first);
        dsp.eq[Vocal as usize].bands.as_mut().unwrap()[2].delay[1][0] = bad as f64;
        assert_eq!(dsp.process(frame), [0.; 2]);
        assert_eq!(dsp.process(frame), first);
    }
}
