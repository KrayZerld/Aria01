import { listen } from "@tauri-apps/api/event";
import { tauriApi } from "@/services/tauriApi";
import type {
  AudioCommandResult,
  AudioErrorCode,
  AudioProgressEvent,
  AudioSnapshot,
  AudioSourceRef,
  AudioStateEvent,
  AudioTransitionEvent,
  AudioWaveformEvent,
  EqPreset,
  Track,
  TrackMediaMeta,
} from "@/types/music";

export interface AudioEngineCallbacks {
  onTimeUpdate: (currentSec: number, durationSec: number) => void;
  onEnded: () => void;
  onError: (
    message: string,
    code?: AudioErrorCode,
    desiredPlaying?: boolean
  ) => void;
  onStateChange: (playing: boolean) => void;
  onTransitioned?: (event: AudioTransitionEvent) => void;
}

export interface WaveformSample {
  active: boolean;
  peak: number;
  rms: number;
}

/**
 * Platform-agnostic playback engine interface backed by the native Rust audio pipeline.
 */
export interface IAudioEngine {
  load(
    source: AudioSourceRef,
    autoPlay: boolean,
    startAtSec?: number,
    trackMeta?: TrackMediaMeta | string
  ): Promise<void>;
  play(): Promise<void>;
  pause(): void;
  stop(): void;
  fadeOutAndStop(): Promise<void>;
  seek(seconds: number): Promise<void>;
  setVolume(volume: number): void;
  setMuted(muted: boolean): void;
  setEqPreset(preset: EqPreset): void;
  setTrackFadeEnabled(enabled: boolean): void;
  setGaplessEnabled?(enabled: boolean): void;
  setLoudnessNormalization(enabled: boolean): void;
  preload(source: AudioSourceRef): void;
  clearPreload(): void;
  prepareNext?(params: {
    source: AudioSourceRef;
    targetIndex?: number | null;
    trackMeta?: TrackMediaMeta | null;
    track?: Track | null;
  }): void;
  clearNext?(): void;
  adoptTransitionSeq?(seq: number): void;
  getPlaybackContext?(): { generation: number; epoch: number };
  getCurrentTime(): number;
  getDuration(): number;
  syncSnapshot?(): Promise<AudioSnapshot | null>;
  adoptSnapshot?(snapshot: AudioSnapshot): void;
  setWaveformEnabled?(enabled: boolean): void;
  sampleWaveform?(out: Float32Array): WaveformSample;
  setCallbacks(callbacks: AudioEngineCallbacks): void;
  dispose(): void;
}

const DEFAULT_TRACK_FADE_OUT_MS = 180;

export class RustAudioEngine implements IAudioEngine {
  private callbacks: AudioEngineCallbacks | null = null;
  private currentGeneration = 0;
  private confirmedGeneration = 0;
  private currentEpoch = 0;
  private activeRequestId = 0;
  private lastEventSeq = 0;
  private lastTransitionSeq = 0;
  private prepareIdSeq = 0;
  private pendingFutureEvents = new Map<
    number,
    { progress?: AudioProgressEvent; state?: AudioStateEvent }
  >();
  private currentTimeSec = 0;
  private durationSec = 0;
  private playing = false;
  private desiredPlaying = false;
  private trackFadeEnabled = true;
  private disposed = false;
  private unlistenProgress: (() => void) | null = null;
  private unlistenState: (() => void) | null = null;
  private unlistenTransition: (() => void) | null = null;
  private unlistenWaveform: (() => void) | null = null;
  private coreListenersReady: Promise<boolean> | null = null;
  private waveformListenerReady: Promise<void> | null = null;
  private initialSyncPromise: Promise<AudioSnapshot | null> | null = null;
  private transportInFlight: Promise<void> | null = null;
  private desiredWaveformEnabled = false;
  private confirmedWaveformEnabled: boolean | null = null;
  private waveformSyncInFlight = false;
  private waveformActive = false;
  private waveformPeak = 0;
  private waveformRms = 0;
  private waveformSamples = new Float32Array(128);
  private pendingFadeWaiter: {
    generation: number;
    resolve: () => void;
    timer: ReturnType<typeof setTimeout>;
  } | null = null;

  constructor() {
    this.ensureListeners();
  }

