use super::*;
use tokio_util::sync::DropGuard;
use types::{AudioCommand::*, AudioErrorCode::*, AudioPlaybackState::*};

struct Playback {
    waveform: waveform::Gate,
    source: AudioSourceRef,
    lifetime: CancellationToken,
    pipeline: CancellationToken,
    eof_received: bool,
    paused_at_end: bool,
    sleep_paused: bool,
    switching: bool,
    started_device: Option<String>,
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.waveform.set(false);
        self.lifetime.cancel();
    }
}

pub(super) struct AudioController<B, S> {
    prepared: Option<(std::sync::Arc<backend::Ticket>, Box<TransitionPlan>)>,
    last_prepare: Option<u64>,
    backend: B,
    emit: S,
    tx: mpsc::WeakSender<Message>,
    snapshot: AudioSnapshot,
    active: Option<Playback>,
    preload: Option<DropGuard>,
    waveform_active: bool,
    timer: SleepTimerSnapshot,
    timer_sink: TimerSink,
    alarm: Option<DropGuard>,
    fade_operation_id: u64,
}

impl<B: AudioBackend, S: FnMut(AudioEvent)> AudioController<B, S> {
    pub(super) fn new(
        backend: B,
        emit: S,
        tx: mpsc::WeakSender<Message>,
        timer_sink: TimerSink,
    ) -> Self {
        Self {
            prepared: None,
            last_prepare: None,
            backend,
            emit,
            tx,
            snapshot: AudioSnapshot {
                volume: 1.0,
                ..Default::default()
            },
            active: None,
            preload: None,
            waveform_active: false,
            timer: Default::default(),
            timer_sink,
            alarm: None,
            fade_operation_id: 0,
        }
    }

    pub(super) async fn run(mut self, mut rx: mpsc::Receiver<Message>) {
        while let Some(message) = rx.recv().await {
            // Reconcile a callback that won before the worker's report arrived.
            self.settle(false);
            match message {
                Message::Prepare(command, plan, reply) => {
                    let _ = reply.send(self.prepare(command, plan));
                }

                Message::Timer(request, reply) => {
                    let result = self.timer_request(request);
                    let _ = reply.send(result);
                }
                Message::Deadline(revision) => self.expire(revision),
                Message::FadeComplete(revision, operation) => {
                    if self.timer.fading
                        && revision == self.timer.revision
                        && operation == self.fade_operation_id
                    {
                        self.pause_for_sleep();
                    }
                }
                Message::Command(command, reply) => {
                    let shutdown = matches!(command, Shutdown);
                    let _ = reply.send(self.command(command));
                    if shutdown {
                        break;
                    }
                }
                Message::Report(generation, epoch, event, session) => {
                    let Some(active) = &self.active else { continue };
                    if active.paused_at_end
                        || generation != self.snapshot.generation
                        || epoch != self.snapshot.epoch
                    {
                        continue;
                    }
                    if matches!(event, BackendEvent::Waveform(_))
                        && (session == 0 || active.waveform.session() != session)
                    {
                        continue;
                    }
                    self.report(event);
                }
            }
        }
    }

    // A dropped guard cancels the wait. A message already queued still has to
    // match the current revision and (for completion) the fade operation.
    fn schedule(&mut self, delay: u64, message: Message) {
        self.alarm = Some(schedule_alarm(delay, self.tx.clone(), message));
    }

    fn commit_timer(&mut self, mut next: SleepTimerSnapshot) {
        self.alarm = None;
        if self.timer.fading {
            self.backend.sleep_fade(None);
        }
        next.revision = self.timer.revision + 1;
        self.timer = next;
        (self.timer_sink)(&self.timer.current());
    }

    fn clear_timer(&mut self) {
        if self.timer.mode != SleepTimerMode::Off {
            self.commit_timer(Default::default());
        }
    }

    fn unbind_track(&mut self) {
        if self.timer.bound_generation.is_some() {
            self.clear_timer();
        }
    }

