import type { EqPreset } from "@/types/music";

export interface AudioEngineCallbacks {
  onTimeUpdate: (currentSec: number, durationSec: number) => void;
  onEnded: () => void;
  onError: (message: string) => void;
  onStateChange: (playing: boolean) => void;
}

export interface WaveformSample {
  active: boolean;
  peak: number;
  rms: number;
}

/**
 * Platform-agnostic playback engine interface.
 */
export interface IAudioEngine {
  load(url: string, autoPlay: boolean, startAtSec?: number): Promise<void>;
  play(): Promise<void>;
  pause(): void;
  stop(): void;
  fadeOutAndStop(): Promise<void>;
  seek(seconds: number): void;
  setVolume(volume: number): void;
  setMuted(muted: boolean): void;
  setEqPreset(preset: EqPreset): void;
  setTrackFadeEnabled(enabled: boolean): void;
  setLoudnessNormalization(enabled: boolean): void;
  preload(url: string): void;
  clearPreload(): void;
  getCurrentTime(): number;
  getDuration(): number;
  sampleWaveform?(out: Float32Array): WaveformSample;
  setCallbacks(callbacks: AudioEngineCallbacks): void;
  dispose(): void;
}

interface EqProfile {
  lowShelfDb: number;
  midLowDb: number;
  midHighDb: number;
  highShelfDb: number;
  trimGain: number;
}

const EQ_PROFILES: Record<EqPreset, EqProfile> = {
  flat: {
    lowShelfDb: 0,
    midLowDb: 0,
    midHighDb: 0,
    highShelfDb: 0,
    trimGain: 1.0,
  },
  vocal: {
    lowShelfDb: -1.5,
    midLowDb: 2.5,
    midHighDb: 2.0,
    highShelfDb: 0.5,
    trimGain: 0.92,
  },
  bass: {
    lowShelfDb: 4.0,
    midLowDb: 1.2,
    midHighDb: 0,
    highShelfDb: 0.5,
    trimGain: 0.84,
  },
  lateNight: {
    lowShelfDb: -3.0,
    midLowDb: 1.0,
    midHighDb: 0.5,
    highShelfDb: -2.5,
    trimGain: 0.96,
  },
};

const FADE_SECONDS = 0.16;
const TRACK_FADE_OUT_SECONDS = 0.18;
const TRACK_FADE_IN_SECONDS = 0.32;
const RESUME_CONTEXT_TIMEOUT_MS = 250;

interface LoudnessProfile {
  threshold: number;
  knee: number;
  ratio: number;
  attack: number;
  release: number;
  makeupGain: number;
}

const LOUDNESS_ACTIVE_PROFILE: LoudnessProfile = {
  threshold: -18,
  knee: 14,
  ratio: 3.2,
  attack: 0.012,
  release: 0.22,
  makeupGain: 1.26,
};

const LOUDNESS_BYPASS_PROFILE: LoudnessProfile = {
  threshold: 0,
  knee: 0,
  ratio: 1,
  attack: 0.003,
  release: 0.25,
  makeupGain: 1.0,
};

export class WebAudioEngine implements IAudioEngine {
  private audio: HTMLAudioElement;
  private preloadAudio: HTMLAudioElement;
  private ctx: AudioContext | null = null;
  private eqLowShelf: BiquadFilterNode | null = null;
  private eqMidLow: BiquadFilterNode | null = null;
  private eqMidHigh: BiquadFilterNode | null = null;
  private eqHighShelf: BiquadFilterNode | null = null;
  private eqTrimNode: GainNode | null = null;
  private compressorNode: DynamicsCompressorNode | null = null;
  private normMakeupNode: GainNode | null = null;
  private analyserNode: AnalyserNode | null = null;
  private timeDomainScratch: Float32Array<ArrayBuffer> | null = null;
  private gainNode: GainNode | null = null;
  private volume = 0.78;
  private muted = false;
  private eqPreset: EqPreset = "flat";
  private trackFadeEnabled = true;
  private loudnessNormalization = false;
  private callbacks: AudioEngineCallbacks | null = null;
  private pauseTimer: ReturnType<typeof setTimeout> | null = null;
  private trackFadeOutCleanup: (() => void) | null = null;
  private metadataWaitCleanup: (() => void) | null = null;
  private mediaElementSourceAttached = false;
  private disposed = false;
  private activeUrl = "";
  private loadSeq = 0;
  private opSeq = 0;
  private pendingStartSec: number | null = null;
  private lastReportedPlaying: boolean | null = null;

