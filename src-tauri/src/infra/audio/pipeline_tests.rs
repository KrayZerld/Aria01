use super::{
    decoder::Sink,
    dsp::Sample,
    output::*,
    types::{AudioCommand::*, AudioPlaybackState::*},
    *,
};
use ringbuf::{
    traits::{Consumer, Observer, Producer, Split},
    HeapRb,
};
use std::{
    sync::{atomic::Ordering::*, Arc},
    thread,
    time::{Duration, Instant},
};

pub(super) fn source() -> AudioSourceRef {
    AudioSourceRef {
        track_id: 1,
        quality_key: "wav".into(),
        is_trial: false,
        trial_start_ms: None,
        trial_end_ms: None,
    }
}
fn sine(frame: usize, rate: u32) -> f32 {
    (frame as f64 * std::f64::consts::TAU * 437. / rate as f64).sin() as f32 * 0.75
}
pub(super) fn wav(rate: u32, n: usize, ch: u16) -> Arc<[u8]> {
    let len = n as u32 * ch as u32 * 2;
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((36 + len).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(ch.to_le_bytes());
    bytes.extend(rate.to_le_bytes());
    bytes.extend((rate * ch as u32 * 2).to_le_bytes());
    bytes.extend((ch * 2).to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(len.to_le_bytes());
    for i in 0..n {
        let v = i16::pcm(sine(i, rate));
        bytes.extend(v.to_le_bytes());
        if ch == 2 {
            bytes.extend((-v).to_le_bytes());
        }
    }
    bytes.into()
}
fn decoded(rate: u32, n: usize, ch: u16, to: u32, start: u64) -> Vec<[f32; 2]> {
    let (p, mut q) = HeapRb::new(128).split();
    let count = decoder::decode(
        &wav(rate, n, ch),
        &source(),
        start,
        to,
        Sink::new(p, 7, CancellationToken::new()),
        |meta| assert!(meta.seekable),
    )
    .unwrap();
    let mut out = Vec::new();
    while let Some(b) = q.try_pop() {
        assert_eq!(b.epoch, 7);
        out.extend_from_slice(&b.frames[..b.len]);
    }
    assert_eq!(out.len() as u64, count);
    out
}

#[test]
fn rates_channels_and_filter_tail() {
    for from in [44100, 48000, 96000] {
        for to in [44100, 48000] {
            for ch in [1, 2] {
                for n in [97, from as usize / 5 + 37] {
                    let out = decoded(from, n, ch, to, 0);
                    assert_eq!(
                        out.len(),
                        (n as f64 * to as f64 / from as f64).round() as usize
                    );
                    for (i, [l, r]) in out.iter().copied().enumerate() {
                        assert!(l.is_finite() && r.is_finite());
                        assert!((if ch == 1 { l - r } else { l + r }).abs() < 0.0001);
                        if i >= 8 && i + 8 < out.len() {
                            assert!(
                                (l - sine(i, to)).abs() < 0.04,
                                "{from}->{to} frame {i} got {l}"
                            );
                        }
                    }
                    assert!(out.iter().rev().take(16).any(|f| f[0].abs() > 0.1));
                }
            }
        }
    }
}
#[test]
fn seek_to_non_packet_boundary() {
    for to in [48000, 44100] {
        let out = decoded(48000, 24000, 1, to, 137);
        assert_eq!(out.len(), (0.363 * to as f64).round() as usize);
        for (i, pair) in out.iter().enumerate().take(128).skip(10) {
            let expected =
                ((0.137 + i as f64 / to as f64) * 437. * std::f64::consts::TAU).sin() as f32 * 0.75;
            assert!(
                (pair[0] - expected).abs() < 0.02,
                "{to} frame {i}: {} expected {expected}",
                pair[0]
            );
        }
    }
}

#[test]
fn sample_limits_and_mapping() {
    assert_eq!(
        [f32::pcm(2.), f32::pcm(-3.), f32::pcm(f32::NAN)],
        [1., -1., 0.]
    );
    assert_eq!([i16::pcm(-2.), i16::pcm(1.)], [-32768, 32767]);
    assert_eq!(
        [u16::pcm(-1.), u16::pcm(0.), u16::pcm(2.)],
        [0, 32768, 65535]
    );
    assert_eq!(dsp::stereo(&[0.6]), [0.6; 2]);
    assert_eq!(dsp::stereo(&[1., -1., 1., -1.]), [0.5, -0.5]);
    let mut mono = [0f32];
    dsp::write(&mut mono, [1., 0.], 0.5);
    assert_eq!(mono, [0.25]);
    let mut multi = [0u16; 4];
    dsp::write(&mut multi, [1., -1.], 1.);
    assert_eq!(multi, [65535, 0, 32768, 32768]);
}

fn render_rig(stale: usize) -> (Renderer, Arc<Controls>, Arc<Stats>, waveform::Reader) {
    let (mut p, q) = HeapRb::new(stale + 4).split();
    for i in 0..stale + 4 {
        let mut b = PcmBlock::new(if i < stale { 0 } else { 1 });
        b.frames.fill(if i < stale { [-1.; 2] } else { [1.; 2] });
        b.len = BLOCK;
        assert!(p.try_push(b).is_ok());
    }
    let c = Arc::new(Controls::new(&AudioSnapshot {
        desired_playing: true,
        volume: 1.,
        ..Default::default()
    }));
    let s = Arc::new(Stats::default());
    let (renderer, reader) = Renderer::new(q, 1, 48000, c.clone(), s.clone(), Default::default());
    (renderer, c, s, reader)
}

#[test]
fn waveform_disabled_consumes_pcm_without_publishing() {
    let (mut renderer, _, stats, mut reader) = render_rig(0);
    renderer.render(&mut [0f32; 1024], 1);
    assert_eq!(stats.consumed.load(Acquire), 1024);
    assert!(reader.latest(0).is_none());
}

#[test]
fn dsp_controls_reach_live_and_rebuilt_renderers() {
    let (mut renderer, controls, _, _) = render_rig(0);
    controls.update(&AudioSnapshot {
        desired_playing: true,
        volume: 0.5,
        eq_preset: EqPreset::Bass,
        loudness_normalization: true,
        ..Default::default()
    });
    let mut out = [0_f32; BLOCK * 4];
    renderer.render(&mut out, 1);
    assert!(out[out.len() - 1] < 0.35);

    for rate in [8000, 44100, 96000] {
        let (mut producer, queue) = HeapRb::new(4).split();
        for i in 0..4 {
            let mut block = PcmBlock::new(2);
            block.len = BLOCK;
            for (j, frame) in block.frames.iter_mut().enumerate() {
                *frame = [sine(i * BLOCK + j, rate) * 0.04; 2];
            }
            assert!(producer.try_push(block).is_ok());
        }
        let (mut rebuilt, _) = Renderer::new(
            queue,
            2,
            rate,
            controls.clone(),
            Arc::default(),
            Default::default(),
        );
        rebuilt.render(&mut out, 1);
        let mut expected = dsp::DspChain::new(rate, EqPreset::Bass, true);
        for (i, sample) in out.iter().enumerate() {
            let y = expected.process([sine(i, rate) * 0.04; 2])[0];
            if i >= rate as usize / 200 {
                assert!((sample - y * 0.5).abs() < 1e-6);
            }
        }
    }
}

#[test]
fn bounded_stale_pause_mute_and_underrun() {
    let (mut r, c, s, _) = render_rig(5);
    let mut out = [1f32; 300];
    r.render(&mut out, 1);
    assert_eq!(out, [0.; 300]);
    r.render(&mut out, 1);
    assert!(out.iter().all(|x| *x > 0.));
    c.playing.store(false, Release);
    r.render(&mut out, 1);
    assert_eq!(s.consumed.load(Acquire), 300);
    assert_eq!(out[299], 0.);
    c.playing.store(true, Release);
    c.volume.store(0, Release);
    let mut silence = [0u16; 1200];
    r.render(&mut silence, 1);
    assert_eq!(silence, [32768; 1200]);
    assert_eq!(s.consumed.load(Acquire), 1024);
    assert!(s.starving.load(Acquire));
}

#[test]
fn ramps_advance_per_frame_and_latch_faded() {
    let (mut r, c, s, _) = render_rig(0);
    let mut out = [0f32; 240];
    r.render(&mut out, 1);
    assert!(out
        .windows(2)
        .all(|p| p[0] >= 0. && p[0] < p[1] && p[1] <= 1.));
    c.fade_ms.store(5, Release);
    r.render(&mut out[..239], 1);
    assert!(!s.faded.load(Acquire));
    r.render(&mut out[239..], 1);
    assert!(out
        .windows(2)
        .all(|p| p[0] <= 1. && p[0] > p[1] && p[1] >= 0.));
    assert!(s.faded.load(Acquire));
}
#[test]
fn final_block_waits_for_eof_even_at_exact_boundary() {
    for n in [17, BLOCK] {
        let (p, q) = HeapRb::new(2).split();
        let sink = Sink::new(p, 0, CancellationToken::new());
        assert_eq!(
            decoder::decode(&wav(48000, n, 1), &source(), 0, 48000, sink, |_| {}).unwrap(),
            n as u64
        );
        let stats = Arc::new(Stats::default());
        let c = Arc::new(Controls::new(&AudioSnapshot {
            desired_playing: true,
            volume: 1.,
            ..Default::default()
        }));
        let (mut r, _) = Renderer::new(q, 0, 48000, c, stats.clone(), Default::default());
        let mut out = [0f32; BLOCK];
        r.render(&mut out, 1);
        assert_eq!(stats.consumed.load(Acquire), 0);
        stats.eof_reported.store(true, Release);
        r.render(&mut out, 1);
        assert_eq!(stats.consumed.load(Acquire), n as u64);
        assert!(out[..n].iter().any(|x| *x != 0.));
    }
}

#[test]
fn full_ring_cancel_joins() {
    let (p, q) = HeapRb::new(1).split();
    let cancel = CancellationToken::new();
    let sink = Sink::new(p, 0, cancel.clone());
    let worker = thread::spawn(move || {
        decoder::decode(&wav(44100, 44100, 1), &source(), 0, 48000, sink, |_| {})
    });
    let start = Instant::now();
    while !q.is_full() {
        assert!(start.elapsed() < Duration::from_secs(3));
        thread::sleep(Duration::from_millis(2));
    }
    cancel.cancel();
    let start = Instant::now();
    while !worker.is_finished() {
        assert!(start.elapsed() < Duration::from_secs(1));
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(worker.join().unwrap(), Err(AudioErrorCode::Cancelled));
}

async fn engine(auto_play: bool) -> (NativeAudioEngine, mpsc::UnboundedReceiver<AudioEvent>) {
    let mut backend = NativeAudioBackend::new(wav(44100, 44100, 2));
    backend.mock = Some(mpsc::unbounded_channel().0);
    let (tx, rx) = mpsc::unbounded_channel();
    let engine = NativeAudioEngine::new(backend, move |e| {
        let _ = tx.send(e);
    });
    engine
        .execute(Load {
            source: source(),
            request_id: 1,
            auto_play,
            start_ms: 0,
        })
        .await
        .unwrap();
    (engine, rx)
}
async fn next(rx: &mut mpsc::UnboundedReceiver<AudioEvent>) -> AudioEvent {
    tokio::time::timeout(Duration::from_secs(3), rx.recv())
        .await
        .unwrap()
        .unwrap()
}

fn check_waveform(frame: &AudioWaveformEvent) {
    assert!(frame.active);
    assert_eq!(frame.samples.len(), 128);
    assert!(frame.samples.iter().all(|x| (-1.0..=1.0).contains(x)));
    assert!(frame.samples.iter().any(|x| x.abs() > 0.5));
    assert!((0.74..0.76).contains(&frame.peak));
    assert!((0.50..0.56).contains(&frame.rms));
}

async fn next_waveform(rx: &mut mpsc::UnboundedReceiver<AudioEvent>) -> AudioWaveformEvent {
    loop {
        match next(rx).await {
            AudioEvent::Waveform(frame) => return frame,
            AudioEvent::State(e) if matches!(e.state, Error | Ended) => panic!("{e:?}"),
            _ => {}
        }
    }
}

#[tokio::test]
async fn waveform_pause_mute_disable_and_stop_emit_one_reset_each() {
    let mut backend = NativeAudioBackend::new(wav(48000, 48000 * 5, 1));
    backend.mock = Some(mpsc::unbounded_channel().0);
    let (tx, mut events) = mpsc::unbounded_channel();
    let engine = NativeAudioEngine::new(backend, move |event| {
        let _ = tx.send(event);
    });
    let s = engine
        .execute(Load {
            source: source(),
            request_id: 1,
            auto_play: true,
            start_ms: 0,
        })
        .await
        .unwrap();
    assert!(!s.waveform_enabled);
    let expected_generation = s.generation;
    for (enable, disable) in [
        (
            SetWaveformEnabled(true),
            Pause {
                expected_generation,
            },
        ),
        (
            Play {
                expected_generation,
            },
            SetMuted(true),
        ),
        (SetMuted(false), SetWaveformEnabled(false)),
        (
            SetWaveformEnabled(true),
            Stop {
                expected_generation,
            },
        ),
    ] {
        engine.execute(enable).await.unwrap();
        check_waveform(&next_waveform(&mut events).await);
        engine.execute(disable).await.unwrap();
        let mut frame = next_waveform(&mut events).await;
        while frame.active {
            frame = next_waveform(&mut events).await;
        }
        assert_eq!(frame, AudioWaveformEvent::default());
        tokio::time::sleep(Duration::from_millis(65)).await;
        while let Ok(event) = events.try_recv() {
            assert!(!matches!(event, AudioEvent::Waveform(_)));
        }
    }
}

#[test]
fn waveform_rebuilt_renderers_follow_device_rate_and_ignore_volume() {
    let gate = waveform::Gate::default();
    gate.set(true);
    let controls = Arc::new(Controls::new(&AudioSnapshot {
        desired_playing: true,
        waveform_enabled: true,
        volume: 0.1,
        ..Default::default()
    }));
    for rate in [48000, 44100, 96000, 8000] {
        let n = rate as usize / 50;
        let (mut producer, queue) = HeapRb::new(n.div_ceil(BLOCK)).split();
        for start in (0..n).step_by(BLOCK) {
            let mut block = PcmBlock::new(1);
            block.len = BLOCK.min(n - start);
            for (i, f) in block.frames.iter_mut().enumerate() {
                *f = [sine(start + i, rate); 2];
            }
            assert!(producer.try_push(block).is_ok());
        }
        let (mut renderer, mut reader) = Renderer::new(
            queue,
            1,
            rate,
            controls.clone(),
            Arc::default(),
            gate.clone(),
        );
        renderer.render(&mut vec![0f32; n - 1], 1);
        assert!(reader.latest(gate.session()).is_none());
        renderer.render(&mut [0f32], 1);
        let frame = reader.latest(gate.session()).unwrap();
        check_waveform(&frame);
        for (i, &x) in frame.samples.iter().enumerate() {
            assert!((x - sine(((i + 1) * n).div_ceil(128) - 1, rate)).abs() < 1e-6);
        }
    }
}

#[tokio::test]
async fn device_rebuild_ignores_late_errors_and_resumes() {
    let (devices, mut opened) = mpsc::unbounded_channel();
    let (tx, mut events) = mpsc::unbounded_channel();
    let mut backend = NativeAudioBackend::new(wav(48000, 48000, 1));
    backend.mock = Some(devices);
    let engine = NativeAudioEngine::new(backend, move |event| {
        let _ = tx.send(event);
    });
    engine.execute(SetWaveformEnabled(true)).await.unwrap();
    engine
        .execute(Load {
            source: source(),
            request_id: 1,
            auto_play: true,
            start_ms: 0,
        })
        .await
        .unwrap();
    let (old_id, old) = tokio::time::timeout(Duration::from_secs(3), opened.recv())
        .await
        .unwrap()
        .unwrap();
    check_waveform(&next_waveform(&mut events).await);
    old.lost_id.store(old_id, Release);
    let (id, new) = tokio::time::timeout(Duration::from_secs(3), opened.recv())
        .await
        .unwrap()
        .unwrap();
    assert_ne!(id, old_id);
    old.lost_id.store(old_id, Release);
    new.lost_id.store(old_id, Release);
    let resumed_at = old.consumed.load(Acquire);
    let mut resumed = false;
    let mut resumed_waveform = false;
    let mut active = true;
    loop {
        match next(&mut events).await {
            AudioEvent::Waveform(frame) => {
                active = frame.active;
                if resumed && active {
                    check_waveform(&frame);
                    resumed_waveform = true;
                }
            }
            AudioEvent::State(e) if e.state == Playing => resumed = true,
            AudioEvent::State(e) if e.state == Ended => break,
            AudioEvent::State(e) => assert_ne!(e.state, Error),
            AudioEvent::Progress(e) if resumed => {
                assert!(e.current_sec >= resumed_at as f64 / 48000.)
            }
            _ => {}
        }
    }
    assert!(resumed);
    assert!(resumed_waveform && !active);
    assert_eq!(resumed_at + new.consumed.load(Acquire), 48000);
}

#[tokio::test]
async fn native_lifecycle_without_waveform_by_default() {
    let (engine, mut rx) = engine(true).await;
    let mut states = Vec::new();
    let mut position = 0.;
    loop {
        match next(&mut rx).await {
            AudioEvent::Waveform(_) => panic!("waveform disabled"),
            AudioEvent::Progress(e) => {
                assert!(e.current_sec > position);
                position = e.current_sec;
            }
            AudioEvent::State(e) => {
                states.push(e.state);
                if e.state == Draining {
                    assert!(position > 0.);
                }
                if e.state == Ended {
                    break;
                }
            }
        }
    }
    assert_eq!(states, [Loading, Playing, Draining, Ended]);
    assert_eq!(position, 1.);
    assert_eq!(engine.execute(GetSnapshot).await.unwrap().state, Ended);
}
#[tokio::test]
async fn native_seek_clock_and_fade() {
    let (engine, mut rx) = engine(false).await;
    while !matches!(next(&mut rx).await,AudioEvent::State(e) if e.state==Paused) {}
    let s = engine
        .execute(Seek {
            expected_generation: 1,
            position_ms: 137,
        })
        .await
        .unwrap();
    assert_eq!((s.epoch, s.current_sec), (1, 0.137));
    engine
        .execute(Play {
            expected_generation: 1,
        })
        .await
        .unwrap();
    loop {
        if let AudioEvent::Progress(e) = next(&mut rx).await {
            assert_eq!(e.epoch, 1);
            assert!((e.current_sec - 0.147).abs() < 1e-9);
            break;
        }
    }
    engine
        .execute(FadeOutAndStop {
            expected_generation: 1,
            duration_ms: 20,
        })
        .await
        .unwrap();
    while !matches!(next(&mut rx).await,AudioEvent::State(e) if e.state==Idle) {}
}
