//! One FIFO for native transports. Never await network or disk I/O in the audio sink.
use rand::seq::SliceRandom;
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::Ordering,
};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{mpsc, oneshot};
use tracing::warn;

use super::types::{
    AudioCommand, AudioPlaybackState, AudioSnapshot, AudioSourceRef, AudioStateEvent,
};
use super::types::{AudioProgressEvent, AudioTransitionEvent, TransitionPlan};
use crate::error::AppError;
use crate::infra::hibernate::{HibernateController, HibernateSnapshot, WakeupPayload};
use crate::{
    commands::{AppState, TrackMediaMeta},
    infra::{
        hibernate::MAIN_WINDOW_LABEL,
        state_store::{PlaybackSnapshot, ShuffleSnapshot},
    },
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

enum Phase {
    Background,
    Adopting {
        ended: Option<Box<AudioStateEvent>>,
        saved: Option<HibernateSnapshot>,
    },
    Foreground,
}

struct Gate {
    seq: u64,
    committed_generation: u64,
    attempt: Option<(u64, u64)>,
    pending: Vec<AudioTransitionEvent>,

    phase: Phase,
    lifecycle: u64,
}

pub struct Coordinator {
    jobs: mpsc::UnboundedSender<Job>,
    gate: std::sync::Mutex<Gate>,
}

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
        Self {
            jobs: tx,
            gate: std::sync::Mutex::new(Gate {
                phase: Phase::Background,
                lifecycle: 0,
                seq: 0,
                committed_generation: 0,
                attempt: None,
                pending: Vec::new(),
            }),
        }
    }

    fn gate(&self) -> std::sync::MutexGuard<'_, Gate> {
        self.gate.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn commit(
        &self,
        state: &AppState,
        plan: TransitionPlan,
        snapshot: AudioSnapshot,
    ) -> Option<AudioTransitionEvent> {
        let mut gate = self.gate();
        let track_id = snapshot.track_id?;
        if gate.committed_generation >= snapshot.generation
            || plan.from_generation.checked_add(1) != Some(snapshot.generation)
        {
            return None;
        }
        let old = state.state_store.get_playback_snapshot();
        let mut playback = plan.candidate.unwrap_or_else(|| old.clone());

        if plan.target_index == Some(playback.queue.len()) {
            if let Some(track) = plan.track.as_ref().filter(|t| t.id == track_id) {
                playback.queue.push(track.clone());
            }
        }
        let target_index = plan
            .target_index
            .filter(|&i| playback.queue.get(i).is_some_and(|t| t.id == track_id));
        if let Some(index) = target_index {
            select_candidate(&mut playback, index);
            state.state_store.commit_transition(playback.clone());
        }
        let next = plan
            .track
            .or_else(|| target_index.map(|i| playback.queue[i].clone()));
        let mut active = state
            .active_track_meta
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let completed = active
            .track
            .take()
            .or_else(|| old.queue.get(old.current_index as usize).cloned())
            .filter(|track| Some(track.id) == plan.from_track_id);
        active.meta = plan
            .track_meta
            .or_else(|| next.as_ref().map(media_meta))
            .unwrap_or_default();
        active.track = next;
        if active.meta.duration_ms.is_none() {
            active.meta.duration_ms = snapshot.duration_sec.map(|d| (d * 1000.) as u64);
        }
        *state
            .active_track_name
            .lock()
            .unwrap_or_else(|e| e.into_inner()) =
            (!active.meta.title.is_empty()).then(|| active.meta.title.clone());
        *state
            .active_resolved_audio
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = plan.resolved.clone();
        state.smtc.update_metadata(active.meta.clone());
        drop(active);
        state.hibernate.update_snapshot_time(0.);
        let history = state.local_history.clone();
        let store = state.state_store.clone();
        self.submit(async move {
            let _ = tokio::task::spawn_blocking(move || {
                if target_index.is_some() && store.flush_transition().is_err() {
                    warn!("Cannot flush transitioned queue");
                }
                if let Some(track) = completed {
                    if history.record(track).is_err() {
                        warn!("Cannot record completed track");
                    }
                }
            })
            .await;
        });
        gate.seq += 1;
        gate.committed_generation = snapshot.generation;
        let event = AudioTransitionEvent {
            transition_seq: gate.seq,
            prepare_id: plan.prepare_id,
            from_generation: plan.from_generation,
            to_generation: snapshot.generation,
            track_id,
            target_index,
            snapshot,
            playback_snapshot: target_index.map(|_| playback),
            resolved_audio: plan.resolved,
        };
        match &mut gate.phase {
            Phase::Foreground => Some(event),
            Phase::Adopting { saved, .. } => {
                if let Some(saved) = saved {
                    saved.current_time_sec = 0.;
                }
                gate.pending.push(event);
                None
            }
            Phase::Background => None,
        }
    }
    // Serialize admission and FIFO submission. Never hold this lock across an await.
    fn route_ended(&self, event: &AudioStateEvent, enqueue: impl FnOnce(Action)) -> bool {
        match &mut self.gate().phase {
            Phase::Background => enqueue(Action::Ended(event.generation)),
            Phase::Adopting { ended, .. } => *ended = Some(Box::new(event.clone())),
            Phase::Foreground => return false,
        }
        true
    }

    pub(crate) async fn consume_wakeup(&self, state: &AppState) -> Result<WakeupPayload, AppError> {
        let lifecycle = {
            let mut gate = self.gate();
            if matches!(gate.phase, Phase::Adopting { .. }) {
                return Err(AppError::invalid_input("主窗口正在接管播放"));
            }
            // Close admission before the barrier so no skip can slip behind it.
            gate.phase = Phase::Adopting {
                ended: None,
                saved: None,
            };
            gate.lifecycle
        };
        self.flush().await;
        loop {
            let _transport = state.transport_lock.lock().await;
            let seq = self.gate().seq;
            // Both snapshots must describe the same controller transition.
            let (audio, sleep_timer) = state
                .sleep_timer
                .request(None)
                .await
                .map(|(audio, timer)| (Some(audio), timer))
                .unwrap_or_default();
            {
                let mut gate = self.gate();
                if lifecycle != gate.lifecycle {
                    return Err(AppError::invalid_input("主窗口已销毁"));
                }
                if seq != gate.seq {
                    continue;
                }
                gate.pending.clear();
                let Phase::Adopting { ended, saved } = &mut gate.phase else {
                    return Err(AppError::invalid_input("播放交接已结束"));
                };
                // A snapshot already including Ended would cause the frontend to
                // discard its replay by eventSeq. Finish that skip before adoption.
                if let Some(s) = &audio {
                    if ended
                        .as_ref()
                        .is_some_and(|e| e.generation != s.generation || e.epoch != s.epoch)
                    {
                        *ended = None;
                    }
                }
                if !audio
                    .as_ref()
                    .is_some_and(|s| s.state == AudioPlaybackState::Ended && ended.is_some())
                {
                    let mut wakeup = state.hibernate.consume_wakeup();
                    wakeup.transition_seq = seq;
                    *saved = wakeup.hibernate_snapshot.clone();
                    wakeup.playback_snapshot = Some(state.state_store.get_playback_snapshot());
                    wakeup.active_resolved_audio = state
                        .active_resolved_audio
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    wakeup.sleep_timer = sleep_timer;
                    wakeup.audio_snapshot = audio;
                    return Ok(wakeup);
                }
                *ended = None;
            }
            if let Some(snapshot) = audio {
                advance(state, Action::Ended(snapshot.generation), &snapshot).await;
            }
        }
    }

    pub(crate) fn finish_adoption(&self, app: &AppHandle) {
        if let Some(event) = self.foreground_with(|event| {
            let _ = app.emit("aria://audio-transitioned", event);
        }) {
            if let Err(err) = app.emit("aria://audio-state", &event) {
                warn!("Cannot replay Ended to main window: {err}");
                self.enqueue(app, Action::Ended(event.generation));
            }
        }
    }

    fn foreground(&self) -> Option<AudioStateEvent> {
        self.foreground_with(|_| {})
    }
    fn foreground_with(
        &self,
        mut emit: impl FnMut(&AudioTransitionEvent),
    ) -> Option<AudioStateEvent> {
        let mut gate = self.gate();
        // A delayed ready from a destroyed WebView must not undo rollback.
        if !matches!(gate.phase, Phase::Adopting { .. }) {
            return None;
        }
        if let Phase::Adopting { ended, .. } = std::mem::replace(&mut gate.phase, Phase::Foreground)
        {
            for event in gate.pending.drain(..) {
                emit(&event);
            }
            return ended.map(|event| *event);
        }
        None
    }

    pub(crate) fn rollback(&self, app: &AppHandle, hibernate: &HibernateController) {
        self.resume_background(hibernate, |action| self.enqueue(app, action));
    }

    fn resume_background(&self, hibernate: &HibernateController, enqueue: impl FnOnce(Action)) {
        let mut gate = self.gate();
        gate.pending.clear();
        gate.attempt = None;
        gate.lifecycle = gate.lifecycle.wrapping_add(1);
        if let Phase::Adopting { ended, saved } =
            std::mem::replace(&mut gate.phase, Phase::Background)
        {
            if let Some(snapshot) = saved {
                hibernate.restore_if_missing(snapshot);
            }
            if let Some(event) = ended {
                enqueue(Action::Ended(event.generation));
            }
        }
    }

    // Bootstrap must not read the old queue while an accepted skip is resolving.
    pub async fn flush(&self) {
        let (done, wait) = oneshot::channel();
        if self.jobs.send(Job::Barrier(done)).is_ok() {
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
        if self.jobs.send(Job::Transport(Box::pin(task))).is_err() {
            warn!("Background playback coordinator unavailable");
        }
    }
}