  constructor() {
    this.audio = this.createAudioElement();
    this.preloadAudio = this.createAudioElement();
    this.bindEvents();
  }

  private createAudioElement(): HTMLAudioElement {
    const el = new Audio();
    el.crossOrigin = "anonymous";
    el.preload = "auto";
    return el;
  }

  private ensureNotDisposed() {
    if (!this.disposed) return;
    this.disposed = false;
    this.mediaElementSourceAttached = false;
    this.audio = this.createAudioElement();
    this.preloadAudio = this.createAudioElement();
    this.bindEvents();
  }

  private clearMetadataWait() {
    if (this.metadataWaitCleanup) {
      const cleanup = this.metadataWaitCleanup;
      this.metadataWaitCleanup = null;
      cleanup();
    }
  }

  private ensureAudioGraph() {
    if (this.ctx) {
      if (this.ctx.state === "suspended") {
        void this.ctx.resume().catch(() => {});
      }
      return;
    }
    if (this.mediaElementSourceAttached) {
      // HTMLMediaElement can only be bound to one MediaElementAudioSourceNode per lifetime
      this.audio.volume = this.effectiveVolume();
      return;
    }
    try {
      const AudioCtx = window.AudioContext;
      if (!AudioCtx) return;
      const ctx = new AudioCtx();
      const source = ctx.createMediaElementSource(this.audio);
      this.mediaElementSourceAttached = true;

      const lowShelf = ctx.createBiquadFilter();
      lowShelf.type = "lowshelf";
      lowShelf.frequency.value = 90;

      const midLow = ctx.createBiquadFilter();
      midLow.type = "peaking";
      midLow.frequency.value = 1500;
      midLow.Q.value = 1.1;

      const midHigh = ctx.createBiquadFilter();
      midHigh.type = "peaking";
      midHigh.frequency.value = 3500;
      midHigh.Q.value = 1.2;

      const highShelf = ctx.createBiquadFilter();
      highShelf.type = "highshelf";
      highShelf.frequency.value = 8000;

      const trimNode = ctx.createGain();

      let compressorNode: DynamicsCompressorNode | null = null;
      let normMakeupNode: GainNode | null = null;
      if (typeof ctx.createDynamicsCompressor === "function") {
        compressorNode = ctx.createDynamicsCompressor();
        normMakeupNode = ctx.createGain();
      }

      const gainNode = ctx.createGain();
      gainNode.gain.value = this.effectiveVolume();

      source.connect(lowShelf);
      lowShelf.connect(midLow);
      midLow.connect(midHigh);
      midHigh.connect(highShelf);
      highShelf.connect(trimNode);

      let postEqNode: AudioNode = trimNode;
      if (compressorNode && normMakeupNode) {
        trimNode.connect(compressorNode);
        compressorNode.connect(normMakeupNode);
        postEqNode = normMakeupNode;
      }

      let analyser: AnalyserNode | null = null;
      if (typeof ctx.createAnalyser === "function") {
        analyser = ctx.createAnalyser();
        analyser.fftSize = 512;
        analyser.smoothingTimeConstant = 0.72;
        postEqNode.connect(analyser);
        analyser.connect(gainNode);
      } else {
        postEqNode.connect(gainNode);
      }
      gainNode.connect(ctx.destination);

      this.ctx = ctx;
      this.eqLowShelf = lowShelf;
      this.eqMidLow = midLow;
      this.eqMidHigh = midHigh;
      this.eqHighShelf = highShelf;
      this.eqTrimNode = trimNode;
      this.compressorNode = compressorNode;
      this.normMakeupNode = normMakeupNode;
      this.analyserNode = analyser;
      this.timeDomainScratch = analyser
        ? new Float32Array(new ArrayBuffer(analyser.fftSize * 4))
        : null;
      this.gainNode = gainNode;
      this.applyEqImmediate();
      this.applyLoudnessImmediate();
    } catch (err) {
      console.warn("WebAudio graph unavailable, falling back to HTMLAudioElement:", err);
      this.ctx = null;
      this.eqLowShelf = null;
      this.eqMidLow = null;
      this.eqMidHigh = null;
      this.eqHighShelf = null;
      this.eqTrimNode = null;
      this.compressorNode = null;
      this.normMakeupNode = null;
      this.analyserNode = null;
      this.timeDomainScratch = null;
      this.gainNode = null;
      this.audio.volume = this.effectiveVolume();
    }
  }

