//! One FIFO for native transports. Never await network or disk I/O in the audio sink.
use rand::seq::SliceRandom;
use std::{collections::HashSet, sync::atomic::Ordering};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{mpsc, oneshot};
use tracing::warn;

use super::types::{AudioCommand, AudioPlaybackState, AudioSnapshot, AudioSourceRef};
use crate::{
    commands::{AppState, TrackMediaMeta},
    infra::{hibernate::MAIN_WINDOW_LABEL, state_store::PlaybackSnapshot},
    netease::models::Track,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Toggle,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    Ended(u64),
}

enum Job {
    Transport(std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>),
    Barrier(oneshot::Sender<()>),
}

pub struct Coordinator(mpsc::UnboundedSender<Job>);

impl Coordinator {
    pub fn new() -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel();
        tauri::async_runtime::spawn(async move {
            while let Some(job) = rx.recv().await {
                match job {
                    Job::Transport(task) => task.await,
                    Job::Barrier(done) => {
                        let _ = done.send(());
                    }
                }
            }
        });
        Self(tx)
    }

    // Bootstrap must not read the old queue while an accepted skip is resolving.
    pub async fn flush(&self) {
        let (done, wait) = oneshot::channel();
        if self.0.send(Job::Barrier(done)).is_ok() {
            let _ = wait.await;
        }
    }

    fn enqueue(&self, app: &AppHandle, action: Action) {
        let app = app.clone();
        self.submit(async move {
            if let Some(state) = app.try_state::<AppState>() {
                execute(&state, action).await;
            }
        });
    }

    fn submit(&self, task: impl std::future::Future<Output = ()> + Send + 'static) {
        if self.0.send(Job::Transport(Box::pin(task))).is_err() {
            warn!("Background playback coordinator unavailable");
        }
    }
}

fn background(app: &AppHandle, state: &AppState) -> bool {
    state.hibernate.is_hibernated() || app.get_webview_window(MAIN_WINDOW_LABEL).is_none()
}

pub fn handle_ended(app: &AppHandle, generation: u64) -> bool {
    let Some(state) = app.try_state::<AppState>() else {
        return false;
    };
    if background(app, &state) || !state.hibernate.is_main_ready() {
        state.background.enqueue(app, Action::Ended(generation));
        return true;
    }
    false
}

pub fn handle_media_action(app: &AppHandle, action: &str) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    if state.is_quitting.load(Ordering::SeqCst) {
        return;
    }
    let command = match action {
        "toggle" => Action::Toggle,
        "next" => Action::Next,
        "previous" => Action::Previous,
        "play" => Action::Play,
        "pause" => Action::Pause,
        "stop" => Action::Stop,
        _ => return,
    };
    if background(app, &state) {
        state.background.enqueue(app, command);
    } else {
        forward(app, &state, action);
    }
}

fn forward(app: &AppHandle, state: &AppState, action: &str) {
    if state
        .hibernate
        .queue_media_action_if_not_ready(true, action)
    {
        let _ = app.emit("aria://media-control", serde_json::json!({"action":action}));
    }
}

fn candidates(s: &PlaybackSnapshot, action: Action, fm: bool) -> Vec<usize> {
    let n = s.queue.len();
    let current = usize::try_from(s.current_index).ok().filter(|&i| i < n);
    let previous = action == Action::Previous;
    let replay = matches!(action, Action::Play | Action::Toggle)
        || (matches!(action, Action::Ended(_)) && s.play_mode == "loopOne");
    let mut indices = Vec::new();
    if previous {
        let end = current.unwrap_or(n);
        indices.extend((0..end).rev().chain((end..n).rev()));
    } else {
        let start = current.map_or(0, |i| i + 1);
        indices.extend(start..n);
        if !fm || s.play_mode == "shuffle" {
            indices.extend(0..start);
        }
        if s.play_mode == "shuffle" {
            indices.shuffle(&mut rand::thread_rng());
            if let Some(i) = current {
                indices.sort_by_key(|&j| s.queue[j].id == s.queue[i].id);
            }
        }
        if replay {
            if let Some(i) = current {
                indices.retain(|&j| j != i);
                indices.insert(0, i);
            }
        }
    }
    indices.retain(|&i| s.queue[i].playable);
    indices
}

fn append_fm(queue: &mut Vec<Track>, fresh: Vec<Track>) -> Vec<usize> {
    let mut ids: HashSet<_> = queue.iter().map(|t| t.id).collect();
    let start = queue.len();
    queue.extend(fresh.into_iter().filter(|t| t.playable && ids.insert(t.id)));
    (start..queue.len()).collect()
}

