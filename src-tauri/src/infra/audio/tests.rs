use super::*;
use tokio::time::{timeout, Duration};
use types::{AudioCommand::*, AudioErrorCode::*, AudioPlaybackState::*};

struct Mock {
    positions: mpsc::UnboundedSender<oneshot::Sender<Result<u64, AudioErrorCode>>>,
    starts: mpsc::UnboundedSender<Pipeline>,
    preloads: mpsc::UnboundedSender<CancellationToken>,
}

impl AudioBackend for Mock {
    fn start(
        &mut self,
        source: AudioSourceRef,
        start_ms: u64,
        pipeline: Pipeline,
        s: &AudioSnapshot,
    ) {
        assert_eq!(s.track_id, Some(source.track_id));
        assert_eq!(s.current_sec, start_ms as f64 / 1000.0);
        self.starts.send(pipeline).unwrap();
    }
    fn update(&mut self, _: &AudioSnapshot) {}
    fn retire_for_switch(&mut self) -> Option<FinalPosition> {
        let (tx, rx) = oneshot::channel();
        self.positions.send(tx).unwrap();
        Some(rx)
    }
    fn fade_out(&mut self, duration_ms: u64) {
        assert_eq!(duration_ms, 200);
    }
    fn preload(&mut self, _: AudioSourceRef, cancel: CancellationToken) {
        self.preloads.send(cancel).unwrap();
    }
}

struct Rig {
    positions: mpsc::UnboundedReceiver<oneshot::Sender<Result<u64, AudioErrorCode>>>,
    engine: NativeAudioEngine,
    starts: mpsc::UnboundedReceiver<Pipeline>,
    events: mpsc::UnboundedReceiver<AudioEvent>,
    preloads: mpsc::UnboundedReceiver<CancellationToken>,
}

fn source(track_id: u64) -> AudioSourceRef {
    AudioSourceRef {
        track_id,
        quality_key: "flac".into(),
        is_trial: false,
        trial_start_ms: None,
        trial_end_ms: None,
    }
}
fn load(request_id: u64, track_id: u64) -> AudioCommand {
    Load {
        request_id,
        source: source(track_id),
        auto_play: true,
        start_ms: 0,
    }
}
fn ready() -> BackendEvent {
    BackendEvent::Ready {
        signal_path: Default::default(),
        duration_sec: Some(180.0),
        seekable: true,
    }
}
fn fade(expected_generation: u64) -> AudioCommand {
    FadeOutAndStop {
        expected_generation,
        duration_ms: 200,
    }
}
fn seek(position_ms: u64) -> AudioCommand {
    Seek {
        expected_generation: 1,
        position_ms,
    }
}

impl Rig {
    fn new() -> Self {
        let (position_tx, positions) = mpsc::unbounded_channel();
        let (tx, events) = mpsc::unbounded_channel();
        let (start_tx, starts) = mpsc::unbounded_channel();
        let (preload_tx, preloads) = mpsc::unbounded_channel();
        let engine = NativeAudioEngine::new(
            Mock {
                positions: position_tx,
                starts: start_tx,
                preloads: preload_tx,
            },
            move |event| {
                tx.send(event).unwrap();
            },
        );
        Self {
            positions,
            engine,
            events,
            starts,
            preloads,
        }
    }
    async fn run(&self, c: AudioCommand) -> AudioSnapshot {
        self.engine.execute(c).await.unwrap()
    }
    async fn start(&mut self, command: AudioCommand) -> Pipeline {
        let snapshot = self.run(command).await;
        let p = self.starts.try_recv().unwrap();
        assert_eq!(
            (snapshot.generation, snapshot.epoch),
            (p.generation, p.epoch)
        );
        p
    }
    fn states(&mut self) -> Vec<AudioPlaybackState> {
        let mut states = vec![];
        while let Ok(event) = self.events.try_recv() {
            if let AudioEvent::State(e) = event {
                states.push(e.state);
            }
        }
        states
    }
}