  private applyEqImmediate() {
    if (
      !this.ctx ||
      !this.eqLowShelf ||
      !this.eqMidLow ||
      !this.eqMidHigh ||
      !this.eqHighShelf ||
      !this.eqTrimNode
    ) {
      return;
    }
    const profile = EQ_PROFILES[this.eqPreset] ?? EQ_PROFILES.flat;
    const now = this.ctx.currentTime;
    this.eqLowShelf.gain.setTargetAtTime(profile.lowShelfDb, now, 0.03);
    this.eqMidLow.gain.setTargetAtTime(profile.midLowDb, now, 0.03);
    this.eqMidHigh.gain.setTargetAtTime(profile.midHighDb, now, 0.03);
    this.eqHighShelf.gain.setTargetAtTime(profile.highShelfDb, now, 0.03);
    this.eqTrimNode.gain.setTargetAtTime(profile.trimGain, now, 0.03);
  }

  private applyLoudnessImmediate() {
    if (!this.ctx || !this.compressorNode || !this.normMakeupNode) {
      return;
    }
    const profile = this.loudnessNormalization
      ? LOUDNESS_ACTIVE_PROFILE
      : LOUDNESS_BYPASS_PROFILE;
    const now = this.ctx.currentTime;
    this.compressorNode.threshold.setTargetAtTime(profile.threshold, now, 0.03);
    this.compressorNode.knee.setTargetAtTime(profile.knee, now, 0.03);
    this.compressorNode.ratio.setTargetAtTime(profile.ratio, now, 0.03);
    this.compressorNode.attack.setTargetAtTime(profile.attack, now, 0.03);
    this.compressorNode.release.setTargetAtTime(profile.release, now, 0.03);
    this.normMakeupNode.gain.setTargetAtTime(profile.makeupGain, now, 0.03);
  }

  private effectiveVolume(): number {
    return this.muted ? 0 : Math.max(0, Math.min(1, this.volume));
  }

  private readonly handleTimeUpdate = () => {
    if (!this.activeUrl) return;
    const dur = Number.isFinite(this.audio.duration) ? this.audio.duration : 0;
    this.callbacks?.onTimeUpdate(this.audio.currentTime || 0, dur);
  };

  private readonly handleLoadedMetadata = () => {
    if (!this.activeUrl) return;
    if (this.pendingStartSec !== null && this.pendingStartSec > 0) {
      const targetSec = this.pendingStartSec;
      this.pendingStartSec = null;
      this.seek(targetSec);
    }
    const dur = Number.isFinite(this.audio.duration) ? this.audio.duration : 0;
    this.callbacks?.onTimeUpdate(this.audio.currentTime || 0, dur);
  };

  private emitPlayingState(playing: boolean): void {
    if (this.lastReportedPlaying === playing) return;
    this.lastReportedPlaying = playing;
    this.callbacks?.onStateChange(playing);
  }

  private readonly handleEnded = () => {
    if (!this.activeUrl) return;
    this.emitPlayingState(false);
    this.callbacks?.onEnded();
  };

  private readonly handlePlay = () => {
    if (!this.activeUrl) return;
    this.emitPlayingState(true);
  };

  private readonly handlePause = () => {
    this.emitPlayingState(false);
  };