  private ensureCoreListeners(): Promise<boolean> {
    if (this.coreListenersReady) return this.coreListenersReady;
    if (this.disposed) return Promise.resolve(false);

    this.coreListenersReady = Promise.allSettled([
      listen<AudioProgressEvent>("aria://audio-progress", (event) => {
        this.handleProgressEvent(event.payload);
      }),
      listen<AudioStateEvent>("aria://audio-state", (event) => {
        this.handleStateEvent(event.payload);
      }),
      listen<AudioTransitionEvent>("aria://audio-transitioned", (event) => {
        this.handleTransitionEvent(event.payload);
      }),
    ]).then((results) => {
      const [progressRes, stateRes, transitionRes] = results;
      const allOk =
        progressRes.status === "fulfilled" &&
        stateRes.status === "fulfilled" &&
        transitionRes.status === "fulfilled";

      if (this.disposed || !allOk) {
        if (progressRes.status === "fulfilled") progressRes.value();
        if (stateRes.status === "fulfilled") stateRes.value();
        if (transitionRes.status === "fulfilled") transitionRes.value();
        if (!allOk) {
          this.coreListenersReady = null;
        }
        return false;
      }

      this.unlistenProgress = progressRes.value;
      this.unlistenState = stateRes.value;
      this.unlistenTransition = transitionRes.value;
      return true;
    });

    return this.coreListenersReady;
  }

  private ensureWaveformListener(): Promise<void> {
    if (this.waveformListenerReady) return this.waveformListenerReady;
    if (this.disposed) return Promise.resolve();

    this.waveformListenerReady = listen<AudioWaveformEvent>(
      "aria://audio-waveform",
      (event) => {
        this.handleWaveformEvent(event.payload);
      }
    )
      .then((unWaveform) => {
        if (this.disposed) {
          unWaveform();
        } else {
          this.unlistenWaveform = unWaveform;
        }
      })
      .catch(() => {
        // Optional waveform channel failure must never block core playback events
        this.waveformListenerReady = null;
      });

    return this.waveformListenerReady;
  }

  private async ensureListeners(): Promise<boolean> {
    const coreOk = await this.ensureCoreListeners();
    void this.ensureWaveformListener();
    return coreOk;
  }

  private resolveFadeWaiter(generation?: number): void {
    const waiter = this.pendingFadeWaiter;
    if (!waiter) return;
    if (generation !== undefined && waiter.generation !== generation) return;
    clearTimeout(waiter.timer);
    this.pendingFadeWaiter = null;
    waiter.resolve();
  }

  private acceptEvent(
    requestId: number,
    generation: number,
    eventSeq: number,
    epoch?: number
  ): boolean {
    if (this.disposed) return false;
    if (requestId < this.activeRequestId) return false;
    if (this.currentGeneration > 0 && generation < this.currentGeneration) {
      return false;
    }
    if (generation > this.currentGeneration) {
      this.currentGeneration = generation;
      this.currentEpoch = epoch ?? 0;
      this.lastEventSeq = 0;
    } else if (epoch !== undefined && epoch > this.currentEpoch) {
      this.currentEpoch = epoch;
    }
    if (eventSeq <= this.lastEventSeq) return false;
    this.lastEventSeq = eventSeq;
    return true;
  }

  /** Exposed for unit testing native waveform event handling deterministically */
  handleWaveformEvent(payload: AudioWaveformEvent): void {
    if (this.disposed || !this.desiredWaveformEnabled) return;
    if (!payload.active || !payload.samples || payload.samples.length === 0) {
      this.waveformActive = false;
      this.waveformPeak = 0;
      this.waveformRms = 0;
      this.waveformSamples.fill(0);
      return;
    }

    const src = payload.samples;
    const dst = this.waveformSamples;
    if (src.length === dst.length) {
      for (let i = 0; i < dst.length; i++) {
        const v = src[i];
        dst[i] = Number.isFinite(v) ? Math.max(-1, Math.min(1, v)) : 0;
      }
    } else {
      const scale = src.length / dst.length;
      for (let i = 0; i < dst.length; i++) {
        const v = src[Math.min(src.length - 1, Math.floor(i * scale))];
        dst[i] = Number.isFinite(v) ? Math.max(-1, Math.min(1, v)) : 0;
      }
    }
    this.waveformPeak = Number.isFinite(payload.peak)
      ? Math.max(0, payload.peak)
      : 0;
    this.waveformRms = Number.isFinite(payload.rms)
      ? Math.max(0, payload.rms)
      : 0;
    this.waveformActive = true;
  }

