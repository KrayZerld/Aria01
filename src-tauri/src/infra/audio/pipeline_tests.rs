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
            AudioEvent::Transitioned(_) | AudioEvent::Waveform(_) => panic!("waveform disabled"),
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

async fn wait_ready(
    events: &mut mpsc::UnboundedReceiver<AudioEvent>,
    expected: AudioPlaybackState,
) -> AudioStateEvent {
    loop {
        if let AudioEvent::State(e) = next(events).await {
            if matches!(e.state, Playing | Paused | Draining | Error | Ended) {
                assert_eq!(e.state, expected, "{e:?}");
                return e;
            }
        }
    }
}

#[tokio::test]
async fn paused_output_switch_preserves_intent_and_position() {
    let (engine, mut events) = engine(false).await;
    wait_ready(&mut events, Paused).await;
    let switching = engine
        .execute(SetOutputDevice(Some("usb".into())))
        .await
        .unwrap();
    assert!(!switching.desired_playing);
    let event = wait_ready(&mut events, Paused).await;
    assert_eq!((event.generation, event.request_id, event.epoch), (1, 1, 1));
    assert_eq!(
        event.signal_path.unwrap().actual_device_id.as_deref(),
        Some("usb")
    );
    let s = engine.execute(GetSnapshot).await.unwrap();
    assert!(!s.desired_playing);
    assert_eq!(s.current_sec, 0.);
}

#[tokio::test]
async fn ready_exposes_signal_path_and_stop_clears_it() {
    let (engine, mut events) = engine(true).await;
    let event = wait_ready(&mut events, Playing).await;
    let s = engine.execute(GetSnapshot).await.unwrap();
    assert_eq!(event.signal_path, s.signal_path);
    assert_eq!(
        s.signal_path,
        Some(SignalPath {
            source_format: Some("WAV".into()),
            source_sample_rate: Some(44100),
            source_channels: Some(2),
            output_sample_rate: Some(48000),
            output_channels: Some(2),
            actual_device_id: Some("default".into()),
            actual_device_name: Some("Mock output".into()),
            using_fallback: false,
        })
    );
    let stopped = engine
        .execute(Stop {
            expected_generation: 1,
        })
        .await
        .unwrap();
    assert_eq!(stopped.signal_path, None);
    loop {
        if let AudioEvent::State(e) = next(&mut events).await {
            if e.state == Idle {
                assert_eq!(e.signal_path, None);
                break;
            }
        }
    }
}

#[tokio::test]
async fn unplug_falls_back_without_overwriting_user_choice() {
    let (devices, mut opened) = mpsc::unbounded_channel();
    let (tx, mut events) = mpsc::unbounded_channel();
    let mut backend = NativeAudioBackend::new(wav(48000, 48000, 1));
    backend.mock = Some(devices);
    let engine = NativeAudioEngine::new(backend, move |e| {
        let _ = tx.send(e);
    });
    engine
        .execute(SetOutputDevice(Some("usb".into())))
        .await
        .unwrap();
    engine
        .execute(Load {
            request_id: 1,
            source: source(),
            auto_play: false,
            start_ms: 100,
        })
        .await
        .unwrap();
    let first = wait_ready(&mut events, Paused).await;
    assert!(!first.signal_path.unwrap().using_fallback);
    let (id, old) = opened.try_recv().unwrap();
    old.lost_id.store(id, Release);
    let fallback = wait_ready(&mut events, Paused).await;
    let s = engine.execute(GetSnapshot).await.unwrap();
    assert_eq!(s.output_device_id.as_deref(), Some("usb"));
    assert_eq!(s.signal_path, fallback.signal_path);
    let path = s.signal_path.unwrap();
    assert!(path.using_fallback);
    assert_eq!(path.actual_device_id.as_deref(), Some("default"));
    let (id, new) = opened.try_recv().unwrap();
    new.lost_id.store(id, Release);
    loop {
        if let AudioEvent::State(e) = next(&mut events).await {
            assert_eq!(e.error_code, Some(AudioErrorCode::DeviceUnavailable));
            assert!(e.signal_path.is_none());
            break;
        }
    }
    assert!(opened.try_recv().is_err());
}