  private readonly handleError = () => {
    // Ignore synthetic errors caused when clearing `src`
    if (!this.activeUrl) return;
    const code = this.audio.error?.code;
    this.callbacks?.onError(`音频解码或流加载失败 (code=${code ?? "unknown"})`);
  };

  private bindEvents() {
    this.audio.addEventListener("timeupdate", this.handleTimeUpdate);
    this.audio.addEventListener("loadedmetadata", this.handleLoadedMetadata);
    this.audio.addEventListener("ended", this.handleEnded);
    this.audio.addEventListener("play", this.handlePlay);
    this.audio.addEventListener("pause", this.handlePause);
    this.audio.addEventListener("error", this.handleError);
  }

  private unbindEvents() {
    if (typeof this.audio.removeEventListener !== "function") return;
    this.audio.removeEventListener("timeupdate", this.handleTimeUpdate);
    this.audio.removeEventListener("loadedmetadata", this.handleLoadedMetadata);
    this.audio.removeEventListener("ended", this.handleEnded);
    this.audio.removeEventListener("play", this.handlePlay);
    this.audio.removeEventListener("pause", this.handlePause);
    this.audio.removeEventListener("error", this.handleError);
  }

  setCallbacks(callbacks: AudioEngineCallbacks): void {
    this.callbacks = callbacks;
    this.lastReportedPlaying = null;
  }

  private clearPauseTimer() {
    if (this.pauseTimer !== null) {
      globalThis.clearTimeout(this.pauseTimer);
      this.pauseTimer = null;
    }
  }

  private clearTrackFadeOut() {
    if (this.trackFadeOutCleanup) {
      const cleanup = this.trackFadeOutCleanup;
      this.trackFadeOutCleanup = null;
      cleanup();
    }
  }

  private waitTrackFadeOut(): Promise<void> {
    this.clearTrackFadeOut();
    return new Promise<void>((resolve) => {
      let settled = false;
      const finish = () => {
        if (settled) return;
        settled = true;
        this.trackFadeOutCleanup = null;
        globalThis.clearTimeout(timer);
        resolve();
      };
      const timer = globalThis.setTimeout(finish, TRACK_FADE_OUT_SECONDS * 1000);
      this.trackFadeOutCleanup = () => {
        globalThis.clearTimeout(timer);
        if (!settled) {
          settled = true;
          resolve();
        }
      };
    });
  }

  private waitForMetadataBeforeStart(mySeq: number): Promise<void> {
    this.clearMetadataWait();
    if (this.audio.readyState >= 1) {
      return Promise.resolve();
    }
    return new Promise<void>((resolve) => {
      let settled = false;
      const finish = () => {
        if (settled) return;
        settled = true;
        this.clearMetadataWait();
        resolve();
      };
      const onReady = () => finish();
      const timer = globalThis.setTimeout(finish, 1500);
      this.audio.addEventListener("loadedmetadata", onReady);
      this.audio.addEventListener("error", onReady);
      this.metadataWaitCleanup = () => {
        globalThis.clearTimeout(timer);
        if (typeof this.audio.removeEventListener === "function") {
          this.audio.removeEventListener("loadedmetadata", onReady);
          this.audio.removeEventListener("error", onReady);
        }
        if (!settled && this.loadSeq !== mySeq) {
          settled = true;
          resolve();
        }
      };
    });
  }