  /** Exposed for unit testing native event handling deterministically */
  handleProgressEvent(payload: AudioProgressEvent): void {
    if (this.disposed) return;
    if (payload.requestId < this.activeRequestId) return;
    if (
      this.confirmedGeneration > 0 &&
      payload.generation > this.confirmedGeneration
    ) {
      const slot = this.pendingFutureEvents.get(payload.generation) ?? {};
      if (!slot.progress || payload.eventSeq > slot.progress.eventSeq) {
        slot.progress = payload;
        this.pendingFutureEvents.set(payload.generation, slot);
      }
      return;
    }
    if (
      !this.acceptEvent(
        payload.requestId,
        payload.generation,
        payload.eventSeq,
        payload.epoch
      )
    ) {
      return;
    }
    if (this.confirmedGeneration === 0 && payload.generation > 0) {
      this.confirmedGeneration = payload.generation;
    }
    this.currentTimeSec = Number.isFinite(payload.currentSec)
      ? Math.max(0, payload.currentSec)
      : 0;
    if (
      payload.durationSec !== null &&
      Number.isFinite(payload.durationSec) &&
      payload.durationSec > 0
    ) {
      this.durationSec = payload.durationSec;
    }
    this.callbacks?.onTimeUpdate(this.currentTimeSec, this.durationSec);
  }

  /** Exposed for unit testing native event handling deterministically */
  handleStateEvent(payload: AudioStateEvent): void {
    if (this.disposed) return;
    if (payload.requestId < this.activeRequestId) return;
    if (
      this.confirmedGeneration > 0 &&
      payload.generation > this.confirmedGeneration
    ) {
      const slot = this.pendingFutureEvents.get(payload.generation) ?? {};
      if (!slot.state || payload.eventSeq > slot.state.eventSeq) {
        slot.state = payload;
        this.pendingFutureEvents.set(payload.generation, slot);
      }
      return;
    }
    if (
      !this.acceptEvent(
        payload.requestId,
        payload.generation,
        payload.eventSeq,
        payload.epoch
      )
    ) {
      return;
    }
    if (this.confirmedGeneration === 0 && payload.generation > 0) {
      this.confirmedGeneration = payload.generation;
    }

    switch (payload.state) {
      case "Playing":
      case "Draining":
        this.desiredPlaying = true;
        if (!this.playing) {
          this.playing = true;
          this.callbacks?.onStateChange(true);
        }
        break;
      case "Paused":
        this.desiredPlaying = false;
        if (this.playing) {
          this.playing = false;
          this.callbacks?.onStateChange(false);
        }
        break;
      case "Idle":
        this.desiredPlaying = false;
        this.resolveFadeWaiter(payload.generation);
        if (this.playing) {
          this.playing = false;
          this.callbacks?.onStateChange(false);
        }
        break;
      case "Stopping":
        this.desiredPlaying = false;
        if (this.playing) {
          this.playing = false;
          this.callbacks?.onStateChange(false);
        }
        break;
      case "Ended":
        this.desiredPlaying = false;
        this.resolveFadeWaiter(payload.generation);
        if (this.playing) {
          this.playing = false;
          this.callbacks?.onStateChange(false);
        }
        this.callbacks?.onEnded();
        break;
      case "Error": {
        const code = payload.errorCode ?? undefined;
        if (code === "Superseded") {
          this.resolveFadeWaiter(payload.generation);
          break;
        }
        const intentBeforeError = this.desiredPlaying;
        this.desiredPlaying = false;
        this.resolveFadeWaiter(payload.generation);
        if (this.playing) {
          this.playing = false;
          this.callbacks?.onStateChange(false);
        }
        // Active-generation Cancelled still terminates the Rust pipeline (P1-02):
        // forward to Store so UI and resolvedAudio reset cleanly without getting stuck.
        this.callbacks?.onError(
          payload.message?.trim() || "音频解码或播放失败",
          code,
          intentBeforeError
        );
        break;
      }
      case "Loading":
      case "Buffering":
      case "Seeking":
        break;
    }
  }

