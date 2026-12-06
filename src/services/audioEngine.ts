import type { EqPreset } from "@/types/music";

export interface AudioEngineCallbacks {
  onTimeUpdate: (currentSec: number, durationSec: number) => void;
  onEnded: () => void;
  onError: (message: string) => void;
  onStateChange: (playing: boolean) => void;
}

/**
 * Platform-agnostic playback engine interface.
 */
export interface IAudioEngine {
  load(url: string, autoPlay: boolean, startAtSec?: number): Promise<void>;
  play(): Promise<void>;
  pause(): void;
  seek(seconds: number): void;
  setVolume(volume: number): void;
  setMuted(muted: boolean): void;
  setEqPreset(preset: EqPreset): void;
  preload(url: string): void;
  getCurrentTime(): number;
  getDuration(): number;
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

export class WebAudioEngine implements IAudioEngine {
  private audio: HTMLAudioElement;
  private preloadAudio: HTMLAudioElement;
  private ctx: AudioContext | null = null;
  private eqLowShelf: BiquadFilterNode | null = null;
  private eqMidLow: BiquadFilterNode | null = null;
  private eqMidHigh: BiquadFilterNode | null = null;
  private eqHighShelf: BiquadFilterNode | null = null;
  private eqTrimNode: GainNode | null = null;
  private gainNode: GainNode | null = null;
  private volume = 0.78;
  private muted = false;
  private eqPreset: EqPreset = "flat";
  private callbacks: AudioEngineCallbacks | null = null;
  private pauseTimer: ReturnType<typeof setTimeout> | null = null;
  private activeUrl = "";
  private loadSeq = 0;
  private opSeq = 0;
  private pendingStartSec: number | null = null;

  constructor() {
    this.audio = new Audio();
    this.audio.crossOrigin = "anonymous";
    this.audio.preload = "auto";

    this.preloadAudio = new Audio();
    this.preloadAudio.crossOrigin = "anonymous";
    this.preloadAudio.preload = "auto";

    this.bindEvents();
  }