    fn timer_request(&mut self, request: Option<SleepTimerSetRequest>) -> TimerReply {
        if let Some(request) = request {
            if request.mode == SleepTimerMode::AfterCurrentTrack {
                self.settle(true);
            }
            let generation = self
                .active
                .as_ref()
                .filter(|_| self.snapshot.state != Stopping)
                .map(|_| self.snapshot.generation);
            let next = request.validate(generation)?;
            if next.mode == SleepTimerMode::Off {
                self.clear_timer();
            } else {
                self.commit_timer(next);
                if let Some(end) = self.timer.deadline_unix_ms {
                    self.schedule(
                        end.saturating_sub(now_ms()),
                        Message::Deadline(self.timer.revision),
                    );
                }
            }
        }
        Ok((self.snapshot.clone(), self.timer.current()))
    }

    fn expire(&mut self, revision: u64) {
        if self.timer.revision != revision
            || self.timer.mode != SleepTimerMode::Countdown
            || self.timer.fading
        {
            return;
        }
        if !self.snapshot.desired_playing || self.active.is_none() {
            self.clear_timer();
            return;
        }
        self.settle(true);
        let _ = self.command(FadeOutAndPause {
            expected_generation: self.snapshot.generation,
            operation_id: self.fade_operation_id + 1,
            duration_ms: FADE_MS,
        });
    }

    fn pause_for_sleep(&mut self) {
        self.snapshot.desired_playing = false;
        self.backend.update(&self.snapshot);
        if let Some(active) = &mut self.active {
            // The last callback may already have consumed the final frame.
            active.sleep_paused = true;
        }
        self.clear_timer();
        self.state(Paused, None);
    }

    fn settle(&mut self, revoke: bool) {
        let Some((ticket, _)) = &self.prepared else {
            return;
        };
        if revoke {
            ticket.revoke();
        }
        if !ticket.pending() {
            if ticket.committed() {
                if let Some(ev) = ticket.event() {
                    self.report(ev);
                } else {
                    self.prepared = None;
                }
            } else {
                self.prepared = None;
            }
        }
    }