  async load(url: string, autoPlay: boolean, startAtSec?: number): Promise<void> {
    this.ensureNotDisposed();
    const mySeq = ++this.loadSeq;
    this.opSeq += 1;
    this.clearPauseTimer();
    this.clearTrackFadeOut();
    this.clearMetadataWait();
    const targetStart =
      typeof startAtSec === "number" && Number.isFinite(startAtSec) && startAtSec > 0
        ? startAtSec
        : null;

    // Smoothly fade out the outgoing track before swapping src when track fade is enabled
    const shouldFadeOut =
      this.trackFadeEnabled &&
      Boolean(this.activeUrl) &&
      !this.audio.paused &&
      Boolean(this.ctx && this.gainNode);

    if (shouldFadeOut && this.ctx && this.gainNode) {
      const now = this.ctx.currentTime;
      this.gainNode.gain.cancelScheduledValues(now);
      this.gainNode.gain.setValueAtTime(this.gainNode.gain.value, now);
      this.gainNode.gain.linearRampToValueAtTime(0.0001, now + TRACK_FADE_OUT_SECONDS);
      await this.waitTrackFadeOut();
      if (this.loadSeq !== mySeq) return;
    }

    this.activeUrl = url;
    this.pendingStartSec = targetStart;
    this.audio.pause();
    this.audio.src = url;
    this.audio.load();

    // When resuming from a non-zero offset, wait for metadata & seek BEFORE calling play()
    // so playback never flashes audible audio from 00:00 before jumping.
    // If metadata wait timed out while readyState is still 0, keep pendingStartSec intact
    // so handleLoadedMetadata applies the seek once metadata arrives instead of losing progress.
    if (autoPlay && targetStart !== null && this.loadSeq === mySeq) {
      await this.waitForMetadataBeforeStart(mySeq);
      if (this.loadSeq !== mySeq) return;
      if (this.pendingStartSec !== null && this.audio.readyState >= 1) {
        const sec = this.pendingStartSec;
        this.pendingStartSec = null;
        this.seek(sec);
      }
    }

    if (autoPlay && this.loadSeq === mySeq) {
      await this.playInternal(
        this.trackFadeEnabled ? TRACK_FADE_IN_SECONDS : FADE_SECONDS
      );
    }
  }

  private suspendAudioContextIfRunning() {
    if (this.ctx && this.ctx.state === "running") {
      void this.ctx.suspend().catch(() => {});
    }
  }

  private async resumeContextBounded(ctx: AudioContext): Promise<void> {
    let timer: ReturnType<typeof setTimeout> | null = null;
    try {
      await Promise.race([
        ctx.resume().catch(() => {}),
        new Promise<void>((resolve) => {
          timer = globalThis.setTimeout(resolve, RESUME_CONTEXT_TIMEOUT_MS);
        }),
      ]);
    } finally {
      if (timer !== null) {
        globalThis.clearTimeout(timer);
      }
    }
  }

  async play(): Promise<void> {
    await this.playInternal(FADE_SECONDS);
  }

  private async playInternal(fadeInSeconds: number): Promise<void> {
    this.ensureNotDisposed();
    this.clearPauseTimer();
    const myOpSeq = ++this.opSeq;

    this.ensureAudioGraph();

    if (this.ctx && this.gainNode) {
      if (this.ctx.state !== "running" && this.ctx.state !== "closed") {
        await this.resumeContextBounded(this.ctx);
        if (this.opSeq !== myOpSeq || !this.ctx || !this.gainNode) {
          return;
        }
      }
      const startTarget = this.effectiveVolume();
      const now = this.ctx.currentTime;
      this.gainNode.gain.cancelScheduledValues(now);
      this.gainNode.gain.setValueAtTime(Math.min(0.001, startTarget), now);
      try {
        await this.audio.play();
        // If pause()/load()/dispose() happened while play() was pending, do not override its ramp
        if (this.opSeq !== myOpSeq || !this.ctx || !this.gainNode) {
          return;
        }
        // Re-read effective volume after awaiting play() so mute/volume changes during buffering win
        const latestTarget = this.effectiveVolume();
        const after = this.ctx.currentTime;
        this.gainNode.gain.cancelScheduledValues(after);
        this.gainNode.gain.setValueAtTime(Math.min(0.001, latestTarget), after);
        this.gainNode.gain.linearRampToValueAtTime(latestTarget, after + fadeInSeconds);
      } catch (err) {
        if (this.opSeq === myOpSeq && this.ctx && this.gainNode) {
          // Restore latest target gain so a failed or interrupted play() never leaves audio stuck muted
          const latestTarget = this.effectiveVolume();
          const resetAt = this.ctx.currentTime;
          this.gainNode.gain.cancelScheduledValues(resetAt);
          this.gainNode.gain.setValueAtTime(latestTarget, resetAt);
        }
        if (err instanceof DOMException && err.name === "AbortError") {
          return;
        }
        throw err;
      }
    } else {
      this.audio.volume = this.effectiveVolume();
      try {
        await this.audio.play();
      } catch (err) {
        if (err instanceof DOMException && err.name === "AbortError") {
          return;
        }
        throw err;
      }
    }
  }

