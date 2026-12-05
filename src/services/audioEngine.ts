export interface AudioEngineCallbacks {
  onTimeUpdate: (currentSec: number, durationSec: number) => void;
  onEnded: () => void;
  onError: (message: string) => void;
  onStateChange: (playing: boolean) => void;
}

/**
 * Platform-agnostic playback engine interface.
 * Swapping WebAudioEngine for a Rust rodio backend in the future only requires
 * providing a new IAudioEngine implementation.
 */
export interface IAudioEngine {
  load(url: string, autoPlay: boolean): Promise<void>;
  play(): Promise<void>;
  pause(): void;
  seek(seconds: number): void;
  setVolume(volume: number): void;
  setMuted(muted: boolean): void;
  preload(url: string): void;
  getCurrentTime(): number;
  getDuration(): number;
  setCallbacks(callbacks: AudioEngineCallbacks): void;
  dispose(): void;
}

const FADE_SECONDS = 0.16;

export class WebAudioEngine implements IAudioEngine {
  private audio: HTMLAudioElement;
  private preloadAudio: HTMLAudioElement;
  private ctx: AudioContext | null = null;
  private gainNode: GainNode | null = null;
  private volume = 0.78;
  private muted = false;
  private callbacks: AudioEngineCallbacks | null = null;
  private pauseTimer: number | null = null;
  private activeUrl = "";
  private loadSeq = 0;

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
      this.gainNode = this.ctx.createGain();
      this.gainNode.gain.value = this.effectiveVolume();
      source.connect(this.gainNode);
      this.gainNode.connect(this.ctx.destination);
    } catch (err) {
      console.warn("WebAudio graph unavailable, falling back to HTMLAudioElement:", err);
      this.ctx = null;
      this.gainNode = null;
      this.audio.volume = this.effectiveVolume();
    }
  }

  private effectiveVolume(): number {
    return this.muted ? 0 : Math.max(0, Math.min(1, this.volume));
  }

  private bindEvents() {
    this.audio.addEventListener("timeupdate", () => {
      if (!this.activeUrl) return;
      const dur = Number.isFinite(this.audio.duration) ? this.audio.duration : 0;
      this.callbacks?.onTimeUpdate(this.audio.currentTime || 0, dur);
    });

    this.audio.addEventListener("loadedmetadata", () => {
      if (!this.activeUrl) return;
      const dur = Number.isFinite(this.audio.duration) ? this.audio.duration : 0;
      this.callbacks?.onTimeUpdate(this.audio.currentTime || 0, dur);
    });

    this.audio.addEventListener("ended", () => {
      if (!this.activeUrl) return;
      this.callbacks?.onStateChange(false);
      this.callbacks?.onEnded();
    });

    this.audio.addEventListener("play", () => {
      this.callbacks?.onStateChange(true);
    });

    this.audio.addEventListener("pause", () => {
      this.callbacks?.onStateChange(false);
    });

    this.audio.addEventListener("error", () => {
      // Ignore synthetic errors caused when clearing `src`
      if (!this.activeUrl) return;
      const code = this.audio.error?.code;
      this.callbacks?.onError(`音频解码或流加载失败 (code=${code ?? "unknown"})`);
    });
  }

  setCallbacks(callbacks: AudioEngineCallbacks): void {
    this.callbacks = callbacks;
  }

  async load(url: string, autoPlay: boolean): Promise<void> {
    if (this.pauseTimer !== null) {
      window.clearTimeout(this.pauseTimer);
      this.pauseTimer = null;
    }

    const mySeq = ++this.loadSeq;
    this.activeUrl = url;
    this.audio.pause();
    this.audio.src = url;
    this.audio.load();

    if (autoPlay && this.loadSeq === mySeq) {
      await this.play();
    }
  }

  async play(): Promise<void> {
    if (this.pauseTimer !== null) {
      window.clearTimeout(this.pauseTimer);
      this.pauseTimer = null;
    }

    this.ensureAudioGraph();
    const target = this.effectiveVolume();

    if (this.ctx && this.gainNode) {
      const now = this.ctx.currentTime;
      this.gainNode.gain.cancelScheduledValues(now);
      this.gainNode.gain.setValueAtTime(Math.min(0.001, target), now);
      try {
        await this.audio.play();
        const after = this.ctx.currentTime;
        this.gainNode.gain.cancelScheduledValues(after);
        this.gainNode.gain.setValueAtTime(Math.min(0.001, target), after);
        this.gainNode.gain.linearRampToValueAtTime(target, after + FADE_SECONDS);
      } catch (err) {
        // Restore target gain so a failed or interrupted play() never leaves audio stuck muted
        const resetAt = this.ctx.currentTime;
        this.gainNode.gain.cancelScheduledValues(resetAt);
        this.gainNode.gain.setValueAtTime(target, resetAt);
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
    if (this.audio.paused) return;

    if (this.ctx && this.gainNode) {
      const now = this.ctx.currentTime;
      this.gainNode.gain.cancelScheduledValues(now);
      this.gainNode.gain.setValueAtTime(this.gainNode.gain.value, now);
      this.gainNode.gain.linearRampToValueAtTime(0.0001, now + FADE_SECONDS);
      this.pauseTimer = window.setTimeout(() => {
        this.audio.pause();
        this.pauseTimer = null;
      }, FADE_SECONDS * 1000);
    } else {
      this.audio.pause();
    }
  }

  seek(seconds: number): void {
    if (!Number.isFinite(seconds) || seconds < 0) return;
    if (Number.isFinite(this.audio.duration) && this.audio.duration > 0) {
      this.audio.currentTime = Math.min(seconds, this.audio.duration - 0.05);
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
    if (this.pauseTimer !== null) {
      window.clearTimeout(this.pauseTimer);
      this.pauseTimer = null;
    }
    this.activeUrl = "";
    this.audio.pause();
    this.audio.removeAttribute("src");
    this.preloadAudio.removeAttribute("src");
    if (this.ctx) {
      void this.ctx.close().catch(() => {});
      this.ctx = null;
      this.gainNode = null;
    }
  }
}

export const audioEngine: IAudioEngine = new WebAudioEngine();