    fn prepare(&mut self, command: AudioCommand, mut plan: Box<TransitionPlan>) -> Reply {
        let PrepareNext {
            expected_generation,
            expected_epoch,
            prepare_id,
            source,
        } = command
        else {
            return Err(InvalidRange);
        };
        if !self.snapshot.gapless_enabled
            || self.timer.fading
            || self.timer.mode == SleepTimerMode::AfterCurrentTrack
        {
            return Ok(self.snapshot.clone());
        }
        if self.last_prepare == Some(prepare_id)
            || self.snapshot.request_id == u64::MAX
            || self.snapshot.generation != expected_generation
            || self.snapshot.epoch != expected_epoch
            || self.snapshot.state == Stopping
            || !self
                .active
                .as_ref()
                .is_some_and(|p| !p.paused_at_end && !p.switching && !p.sleep_paused)
        {
            return Err(Superseded);
        }
        self.settle(true);
        if self.snapshot.generation != expected_generation {
            return Err(Superseded);
        }
        let token = self
            .active
            .as_ref()
            .ok_or(Superseded)?
            .pipeline
            .child_token();
        let ticket = backend::Ticket::new(prepare_id, source, token);
        plan.from_generation = expected_generation;
        plan.prepare_id = prepare_id;
        self.last_prepare = Some(prepare_id);
        plan.from_track_id = self.snapshot.track_id;
        self.prepared = Some((ticket.clone(), plan));
        self.backend.prepare(ticket);
        Ok(self.snapshot.clone())
    }
    fn command(&mut self, command: AudioCommand) -> Reply {
        match &command {
            Load { request_id, .. } if *request_id > self.snapshot.request_id => self.settle(true),
            Seek {
                expected_generation,
                ..
            }
            | Stop {
                expected_generation,
            }
            | FadeOutAndPause {
                expected_generation,
                ..
            }
            | FadeOutAndStop {
                expected_generation,
                ..
            } if *expected_generation == self.snapshot.generation => self.settle(true),
            SetOutputDevice(id) if *id != self.snapshot.output_device_id => self.settle(true),
            Shutdown | ClearNext | SetGaplessEnabled(false) => self.settle(true),
            _ => {}
        }

        match command {
            PrepareNext { .. } => return self.prepare(command, Box::default()),
            ClearNext => {}
            SetGaplessEnabled(enabled) => self.snapshot.gapless_enabled = enabled,
            Play {
                expected_generation,
            }
            | Pause {
                expected_generation,
            }
            | Seek {
                expected_generation,
                ..
            }
            | Stop {
                expected_generation,
            }
            | FadeOutAndPause {
                expected_generation,
                ..
            }
            | FadeOutAndStop {
                expected_generation,
                ..
            } if self.active.is_none()
                || self.snapshot.generation != expected_generation
                || (self.snapshot.state == Stopping
                    && !matches!(command, Stop { .. } | FadeOutAndStop { .. })) =>
            {
                return Err(Superseded)
            }

            Load {
                request_id,
                source,
                auto_play,
                start_ms,
            } => {
                let s = &mut self.snapshot;
                if s.generation != 0 && request_id <= s.request_id {
                    return Err(Superseded);
                }
                self.backend.retire(true);
                self.unbind_track();
                let s = &mut self.snapshot;
                self.active = None;
                let lifetime = CancellationToken::new();
                self.active = Some(Playback {
                    waveform: waveform::Gate::default(),
                    source: source.clone(),
                    pipeline: lifetime.child_token(),
                    lifetime,
                    eof_received: false,
                    paused_at_end: false,
                    sleep_paused: false,
                    switching: false,
                    started_device: s.output_device_id.clone(),
                });
                *s = AudioSnapshot {
                    request_id,
                    generation: s.generation + 1,
                    track_id: Some(source.track_id),
                    desired_playing: auto_play,
                    output_device_id: s.output_device_id.clone(),
                    volume: s.volume,
                    muted: s.muted,
                    waveform_enabled: s.waveform_enabled,
                    gapless_enabled: s.gapless_enabled,
                    track_fade_enabled: s.track_fade_enabled,
                    eq_preset: s.eq_preset,
                    loudness_normalization: s.loudness_normalization,
                    ..Default::default()
                };
                self.start(Loading, start_ms);
            }
            Seek { position_ms, .. } => {
                let s = &mut self.snapshot;
                if !s.seekable {
                    return Err(SeekUnsupported);
                }
                if s.duration_sec
                    .is_some_and(|d| position_ms as f64 / 1000.0 > d)
                {
                    return Err(InvalidRange);
                }
                self.backend.retire(false);
                if self.timer.fading {
                    self.clear_timer();
                }
                let s = &mut self.snapshot;
                let active = self.active.as_mut().ok_or(Superseded)?;
                active.switching = false;
                Self::reset_pipeline(active, s);
                self.start(Seeking, position_ms);
            }
            SetOutputDevice(id) => {
                let id = id.filter(|v| !v.trim().is_empty());
                if self.snapshot.output_device_id != id {
                    self.snapshot.output_device_id = id;
                    if self.snapshot.seekable
                        && self.snapshot.state != Stopping
                        && !self.active.as_ref().is_some_and(|p| p.paused_at_end)
                    {
                        self.switch_output();
                    }
                }
            }
            Play { .. } | Pause { .. } => {
                let play = matches!(command, Play { .. });
                if !play && self.timer.fading {
                    self.pause_for_sleep();
                    return Ok(self.snapshot.clone());
                }
                if self.timer.fading {
                    self.clear_timer();
                }
                self.snapshot.desired_playing = play;
                if play {
                    let active = self.active.as_mut().ok_or(Superseded)?;
                    active.sleep_paused = false;
                    if active.paused_at_end {
                        self.backend.retire(false);
                        Self::reset_pipeline(active, &mut self.snapshot);
                        self.start(Seeking, 0);
                        self.report(BackendEvent::Progress(0.0));
                        return Ok(self.snapshot.clone());
                    }
                }
                if matches!(self.snapshot.state, Playing | Paused | Draining) {
                    self.ready();
                }
                self.backend.update(&self.snapshot);
            }
            FadeOutAndPause {
                expected_generation,
                operation_id,
                duration_ms,
            } => {
                if self.timer.mode != SleepTimerMode::Countdown
                    || self.timer.fading
                    || operation_id <= self.fade_operation_id
                    || !self.snapshot.desired_playing
                    || duration_ms != FADE_MS
                {
                    return Err(Superseded);
                }
                self.fade_operation_id = operation_id;

                self.backend.sleep_fade(Some(duration_ms));
                self.commit_timer(SleepTimerSnapshot {
                    bound_generation: Some(expected_generation),
                    fading: true,
                    ..self.timer.clone()
                });
                self.schedule(
                    duration_ms,
                    Message::FadeComplete(self.timer.revision, operation_id),
                );
            }
            FadeOutAndStop { duration_ms, .. } => {
                self.unbind_track();
                if self
                    .active
                    .as_ref()
                    .is_some_and(|p| p.switching || p.paused_at_end)
                {
                    self.stop();
                } else if self.snapshot.state != Stopping {
                    self.snapshot.desired_playing = false;
                    self.state(Stopping, None);
                    self.backend.fade_out(duration_ms);
                }
            }
            Stop { .. } => self.stop(),
            Shutdown => {
                self.preload = None;
                self.clear_timer();
                self.stop();
            }
            SetVolume(_)
            | SetMuted(_)
            | SetWaveformEnabled(_)
            | SetTrackFade(_)
            | SetEqPreset(_)
            | SetLoudnessNormalization(_) => {
                match command {
                    SetVolume(v) if (0.0..=1.0).contains(&v) => self.snapshot.volume = v,
                    SetMuted(m) => self.snapshot.muted = m,
                    SetWaveformEnabled(enabled) => self.snapshot.waveform_enabled = enabled,
                    SetTrackFade(f) => self.snapshot.track_fade_enabled = f,
                    SetEqPreset(preset) => self.snapshot.eq_preset = preset,
                    SetLoudnessNormalization(enabled) => {
                        self.snapshot.loudness_normalization = enabled
                    }
                    _ => return Err(InvalidRange),
                }
                self.sync_waveform();
                self.backend.update(&self.snapshot);
            }
            Preload(source) => {
                let cancel = CancellationToken::new();
                self.preload = Some(cancel.clone().drop_guard());
                self.backend.preload(source, cancel);
            }
            ClearPreload => self.preload = None,
            GetSnapshot => {}
        }
        Ok(self.snapshot.clone())
    }