async fn execute(state: &AppState, action: Action) {
    use AudioPlaybackState::*;
    if state.is_quitting.load(Ordering::SeqCst) {
        return;
    }
    let _transport = state.transport_lock.lock().await;
    let Ok(s) = state.audio.execute(AudioCommand::GetSnapshot).await else {
        return;
    };
    let expected_generation = s.generation;
    let inactive = matches!(s.state, Idle | Ended | Error);
    let command = match action {
        Action::Ended(g) if g != s.generation || s.state != Ended => return,
        Action::Toggle | Action::Play if inactive => None,
        Action::Toggle if s.desired_playing => Some(AudioCommand::Pause {
            expected_generation,
        }),
        Action::Toggle | Action::Play => Some(AudioCommand::Play {
            expected_generation,
        }),
        Action::Pause => Some(AudioCommand::Pause {
            expected_generation,
        }),
        Action::Stop => Some(AudioCommand::Stop {
            expected_generation,
        }),
        Action::Previous if s.current_sec > 4.0 && s.seekable => {
            if state.seek_track(expected_generation, 0).await.is_ok() {
                state.hibernate.update_snapshot_time(0.0);
            }
            return;
        }
        _ => None,
    };
    if let Some(command) = command {
        let _ = state.audio.execute(command).await;
        return;
    }
    advance(state, action, &s).await;
}