#[tokio::test]
async fn burst_loads_reject_late_requests_and_reports() {
    let mut r = Rig::new();
    let mut old = vec![];
    for id in 1..=40 {
        old.push(r.start(load(id, id)).await);
    }
    let last = old.pop().unwrap();
    last.report(ready()).await;
    let before = r.run(GetSnapshot).await;
    assert_eq!(
        (before.track_id, before.request_id, before.state),
        (Some(40), 40, Playing)
    );
    for p in old {
        assert!(p.cancel.is_cancelled());
        p.report(BackendEvent::Progress(98.0)).await;
        p.report(BackendEvent::Failed(DeviceLost, String::new()))
            .await;
    }
    assert_eq!(r.engine.execute(load(35, 35)).await, Err(Superseded));
    assert_eq!(r.run(GetSnapshot).await, before);
    assert!(!last.cancel.is_cancelled());
}

#[tokio::test]
async fn concurrent_loads_converge_on_highest_request_id() {
    let mut r = Rig::new();
    let mut jobs = tokio::task::JoinSet::new();
    for id in 1..=64 {
        let engine = r.engine.clone();
        jobs.spawn(async move { engine.execute(load(id, id)).await });
    }
    while let Some(result) = jobs.join_next().await {
        assert!(matches!(result.unwrap(), Ok(_) | Err(Superseded)));
    }
    let s = r.run(GetSnapshot).await;
    assert_eq!((s.request_id, s.track_id), (64, Some(64)));
    let mut live = vec![];
    while let Ok(p) = r.starts.try_recv() {
        if !p.cancel.is_cancelled() {
            live.push(p.generation);
        }
    }
    assert_eq!(live, [s.generation]);
}

#[tokio::test]
async fn same_track_does_not_reuse_generation() {
    let mut r = Rig::new();
    let a = r.start(load(1, 7)).await;
    let b = r.start(load(2, 8)).await;
    let next = r.start(load(3, 7)).await;
    assert!(a.generation < b.generation && b.generation < next.generation);
    a.report(ready()).await;
    assert_eq!(r.run(GetSnapshot).await.state, Loading);
    next.report(ready()).await;
    assert_eq!(r.run(GetSnapshot).await.state, Playing);
}

#[tokio::test]
async fn stale_commands_and_fade_completion_cannot_stop_replacement() {
    let mut r = Rig::new();
    let a = r.start(load(1, 7)).await;
    a.report(ready()).await;
    assert_eq!(r.run(fade(1)).await.state, Stopping);
    let b = r.start(load(2, 8)).await;
    b.report(ready()).await;
    let before = r.run(GetSnapshot).await;
    a.report(BackendEvent::Faded).await;
    for command in [
        fade(1),
        Stop {
            expected_generation: 1,
        },
        Play {
            expected_generation: 1,
        },
        Pause {
            expected_generation: 1,
        },
        seek(10),
    ] {
        assert_eq!(r.engine.execute(command).await, Err(Superseded));
    }
    assert_eq!(r.run(GetSnapshot).await, before);
    r.run(fade(2)).await;
    b.report(BackendEvent::Faded).await;
    assert_eq!(r.run(GetSnapshot).await.state, Idle);
    assert!(b.cancel.is_cancelled());
}

#[tokio::test]
async fn intent_survives_loading_and_rebuffering() {
    let mut r = Rig::new();
    let p = r.start(load(1, 7)).await;
    let pause = || Pause {
        expected_generation: 1,
    };
    let play = || Play {
        expected_generation: 1,
    };
    assert_eq!(r.run(pause()).await.state, Loading);
    p.report(ready()).await;
    assert_eq!(r.run(GetSnapshot).await.state, Paused);
    for _ in 0..40 {
        let (_, s) = tokio::join!(biased; r.run(pause()),r.run(play()));
        assert!(s.desired_playing);
        assert_eq!(s.state, Playing);
    }
    p.report(BackendEvent::Buffering).await;
    assert_eq!(r.run(pause()).await.state, Buffering);
    p.report(ready()).await;
    let s = r.run(GetSnapshot).await;
    assert!(!s.desired_playing);
    assert_eq!(s.state, Paused);
}