    fn reset_pipeline(active: &mut Playback, snapshot: &mut AudioSnapshot) {
        active.eof_received = false;
        active.paused_at_end = false;
        active.sleep_paused = false;
        active.pipeline.cancel();
        active.pipeline = active.lifetime.child_token();
        snapshot.epoch += 1;
        snapshot.signal_path = None;
    }

    fn switch_output(&mut self) {
        self.settle(true);
        let Some(active) = self.active.as_mut() else {
            return;
        };
        // Coalesce further selections until the retiring stream has stopped.
        if active.switching {
            return;
        }
        let Some(position) = self.backend.retire_for_switch() else {
            return;
        };
        active.switching = true;
        Self::reset_pipeline(active, &mut self.snapshot);
        let pipeline = Self::pipeline(active, &self.snapshot, self.tx.clone());
        self.state(Buffering, None);
        tokio::spawn(async move {
            let result = tokio::select! {
                _ = pipeline.cancel.cancelled() => return,
                result = position => result.unwrap_or(Err(DeviceUnavailable)),
            };
            let event = match result {
                Ok(ms) => BackendEvent::ResumeOutput(ms),
                Err(e) => BackendEvent::Failed(e, format!("Output switch failed ({e:?})")),
            };
            pipeline.report(event).await;
        });
    }