  private pruneFutureEvents(upToGeneration: number): void {
    for (const gen of this.pendingFutureEvents.keys()) {
      if (gen <= upToGeneration) {
        this.pendingFutureEvents.delete(gen);
      }
    }
  }

  private replayPendingEvents(generation: number): void {
    const buffered = this.pendingFutureEvents.get(generation);
    this.pruneFutureEvents(generation);
    if (!buffered) return;
    const events: (AudioProgressEvent | AudioStateEvent)[] = [];
    if (buffered.progress) events.push(buffered.progress);
    if (buffered.state) events.push(buffered.state);
    events.sort((a, b) => a.eventSeq - b.eventSeq);
    for (const event of events) {
      if ("state" in event) {
        this.handleStateEvent(event);
      } else {
        this.handleProgressEvent(event);
      }
    }
  }

  /** Exposed for unit testing native Gapless transition event handling deterministically */
  handleTransitionEvent(payload: AudioTransitionEvent): void {
    if (this.disposed) return;
    if (payload.transitionSeq <= this.lastTransitionSeq) return;
    if (
      payload.toGeneration < this.confirmedGeneration ||
      payload.toGeneration < this.currentGeneration ||
      payload.snapshot.requestId < this.activeRequestId
    ) {
      return;
    }
    const buffered = this.pendingFutureEvents.get(payload.toGeneration);
    this.lastTransitionSeq = payload.transitionSeq;
    this.confirmedGeneration = payload.toGeneration;
    this.adoptSnapshot(payload.snapshot);
    this.callbacks?.onTransitioned?.(payload);

    // Restore buffered slot if adoptSnapshot pruned it, then replay strictly by eventSeq
    if (buffered) {
      this.pendingFutureEvents.set(payload.toGeneration, buffered);
    }
    this.replayPendingEvents(payload.toGeneration);
  }

  adoptTransitionSeq(seq: number): void {
    if (Number.isFinite(seq) && seq > this.lastTransitionSeq) {
      this.lastTransitionSeq = seq;
    }
  }

  getPlaybackContext(): { generation: number; epoch: number } {
    return {
      generation: this.currentGeneration,
      epoch: this.currentEpoch,
    };
  }

  /**
   * Applies command reply snapshot without advancing `lastEventSeq`, so authoritative
   * state events emitted for the same transition are never swallowed.
   */
  private applyCommandSnapshot(snapshot: AudioSnapshot | null): void {
    if (!snapshot) return;
    if (snapshot.requestId < this.activeRequestId) return;
    if (
      snapshot.generation < this.currentGeneration ||
      (snapshot.generation === this.currentGeneration &&
        snapshot.eventSeq < this.lastEventSeq)
    ) {
      return;
    }
    this.activeRequestId = Math.max(this.activeRequestId, snapshot.requestId);
    let confirmedNewGen: number | null = null;
    if (snapshot.generation > this.currentGeneration) {
      this.currentGeneration = snapshot.generation;
      this.confirmedGeneration = Math.max(
        this.confirmedGeneration,
        snapshot.generation
      );
      this.currentEpoch = snapshot.epoch;
      this.lastEventSeq = 0;
      confirmedNewGen = snapshot.generation;
    } else if (snapshot.epoch > this.currentEpoch) {
      this.currentEpoch = snapshot.epoch;
    }
    if (Number.isFinite(snapshot.currentSec) && snapshot.currentSec >= 0) {
      this.currentTimeSec = snapshot.currentSec;
    }
    if (
      snapshot.durationSec !== null &&
      Number.isFinite(snapshot.durationSec) &&
      snapshot.durationSec > 0
    ) {
      this.durationSec = snapshot.durationSec;
    }
    this.trackFadeEnabled = snapshot.trackFadeEnabled;
    if (confirmedNewGen !== null) {
      this.replayPendingEvents(confirmedNewGen);
    }
  }

  private assertCommandOk(
    res: AudioCommandResult,
    ignoreCodes: readonly AudioErrorCode[] = ["Superseded", "Cancelled"]
  ): void {
    if (res.snapshot) {
      this.applyCommandSnapshot(res.snapshot);
      return;
    }
    if (res.errorCode && !ignoreCodes.includes(res.errorCode)) {
      throw new Error(res.message || `音频引擎错误 (${res.errorCode})`);
    }
  }