  private ensureAudioGraph() {
    if (this.ctx) {
      if (this.ctx.state === "suspended") {
        void this.ctx.resume().catch(() => {});
      }
      return;
    }
    try {
      const AudioCtx = window.AudioContext;
      if (!AudioCtx) return;
      this.ctx = new AudioCtx();
      const source = this.ctx.createMediaElementSource(this.audio);

      const lowShelf = this.ctx.createBiquadFilter();
      lowShelf.type = "lowshelf";
      lowShelf.frequency.value = 90;

      const midLow = this.ctx.createBiquadFilter();
      midLow.type = "peaking";
      midLow.frequency.value = 1500;
      midLow.Q.value = 1.1;

      const midHigh = this.ctx.createBiquadFilter();
      midHigh.type = "peaking";
      midHigh.frequency.value = 3500;
      midHigh.Q.value = 1.2;

      const highShelf = this.ctx.createBiquadFilter();
      highShelf.type = "highshelf";
      highShelf.frequency.value = 8000;

      const trimNode = this.ctx.createGain();
      const gainNode = this.ctx.createGain();
      gainNode.gain.value = this.effectiveVolume();

      source.connect(lowShelf);
      lowShelf.connect(midLow);
      midLow.connect(midHigh);
      midHigh.connect(highShelf);
      highShelf.connect(trimNode);
      trimNode.connect(gainNode);
      gainNode.connect(this.ctx.destination);

      this.eqLowShelf = lowShelf;
      this.eqMidLow = midLow;
      this.eqMidHigh = midHigh;
      this.eqHighShelf = highShelf;
      this.eqTrimNode = trimNode;
      this.gainNode = gainNode;
      this.applyEqImmediate();
    } catch (err) {
      console.warn("WebAudio graph unavailable, falling back to HTMLAudioElement:", err);
      this.ctx = null;
      this.eqLowShelf = null;
      this.eqMidLow = null;
      this.eqMidHigh = null;
      this.eqHighShelf = null;
      this.eqTrimNode = null;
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

  private readonly handleEnded = () => {
    if (!this.activeUrl) return;
    this.callbacks?.onStateChange(false);
    this.callbacks?.onEnded();
  };

  private readonly handlePlay = () => {
    this.callbacks?.onStateChange(true);
  };

  private readonly handlePause = () => {
    this.callbacks?.onStateChange(false);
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
  }

  private clearPauseTimer() {
    if (this.pauseTimer !== null) {
      globalThis.clearTimeout(this.pauseTimer);
      this.pauseTimer = null;
    }
  }

  async load(url: string, autoPlay: boolean, startAtSec?: number): Promise<void> {
    this.clearPauseTimer();
    this.opSeq += 1;

    const mySeq = ++this.loadSeq;
    this.activeUrl = url;
    this.pendingStartSec =
      typeof startAtSec === "number" && Number.isFinite(startAtSec) && startAtSec > 0
        ? startAtSec
        : null;
    this.audio.pause();
    this.audio.src = url;
    this.audio.load();

    if (autoPlay && this.loadSeq === mySeq) {
      await this.play();
    }
  }

  async play(): Promise<void> {
    this.clearPauseTimer();
    const myOpSeq = ++this.opSeq;

    this.ensureAudioGraph();
    const target = this.effectiveVolume();

    if (this.ctx && this.gainNode) {
      if (this.ctx.state === "suspended") {
        await this.ctx.resume().catch(() => {});
        if (this.opSeq !== myOpSeq || !this.ctx || !this.gainNode) {
          return;
        }
      }
      const now = this.ctx.currentTime;
      this.gainNode.gain.cancelScheduledValues(now);
      this.gainNode.gain.setValueAtTime(Math.min(0.001, target), now);
      try {
        await this.audio.play();
        // If pause()/load()/dispose() happened while play() was pending, do not override its ramp
        if (this.opSeq !== myOpSeq || !this.ctx || !this.gainNode) {
          return;
        }
        const after = this.ctx.currentTime;
        this.gainNode.gain.cancelScheduledValues(after);
        this.gainNode.gain.setValueAtTime(Math.min(0.001, target), after);
        this.gainNode.gain.linearRampToValueAtTime(target, after + FADE_SECONDS);
      } catch (err) {
        if (this.opSeq === myOpSeq && this.ctx && this.gainNode) {
          // Restore target gain so a failed or interrupted play() never leaves audio stuck muted
          const resetAt = this.ctx.currentTime;
          this.gainNode.gain.cancelScheduledValues(resetAt);
          this.gainNode.gain.setValueAtTime(target, resetAt);
        }
        if (err instanceof DOMException && err.name === "AbortError") {
          return;
        }
        throw err;
      }
    } else {
      this.audio.volume = target;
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
      return;
    }

    // Clear any existing fade-out timer before scheduling a new one to prevent leaked pauses
    this.clearPauseTimer();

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
        }
      }, FADE_SECONDS * 1000);
    } else {
      this.audio.pause();
    }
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

  private applyVolumeImmediate(): void {
    const target = this.effectiveVolume();
    if (this.ctx && this.gainNode) {
      const now = this.ctx.currentTime;
      this.gainNode.gain.cancelScheduledValues(now);
      this.gainNode.gain.setTargetAtTime(target, now, 0.02);
    } else {
      this.audio.volume = target;
    }
  }

  preload(url: string): void {
    if (!url || this.preloadAudio.src === url) return;
    this.preloadAudio.src = url;
    this.preloadAudio.load();
  }

  getCurrentTime(): number {
    return this.audio.currentTime || 0;
  }

  getDuration(): number {
    return Number.isFinite(this.audio.duration) ? this.audio.duration : 0;
  }

  dispose(): void {
    this.opSeq += 1;
    this.clearPauseTimer();
    this.unbindEvents();
    this.callbacks = null;
    this.activeUrl = "";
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
      this.gainNode = null;
    }
  }
}

export const audioEngine: IAudioEngine = new WebAudioEngine();