  pause(): void {
    this.opSeq += 1;
    if (this.audio.paused) {
      this.clearPauseTimer();
      this.suspendAudioContextIfRunning();
      this.emitPlayingState(false);
      return;
    }

    // Clear any existing fade-out timer before scheduling a new one to prevent leaked pauses
    this.clearPauseTimer();
    // Reflect paused state immediately so rapid Space/toggle presses during the 160ms fade never re-pause
    this.emitPlayingState(false);

    if (this.ctx && this.gainNode) {
      const myOpSeq = this.opSeq;
      const now = this.ctx.currentTime;
      this.gainNode.gain.cancelScheduledValues(now);
      this.gainNode.gain.setValueAtTime(this.gainNode.gain.value, now);
      this.gainNode.gain.linearRampToValueAtTime(0.0001, now + FADE_SECONDS);
      this.pauseTimer = globalThis.setTimeout(() => {
        this.pauseTimer = null;
        if (this.opSeq === myOpSeq) {
          this.audio.pause();
          this.suspendAudioContextIfRunning();
        }
      }, FADE_SECONDS * 1000);
    } else {
      this.audio.pause();
      this.suspendAudioContextIfRunning();
    }
  }

  stop(): void {
    this.loadSeq += 1;
    this.opSeq += 1;
    this.clearPauseTimer();
    this.clearTrackFadeOut();
    this.clearMetadataWait();
    this.activeUrl = "";
    this.pendingStartSec = null;
    if (!this.audio.paused) {
      this.audio.pause();
    }
    this.suspendAudioContextIfRunning();
    this.emitPlayingState(false);
  }

  async fadeOutAndStop(): Promise<void> {
    const shouldFadeOut =
      this.trackFadeEnabled &&
      Boolean(this.activeUrl) &&
      !this.audio.paused &&
      Boolean(this.ctx && this.gainNode);

    if (!shouldFadeOut) {
      this.stop();
      return;
    }

    const myLoadSeq = ++this.loadSeq;
    const myOpSeq = ++this.opSeq;
    this.clearPauseTimer();
    this.clearTrackFadeOut();
    this.clearMetadataWait();
    // Detach activeUrl immediately so outgoing track cannot emit timeupdate/ended/error
    // for the incoming track while fading out.
    this.activeUrl = "";
    this.pendingStartSec = null;
    this.emitPlayingState(false);

    if (this.ctx && this.gainNode) {
      const now = this.ctx.currentTime;
      this.gainNode.gain.cancelScheduledValues(now);
      this.gainNode.gain.setValueAtTime(this.gainNode.gain.value, now);
      this.gainNode.gain.linearRampToValueAtTime(0.0001, now + TRACK_FADE_OUT_SECONDS);
      await this.waitTrackFadeOut();
      if (this.loadSeq !== myLoadSeq || this.opSeq !== myOpSeq) {
        return;
      }
    }

    if (!this.audio.paused) {
      this.audio.pause();
    }
    this.suspendAudioContextIfRunning();
  }

  seek(seconds: number): void {
    if (!Number.isFinite(seconds) || seconds < 0) return;
    if (Number.isFinite(this.audio.duration) && this.audio.duration > 0) {
      this.audio.currentTime = Math.max(
        0,
        Math.min(seconds, this.audio.duration - 0.05)
      );
    } else {
      this.audio.currentTime = seconds;
    }
  }

  setVolume(volume: number): void {
    if (!Number.isFinite(volume)) return;
    this.volume = Math.max(0, Math.min(1, volume));
    this.applyVolumeImmediate();
  }

  setMuted(muted: boolean): void {
    this.muted = muted;
    this.applyVolumeImmediate();
  }