  setCallbacks(callbacks: AudioEngineCallbacks): void {
    this.callbacks = callbacks;
  }

  /**
   * Adopts an authoritative snapshot returned after background coordinator flush,
   * rejecting stale generations/eventSeqs so wakeup never regresses to an older track.
   */
  adoptSnapshot(snap: AudioSnapshot): void {
    if (
      snap.generation < this.currentGeneration ||
      (snap.generation === this.currentGeneration &&
        snap.eventSeq < this.lastEventSeq)
    ) {
      return;
    }
    this.activeRequestId = Math.max(this.activeRequestId, snap.requestId);
    this.currentGeneration = snap.generation;
    this.confirmedGeneration = Math.max(
      this.confirmedGeneration,
      snap.generation
    );
    this.currentEpoch = snap.epoch;
    this.lastEventSeq = snap.eventSeq;
    this.pruneFutureEvents(snap.generation);
    if (Number.isFinite(snap.currentSec) && snap.currentSec >= 0) {
      this.currentTimeSec = snap.currentSec;
    }
    if (
      snap.durationSec !== null &&
      Number.isFinite(snap.durationSec) &&
      snap.durationSec > 0
    ) {
      this.durationSec = snap.durationSec;
    }
    this.trackFadeEnabled = snap.trackFadeEnabled;
    this.desiredPlaying = snap.desiredPlaying;
    this.confirmedWaveformEnabled = snap.waveformEnabled;
    if (this.confirmedWaveformEnabled !== this.desiredWaveformEnabled) {
      this.flushWaveformSync();
    }
    const isNowPlaying = snap.state === "Playing" || snap.state === "Draining";
    if (this.playing !== isNowPlaying) {
      this.playing = isNowPlaying;
      this.callbacks?.onStateChange(isNowPlaying);
    }
  }

  async syncSnapshot(): Promise<AudioSnapshot | null> {
    const listenersOk = await this.ensureListeners();
    if (!listenersOk) {
      return null;
    }
    if (this.initialSyncPromise) return this.initialSyncPromise;
    this.initialSyncPromise = (async () => {
      try {
        const res = await tauriApi.audioGetSnapshot();
        const snap = res.snapshot;
        if (!snap) return null;
        if (
          snap.generation < this.currentGeneration ||
          (snap.generation === this.currentGeneration &&
            snap.eventSeq < this.lastEventSeq)
        ) {
          return null;
        }
        this.adoptSnapshot(snap);
        return snap;
      } catch {
        // Ignore outside Tauri runtime
        return null;
      }
    })();
    return this.initialSyncPromise;
  }

  async load(
    source: AudioSourceRef,
    autoPlay: boolean,
    startAtSec?: number,
    trackMeta?: TrackMediaMeta | string
  ): Promise<void> {
    await this.syncSnapshot();
    this.resolveFadeWaiter();
    const myRequestId = ++this.activeRequestId;
    const startMs =
      startAtSec && Number.isFinite(startAtSec) && startAtSec > 0
        ? Math.round(startAtSec * 1000)
        : 0;

    this.desiredPlaying = autoPlay;
    this.currentTimeSec = startMs / 1000;
    this.durationSec = 0;

    const resolvedMeta =
      typeof trackMeta === "string" ? null : (trackMeta ?? null);
    const resolvedName =
      typeof trackMeta === "string"
        ? trackMeta
        : (trackMeta?.title ?? null);

    let res = await tauriApi.audioLoad(
      myRequestId,
      source,
      autoPlay,
      startMs,
      resolvedName,
      resolvedMeta
    );
    if (myRequestId !== this.activeRequestId) {
      return;
    }
    // If an in-flight Gapless transition claimed the same requestId on Rust before our manual load,
    // rebase above the authoritative snapshot and retry once so user intent always wins.
    if (res.errorCode === "Superseded") {
      const latest = await tauriApi.audioGetSnapshot().catch(() => null);
      if (myRequestId !== this.activeRequestId) {
        return;
      }
      const floor = Math.max(
        this.activeRequestId,
        latest?.snapshot?.requestId ?? 0
      );
      const retryRequestId = floor + 1;
      this.activeRequestId = retryRequestId;
      res = await tauriApi.audioLoad(
        retryRequestId,
        source,
        autoPlay,
        startMs,
        resolvedName,
        resolvedMeta
      );
      if (retryRequestId !== this.activeRequestId) {
        return;
      }
    }
    this.assertCommandOk(res);
  }

