use super::*;
use tokio_util::sync::DropGuard;
use types::{AudioCommand::*, AudioErrorCode::*, AudioPlaybackState::*};

struct Playback {
    waveform: waveform::Gate,
    source: AudioSourceRef,
    lifetime: CancellationToken,
    pipeline: CancellationToken,
    eof_received: bool,
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.waveform.set(false);
        self.lifetime.cancel();
    }
}

pub(super) struct AudioController<B, S> {
    backend: B,
    emit: S,
    tx: mpsc::WeakSender<Message>,
    snapshot: AudioSnapshot,
    active: Option<Playback>,
    preload: Option<DropGuard>,
    waveform_active: bool,
}

impl<B: AudioBackend, S: FnMut(AudioEvent)> AudioController<B, S> {
    pub(super) fn new(backend: B, emit: S, tx: mpsc::WeakSender<Message>) -> Self {
        Self {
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
        }
    }

    pub(super) async fn run(mut self, mut rx: mpsc::Receiver<Message>) {
        while let Some(message) = rx.recv().await {
            match message {
                Message::Command(command, reply) => {
                    let shutdown = matches!(command, Shutdown);
                    let _ = reply.send(self.command(command));
                    if shutdown {
                        break;
                    }
                }
                Message::Report(generation, epoch, event, session) => {
                    let Some(active) = &self.active else { continue };
                    if generation != self.snapshot.generation || epoch != self.snapshot.epoch {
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

    fn command(&mut self, command: AudioCommand) -> Reply {
        match command {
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
                self.active = None;
                let lifetime = CancellationToken::new();
                self.active = Some(Playback {
                    waveform: waveform::Gate::default(),
                    source: source.clone(),
                    pipeline: lifetime.child_token(),
                    lifetime,
                    eof_received: false,
                });
                *s = AudioSnapshot {
                    request_id,
                    generation: s.generation + 1,
                    track_id: Some(source.track_id),
                    desired_playing: auto_play,
                    volume: s.volume,
                    muted: s.muted,
                    waveform_enabled: s.waveform_enabled,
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
                s.epoch += 1;
                self.backend.retire(false);
                let active = self.active.as_mut().ok_or(Superseded)?;
                active.eof_received = false;
                active.pipeline.cancel();
                active.pipeline = active.lifetime.child_token();
                self.start(Seeking, position_ms);
            }
            Play { .. } | Pause { .. } => {
                self.snapshot.desired_playing = matches!(command, Play { .. });
                if matches!(self.snapshot.state, Playing | Paused | Draining) {
                    self.ready();
                }
                self.backend.update(&self.snapshot);
            }
            FadeOutAndStop { duration_ms, .. } => {
                if self.snapshot.state != Stopping {
                    self.snapshot.desired_playing = false;
                    self.state(Stopping, None);
                    self.backend.fade_out(duration_ms);
                }
            }
            Stop { .. } => self.stop(),
            Shutdown => {
                self.preload = None;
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

    fn start(&mut self, state: AudioPlaybackState, start_ms: u64) {
        self.snapshot.current_sec = start_ms as f64 / 1000.0;
        self.state(state, None);
        let active = self.active.as_ref().expect("load or validated seek");
        let pipeline = Pipeline {
            waveform: active.waveform.clone(),
            generation: self.snapshot.generation,
            epoch: self.snapshot.epoch,
            cancel: active.pipeline.clone(),
            tx: self.tx.clone(),
        };
        self.backend
            .start(active.source.clone(), start_ms, pipeline, &self.snapshot);
    }

    fn stop(&mut self) {
        self.backend.retire(false);
        self.active = None;
        let s = &mut self.snapshot;
        s.desired_playing = false;
        s.track_id = None;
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
            BackendEvent::Waveform(frame) => {
                self.waveform_active = frame.active;
                (self.emit)(AudioEvent::Waveform(frame));
            }
            BackendEvent::Ready {
                duration_sec,
                seekable,
            } if matches!(s.state, Loading | Seeking | Buffering) => {
                s.duration_sec = duration_sec.filter(|d| d.is_finite() && *d >= 0.0);
                s.seekable = seekable;
                self.ready();
            }
            BackendEvent::Buffering if !matches!(s.state, Draining | Buffering) => {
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
        }));
    }
}