fn background(app: &AppHandle, state: &AppState) -> bool {
    state.hibernate.is_hibernated() || app.get_webview_window(MAIN_WINDOW_LABEL).is_none()
}

pub fn handle_ended(app: &AppHandle, event: &AudioStateEvent) -> bool {
    let Some(state) = app.try_state::<AppState>() else {
        return false;
    };
    state
        .background
        .route_ended(event, |action| state.background.enqueue(app, action))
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
        let gate = state.background.gate();
        if matches!(gate.phase, Phase::Background) {
            state.background.enqueue(app, command);
            return;
        }
    }
    forward(app, &state, action);
}

fn forward(app: &AppHandle, state: &AppState, action: &str) {
    if state
        .hibernate
        .queue_media_action_if_not_ready(true, action)
    {
        let _ = app.emit("aria://media-control", serde_json::json!({"action":action}));
    }
}

fn shuffle_candidates(
    s: &mut PlaybackSnapshot,
    current: Option<usize>,
    previous: bool,
    replay: bool,
) -> Vec<usize> {
    let n = s.queue.len();
    let mut seen = HashSet::new();
    if s.queue_keys.len() != n
        || s.queue_keys
            .iter()
            .any(|key| key.is_empty() || !seen.insert(key))
    {
        s.queue_keys = (0..n).map(|i| format!("bg-{i}")).collect();
        s.shuffle_state = None;
    }
    let playable: HashMap<_, _> = s
        .queue_keys
        .iter()
        .enumerate()
        .filter(|(i, _)| s.queue[*i].playable)
        .map(|(i, key)| (key, i))
        .collect();
    let current = current.filter(|&i| s.queue[i].playable);
    let valid = s.shuffle_state.as_ref().filter(|deck| {
        let mut unique = HashSet::new();
        deck.order_keys.len() == playable.len()
            && current.is_some_and(|i| deck.order_keys.get(deck.cursor) == Some(&s.queue_keys[i]))
            && deck
                .order_keys
                .iter()
                .all(|key| playable.contains_key(key) && unique.insert(key))
    });
    if let Some(deck) = valid {
        let indices: Vec<_> = if previous {
            deck.order_keys[..deck.cursor]
                .iter()
                .rev()
                .map(|k| playable[k])
                .collect()
        } else {
            deck.order_keys[deck.cursor + usize::from(!replay)..]
                .iter()
                .map(|k| playable[k])
                .collect()
        };
        if !indices.is_empty() {
            return indices;
        }
    }

    // Anchor the first deck at the current track. At a round boundary all keys re-enter.
    let anchor = current.filter(|_| valid.is_none());
    let mut indices: Vec<_> = playable
        .values()
        .copied()
        .filter(|&i| Some(i) != anchor)
        .collect();
    indices.shuffle(&mut rand::thread_rng());
    if let Some(i) = current {
        // Only constrain the first pick. Pinning the current key to the end
        // would make the same track finish every subsequent round.
        if let Some(pos) = indices
            .iter()
            .position(|&j| s.queue[j].id != s.queue[i].id)
            .or_else(|| indices.iter().position(|&j| j != i))
        {
            indices.swap(0, pos);
        }
    }
    let mut order_keys: Vec<_> = indices.iter().map(|&i| s.queue_keys[i].clone()).collect();
    if let Some(i) = anchor {
        order_keys.insert(0, s.queue_keys[i].clone());
        if replay || indices.is_empty() {
            indices.insert(0, i);
        }
    }
    if previous {
        order_keys.reverse();
    }
    s.shuffle_state = Some(ShuffleSnapshot {
        order_keys,
        cursor: 0,
    });
    indices
}