  private enqueueTransport<T>(task: () => Promise<T>): Promise<T> {
    const exec: Promise<T> = this.transportInFlight
      ? this.transportInFlight.then(task, task)
      : (() => {
          try {
            return task();
          } catch (err) {
            return Promise.reject(err);
          }
        })();
    const settled = exec.then(
      () => undefined,
      () => undefined
    );
    this.transportInFlight = settled;
    void settled.finally(() => {
      if (this.transportInFlight === settled) {
        this.transportInFlight = null;
      }
    });
    return exec;
  }

  async play(): Promise<void> {
    const gen = this.currentGeneration;
    if (gen <= 0) {
      throw new Error("当前没有可播放的音频实例");
    }
    this.desiredPlaying = true;
    await this.enqueueTransport(async () => {
      if (this.disposed || this.currentGeneration !== gen) return;
      const res = await tauriApi.audioPlay(gen);
      this.assertCommandOk(res, ["Superseded", "Cancelled"]);
    });
  }

  pause(): void {
    const gen = this.currentGeneration;
    this.desiredPlaying = false;
    if (gen <= 0) return;
    void this.enqueueTransport(async () => {
      if (this.disposed || this.currentGeneration !== gen) return;
      try {
        const res = await tauriApi.audioPause(gen);
        if (res.snapshot) this.applyCommandSnapshot(res.snapshot);
      } catch {
        // Ignore transient pause errors
      }
    });
  }

  stop(): void {
    const gen = this.currentGeneration;
    this.resolveFadeWaiter();
    this.activeRequestId += 1;
    this.desiredPlaying = false;
    this.playing = false;
    this.currentTimeSec = 0;
    this.durationSec = 0;
    if (gen <= 0) return;
    void this.enqueueTransport(async () => {
      if (this.disposed) return;
      try {
        const res = await tauriApi.audioStop(gen);
        if (res.snapshot) this.applyCommandSnapshot(res.snapshot);
      } catch {
        // Ignore transient stop errors
      }
    });
  }

  async fadeOutAndStop(): Promise<void> {
    const gen = this.currentGeneration;
    this.desiredPlaying = false;
    if (gen <= 0 || !this.playing) {
      if (gen > 0) {
        try {
          const res = await tauriApi.audioStop(gen);
          if (res.snapshot) this.applyCommandSnapshot(res.snapshot);
        } catch {
          // Ignore stop errors during transition
        }
      }
      return;
    }
    const durationMs = this.trackFadeEnabled ? DEFAULT_TRACK_FADE_OUT_MS : 0;
    try {
      const res = await tauriApi.audioFadeOutAndStop(gen, durationMs);
      if (res.snapshot) this.applyCommandSnapshot(res.snapshot);
      if (durationMs > 0 && res.snapshot?.state === "Stopping") {
        await new Promise<void>((resolve) => {
          this.resolveFadeWaiter();
          const timer = setTimeout(() => {
            if (this.pendingFadeWaiter?.generation === gen) {
              this.pendingFadeWaiter = null;
            }
            resolve();
          }, durationMs + 120);
          this.pendingFadeWaiter = { generation: gen, resolve, timer };
        });
      }
    } catch {
      // Ignore superseded/cancelled fade errors during rapid track switching
    }
  }

  async seek(seconds: number): Promise<void> {
    const gen = this.currentGeneration;
    if (gen <= 0 || !Number.isFinite(seconds)) return;
    const clamped = Math.max(0, seconds);
    this.currentTimeSec = clamped;
    const res = await tauriApi.audioSeek(gen, Math.round(clamped * 1000));
    if (res.snapshot) {
      this.applyCommandSnapshot(res.snapshot);
    }
  }

  setVolume(volume: number): void {
    const clamped = Math.max(
      0,
      Math.min(1, Number.isFinite(volume) ? volume : 0.78)
    );
    void tauriApi.audioSetVolume(clamped).catch(() => {});
  }

  setMuted(muted: boolean): void {
    void tauriApi.audioSetMuted(muted).catch(() => {});
  }