#[tokio::test]
async fn seek_replaces_epoch_and_preserves_event_order() {
    let mut r = Rig::new();
    let p = r.start(load(1, 7)).await;
    assert_eq!(r.engine.execute(seek(0)).await, Err(SeekUnsupported));
    p.report(ready()).await;
    let a = r.start(seek(1000)).await;
    let b = r.start(seek(2000)).await;
    assert_eq!((a.epoch, b.epoch), (1, 2));
    assert!(p.cancel.is_cancelled() && a.cancel.is_cancelled());
    assert!(!b.cancel.is_cancelled());
    r.run(Pause {
        expected_generation: 1,
    })
    .await;
    a.report(ready()).await;
    a.report(BackendEvent::Progress(100.0)).await;
    a.report(BackendEvent::Eof).await;
    a.report(BackendEvent::Drained).await;
    let s = r.run(GetSnapshot).await;
    assert_eq!((s.state, s.current_sec), (Seeking, 2.0));
    b.report(ready()).await;
    b.report(BackendEvent::Progress(2.1)).await;
    let s = r.run(GetSnapshot).await;
    assert_eq!((s.state, s.current_sec), (Paused, 2.1));
    for seq in 1..=s.event_seq {
        let n = match r.events.try_recv().unwrap() {
            AudioEvent::State(e) => e.event_seq,
            AudioEvent::Progress(e) => e.event_seq,
            AudioEvent::Transitioned(_) | AudioEvent::Waveform(_) => panic!("waveform disabled"),
        };
        assert_eq!(seq, n);
    }
}

#[tokio::test]
async fn only_real_eof_followed_by_drain_ends_once() {
    let mut r = Rig::new();
    let p = r.start(load(1, 7)).await;
    p.report(ready()).await;
    p.report(BackendEvent::Drained).await;
    assert_eq!(r.run(GetSnapshot).await.state, Playing);
    p.report(BackendEvent::Eof).await;
    assert_eq!(r.run(GetSnapshot).await.state, Draining);
    p.report(BackendEvent::Buffering).await;
    p.report(BackendEvent::Drained).await;
    p.report(BackendEvent::Eof).await;
    p.report(BackendEvent::Drained).await;
    assert_eq!(r.run(GetSnapshot).await.state, Ended);
    assert_eq!(r.states(), [Loading, Playing, Draining, Ended]);
}

#[tokio::test]
async fn draining_can_pause_resume_and_finish_ended() {
    let mut r = Rig::new();
    let p = r.start(load(1, 5)).await;
    p.report(BackendEvent::Ready {
        signal_path: Default::default(),
        duration_sec: Some(12.0),
        seekable: true,
    })
    .await;
    p.report(BackendEvent::Eof).await;
    assert_eq!(r.run(GetSnapshot).await.state, Draining);

    r.run(Pause {
        expected_generation: 1,
    })
    .await;
    assert_eq!(r.run(GetSnapshot).await.state, Paused);

    r.run(Play {
        expected_generation: 1,
    })
    .await;
    assert_eq!(r.run(GetSnapshot).await.state, Draining);

    p.report(BackendEvent::Drained).await;
    assert_eq!(r.run(GetSnapshot).await.state, Ended);
    assert_eq!(
        r.states(),
        [Loading, Playing, Draining, Paused, Draining, Ended]
    );
}

