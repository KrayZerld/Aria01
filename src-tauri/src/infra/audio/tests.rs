use super::*;
use tokio::time::{timeout, Duration};
use types::{AudioCommand::*, AudioErrorCode::*, AudioPlaybackState::*};

struct Mock {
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
    fn fade_out(&mut self, duration_ms: u64) {
        assert_eq!(duration_ms, 200);
    }
    fn preload(&mut self, _: AudioSourceRef, cancel: CancellationToken) {
        self.preloads.send(cancel).unwrap();
    }
}

struct Rig {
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
        let (tx, events) = mpsc::unbounded_channel();
        let (start_tx, starts) = mpsc::unbounded_channel();
        let (preload_tx, preloads) = mpsc::unbounded_channel();
        let engine = NativeAudioEngine::new(
            Mock {
                starts: start_tx,
                preloads: preload_tx,
            },
            move |event| {
                tx.send(event).unwrap();
            },
        );
        Self {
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
        while let Ok(AudioEvent::State(e)) = self.events.try_recv() {
            states.push(e.state);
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
            AudioEvent::Waveform(_) => panic!("waveform disabled"),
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