  setEqPreset(preset: EqPreset): void {
    void tauriApi.audioSetEqPreset(preset).catch(() => {});
  }

  setTrackFadeEnabled(enabled: boolean): void {
    this.trackFadeEnabled = enabled;
    void tauriApi.audioSetTrackFade(enabled).catch(() => {});
  }

  setGaplessEnabled(enabled: boolean): void {
    void tauriApi.audioSetGaplessEnabled(enabled).catch(() => {});
  }

  setLoudnessNormalization(enabled: boolean): void {
    void tauriApi.audioSetLoudnessNormalization(enabled).catch(() => {});
  }

  private flushWaveformSync(): void {
    if (this.waveformSyncInFlight) return;
    const target = this.desiredWaveformEnabled;
    if (this.confirmedWaveformEnabled === target) return;
    this.waveformSyncInFlight = true;
    void tauriApi
      .audioSetWaveformEnabled(target)
      .then((res) => {
        if (res.snapshot && !res.errorCode) {
          this.confirmedWaveformEnabled = res.snapshot.waveformEnabled;
        }
      })
      .catch(() => {
        // Leave confirmedWaveformEnabled unchanged so a later retry can reconcile
      })
      .finally(() => {
        this.waveformSyncInFlight = false;
        if (
          !this.disposed &&
          this.confirmedWaveformEnabled !== this.desiredWaveformEnabled
        ) {
          this.flushWaveformSync();
        }
      });
  }

  setWaveformEnabled(enabled: boolean): void {
    this.desiredWaveformEnabled = enabled;
    if (!enabled) {
      this.waveformActive = false;
      this.waveformPeak = 0;
      this.waveformRms = 0;
      this.waveformSamples.fill(0);
    }
    this.flushWaveformSync();
  }

  preload(source: AudioSourceRef): void {
    void tauriApi.audioPreload(source).catch(() => {});
  }

  clearPreload(): void {
    void tauriApi.audioClearPreload().catch(() => {});
  }

  prepareNext(params: {
    source: AudioSourceRef;
    targetIndex?: number | null;
    trackMeta?: TrackMediaMeta | null;
    track?: Track | null;
  }): void {
    if (this.disposed || this.currentGeneration <= 0) return;
    const prepareId = ++this.prepareIdSeq;
    void tauriApi
      .audioPrepareNext({
        expectedGeneration: this.currentGeneration,
        expectedEpoch: this.currentEpoch,
        prepareId,
        source: params.source,
        targetIndex: params.targetIndex ?? null,
        trackMeta: params.trackMeta ?? null,
        track: params.track ?? null,
      })
      .catch(() => {});
  }

  clearNext(): void {
    void tauriApi.audioClearNext().catch(() => {});
  }

  getCurrentTime(): number {
    return this.currentTimeSec;
  }

  getDuration(): number {
    return this.durationSec;
  }

  sampleWaveform(out: Float32Array): WaveformSample {
    if (!this.waveformActive || out.length === 0) {
      out.fill(0);
      return { active: false, peak: 0, rms: 0 };
    }
    const src = this.waveformSamples;
    if (out.length === src.length) {
      out.set(src);
    } else {
      const scale = src.length / out.length;
      for (let i = 0; i < out.length; i++) {
        out[i] = src[Math.min(src.length - 1, Math.floor(i * scale))];
      }
    }
    return {
      active: true,
      peak: this.waveformPeak,
      rms: this.waveformRms,
    };
  }

  dispose(): void {
    this.disposed = true;
    this.transportInFlight = null;
    this.resolveFadeWaiter();
    if (
      this.desiredWaveformEnabled ||
      this.confirmedWaveformEnabled === true
    ) {
      this.desiredWaveformEnabled = false;
      void tauriApi.audioSetWaveformEnabled(false).catch(() => {});
    }
    this.waveformActive = false;
    this.waveformSamples.fill(0);
    this.unlistenProgress?.();
    this.unlistenProgress = null;
    this.unlistenState?.();
    this.unlistenState = null;
    this.unlistenTransition?.();
    this.unlistenTransition = null;
    this.unlistenWaveform?.();
    this.unlistenWaveform = null;
  }
}

export const audioEngine: IAudioEngine = new RustAudioEngine();