#[tokio::test]
async fn switch_resumes_from_final_consumed_frames() {
    let (devices, mut opened) = mpsc::unbounded_channel();
    let (tx, mut events) = mpsc::unbounded_channel();
    let mut backend = NativeAudioBackend::new(wav(48000, 96000, 1));
    backend.mock = Some(devices);
    let engine = NativeAudioEngine::new(backend, move |e| {
        let _ = tx.send(e);
    });
    engine
        .execute(Load {
            request_id: 1,
            source: source(),
            auto_play: true,
            start_ms: 200,
        })
        .await
        .unwrap();
    wait_ready(&mut events, Playing).await;
    let (_, old) = opened.try_recv().unwrap();
    while !matches!(next(&mut events).await, AudioEvent::Progress(_)) {}
    engine
        .execute(SetOutputDevice(Some("usb".into())))
        .await
        .unwrap();
    wait_ready(&mut events, Playing).await;
    let final_frames = old.consumed.load(Acquire);
    assert!(final_frames > 0);
    let (_, new) = opened.try_recv().unwrap();
    loop {
        if let AudioEvent::State(e) = next(&mut events).await {
            assert_eq!(e.epoch, 1);
            assert_ne!(e.state, Error);
            if e.state == Ended {
                break;
            }
        }
    }
    // 2 s of PCM minus the initial 200 ms seek, allowing half a millisecond of rounding.
    let consumed = final_frames + new.consumed.load(Acquire);
    assert!(consumed.abs_diff(86400) <= 24, "consumed {consumed} frames");
}

#[test]
fn sleep_gain_ramps_to_silence_freezes_pcm_and_recovers() {
    let (mut renderer, controls, stats, _) = render_rig(0);
    let mut out = [0f32; 240];
    renderer.render(&mut out, 1);
    assert_eq!(out[239], 1.);
    controls.sleep_ms.store(5, Release);
    renderer.render(&mut out, 1);
    assert!(out.windows(2).all(|p| p[0] > p[1]));
    assert_eq!(out[239], 0.);
    renderer.render(&mut out, 1);
    assert_eq!(out, [0.; 240]);
    controls.playing.store(false, Release);
    controls.sleep_ms.store(NO_FADE, Release);
    renderer.render(&mut out, 1);
    assert_eq!(stats.consumed.load(Acquire), 480);
    assert!(!stats.faded.load(Acquire));
    controls.playing.store(true, Release);
    renderer.render(&mut out, 1);
    assert!(out.windows(2).all(|p| p[0] < p[1]));
    assert_eq!(out[239], 1.);
    assert_eq!(stats.consumed.load(Acquire), 720);
}