    fn pipeline(
        active: &Playback,
        snapshot: &AudioSnapshot,
        tx: mpsc::WeakSender<Message>,
    ) -> Pipeline {
        Pipeline {
            waveform: active.waveform.clone(),
            generation: snapshot.generation,
            epoch: snapshot.epoch,
            cancel: active.pipeline.clone(),
            tx,
        }
    }

    fn start(&mut self, state: AudioPlaybackState, start_ms: u64) {
        self.snapshot.current_sec = start_ms as f64 / 1000.0;
        if state != Buffering || self.snapshot.state != Buffering {
            self.state(state, None);
        }
        let Some(active) = self.active.as_mut() else {
            return;
        };
        let pipeline = Self::pipeline(active, &self.snapshot, self.tx.clone());
        active.started_device = self.snapshot.output_device_id.clone();
        self.backend
            .start(active.source.clone(), start_ms, pipeline, &self.snapshot);
    }

    fn stop(&mut self) {
        self.backend.retire(false);
        self.unbind_track();
        self.active = None;
        let s = &mut self.snapshot;
        s.desired_playing = false;
        s.track_id = None;
        s.signal_path = None;
        s.current_sec = 0.0;
        s.duration_sec = None;
        s.seekable = false;
        if s.state != Idle {
            self.state(Idle, None);
        }
    }

    fn ready(&mut self) {
        let eof = self.active.as_ref().is_some_and(|p| p.eof_received);
        let next = if self.snapshot.desired_playing {
            if eof {
                Draining
            } else {
                Playing
            }
        } else {
            Paused
        };
        if self.snapshot.state != next {
            self.state(next, None);
        }
    }