async fn advance(state: &AppState, action: Action, s: &AudioSnapshot) {
    let Some(request_id) = s.request_id.checked_add(1) else {
        return;
    };
    let mut playback = state.state_store.get_playback_snapshot();
    let settings = state.state_store.get_settings();
    let fm = state.hibernate.is_fm_mode();
    if matches!(action, Action::Ended(_)) {
        let Some(track) = playback
            .queue
            .get(playback.current_index as usize)
            .filter(|t| Some(t.id) == s.track_id)
            .cloned()
        else {
            return;
        };
        let history = state.local_history.clone();
        if !matches!(
            tokio::task::spawn_blocking(move || history.record(track)).await,
            Ok(Ok(_))
        ) {
            warn!("Cannot record completed background track");
        }
    }
    let mut pending = candidates(&playback, action, fm).into_iter();
    let mut trials = 0;
    let mut failures = 0;
    loop {
        if state.is_quitting.load(Ordering::SeqCst) {
            return;
        }
        let index = match pending.next() {
            Some(i) => i,
            None if fm && action != Action::Previous => {
                let Ok(fresh) = state.netease.get_personal_fm().await else {
                    return;
                };
                pending = append_fm(&mut playback.queue, fresh).into_iter();
                let Some(i) = pending.next() else { return };
                i
            }
            None => return,
        };
        let track = &playback.queue[index];
        let mut resolved = match state
            .resolver
            .resolve(track, settings.preferred_quality)
            .await
        {
            Ok(source) => source,
            Err(_) => {
                failures += 1;
                if failures >= 3 {
                    warn!("Background playback stopped after three resolution failures");
                    return;
                }
                continue;
            }
        };
        failures = 0;
        if resolved.metadata.is_trial && settings.skip_trial_tracks {
            trials += 1;
            if trials >= 6 {
                warn!("Background playback stopped after six trial tracks");
                return;
            }
            continue;
        }
        if state.is_quitting.load(Ordering::SeqCst) {
            return;
        }
        resolved.metadata.source_name = state.resolver.name().to_owned();
        let m = &resolved.metadata;
        let source = AudioSourceRef {
            track_id: m.track_id,
            quality_key: m.quality_key.clone(),
            is_trial: m.is_trial,
            trial_start_ms: m.trial_start_ms,
            trial_end_ms: m.trial_end_ms,
        };
        let meta = TrackMediaMeta {
            title: track.name.clone(),
            artist: Some(
                track
                    .artists
                    .iter()
                    .map(|a| a.name.as_str())
                    .collect::<Vec<_>>()
                    .join(" / "),
            ),
            album: Some(track.album.name.clone()),
            cover_url: Some(track.cover_url.clone()),
            duration_ms: Some(track.duration_ms),
        }
        .cleaned(None);
        // Keep the current engine instance if the atomic disk write fails.
        playback.current_index = index as i32;
        let store = state.state_store.clone();
        if !matches!(
            tokio::task::spawn_blocking(move || store.save_playback_snapshot(playback)).await,
            Ok(Ok(()))
        ) {
            warn!("Cannot persist background playback queue");
            return;
        }
        // transport_lock excludes other loads from GetSnapshot through this point.
        state.cache.register_stream(resolved);
        if state
            .load_track(request_id, source, meta, true, 0)
            .await
            .is_ok()
        {
            state.hibernate.update_snapshot_time(0.0);
        } else {
            warn!("Audio controller rejected background load");
        }
        return;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::listening_history::LocalHistoryStore,
        infra::{
            audio::{AudioBackend, AudioEvent, BackendEvent, NativeAudioEngine, Pipeline},
            auth_store::AuthStore,
            cache::CacheManager,
            hibernate::HibernateController,
            smtc::Timeline,
            state_store::StateStore,
        },
        netease::{
            client::NeteaseClient,
            models::{AlbumRef, NeteaseError, QualityLevel, ResolvedTrackSource},
            resolver::TrackResolver,
        },
    };
    use std::{
        path::PathBuf,
        sync::{atomic::AtomicUsize, Arc, Weak},
    };
    use tokio_util::sync::CancellationToken;

    fn track(id: u64) -> Track {
        Track {
            id,
            name: format!("Song {id}"),
            artists: vec![],
            album: AlbumRef {
                id,
                name: "Test".into(),
                cover_url: String::new(),
            },
            duration_ms: 60000,
            cover_url: String::new(),
            playable: true,
            is_vip: false,
            max_quality: QualityLevel::Lossless,
        }
    }

    #[test]
    fn modes_skip_unplayable_wrap_and_refill_without_duplicates() {
        let mut s = PlaybackSnapshot {
            queue: vec![track(1), track(2), track(3), track(1)],
            current_index: 0,
            ..Default::default()
        };
        s.queue[1].playable = false;
        assert_eq!(candidates(&s, Action::Next, false), [2, 3, 0]);
        s.current_index = 3;
        assert_eq!(candidates(&s, Action::Next, false)[0], 0);
        assert!(candidates(&s, Action::Next, true).is_empty());
        s.play_mode = "loopOne".into();
        assert_eq!(candidates(&s, Action::Ended(1), false)[0], 3);
        s.play_mode = "shuffle".into();
        assert_eq!(candidates(&s, Action::Next, false)[0], 2);
        assert_eq!(
            append_fm(&mut s.queue, vec![track(3), track(4), track(4)]),
            [4]
        );
    }

    #[derive(Default)]
    struct Resolver {
        calls: AtomicUsize,
        fail: bool,
        trial: bool,
    }

    #[async_trait::async_trait]
    impl TrackResolver for Resolver {
        fn name(&self) -> &'static str {
            "mock"
        }
        async fn resolve(
            &self,
            t: &Track,
            quality: QualityLevel,
        ) -> Result<ResolvedTrackSource, NeteaseError> {
            assert_eq!(quality, QualityLevel::Lossless);
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.fail {
                return Err(NeteaseError::TrackUnavailable);
            }
            let mut source = crate::netease::parser::parse_resolved_audio_item(
                t.id,
                &serde_json::json!({"url":"https://m8.music.126.net/test.flac"}),
            )?;
            source.metadata.is_trial = self.trial;
            Ok(source)
        }
    }

    struct Backend(mpsc::UnboundedSender<Pipeline>);
    impl AudioBackend for Backend {
        fn start(&mut self, _: AudioSourceRef, _: u64, p: Pipeline, _: &AudioSnapshot) {
            self.0.send(p).unwrap();
        }
        fn update(&mut self, _: &AudioSnapshot) {}
        fn fade_out(&mut self, _: u64) {}
        fn preload(&mut self, _: AudioSourceRef, _: CancellationToken) {}
    }

    struct Rig {
        dir: PathBuf,
        state: Arc<AppState>,
        starts: mpsc::UnboundedReceiver<Pipeline>,
    }
    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
    fn submit(state: &Arc<AppState>, action: Action) {
        let owner = state.clone();
        state
            .background
            .submit(async move { execute(&owner, action).await });
    }
    impl Rig {
        fn new(resolver: Arc<Resolver>) -> Self {
            let dir = std::env::temp_dir().join(format!("aria-bg-{}", rand::random::<u128>()));
            let store = StateStore::load(dir.clone());
            store
                .save_playback_snapshot(PlaybackSnapshot {
                    queue: (1..=9).map(track).collect(),
                    current_index: 0,
                    ..Default::default()
                })
                .unwrap();
            store
                .save_settings(crate::infra::state_store::AppSettings {
                    skip_trial_tracks: true,
                    ..Default::default()
                })
                .unwrap();
            let (tx, starts) = mpsc::unbounded_channel();
            let state = Arc::new_cyclic(|weak: &Weak<AppState>| {
                let owner = weak.clone();
                let mut timeline = Timeline::default();
                let audio = NativeAudioEngine::new(Backend(tx), move |event| {
                    if let AudioEvent::State(e) = event {
                        let state = owner.upgrade().unwrap();
                        state.sync_media_state(&mut timeline, &e);
                        state.hibernate.sync_audio_state(e.state);
                        if e.state == AudioPlaybackState::Ended {
                            submit(&state, Action::Ended(e.generation));
                        }
                    }
                });
                AppState {
                    local_history: LocalHistoryStore::load(dir.clone()),
                    netease: NeteaseClient::new(false, None, None).unwrap(),
                    resolver,
                    auth_store: AuthStore::new(dir.clone()),
                    cache: CacheManager::new(dir.clone(), 64, 64),
                    state_store: store,
                    hibernate: HibernateController::new(),
                    audio,
                    smtc: Default::default(),
                    background: Coordinator::new(),
                    active_track_meta: Default::default(),
                    active_resolved_audio: Default::default(),
                    transport_lock: Default::default(),
                    active_track_name: Default::default(),
                    last_normal_geometry: Default::default(),
                    settings_write_lock: Default::default(),
                    is_quitting: Default::default(),
                }
            });
            state.hibernate.mark_hibernated(true);
            Self { dir, state, starts }
        }
        async fn snapshot(&self) -> AudioSnapshot {
            self.state
                .audio
                .execute(AudioCommand::GetSnapshot)
                .await
                .unwrap()
        }
        async fn key(&self, action: Action) -> AudioSnapshot {
            submit(&self.state, action);
            self.state.background.flush().await;
            self.snapshot().await
        }
        async fn ready(&mut self) -> Pipeline {
            let p = self.starts.try_recv().unwrap();
            p.report(BackendEvent::Ready {
                duration_sec: Some(60.0),
                seekable: true,
            })
            .await;
            assert_eq!(self.snapshot().await.state, AudioPlaybackState::Playing);
            p
        }
    }

    #[tokio::test]
    async fn ended_advances_once_and_persists_history_and_metadata() {
        let mut rig = Rig::new(Default::default());
        let first = rig.key(Action::Play).await;
        let p = rig.ready().await;
        p.report(BackendEvent::Eof).await;
        p.report(BackendEvent::Drained).await;
        rig.snapshot().await;
        let next = rig.key(Action::Ended(first.generation)).await;
        assert_eq!(next.request_id, first.request_id + 1);
        assert_eq!(next.track_id, Some(2));
        assert!(next.desired_playing);
        assert_eq!(next.current_sec, 0.0);
        assert_eq!(
            StateStore::load(rig.dir.clone())
                .get_playback_snapshot()
                .current_index,
            1
        );
        assert_eq!(
            LocalHistoryStore::load(rig.dir.clone()).snapshot().unwrap()[0].id,
            1
        );
        assert_eq!(
            rig.state.active_track_name.lock().unwrap().as_deref(),
            Some("Song 2")
        );
        assert_eq!(
            rig.state
                .active_resolved_audio
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .track_id,
            2
        );
    }

    #[tokio::test]
    async fn native_keys_toggle_seek_skip_and_stop_without_window() {
        use AudioPlaybackState::*;
        let mut rig = Rig::new(Default::default());
        assert_eq!(rig.key(Action::Toggle).await.track_id, Some(1));
        rig.ready().await;
        rig.state
            .audio
            .execute(AudioCommand::SetWaveformEnabled(true))
            .await
            .unwrap();
        assert!(rig.state.audio.disable_waveform());
        let playing = rig.snapshot().await;
        assert!(!playing.waveform_enabled);
        assert_eq!(playing.state, Playing);
        assert_eq!(rig.key(Action::Toggle).await.state, Paused);
        assert_eq!(rig.key(Action::Toggle).await.state, Playing);
        assert_eq!(rig.key(Action::Next).await.track_id, Some(2));
        let p = rig.ready().await;
        p.report(BackendEvent::Progress(4.001)).await;
        let seek = rig.key(Action::Previous).await;
        assert_eq!(
            (seek.track_id, seek.current_sec, seek.epoch),
            (Some(2), 0.0, 1)
        );
        let p = rig.ready().await;
        p.report(BackendEvent::Progress(4.0)).await;
        assert_eq!(rig.key(Action::Previous).await.track_id, Some(1));
        submit(&rig.state, Action::Next);
        assert_eq!(rig.key(Action::Next).await.track_id, Some(3));
        assert_eq!(rig.key(Action::Stop).await.state, Idle);
        assert!(rig.state.active_resolved_audio.lock().unwrap().is_none());
        assert!(rig.state.hibernate.is_hibernated());
    }

    #[tokio::test]
    async fn resolution_limits_leave_queue_unchanged() {
        for (fail, limit) in [(true, 3), (false, 6)] {
            let resolver = Arc::new(Resolver {
                fail,
                trial: !fail,
                ..Default::default()
            });
            let rig = Rig::new(resolver.clone());
            assert_eq!(rig.key(Action::Next).await.state, AudioPlaybackState::Idle);
            assert_eq!(resolver.calls.load(Ordering::SeqCst), limit);
            assert_eq!(
                rig.state.state_store.get_playback_snapshot().current_index,
                0
            );
        }
    }
}