#[tokio::test]
async fn sleep_native_decoder_freezes_and_resumes_same_pcm_stream() {
    let mut backend = NativeAudioBackend::new(wav(48000, 48000 * 6, 2));
    let (output, mut devices) = mpsc::unbounded_channel();
    backend.mock = Some(output);
    let (tx, mut changes) = mpsc::unbounded_channel();
    let engine = NativeAudioEngine::with_timer(
        backend,
        |_| {},
        move |s| {
            let _ = tx.send(s.clone());
        },
    );
    engine
        .execute(Load {
            source: source(),
            request_id: 1,
            auto_play: true,
            start_ms: 0,
        })
        .await
        .unwrap();
    let timer = engine.sleep_timer();
    let (_, stats) = devices.recv().await.unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while stats.consumed.load(Acquire) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let (_, set) = timer
        .request(Some(SleepTimerSetRequest {
            mode: SleepTimerMode::Countdown,
            minutes: Some(1),
        }))
        .await
        .unwrap();
    assert_eq!(changes.recv().await.unwrap().revision, set.revision);
    engine
        .tx
        .send(Message::Deadline(set.revision))
        .await
        .unwrap();
    assert!(changes.recv().await.unwrap().fading);
    let off = tokio::time::timeout(Duration::from_secs(5), changes.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (off.revision, off.mode),
        (set.revision + 2, SleepTimerMode::Off)
    );
    let (snapshot, _) = timer.request(None).await.unwrap();
    let consumed = stats.consumed.load(Acquire);
    assert_eq!(snapshot.state, Paused);
    assert_eq!(snapshot.current_sec, consumed as f64 / 48000.);
    assert!(consumed >= 3 * 48000);
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(stats.consumed.load(Acquire), consumed);
    assert!(!stats.faded.load(Acquire));
    engine
        .execute(Play {
            expected_generation: 1,
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(1), async {
        while stats.consumed.load(Acquire) == consumed {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert!(devices.try_recv().is_err());
    assert!(changes.try_recv().is_err());
    engine.execute(Shutdown).await.unwrap();
}

fn pcm_ring(bytes: Arc<[u8]>) -> ringbuf::HeapCons<PcmBlock> {
    let (prod, cons) = HeapRb::new(64).split();
    decoder::decode(
        &bytes,
        &source(),
        0,
        48000,
        Sink::new(prod, 0, CancellationToken::new()),
        |_| {},
    )
    .unwrap();
    cons
}
fn capture(a: Arc<[u8]>, b: Option<Arc<[u8]>>, frames: usize) -> Vec<f32> {
    let c = Arc::new(Controls::new(&AudioSnapshot {
        desired_playing: true,
        volume: 1.,
        ..Default::default()
    }));
    let stats = Arc::new(Stats::default());
    let (mut renderer, _reader) =
        Renderer::new(pcm_ring(a), 0, 48000, c, stats.clone(), Default::default());
    let mut exchange = renderer.connect();
    let ticket = backend::Ticket::new(71, source(), CancellationToken::new());
    let split = b.is_some();
    if let Some(bytes) = b {
        assert!(exchange
            .incoming
            .try_push(Slot {
                ticket: ticket.clone(),
                pcm: pcm_ring(bytes)
            })
            .is_ok());
    }
    let mut out = vec![0.; frames * 2];
    renderer.render(&mut out, 2);
    assert_eq!(stats.consumed.load(Acquire), frames as u64);
    assert_eq!(ticket.committed(), split);
    out
}

#[test]
fn gapless_split_wav_matches_every_frame_in_one_callback() {
    // A non-zero, unique sample at every frame makes duplicated samples observable.
    let clip = |start: usize, n: usize| {
        let mut bytes = wav(48000, n, 1).to_vec();
        for (i, sample) in bytes[44..].chunks_exact_mut(2).enumerate() {
            sample.copy_from_slice(&((start + i + 1000) as i16).to_le_bytes());
        }
        Arc::<[u8]>::from(bytes)
    };
    let n = 4093;
    let whole = capture(clip(0, n), None, n);
    assert!(whole.iter().all(|v| *v != 0.));
    for cut in [1, 256, 1753, 4092] {
        let split = capture(clip(0, cut), Some(clip(cut, n - cut)), n);
        assert_eq!(split, whole, "boundary {cut}");
        for (i, frame) in split.chunks_exact(2).enumerate().skip(240) {
            assert_eq!(frame, [(i + 1000) as f32 / 32768.; 2]);
        }
    }
}

struct Rates;
impl MediaSourceOpener for Rates {
    fn open(
        &self,
        s: &AudioSourceRef,
        c: CancellationToken,
    ) -> Result<Box<dyn symphonia::core::io::MediaSource>, AudioErrorCode> {
        let rate = match s.track_id {
            1 => 44100,
            2 => 48000,
            3 => 96000,
            _ => return Err(AudioErrorCode::DecodeFailed),
        };
        wav(rate, rate as usize / 5, 2).open(s, c)
    }
}
async fn queued(
    id: u64,
) -> (
    NativeAudioEngine,
    mpsc::UnboundedReceiver<AudioEvent>,
    mpsc::UnboundedReceiver<(u64, Arc<Stats>)>,
    Arc<Stats>,
) {
    let (tx, mut sessions) = mpsc::unbounded_channel();
    let mut backend = NativeAudioBackend::new(Rates);
    backend.mock = Some(tx);
    let (tx, events) = mpsc::unbounded_channel();
    let engine = NativeAudioEngine::new(backend, move |e| {
        let _ = tx.send(e);
    });
    engine
        .execute(Load {
            source: source(),
            request_id: 10,
            auto_play: false,
            start_ms: 0,
        })
        .await
        .unwrap();
    let (_, stats) = sessions.recv().await.unwrap();
    let s = engine
        .execute(PrepareNext {
            expected_generation: 1,
            expected_epoch: 0,
            prepare_id: 501,
            source: AudioSourceRef {
                track_id: id,
                ..source()
            },
        })
        .await
        .unwrap();
    assert_eq!((s.request_id, s.generation), (10, 1));
    if id <= 3 {
        tokio::time::timeout(Duration::from_secs(3), async {
            while !stats.next_ready.load(Acquire) {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap();
    }
    (engine, events, sessions, stats)
}

#[tokio::test]
async fn gapless_loop_and_rate_changes_keep_stream_and_rebase_progress() {
    for (id, rate) in [(1, 44100), (2, 48000), (3, 96000)] {
        let (engine, mut rx, mut sessions, stats) = queued(id).await;
        engine
            .execute(Play {
                expected_generation: 1,
            })
            .await
            .unwrap();
        let mut commits = 0;
        let mut progress = false;
        loop {
            match next(&mut rx).await {
                AudioEvent::Transitioned(commit) => {
                    commits += 1;
                    let (plan, s) = *commit;
                    assert_eq!(plan.prepare_id, 501);
                    assert_eq!(
                        (
                            s.generation,
                            s.request_id,
                            s.epoch,
                            s.event_seq,
                            s.track_id,
                            s.current_sec
                        ),
                        (2, 11, 0, 1, Some(id), 0.)
                    );
                    let path = s.signal_path.unwrap();
                    assert_eq!(
                        (path.source_sample_rate, path.output_sample_rate),
                        (Some(rate), Some(48000))
                    );
                }
                AudioEvent::Progress(p) if p.generation == 2 => {
                    assert_eq!((p.request_id, p.epoch), (11, 0));
                    progress = true;
                }
                AudioEvent::State(e) if e.state == Ended => break,
                _ => {}
            }
        }
        assert_eq!(commits, 1);
        assert!(progress && sessions.try_recv().is_err());
        assert_eq!(stats.consumed.load(Acquire), 19200);
    }
}

#[tokio::test]
async fn gapless_clear_disable_failure_and_manual_load() {
    for (id, command) in [
        (2, ClearNext),
        (2, SetGaplessEnabled(false)),
        (9, GetSnapshot),
    ] {
        let (engine, mut rx, _, stats) = queued(id).await;
        engine.execute(command).await.unwrap();
        engine
            .execute(Play {
                expected_generation: 1,
            })
            .await
            .unwrap();
        loop {
            match next(&mut rx).await {
                AudioEvent::Transitioned(_) => panic!("revoked transition"),
                AudioEvent::State(e) if e.state == Ended => break,
                _ => {}
            }
        }
        assert_eq!(stats.consumed.load(Acquire), 9600);
    }
    let (engine, mut rx, _, _) = queued(2).await;
    let s = engine
        .execute(Load {
            request_id: 11,
            source: AudioSourceRef {
                track_id: 3,
                ..source()
            },
            auto_play: true,
            start_ms: 0,
        })
        .await
        .unwrap();
    assert_eq!((s.generation, s.track_id), (2, Some(3)));
    loop {
        match next(&mut rx).await {
            AudioEvent::Transitioned(_) => panic!("competing commit"),
            AudioEvent::State(e) if e.state == Ended => break,
            _ => {}
        }
    }
}

#[tokio::test]
async fn gapless_sleep_revokes_ready_ring_and_pauses_at_end() {
    for mode in [SleepTimerMode::AfterCurrentTrack, SleepTimerMode::Countdown] {
        let (engine, mut rx, _, stats) = queued(2).await;
        engine
            .sleep_timer()
            .request(Some(SleepTimerSetRequest {
                mode,
                minutes: Some(1),
            }))
            .await
            .unwrap();
        engine
            .execute(Play {
                expected_generation: 1,
            })
            .await
            .unwrap();
        if mode == SleepTimerMode::Countdown {
            engine
                .execute(FadeOutAndPause {
                    expected_generation: 1,
                    operation_id: 1,
                    duration_ms: FADE_MS,
                })
                .await
                .unwrap();
        }
        loop {
            match next(&mut rx).await {
                AudioEvent::Transitioned(_) => panic!("sleep transition"),
                AudioEvent::State(e)
                    if e.state == Paused && stats.consumed.load(Acquire) == 9600 =>
                {
                    break
                }
                _ => {}
            }
        }
        let s = engine.execute(GetSnapshot).await.unwrap();
        assert_eq!((s.track_id, s.state), (Some(1), Paused));
    }
}

#[tokio::test]
async fn gapless_three_tracks_one_session() {
    let (engine, mut events, mut sessions, stats) = queued(2).await;
    engine
        .execute(Play {
            expected_generation: 1,
        })
        .await
        .unwrap();
    let mut ids = Vec::new();
    loop {
        match next(&mut events).await {
            AudioEvent::Transitioned(commit) => {
                let (plan, s) = *commit;
                ids.push((plan.prepare_id, s.generation, s.request_id, s.track_id));
                if s.generation == 2 {
                    engine
                        .execute(PrepareNext {
                            expected_generation: 2,
                            expected_epoch: 0,
                            prepare_id: 502,
                            source: AudioSourceRef {
                                track_id: 3,
                                ..source()
                            },
                        })
                        .await
                        .unwrap();
                }
            }
            AudioEvent::State(e) if e.state == Ended => break,
            _ => {}
        }
    }
    assert_eq!(ids, [(501, 2, 11, Some(2)), (502, 3, 12, Some(3))]);
    assert_eq!(stats.consumed.load(Acquire), 28800);
    assert!(sessions.try_recv().is_err());
}

#[tokio::test]
async fn gapless_seek_and_device_change_retire_next() {
    for command in [
        Seek {
            expected_generation: 1,
            position_ms: 50,
        },
        SetOutputDevice(Some("other".into())),
    ] {
        let (engine, mut events, mut sessions, _) = queued(2).await;
        let s = engine.execute(command).await.unwrap();
        assert_eq!(s.epoch, 1);
        let _session = tokio::time::timeout(Duration::from_secs(2), sessions.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            engine
                .execute(PrepareNext {
                    expected_generation: 1,
                    expected_epoch: 0,
                    prepare_id: 502,
                    source: source()
                })
                .await,
            Err(AudioErrorCode::Superseded)
        );
        engine
            .execute(Play {
                expected_generation: 1,
            })
            .await
            .unwrap();
        loop {
            match next(&mut events).await {
                AudioEvent::Transitioned(_) => panic!("stale device PCM"),
                AudioEvent::State(e) if e.state == Ended => {
                    assert_eq!(e.generation, 1);
                    break;
                }
                _ => {}
            }
        }
    }
}

#[tokio::test]
async fn gapless_preference_survives_load() {
    let (engine, _, _, _) = queued(2).await;
    engine.execute(SetGaplessEnabled(false)).await.unwrap();
    let s = engine
        .execute(Load {
            request_id: 11,
            source: source(),
            auto_play: false,
            start_ms: 0,
        })
        .await
        .unwrap();
    assert!(!s.gapless_enabled);
    let after = engine
        .execute(PrepareNext {
            expected_generation: s.generation,
            expected_epoch: 0,
            prepare_id: 902,
            source: source(),
        })
        .await
        .unwrap();
    assert!(!after.gapless_enabled);
    assert_eq!((after.request_id, after.generation), (11, 2));
}

#[tokio::test]
async fn gapless_prepare_and_load_race_only_manual_instance_survives() {
    for prepare_first in [true, false] {
        let (engine, mut events, _, _) = queued(2).await;
        let prepare = engine.execute(PrepareNext {
            expected_generation: 1,
            expected_epoch: 0,
            prepare_id: 502,
            source: source(),
        });
        let load = engine.execute(Load {
            request_id: 11,
            source: AudioSourceRef {
                track_id: 3,
                ..source()
            },
            auto_play: true,
            start_ms: 0,
        });
        let (prepared, loaded) = if prepare_first {
            tokio::join!(biased;prepare,load)
        } else {
            let (loaded, prepared) = tokio::join!(biased;load,prepare);
            (prepared, loaded)
        };
        if prepare_first {
            assert_eq!(prepared.unwrap().request_id, 10);
        } else {
            assert_eq!(prepared, Err(AudioErrorCode::Superseded));
        }
        assert_eq!(loaded.unwrap().generation, 2);
        loop {
            match next(&mut events).await {
                AudioEvent::Transitioned(_) => panic!("stale preparation committed"),
                AudioEvent::State(e) if e.state == Ended => break,
                _ => {}
            }
        }
        let s = engine.execute(GetSnapshot).await.unwrap();
        assert_eq!((s.generation, s.request_id, s.track_id), (2, 11, Some(3)));
    }
}