  setEqPreset(preset: EqPreset): void {
    this.eqPreset = preset in EQ_PROFILES ? preset : "flat";
    this.applyEqImmediate();
  }

  setTrackFadeEnabled(enabled: boolean): void {
    this.trackFadeEnabled = Boolean(enabled);
  }

  setLoudnessNormalization(enabled: boolean): void {
    this.loudnessNormalization = Boolean(enabled);
    this.applyLoudnessImmediate();
  }

  private applyVolumeImmediate(): void {
    const target = this.effectiveVolume();
    if (this.ctx && this.gainNode) {
      const now = this.ctx.currentTime;
      this.gainNode.gain.cancelScheduledValues(now);
      this.gainNode.gain.setTargetAtTime(target, now, 0.02);
    } else {
      this.audio.volume = this.effectiveVolume();
    }
  }

  preload(url: string): void {
    if (!url || this.preloadAudio.src === url) return;
    this.preloadAudio.src = url;
    this.preloadAudio.load();
  }

  clearPreload(): void {
    if (!this.preloadAudio.src) return;
    this.preloadAudio.removeAttribute("src");
    this.preloadAudio.load();
  }

  getCurrentTime(): number {
    return this.audio.currentTime || 0;
  }

  getDuration(): number {
    return Number.isFinite(this.audio.duration) ? this.audio.duration : 0;
  }

  sampleWaveform(out: Float32Array): WaveformSample {
    if (
      !this.analyserNode ||
      !this.timeDomainScratch ||
      this.audio.paused ||
      this.muted ||
      this.volume <= 0 ||
      out.length === 0
    ) {
      out.fill(0);
      return { active: false, peak: 0, rms: 0 };
    }

    this.analyserNode.getFloatTimeDomainData(this.timeDomainScratch);
    const raw = this.timeDomainScratch;
    const rawLen = raw.length;
    const windowLen = Math.min(256, Math.floor(rawLen / 2));

    // Rising zero-crossing trigger stabilizes waveform phase like a hardware oscilloscope
    let triggerIdx = 0;
    const searchLimit = rawLen - windowLen;
    for (let i = 1; i < searchLimit; i++) {
      if (raw[i - 1] <= 0 && raw[i] > 0) {
        triggerIdx = i;
        break;
      }
    }

    const outLen = out.length;
    let peak = 0;
    let sumSq = 0;
    for (let i = 0; i < outLen; i++) {
      const pos =
        outLen > 1 ? triggerIdx + (i / (outLen - 1)) * (windowLen - 1) : triggerIdx;
      const idx0 = Math.floor(pos);
      const idx1 = Math.min(rawLen - 1, idx0 + 1);
      const frac = pos - idx0;
      const sample = raw[idx0] + (raw[idx1] - raw[idx0]) * frac;
      out[i] = sample;
      const abs = Math.abs(sample);
      if (abs > peak) peak = abs;
      sumSq += sample * sample;
    }

    return {
      active: true,
      peak,
      rms: Math.sqrt(sumSq / outLen),
    };
  }

  dispose(): void {
    this.disposed = true;
    this.loadSeq += 1;
    this.opSeq += 1;
    this.clearPauseTimer();
    this.clearTrackFadeOut();
    this.clearMetadataWait();
    this.unbindEvents();
    this.callbacks = null;
    this.lastReportedPlaying = null;
    this.activeUrl = "";
    this.pendingStartSec = null;
    this.audio.pause();
    this.audio.removeAttribute("src");
    this.audio.load();
    this.preloadAudio.removeAttribute("src");
    this.preloadAudio.load();
    if (this.ctx) {
      void this.ctx.close().catch(() => {});
      this.ctx = null;
      this.eqLowShelf = null;
      this.eqMidLow = null;
      this.eqMidHigh = null;
      this.eqHighShelf = null;
      this.eqTrimNode = null;
      this.compressorNode = null;
      this.normMakeupNode = null;
      this.analyserNode = null;
      this.timeDomainScratch = null;
      this.gainNode = null;
    }
  }
}

export const audioEngine: IAudioEngine = new WebAudioEngine();