    fn report(&mut self, event: BackendEvent) {
        let s = &mut self.snapshot;
        if s.state == Stopping {
            if matches!(
                event,
                BackendEvent::Faded | BackendEvent::Failed(..) | BackendEvent::Drained
            ) {
                self.stop();
            }
            return;
        }
        match event {
            BackendEvent::TrackTransitioned {
                prepare_id,
                info,
                signal_path,
            } => {
                if !self
                    .prepared
                    .as_ref()
                    .is_some_and(|(t, _)| t.id == prepare_id)
                {
                    return;
                }
                let Some(active) = &mut self.active else {
                    return;
                };
                let Some((ticket, plan)) = self.prepared.take() else {
                    return;
                };
                active.source = ticket.source.clone();
                active.eof_received = false;
                active.sleep_paused = false;
                s.generation += 1;
                s.request_id += 1;
                s.epoch = 0;
                s.event_seq = 1;
                s.track_id = Some(active.source.track_id);
                s.current_sec = 0.;
                s.duration_sec = info.duration.filter(|v| v.is_finite() && *v >= 0.);
                s.seekable = info.seekable;
                s.signal_path = Some(signal_path);
                s.state = if s.desired_playing { Playing } else { Paused };
                (self.emit)(AudioEvent::Transitioned(Box::new((*plan, s.clone()))));
                self.state(self.snapshot.state, None);
            }

            BackendEvent::Waveform(frame) => {
                self.waveform_active = frame.active;
                (self.emit)(AudioEvent::Waveform(frame));
            }
            BackendEvent::Ready {
                duration_sec,
                seekable,
                signal_path,
            } if matches!(s.state, Loading | Seeking | Buffering) || s.signal_path.is_none() => {
                s.duration_sec = duration_sec.filter(|d| d.is_finite() && *d >= 0.0);
                s.seekable = seekable;
                s.signal_path = Some(signal_path);
                // Selection may have changed during the initial probe.
                if seekable
                    && self
                        .active
                        .as_ref()
                        .is_some_and(|p| p.started_device != s.output_device_id)
                {
                    self.switch_output();
                } else {
                    self.ready();
                }
            }
            BackendEvent::ResumeOutput(ms) => {
                if let Some(p) = self.active.as_mut().filter(|p| p.switching) {
                    p.switching = false;
                    let state = if s.state == Paused { Paused } else { Buffering };
                    self.start(state, ms);
                }
            }
            BackendEvent::Reconnecting => {
                if let Some((t, _)) = self.prepared.take() {
                    t.revoke();
                }
                s.signal_path = None;
                if let Some(p) = self.active.as_mut() {
                    p.eof_received = false;
                }
                self.state(Buffering, None);
            }
            BackendEvent::Buffering
                if s.desired_playing && !matches!(s.state, Draining | Buffering) =>
            {
                self.state(Buffering, None)
            }
            BackendEvent::Progress(current_sec)
                if current_sec.is_finite() && current_sec >= 0.0 =>
            {
                s.current_sec = current_sec;
                s.event_seq += 1;
                (self.emit)(AudioEvent::Progress(AudioProgressEvent {
                    request_id: s.request_id,
                    generation: s.generation,
                    epoch: s.epoch,
                    event_seq: s.event_seq,
                    current_sec,
                    duration_sec: s.duration_sec,
                }));
            }
            // Latch EOF independently so Draining can pause and resume cleanly without losing Drained.
            BackendEvent::Eof => {
                if let Some(active) = self.active.as_mut() {
                    active.eof_received = true;
                }
                if self.snapshot.desired_playing && self.snapshot.state != Draining {
                    self.state(Draining, None);
                }
            }
            BackendEvent::Drained if self.active.as_ref().is_some_and(|p| p.eof_received) => {
                let bound = self.timer.bound_generation == Some(s.generation);
                if bound || self.active.as_ref().is_some_and(|p| p.sleep_paused) {
                    if let Some(active) = &mut self.active {
                        active.paused_at_end = true;
                        active.eof_received = false;
                        active.pipeline.cancel();
                    }
                    self.backend.retire(false);
                    if bound {
                        self.pause_for_sleep();
                    }
                    return;
                }
                self.active = None;
                let s = &mut self.snapshot;
                s.desired_playing = false;
                s.seekable = false;
                self.state(Ended, None);
            }
            BackendEvent::Failed(code, message) => {
                self.active = None;
                s.desired_playing = false;
                s.seekable = false;
                self.unbind_track();
                self.state(Error, Some((code, message)));
            }
            _ => {}
        }
    }

    fn sync_waveform(&mut self) {
        let s = &self.snapshot;
        let enabled = s.waveform_enabled
            && !s.muted
            && s.desired_playing
            && matches!(s.state, Playing | Draining);
        if let Some(active) = &self.active {
            active.waveform.set(enabled);
        }
        if !enabled && self.waveform_active {
            self.waveform_active = false;
            (self.emit)(AudioEvent::Waveform(AudioWaveformEvent::default()));
        }
    }

    fn state(&mut self, state: AudioPlaybackState, error: Option<(AudioErrorCode, String)>) {
        if matches!(state, Ended | Error | Idle) {
            if let Some((t, _)) = self.prepared.take() {
                t.revoke();
            }
        }
        if matches!(state, Ended | Error) {
            self.snapshot.signal_path = None;
        }
        self.snapshot.state = state;
        self.sync_waveform();
        let s = &mut self.snapshot;
        s.event_seq += 1;
        let (error_code, message) = error.unzip();
        (self.emit)(AudioEvent::State(AudioStateEvent {
            request_id: s.request_id,
            generation: s.generation,
            epoch: s.epoch,
            event_seq: s.event_seq,
            state,
            error_code,
            message,
            signal_path: s.signal_path.clone(),
            output_device_id: s.output_device_id.clone(),
        }));
    }
}