#[tokio::test]
async fn interrupted_drain_never_ends() {
    let mut r = Rig::new();
    for id in 1..=3 {
        let p = r.start(load(id, id)).await;
        p.report(BackendEvent::Eof).await;
        match id {
            1 => {
                r.run(Stop {
                    expected_generation: 1,
                })
                .await;
            }
            2 => {
                p.report(BackendEvent::Failed(DecodeFailed, "bad frame".into()))
                    .await;
            }
            _ => {
                r.run(load(4, 4)).await;
            }
        }
        p.report(BackendEvent::Drained).await;
        assert_eq!(
            r.run(GetSnapshot).await.state,
            [Idle, Error, Loading][id as usize - 1]
        );
        assert!(p.cancel.is_cancelled());
    }
    assert!(!r.states().contains(&Ended));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blocked_workers_exit_on_stop_replace_and_shutdown() {
    timeout(Duration::from_secs(3), async {
        for command in [
            Stop {
                expected_generation: 1,
            },
            load(2, 9),
            Shutdown,
        ] {
            let mut r = Rig::new();
            let p = r.start(load(1, 7)).await;
            let cancel = p.cancel.clone();
            let (started, waiting) = oneshot::channel();
            let worker = tokio::spawn(async move {
                let (tx, _rx) = mpsc::channel(1);
                tx.send(1).await.unwrap();
                started.send(()).unwrap();
                tokio::select! {
                    _ = cancel.cancelled() => {},
                    _ = tx.send(2) => panic!("full buffer accepted data"),
                }
            });
            waiting.await.unwrap();
            let shutdown = matches!(command, Shutdown);
            r.run(command).await;
            worker.await.unwrap();
            if shutdown {
                assert_eq!(r.engine.execute(GetSnapshot).await, Err(Cancelled));
            }
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn dsp_preferences_survive_track_changes() {
    let r = Rig::new();
    let initial = r.run(load(1, 7)).await;
    assert_eq!(initial.eq_preset, EqPreset::Flat);
    assert!(!initial.loudness_normalization);
    let s = r.run(SetEqPreset(EqPreset::LateNight)).await;
    assert_eq!(s.eq_preset, EqPreset::LateNight);
    assert!(
        r.run(SetLoudnessNormalization(true))
            .await
            .loudness_normalization
    );
    let next = r.run(load(2, 8)).await;
    assert_eq!(next.eq_preset, EqPreset::LateNight);
    assert!(next.loudness_normalization);
    let json = serde_json::to_value(next).unwrap();
    assert_eq!(json["eqPreset"], "lateNight");
    assert_eq!(json["loudnessNormalization"], true);
}

#[tokio::test]
async fn preload_lifetime_and_preferences_are_independent() {
    let mut r = Rig::new();
    r.run(Preload(source(7))).await;
    let token = r.preloads.try_recv().unwrap();
    r.run(SetVolume(0.5)).await;
    r.run(SetMuted(true)).await;
    r.run(SetTrackFade(true)).await;
    let p = r.start(load(1, 8)).await;
    assert!(!token.is_cancelled());
    let s = r.run(ClearPreload).await;
    assert!(token.is_cancelled() && !p.cancel.is_cancelled());
    assert!(s.muted && s.track_fade_enabled);
    assert_eq!(s.volume, 0.5);
    drop(r);
    timeout(Duration::from_secs(2), p.cancel.cancelled())
        .await
        .unwrap();
}

#[tokio::test]
async fn seek_supersedes_pending_output_switch() {
    let mut rig = Rig::new();
    let old = rig.start(load(7, 1)).await;
    old.report(ready()).await;
    let switching = rig.run(SetOutputDevice(Some("usb".into()))).await;
    assert_eq!(
        (switching.request_id, switching.generation, switching.epoch),
        (7, 1, 1)
    );
    assert!(switching.desired_playing && old.cancel.is_cancelled());
    let position = rig.positions.try_recv().unwrap();
    let latest = rig.start(seek(12345)).await;
    let _ = position.send(Ok(350));
    tokio::task::yield_now().await;
    latest.report(ready()).await;
    let s = rig.run(GetSnapshot).await;
    assert_eq!((s.epoch, s.state, s.current_sec), (2, Playing, 12.345));
    assert!(rig.starts.try_recv().is_err());
}

#[tokio::test]
async fn unseekable_keeps_stream_and_next_load_inherits_preference() {
    let mut rig = Rig::new();
    let p = rig.start(load(1, 1)).await;
    p.report(BackendEvent::Ready {
        duration_sec: None,
        seekable: false,
        signal_path: Default::default(),
    })
    .await;
    let s = rig.run(SetOutputDevice(Some("usb".into()))).await;
    assert_eq!((s.state, s.epoch), (Playing, 0));
    assert!(!p.cancel.is_cancelled());
    let next = rig.run(load(2, 2)).await;
    assert_eq!(next.output_device_id.as_deref(), Some("usb"));
    assert_eq!(next.signal_path, None);
}

#[tokio::test]
async fn stop_or_load_discards_retiring_position() {
    for command in [
        Stop {
            expected_generation: 1,
        },
        load(2, 2),
    ] {
        let mut rig = Rig::new();
        rig.start(load(1, 1)).await.report(ready()).await;
        rig.run(SetOutputDevice(Some("usb".into()))).await;
        let position = rig.positions.try_recv().unwrap();
        let latest = rig.run(command).await;
        let _ = position.send(Ok(9999));
        tokio::task::yield_now().await;
        assert_eq!(rig.run(GetSnapshot).await, latest);
        assert_eq!(rig.starts.len(), usize::from(latest.state == Loading));
    }
}

#[tokio::test]
async fn rapid_selections_share_one_retirement_and_use_latest_intent() {
    let mut rig = Rig::new();
    rig.start(load(1, 1)).await.report(ready()).await;
    rig.run(SetOutputDevice(Some("usb".into()))).await;
    rig.run(SetOutputDevice(Some("  ".into()))).await;
    rig.run(Pause {
        expected_generation: 1,
    })
    .await;
    rig.positions.try_recv().unwrap().send(Ok(1234)).unwrap();
    let next = timeout(Duration::from_secs(1), rig.starts.recv())
        .await
        .unwrap()
        .unwrap();
    next.report(ready()).await;
    let s = rig.run(GetSnapshot).await;
    assert_eq!(
        (s.state, s.current_sec, s.output_device_id),
        (Paused, 1.234, None)
    );
    assert!(rig.positions.is_empty());
}

use SleepTimerMode::{AfterCurrentTrack, Countdown, Off};

impl Rig {
    async fn timer(&self, mode: SleepTimerMode) -> SleepTimerSnapshot {
        self.engine
            .sleep_timer()
            .request(Some(SleepTimerSetRequest {
                mode,
                minutes: Some(1),
            }))
            .await
            .unwrap()
            .1
    }

    async fn read_timer(&self) -> SleepTimerSnapshot {
        self.engine.sleep_timer().request(None).await.unwrap().1
    }

    async fn inject(&self, message: Message) {
        self.engine.tx.send(message).await.unwrap();
    }

    async fn fading(&mut self) -> Pipeline {
        let p = self.start(load(1, 42)).await;
        p.report(ready()).await;
        p.report(BackendEvent::Progress(12.25)).await;
        let timer = self.timer(Countdown).await;
        assert_eq!(timer.remaining_sec, Some(60));
        self.inject(Message::Deadline(timer.revision)).await;
        let fading = self.read_timer().await;
        assert!(fading.fading);
        assert_eq!(fading.bound_generation, Some(1));
        assert_eq!(fading.remaining_sec, Some(0));
        assert_eq!(self.run(GetSnapshot).await.state, Playing);
        p
    }
}

#[tokio::test]
async fn sleep_countdown_pauses_in_place_after_three_seconds() {
    let mut rig = Rig::new();
    let p = rig.fading().await;
    let start = tokio::time::Instant::now();
    let paused = timeout(Duration::from_secs(5), async {
        loop {
            if let Some(AudioEvent::State(e)) = rig.events.recv().await {
                if e.state == Paused {
                    break rig.run(GetSnapshot).await;
                }
            }
        }
    })
    .await
    .unwrap();
    assert!(start.elapsed() >= Duration::from_millis(2900));
    assert_eq!((paused.track_id, paused.current_sec), (Some(42), 12.25));
    assert!(!paused.desired_playing && !p.cancel.is_cancelled());
    assert_eq!(rig.read_timer().await.mode, Off);
    let resumed = rig
        .run(Play {
            expected_generation: 1,
        })
        .await;
    assert_eq!((resumed.state, resumed.current_sec), (Playing, 12.25));
    p.report(BackendEvent::Progress(12.5)).await;
    assert_eq!(rig.run(GetSnapshot).await.current_sec, 12.5);
}

#[tokio::test]
async fn sleep_interventions_reject_queued_completions() {
    for command in [
        Play {
            expected_generation: 1,
        },
        load(2, 99),
        seek(50),
        Pause {
            expected_generation: 1,
        },
    ] {
        let mut rig = Rig::new();
        rig.fading().await;
        let revision = rig.read_timer().await.revision;
        let pause = matches!(command, Pause { .. });
        let before = rig.run(command).await;
        assert_eq!(before.desired_playing, !pause);
        assert_eq!(rig.read_timer().await.mode, Off);
        rig.inject(Message::FadeComplete(revision, 1)).await;
        let after = rig.run(GetSnapshot).await;
        assert_eq!(
            (after.state, after.track_id, after.current_sec),
            (before.state, before.track_id, before.current_sec)
        );
        if before.desired_playing {
            assert_ne!(after.state, Paused);
        } else {
            assert_eq!(after.state, Paused);
        }
    }
}

#[tokio::test]
async fn sleep_drain_suppresses_ended_and_replays_same_source() {
    let mut rig = Rig::new();
    let p = rig.fading().await;
    p.report(BackendEvent::Eof).await;
    p.report(BackendEvent::Progress(180.)).await;
    p.report(BackendEvent::Drained).await;
    let paused = rig.run(GetSnapshot).await;
    assert_eq!(
        (paused.state, paused.track_id, paused.current_sec),
        (Paused, Some(42), 180.)
    );
    assert_eq!(rig.read_timer().await.mode, Off);
    assert_eq!(rig.states(), [Loading, Playing, Draining, Paused]);
    let replay = rig
        .start(Play {
            expected_generation: 1,
        })
        .await;
    assert_eq!(replay.epoch, 1);
    replay.report(ready()).await;
    let s = rig.run(GetSnapshot).await;
    assert_eq!(
        (s.state, s.current_sec, s.track_id),
        (Playing, 0., Some(42))
    );
}

#[tokio::test]
async fn sleep_revision_and_operation_survive_reset_cancel_and_device_change() {
    let mut rig = Rig::new();
    rig.fading().await;
    let old = rig.read_timer().await;
    let reset = rig.timer(Countdown).await;
    rig.inject(Message::FadeComplete(old.revision, 1)).await;
    rig.timer(Off).await;
    let latest = rig.timer(Countdown).await;
    rig.inject(Message::Deadline(reset.revision)).await;
    assert_eq!(rig.read_timer().await.revision, latest.revision);
    rig.inject(Message::Deadline(latest.revision)).await;
    let fade = rig.read_timer().await;
    rig.inject(Message::FadeComplete(fade.revision, 1)).await;
    assert_eq!(rig.run(GetSnapshot).await.state, Playing);
    rig.run(SetOutputDevice(Some("usb".into()))).await;
    rig.positions.try_recv().unwrap().send(Ok(13000)).unwrap();
    let p = timeout(Duration::from_secs(1), rig.starts.recv())
        .await
        .unwrap()
        .unwrap();
    p.report(ready()).await;
    assert_eq!(rig.read_timer().await, fade);
    rig.inject(Message::FadeComplete(fade.revision, 2)).await;
    assert_eq!(rig.run(GetSnapshot).await.state, Paused);
}

#[tokio::test]
async fn sleep_after_track_survives_seek_but_not_load() {
    let mut rig = Rig::new();
    rig.start(load(1, 42)).await.report(ready()).await;
    let before = rig.timer(AfterCurrentTrack).await;
    rig.start(seek(20)).await;
    assert_eq!(rig.read_timer().await, before);
    rig.start(load(2, 43)).await;
    assert_eq!(rig.read_timer().await.mode, Off);
}

#[tokio::test]
async fn sleep_idle_and_paused_expiry_only_clear_timer() {
    let mut rig = Rig::new();
    for state in [Idle, Paused] {
        if state == Paused {
            rig.start(load(1, 42)).await.report(ready()).await;
            rig.run(Pause {
                expected_generation: 1,
            })
            .await;
        }
        let timer = rig.timer(Countdown).await;
        rig.states();
        rig.inject(Message::Deadline(timer.revision)).await;
        assert_eq!(rig.read_timer().await.mode, Off);
        assert_eq!(rig.run(GetSnapshot).await.state, state);
        assert!(rig.states().is_empty());
    }
}

#[tokio::test]
async fn sleep_invalid_request_preserves_existing_timer() {
    let rig = Rig::new();
    let original = rig.timer(Countdown).await;
    for (mode, minutes) in [
        (Countdown, None),
        (Countdown, Some(0)),
        (Countdown, Some(481)),
        (AfterCurrentTrack, None),
    ] {
        let error = rig
            .engine
            .sleep_timer()
            .request(Some(SleepTimerSetRequest { mode, minutes }))
            .await
            .unwrap_err();
        assert_eq!(error.code, crate::error::ErrorCode::InvalidInput);
        assert_eq!(rig.read_timer().await.revision, original.revision);
    }
}

#[tokio::test]
async fn sleep_cancel_during_fade_keeps_playing_and_late_drain_cannot_skip() {
    let mut rig = Rig::new();
    let pipeline = rig.fading().await;
    let fading = rig.read_timer().await;
    let off = rig.timer(Off).await;
    assert_eq!(off, rig.timer(Off).await);
    rig.inject(Message::FadeComplete(fading.revision, 1)).await;
    assert_eq!(rig.run(GetSnapshot).await.state, Playing);
    rig.timer(AfterCurrentTrack).await;
    pipeline.report(BackendEvent::Eof).await;
    pipeline.report(BackendEvent::Drained).await;
    pipeline
        .report(BackendEvent::Failed(DeviceLost, "retired".into()))
        .await;
    assert_eq!(rig.run(GetSnapshot).await.state, Paused);
    assert_eq!(rig.run(fade(1)).await.state, Idle);
}

#[tokio::test]
async fn sleep_pause_while_switching_retains_ready_metadata() {
    let mut rig = Rig::new();
    rig.fading().await;
    let timer = rig.read_timer().await;
    rig.run(SetOutputDevice(Some("usb".into()))).await;
    rig.inject(Message::FadeComplete(timer.revision, 1)).await;
    assert_eq!(rig.run(GetSnapshot).await.state, Paused);
    rig.positions.try_recv().unwrap().send(Ok(14000)).unwrap();
    let p = timeout(Duration::from_secs(1), rig.starts.recv())
        .await
        .unwrap()
        .unwrap();
    p.report(ready()).await;
    let paused = rig.run(GetSnapshot).await;
    assert_eq!((paused.state, paused.current_sec), (Paused, 14.));
    assert!(paused.signal_path.is_some());
}