fn select_candidate(s: &mut PlaybackSnapshot, index: usize) {
    s.current_index = index as i32;
    if let Some(deck) = &mut s.shuffle_state {
        if let Some(cursor) = deck
            .order_keys
            .iter()
            .position(|key| Some(key) == s.queue_keys.get(index))
        {
            deck.cursor = cursor;
        } else {
            s.shuffle_state = None;
        }
    }
}

fn candidates(s: &mut PlaybackSnapshot, action: Action, fm: bool) -> Vec<usize> {
    let n = s.queue.len();
    let current = usize::try_from(s.current_index).ok().filter(|&i| i < n);
    let previous = action == Action::Previous;
    let replay = matches!(action, Action::Play | Action::Toggle)
        || (matches!(action, Action::Ended(_)) && s.play_mode == "loopOne");
    if s.play_mode == "shuffle" {
        return shuffle_candidates(s, current, previous, replay);
    }
    let mut indices = Vec::new();
    if previous {
        let end = current.unwrap_or(n);
        indices.extend((0..end).rev().chain((end..n).rev()));
    } else {
        let start = current.map_or(0, |i| i + 1);
        indices.extend(start..n);
        if !fm {
            indices.extend(0..start);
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

pub(crate) fn maybe_prepare(app: &AppHandle, p: &AudioProgressEvent) {
    if !p.duration_sec.is_some_and(|d| d - p.current_sec <= 12.) {
        return;
    }
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let key = (p.generation, p.epoch);
    {
        let mut gate = state.background.gate();
        if !matches!(gate.phase, Phase::Background) || gate.attempt == Some(key) {
            return;
        }
        gate.attempt = Some(key);
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let Some(state) = app.try_state::<AppState>() else {
            return;
        };
        let Ok((s, timer)) = state.sleep_timer.request(None).await else {
            return;
        };
        if (s.generation, s.epoch) != key
            || !s.gapless_enabled
            || !s.desired_playing
            || timer.fading
            || timer.mode == super::SleepTimerMode::AfterCurrentTrack
        {
            let mut gate = state.background.gate();
            if gate.attempt == Some(key) {
                gate.attempt = None;
            }
            return;
        }
        resolve_candidate(&state, Action::Ended(s.generation), &s, true).await;
    });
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

    let Ok(current) = state.audio.execute(AudioCommand::ClearNext).await else {
        return;
    };
    advance(state, action, &current).await;
}

fn media_meta(track: &Track) -> TrackMediaMeta {
    TrackMediaMeta {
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
    .cleaned(None)
}
async fn advance(state: &AppState, action: Action, s: &AudioSnapshot) {
    resolve_candidate(state, action, s, false).await;
}
async fn resolve_candidate(state: &AppState, action: Action, s: &AudioSnapshot, prepare: bool) {
    let Some(request_id) = s.request_id.checked_add(1) else {
        return;
    };
    let mut playback = state.state_store.get_playback_snapshot();
    let settings = state.state_store.get_settings();
    let fm = state.hibernate.is_fm_mode();

    if prepare
        && playback
            .queue
            .get(playback.current_index as usize)
            .map(|track| track.id)
            != s.track_id
    {
        return;
    }
    if !prepare && matches!(action, Action::Ended(_)) {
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
    let mut pending = candidates(&mut playback, action, fm).into_iter();
    // A short tail can consist entirely of trials or failed resolutions.
    // Allow one rollover, without resolving the same entries twice.
    let mut rollover = playback.play_mode == "shuffle"
        && pending.len() > 0
        && pending.len() < playback.queue.iter().filter(|t| t.playable).count();
    let mut attempted = HashSet::new();
    let mut trials = 0;
    let mut failures = 0;
    loop {
        if state.is_quitting.load(Ordering::SeqCst) {
            return;
        }
        let index = match pending.next() {
            Some(i) => i,
            None if rollover => {
                rollover = false;
                playback.shuffle_state = None;
                pending = candidates(&mut playback, action, fm).into_iter();
                continue;
            }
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
        if !attempted.insert(index) {
            continue;
        }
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

        let meta = media_meta(track);
        if prepare {
            // Serialize only final admission. Manual skips may replace the
            // queue while the resolver is waiting on network I/O.
            let _transport = state.transport_lock.lock().await;
            let Ok(live) = state.audio.execute(AudioCommand::GetSnapshot).await else {
                return;
            };
            if (live.generation, live.epoch) != (s.generation, s.epoch)
                || !live.gapless_enabled
                || !live.desired_playing
            {
                return;
            }
            let gate_ok = {
                let gate = state.background.gate();
                matches!(gate.phase, Phase::Background)
                    && gate.attempt == Some((s.generation, s.epoch))
            };
            if !gate_ok {
                return;
            }
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1 << 52);
            let prepare_id = NEXT.fetch_add(1, Ordering::Relaxed);
            let plan = TransitionPlan {
                from_track_id: s.track_id,
                prepare_id,
                from_generation: s.generation,
                target_index: Some(index),
                track_meta: Some(meta),
                track: Some(track.clone()),
                resolved: Some(resolved.metadata.clone()),
                candidate: Some(playback),
            };
            state.cache.register_stream(resolved);
            let _ = state
                .audio
                .prepare(
                    AudioCommand::PrepareNext {
                        expected_generation: s.generation,
                        expected_epoch: s.epoch,
                        prepare_id,
                        source,
                    },
                    plan,
                )
                .await;
            return;
        }
        // Keep the current engine instance if the atomic disk write fails.
        select_candidate(&mut playback, index);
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
    fn shared_shuffle_steps_rewinds_and_reshuffles() {
        let mut s = PlaybackSnapshot {
            queue: (1..=4).map(track).collect(),
            queue_keys: ["a", "b", "c", "d"].map(String::from).into(),
            current_index: 0,
            play_mode: "shuffle".into(),
            shuffle_state: Some(ShuffleSnapshot {
                order_keys: ["a", "d", "b", "c"].map(String::from).into(),
                cursor: 0,
            }),
            ..Default::default()
        };
        for (action, index, cursor) in [
            (Action::Next, 3, 1),
            (Action::Ended(1), 1, 2),
            (Action::Previous, 3, 1),
            (Action::Next, 1, 2),
            (Action::Next, 2, 3),
        ] {
            let chosen = candidates(&mut s, action, false)[0];
            assert_eq!(chosen, index);
            select_candidate(&mut s, chosen);
            assert_eq!(s.shuffle_state.as_ref().unwrap().cursor, cursor);
        }
        let fresh = candidates(&mut s, Action::Next, false);
        assert_ne!(fresh[0], 2);
        assert_eq!(fresh.iter().collect::<HashSet<_>>().len(), 4);
        select_candidate(&mut s, fresh[0]);
        assert_eq!(s.shuffle_state.unwrap().cursor, 0);
    }

    #[test]
    fn modes_skip_unplayable_wrap_and_refill_without_duplicates() {
        let mut s = PlaybackSnapshot {
            queue: vec![track(1), track(2), track(3), track(1)],
            current_index: 0,
            ..Default::default()
        };
        s.queue[1].playable = false;
        assert_eq!(candidates(&mut s, Action::Next, false), [2, 3, 0]);
        s.current_index = 3;
        assert_eq!(candidates(&mut s, Action::Next, false)[0], 0);
        assert!(candidates(&mut s, Action::Next, true).is_empty());
        s.play_mode = "loopOne".into();
        assert_eq!(candidates(&mut s, Action::Ended(1), false)[0], 3);
        s.play_mode = "shuffle".into();
        assert_eq!(candidates(&mut s, Action::Next, false)[0], 2);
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

    struct Backend(mpsc::UnboundedSender<Pipeline>, mpsc::UnboundedSender<u64>);
    impl AudioBackend for Backend {
        fn prepare(&mut self, ticket: Arc<super::super::backend::Ticket>) {
            self.1.send(ticket.id).unwrap();
        }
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
        plans: mpsc::UnboundedReceiver<u64>,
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
            let (tickets, plans) = mpsc::unbounded_channel();
            let state = Arc::new_cyclic(|weak: &Weak<AppState>| {
                let owner = weak.clone();
                let mut timeline = Timeline::default();
                let audio = NativeAudioEngine::new(Backend(tx, tickets), move |event| {
                    if let AudioEvent::Transitioned(commit) = event {
                        let state = owner.upgrade().unwrap();
                        let (plan, snapshot) = *commit;
                        state.background.commit(&state, plan, snapshot);
                        return;
                    }

                    if let AudioEvent::State(e) = event {
                        let state = owner.upgrade().unwrap();
                        state.sync_media_state(&mut timeline, &e);
                        state.hibernate.sync_audio_state(e.state);
                        if e.state == AudioPlaybackState::Ended {
                            state
                                .background
                                .route_ended(&e, |action| submit(&state, action));
                        }
                    }
                });
                AppState {
                    local_history: LocalHistoryStore::load(dir.clone()),
                    netease: NeteaseClient::new(false, None, None).unwrap(),
                    resolver,
                    auth: Default::default(),
                    auth_store: AuthStore::new(dir.clone()),
                    cache: CacheManager::new(dir.clone(), 64, 64),
                    state_store: store,
                    hibernate: HibernateController::new(),
                    sleep_timer: audio.sleep_timer(),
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
            Self {
                dir,
                state,
                starts,
                plans,
            }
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
                signal_path: Default::default(),
                duration_sec: Some(60.0),
                seekable: true,
            })
            .await;
            assert_eq!(self.snapshot().await.state, AudioPlaybackState::Playing);
            p
        }
    }

    #[tokio::test]
    async fn wakeup_keeps_full_shuffle_after_skip_beyond_disk_window() {
        let mut rig = Rig::new(Default::default());
        let keys: Vec<_> = (1..=500).map(|i| format!("k{i}")).collect();
        let mut order = keys.clone();
        order.swap(1, 499);
        rig.state
            .state_store
            .save_playback_snapshot(PlaybackSnapshot {
                queue: (1..=500).map(track).collect(),
                current_index: 0,
                queue_keys: keys,
                play_mode: "shuffle".into(),
                shuffle_state: Some(ShuffleSnapshot {
                    order_keys: order,
                    cursor: 0,
                }),
                ..Default::default()
            })
            .unwrap();
        rig.key(Action::Play).await;
        rig.ready().await;
        assert_eq!(rig.key(Action::Next).await.track_id, Some(500));
        let wake = rig
            .state
            .background
            .consume_wakeup(&rig.state)
            .await
            .unwrap();
        let json = serde_json::to_value(&wake).unwrap();
        let snap = &json["playbackSnapshot"];
        assert_eq!(snap["currentIndex"], 499);
        assert_eq!(snap["queueKeys"][499], "k500");
        assert_eq!(snap["shuffleState"]["orderKeys"][1], "k500");
        assert_eq!(snap["shuffleState"]["cursor"], 1);
        assert_eq!(json["pendingMediaActions"], serde_json::json!([]));
    }

    #[tokio::test]
    async fn sleep_after_track_blocks_background_and_adopting_skip() {
        use crate::infra::sleep_timer::{SleepTimerMode, SleepTimerSetRequest};
        for adopting in [false, true] {
            let mut rig = Rig::new(Default::default());
            rig.key(Action::Play).await;
            let pipeline = rig.ready().await;
            let state = rig.state.clone();
            let bg = &state.background;
            let (_, timer) = state
                .sleep_timer
                .request(Some(SleepTimerSetRequest {
                    mode: SleepTimerMode::AfterCurrentTrack,
                    minutes: None,
                }))
                .await
                .unwrap();
            if adopting {
                let wake = bg.consume_wakeup(&state).await.unwrap();
                assert_eq!(wake.sleep_timer, timer);
                assert_eq!(
                    serde_json::to_value(wake).unwrap()["sleepTimer"]["mode"],
                    "afterCurrentTrack"
                );
            }
            pipeline.report(BackendEvent::Eof).await;
            pipeline.report(BackendEvent::Progress(60.)).await;
            pipeline.report(BackendEvent::Drained).await;
            assert_eq!(rig.snapshot().await.state, AudioPlaybackState::Paused);
            bg.flush().await;
            assert_eq!(rig.snapshot().await.track_id, Some(1));
            if !adopting {
                let wake = bg.consume_wakeup(&state).await.unwrap();
                assert_eq!(wake.sleep_timer.mode, SleepTimerMode::Off);
                assert_eq!(wake.playback_snapshot.unwrap().current_index, 0);
            }
            assert!(bg.foreground().is_none());
            let replay = rig.key(Action::Play).await;
            assert_eq!((replay.track_id, replay.current_sec), (Some(1), 0.));
            rig.ready().await;
        }
    }

    #[tokio::test]
    async fn gapless_adoption_snapshot_replay_and_rollback() {
        for timing in 0..3 {
            let mut rig = Rig::new(Default::default());
            rig.key(Action::Play).await;
            let pipeline = rig.ready().await;
            let state = rig.state.clone();
            let bg = &state.background;
            let s = rig.snapshot().await;
            bg.gate().attempt = Some((s.generation, s.epoch));
            resolve_candidate(&state, Action::Ended(s.generation), &s, true).await;
            let id = rig.plans.try_recv().unwrap();
            assert_eq!(state.state_store.get_playback_snapshot().current_index, 0);
            assert!(state.local_history.snapshot().unwrap().is_empty());
            let transition = move || async move {
                for _ in 0..2 {
                    pipeline
                        .report(BackendEvent::TrackTransitioned {
                            prepare_id: id,
                            info: super::super::decoder::Info {
                                duration: Some(60.),
                                seekable: true,
                                source_format: "flac",
                                source_sample_rate: Some(44100),
                                source_channels: Some(2),
                            },
                            signal_path: Default::default(),
                        })
                        .await;
                }
            };
            let wake = if timing == 0 {
                let (go, wait) = oneshot::channel();
                bg.submit(async move {
                    wait.await.unwrap();
                    transition().await;
                });
                let (w, ()) =
                    tokio::join!(biased;bg.consume_wakeup(&state),async{go.send(()).unwrap()});
                w.unwrap()
            } else {
                let w = bg.consume_wakeup(&state).await.unwrap();
                transition().await;
                w
            };
            let included = timing == 0;
            assert_eq!(
                serde_json::to_value(&wake).unwrap()["transitionSeq"],
                u64::from(included)
            );
            assert_eq!(
                wake.audio_snapshot.unwrap().track_id,
                Some(if included { 2 } else { 1 })
            );
            assert_eq!(
                wake.active_resolved_audio.unwrap().track_id,
                if included { 2 } else { 1 }
            );
            assert_eq!(
                wake.playback_snapshot.unwrap().current_index,
                i32::from(included)
            );
            assert_eq!(rig.snapshot().await.generation, 2);
            bg.flush().await;
            assert_eq!(bg.gate().seq, 1);
            assert_eq!(
                state
                    .local_history
                    .snapshot()
                    .unwrap()
                    .iter()
                    .map(|t| t.id)
                    .collect::<Vec<_>>(),
                [1]
            );
            assert_eq!(state.state_store.get_playback_snapshot().current_index, 1);
            if timing == 2 {
                bg.resume_background(&state.hibernate, |a| submit(&state, a));
                assert_eq!(rig.key(Action::Next).await.track_id, Some(3));
            } else {
                let mut seen = Vec::new();
                for _ in 0..2 {
                    bg.foreground_with(|event| seen.push(event.transition_seq));
                }
                assert_eq!(seen, if included { vec![] } else { vec![1] });
            }
        }
    }

    #[tokio::test]
    async fn ended_during_flush_is_processed_before_snapshot() {
        let mut rig = Rig::new(Default::default());
        rig.key(Action::Play).await;
        let pipeline = rig.ready().await;
        let state = rig.state.clone();
        let bg = &state.background;
        let (release, wait) = oneshot::channel();
        bg.submit(async move {
            wait.await.unwrap();
            pipeline.report(BackendEvent::Eof).await;
            pipeline.report(BackendEvent::Drained).await;
        });
        // Poll adoption first, then let the already admitted job drain the track.
        let (payload, ()) =
            tokio::join!(biased; bg.consume_wakeup(&state), async { release.send(()).unwrap() });
        let wakeup = payload.unwrap();
        assert_eq!(wakeup.audio_snapshot.unwrap().track_id, Some(2));
        assert_eq!(wakeup.playback_snapshot.unwrap().current_index, 1);
        assert_eq!(wakeup.active_resolved_audio.unwrap().track_id, 2);
        assert!(bg.foreground().is_none());
    }

    #[tokio::test]
    async fn adoption_flushes_accepted_skip_then_replays_ended_once_or_rolls_back() {
        for destroyed in [false, true] {
            let mut rig = Rig::new(Default::default());
            rig.key(Action::Play).await;
            rig.ready().await;
            submit(&rig.state, Action::Next);
            let state = rig.state.clone();
            let bg = &state.background;
            let wakeup = bg.consume_wakeup(&state).await.unwrap();
            let json = serde_json::to_value(&wakeup).unwrap();
            assert_eq!(json["playbackSnapshot"]["queue"][1]["id"], 2);
            let playback = wakeup.playback_snapshot.unwrap();
            let audio = wakeup.audio_snapshot.unwrap();
            assert_eq!(playback.queue[playback.current_index as usize].id, 2);
            assert_eq!(audio.track_id, Some(2));
            assert_eq!(wakeup.active_resolved_audio.unwrap().track_id, 2);
            let p = rig.ready().await;
            p.report(BackendEvent::Eof).await;
            p.report(BackendEvent::Drained).await;
            assert_eq!(rig.snapshot().await.state, AudioPlaybackState::Ended);
            bg.flush().await;
            assert_eq!(rig.snapshot().await.generation, audio.generation);
            assert_eq!(state.state_store.get_playback_snapshot().current_index, 1);
            if destroyed {
                bg.resume_background(&state.hibernate, |action| submit(&state, action));
                bg.flush().await;
                assert_eq!(rig.snapshot().await.track_id, Some(3));
                assert_eq!(state.state_store.get_playback_snapshot().current_index, 2);
            } else {
                let event = bg.foreground().unwrap();
                assert_eq!(event.generation, audio.generation);
                assert_eq!(event.state, AudioPlaybackState::Ended);
                assert!(event.event_seq > audio.event_seq);
                assert!(!bg.route_ended(&event, |_| panic!("foreground skip")));
            }
            assert!(bg.foreground().is_none());
            if destroyed {
                assert!(matches!(bg.gate().phase, Phase::Background));
            }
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
