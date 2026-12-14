import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

class MockAudioElement {
  crossOrigin = "";
  preload = "";
  src = "";
  volume = 1;
  private _currentTime = 0;
  duration = 180;
  readyState = 0;

  get currentTime(): number {
    return this._currentTime;
  }

  set currentTime(val: number) {
    // Mirror real HTMLMediaElement behavior: seeking while readyState === 0 is ignored until metadata loads
    if (this.readyState === 0) return;
    this._currentTime = val;
  }
  paused = true;
  error: { code: number } | null = null;
  listeners = new Map<string, Set<() => void>>();
  playImpl: () => Promise<void> = async () => {
    this.paused = false;
  };
  pauseSpy = vi.fn(() => {
    this.paused = true;
  });
  loadSpy = vi.fn();
  removeAttribute = vi.fn();
  addEventListener = vi.fn((type: string, cb: () => void) => {
    let set = this.listeners.get(type);
    if (!set) {
      set = new Set();
      this.listeners.set(type, set);
    }
    set.add(cb);
  });
  removeEventListener = vi.fn((type: string, cb: () => void) => {
    this.listeners.get(type)?.delete(cb);
  });

  emit(type: string): void {
    if (type === "loadedmetadata") {
      this.readyState = 1;
    }
    const cbs = this.listeners.get(type);
    if (!cbs) return;
    for (const cb of [...cbs]) {
      cb();
    }
  }

  play(): Promise<void> {
    return this.playImpl();
  }

  pause(): void {
    this.pauseSpy();
  }

  load(): void {
    this.loadSpy();
  }
}

class MockGainParam {
  value = 1;
  cancelScheduledValues = vi.fn();
  setValueAtTime = vi.fn((v: number) => {
    this.value = v;
  });
  linearRampToValueAtTime = vi.fn((v: number) => {
    this.value = v;
  });
  setTargetAtTime = vi.fn((v: number) => {
    this.value = v;
  });
}

class MockAudioNode {
  type = "";
  frequency = { value: 0 };
  Q = { value: 0 };
  gain = new MockGainParam();
  connect = vi.fn();
}

class MockAnalyserNode extends MockAudioNode {
  fftSize = 512;
  smoothingTimeConstant = 0.72;
  frequencyBinCount = 256;
  timeDomainData = new Float32Array(512);
  getFloatTimeDomainData = vi.fn((target: Float32Array) => {
    target.set(this.timeDomainData.subarray(0, target.length));
  });
}

class MockCompressorNode extends MockAudioNode {
  threshold = new MockGainParam();
  knee = new MockGainParam();
  ratio = new MockGainParam();
  attack = new MockGainParam();
  release = new MockGainParam();
}

class MockAudioContext {
  state = "running";
  currentTime = 1.0;
  destination = new MockAudioNode();
  lastGainNode: MockAudioNode | null = null;
  lastAnalyserNode: MockAnalyserNode | null = null;
  lastCompressorNode: MockCompressorNode | null = null;
  gainNodes: MockAudioNode[] = [];

  createMediaElementSource = vi.fn(() => new MockAudioNode());
  createBiquadFilter = vi.fn(() => new MockAudioNode());
  createDynamicsCompressor = vi.fn(() => {
    const node = new MockCompressorNode();
    this.lastCompressorNode = node;
    return node;
  });
  createAnalyser = vi.fn(() => {
    const node = new MockAnalyserNode();
    this.lastAnalyserNode = node;
    return node;
  });
  createGain = vi.fn(() => {
    const node = new MockAudioNode();
    this.gainNodes.push(node);
    this.lastGainNode = node;
    return node;
  });
  resume = vi.fn(async () => {
    this.state = "running";
  });
  suspend = vi.fn(async () => {
    this.state = "suspended";
  });
  close = vi.fn().mockResolvedValue(undefined);
}

describe("WebAudioEngine fade & concurrency guards", () => {
  const createdAudios: MockAudioElement[] = [];
  let createdCtx: MockAudioContext | null = null;

  beforeEach(() => {
    vi.useFakeTimers();
    createdAudios.length = 0;
    createdCtx = null;

    vi.stubGlobal(
      "Audio",
      vi.fn(() => {
        const el = new MockAudioElement();
        createdAudios.push(el);
        return el;
      })
    );
    vi.stubGlobal("window", {
      AudioContext: vi.fn(() => {
        createdCtx = new MockAudioContext();
        return createdCtx;
      }),
      setTimeout: globalThis.setTimeout.bind(globalThis),
      clearTimeout: globalThis.clearTimeout.bind(globalThis),
    });
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.resetModules();
  });

  it("never triggers a ghost pause after rapid double pause() followed by play()", async () => {
    const { WebAudioEngine } = await import("@/services/audioEngine");
    createdAudios.length = 0;
    const engine = new WebAudioEngine();
    const mainAudio = createdAudios[0];

    await engine.play();
    expect(mainAudio.paused).toBe(false);
    mainAudio.pauseSpy.mockClear();

    // Two rapid pause() calls within the 160ms fade-out window
    engine.pause();
    vi.advanceTimersByTime(50);
    engine.pause();
    vi.advanceTimersByTime(30);

    // User resumes playback before either fade-out timer finishes
    await engine.play();
    expect(mainAudio.paused).toBe(false);

    // Advance well past 160ms: neither pause timer should fire
    vi.advanceTimersByTime(300);
    expect(mainAudio.pauseSpy).not.toHaveBeenCalled();
    expect(mainAudio.paused).toBe(false);
    engine.dispose();
  });

  it("does not overwrite pause fade-out if an in-flight play() resolves after pause()", async () => {
    const { WebAudioEngine } = await import("@/services/audioEngine");
    createdAudios.length = 0;
    const engine = new WebAudioEngine();
    const mainAudio = createdAudios[0];

    let resolvePlay!: () => void;
    mainAudio.playImpl = () =>
      new Promise<void>((resolve) => {
        mainAudio.paused = false;
        resolvePlay = resolve;
      });

    const playPromise = engine.play();
    const gainParam = createdCtx!.lastGainNode!.gain;
    gainParam.linearRampToValueAtTime.mockClear();

    // Pause interrupts the pending play()
    engine.pause();
    expect(gainParam.linearRampToValueAtTime).toHaveBeenCalledTimes(1);
    expect(gainParam.linearRampToValueAtTime.mock.calls[0][0]).toBeCloseTo(
      0.0001
    );

    // Pending play() resolves afterwards -> must NOT schedule a fade-in ramp
    resolvePlay();
    await playPromise;
    expect(gainParam.linearRampToValueAtTime).toHaveBeenCalledTimes(1);
    engine.dispose();
  });

  it("unbinds all audio DOM listeners on dispose() and never seeks to negative time on ultra-short audio", async () => {
    const { WebAudioEngine } = await import("@/services/audioEngine");
    createdAudios.length = 0;
    const engine = new WebAudioEngine();
    const mainAudio = createdAudios[0];

    mainAudio.readyState = 1;
    mainAudio.duration = 0.02;
    engine.seek(1);
    expect(mainAudio.currentTime).toBe(0);

    engine.dispose();
    expect(mainAudio.removeEventListener).toHaveBeenCalledTimes(6);
    expect(mainAudio.removeEventListener.mock.calls.map((c) => c[0]).sort()).toEqual(
      mainAudio.addEventListener.mock.calls.map((c) => c[0]).sort()
    );
  });

  it("suspends AudioContext after pause fade-out completes and resumes on subsequent play()", async () => {
    const { WebAudioEngine } = await import("@/services/audioEngine");
    createdAudios.length = 0;
    const engine = new WebAudioEngine();
    const mainAudio = createdAudios[0];

    await engine.play();
    expect(createdCtx!.state).toBe("running");

    engine.pause();
    expect(createdCtx!.suspend).not.toHaveBeenCalled();

    // Advance past 160ms fade-out window -> audio pauses and AudioContext suspends
    vi.advanceTimersByTime(170);
    expect(mainAudio.pauseSpy).toHaveBeenCalledTimes(1);
    expect(createdCtx!.suspend).toHaveBeenCalledTimes(1);
    expect(createdCtx!.state).toBe("suspended");

    // Next play() resumes the suspended AudioContext
    await engine.play();
    expect(createdCtx!.resume).toHaveBeenCalledTimes(1);
    expect(createdCtx!.state).toBe("running");

    engine.dispose();
  });

  it("does not suspend AudioContext when play() cancels an in-flight pause fade-out", async () => {
    const { WebAudioEngine } = await import("@/services/audioEngine");
    createdAudios.length = 0;
    const engine = new WebAudioEngine();

    await engine.play();
    engine.pause();
    vi.advanceTimersByTime(60);

    await engine.play();
    vi.advanceTimersByTime(250);
    expect(createdCtx!.suspend).not.toHaveBeenCalled();
    expect(createdCtx!.state).toBe("running");

    engine.dispose();
  });

  it("waits for loadedmetadata and seeks BEFORE calling audio.play() when resuming from startAtSec > 0", async () => {
    const { WebAudioEngine } = await import("@/services/audioEngine");
    createdAudios.length = 0;
    const engine = new WebAudioEngine();
    const mainAudio = createdAudios[0];

    let playCalledAtCurrentTime: number | null = null;
    mainAudio.playImpl = async () => {
      playCalledAtCurrentTime = mainAudio.currentTime;
      mainAudio.paused = false;
    };

    const loadPromise = engine.load("http://aria.localhost/audio/1/lossless_flac", true, 84.5);

    // Before loadedmetadata fires, play() must NOT have started from 00:00
    await Promise.resolve();
    expect(playCalledAtCurrentTime).toBeNull();

    mainAudio.emit("loadedmetadata");
    await loadPromise;

    expect(playCalledAtCurrentTime).toBeCloseTo(84.5);
    expect(mainAudio.paused).toBe(false);
    engine.dispose();
  });

  it("preserves pendingStartSec across 1500ms metadata timeout and seeks once loadedmetadata eventually fires", async () => {
    const { WebAudioEngine } = await import("@/services/audioEngine");
    createdAudios.length = 0;
    const engine = new WebAudioEngine();
    const mainAudio = createdAudios[0];

    const loadPromise = engine.load(
      "http://aria.localhost/audio/2/hires_flac",
      true,
      112.4
    );

    // Slow network: 1500ms passes while readyState is still 0
    vi.advanceTimersByTime(1500);
    await loadPromise;
    expect(mainAudio.readyState).toBe(0);
    expect(mainAudio.currentTime).toBe(0);

    // Metadata finally arrives later -> pendingStartSec must still be applied instead of lost
    mainAudio.emit("loadedmetadata");
    expect(mainAudio.currentTime).toBeCloseTo(112.4);
    engine.dispose();
  });

  it("recreates HTMLAudioElement cleanly if reused after dispose()", async () => {
    const { WebAudioEngine } = await import("@/services/audioEngine");
    createdAudios.length = 0;
    const engine = new WebAudioEngine();
    const firstAudio = createdAudios[0];

    await engine.play();
    engine.dispose();

    await engine.play();
    expect(createdAudios.length).toBeGreaterThan(2);
    expect(createdAudios[2]).not.toBe(firstAudio);
    expect(createdAudios[2].paused).toBe(false);
    engine.dispose();
  });

  it("does not hang play() when AudioContext.resume() stays pending without user gesture", async () => {
    const { WebAudioEngine } = await import("@/services/audioEngine");
    createdAudios.length = 0;
    const engine = new WebAudioEngine();
    const mainAudio = createdAudios[0];

    await engine.play();
    createdCtx!.state = "suspended";
    createdCtx!.resume.mockImplementationOnce(() => new Promise<void>(() => {}));
    mainAudio.paused = true;

    let finished = false;
    const playPromise = engine.play().then(() => {
      finished = true;
    });

    await Promise.resolve();
    expect(finished).toBe(false);

    vi.advanceTimersByTime(260);
    await playPromise;

    expect(finished).toBe(true);
    expect(mainAudio.paused).toBe(false);
    engine.dispose();
  });

  it("reports paused immediately during 160ms fade-out without duplicates and silences events on stop()", async () => {
    const { WebAudioEngine } = await import("@/services/audioEngine");
    createdAudios.length = 0;
    const engine = new WebAudioEngine();
    const mainAudio = createdAudios[0];

    const onStateChange = vi.fn();
    const onTimeUpdate = vi.fn();
    const onEnded = vi.fn();
    engine.setCallbacks({
      onTimeUpdate,
      onEnded,
      onError: vi.fn(),
      onStateChange,
    });

    await engine.load("http://aria.localhost/audio/9/lossless_flac", true);
    mainAudio.emit("play");
    expect(onStateChange).toHaveBeenLastCalledWith(true);
    onStateChange.mockClear();

    // Pause emits false immediately before 160ms fade completes
    engine.pause();
    expect(onStateChange).toHaveBeenCalledTimes(1);
    expect(onStateChange).toHaveBeenLastCalledWith(false);

    // DOM pause firing at end of fade must be deduplicated
    vi.advanceTimersByTime(170);
    mainAudio.emit("pause");
    expect(onStateChange).toHaveBeenCalledTimes(1);

    // stop() clears activeUrl so stale timeupdate/ended events cannot leak
    engine.stop();
    mainAudio.emit("timeupdate");
    mainAudio.emit("ended");
    expect(onTimeUpdate).not.toHaveBeenCalled();
    expect(onEnded).not.toHaveBeenCalled();
    engine.dispose();
  });

  it("samples phase-stabilized time-domain waveform when playing and zeroes buffer when paused or muted", async () => {
    const { WebAudioEngine } = await import("@/services/audioEngine");
    createdAudios.length = 0;
    const engine = new WebAudioEngine();
    const out = new Float32Array(32);

    // Before play, paused -> inactive and zeroes output
    out.fill(0.5);
    expect(engine.sampleWaveform(out)).toEqual({ active: false, peak: 0, rms: 0 });
    expect(out.every((v) => v === 0)).toBe(true);

    await engine.play();
    expect(createdCtx?.lastAnalyserNode).not.toBeNull();

    // Synthesize a clean sine wave starting negative so rising zero-crossing trigger kicks in
    const buf = createdCtx!.lastAnalyserNode!.timeDomainData;
    for (let i = 0; i < buf.length; i++) {
      buf[i] = Math.sin(((i - 12) / 32) * Math.PI * 2) * 0.6;
    }

    const sample = engine.sampleWaveform(out);
    expect(sample.active).toBe(true);
    expect(out[0]).toBeGreaterThan(0);
    expect(sample.peak).toBeGreaterThan(0.5);
    expect(sample.rms).toBeGreaterThan(0.3);

    // Muted -> inactive and zeroes output
    engine.setMuted(true);
    expect(engine.sampleWaveform(out)).toEqual({ active: false, peak: 0, rms: 0 });
    expect(out.every((v) => v === 0)).toBe(true);

    engine.dispose();
  });

  it("fades out outgoing playing track before switching src when trackFadeEnabled is true and skips wait when disabled", async () => {
    const { WebAudioEngine } = await import("@/services/audioEngine");
    createdAudios.length = 0;
    const engine = new WebAudioEngine();
    const mainAudio = createdAudios[0];

    await engine.load("http://aria.localhost/audio/10/lossless_flac", true);
    expect(mainAudio.paused).toBe(false);
    expect(mainAudio.src).toBe("http://aria.localhost/audio/10/lossless_flac");

    // Switching while playing fades out for 180ms before swapping src
    const switchPromise = engine.load(
      "http://aria.localhost/audio/11/lossless_flac",
      true
    );
    await Promise.resolve();
    expect(mainAudio.src).toBe("http://aria.localhost/audio/10/lossless_flac");

    // A rapid newer load supersedes the in-flight fade-out cleanly
    const newerSwitch = engine.load(
      "http://aria.localhost/audio/12/lossless_flac",
      true
    );
    vi.advanceTimersByTime(190);
    await Promise.all([switchPromise, newerSwitch]);
    expect(mainAudio.src).toBe("http://aria.localhost/audio/12/lossless_flac");
    expect(mainAudio.paused).toBe(false);

    // Disabling trackFade switches src immediately without waiting for fade-out timer
    engine.setTrackFadeEnabled(false);
    const instantSwitch = engine.load(
      "http://aria.localhost/audio/13/lossless_flac",
      true
    );
    expect(mainAudio.src).toBe("http://aria.localhost/audio/13/lossless_flac");
    await instantSwitch;

    engine.dispose();
  });

  it("toggles loudness normalization compressor parameters smoothly without recreating graph", async () => {
    const { WebAudioEngine } = await import("@/services/audioEngine");
    createdAudios.length = 0;
    const engine = new WebAudioEngine();

    await engine.play();
    const comp = createdCtx?.lastCompressorNode;
    expect(comp).not.toBeNull();
    // Default bypass state: ratio 1, threshold 0
    expect(comp!.ratio.value).toBe(1);
    expect(comp!.threshold.value).toBe(0);

    engine.setLoudnessNormalization(true);
    expect(comp!.threshold.value).toBe(-18);
    expect(comp!.ratio.value).toBeCloseTo(3.2);
    // Makeup gain node is created right after compressor (before master gainNode)
    const makeupGain = createdCtx!.gainNodes[1];
    expect(makeupGain.gain.value).toBeCloseTo(1.26);

    engine.setLoudnessNormalization(false);
    expect(comp!.threshold.value).toBe(0);
    expect(comp!.ratio.value).toBe(1);
    expect(makeupGain.gain.value).toBeCloseTo(1.0);

    engine.dispose();
  });

  it("fadeOutAndStop fades out playing track and detaches outgoing callbacks immediately", async () => {
    vi.useFakeTimers();
    try {
      const { WebAudioEngine } = await import("@/services/audioEngine");
      createdAudios.length = 0;
      const engine = new WebAudioEngine();
      const mainAudio = createdAudios[0];
      const onTimeUpdate = vi.fn();
      const onEnded = vi.fn();
      const onStateChange = vi.fn();
      engine.setCallbacks({
        onTimeUpdate,
        onEnded,
        onError: vi.fn(),
        onStateChange,
      });

      await engine.load("http://aria.localhost/audio/21/lossless_flac", true);
      expect(mainAudio.paused).toBe(false);
      onTimeUpdate.mockClear();
      onEnded.mockClear();

      const fadePromise = engine.fadeOutAndStop();
      // Audio continues fading for 180ms, but outgoing callbacks are detached immediately
      expect(mainAudio.paused).toBe(false);
      mainAudio.emit("timeupdate");
      mainAudio.emit("ended");
      expect(onTimeUpdate).not.toHaveBeenCalled();
      expect(onEnded).not.toHaveBeenCalled();

      await vi.advanceTimersByTimeAsync(200);
      await fadePromise;
      expect(mainAudio.paused).toBe(true);
      expect(onStateChange).toHaveBeenLastCalledWith(false);

      engine.dispose();
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not override mute applied while audio.play() is pending", async () => {
    const { WebAudioEngine } = await import("@/services/audioEngine");
    createdAudios.length = 0;
    const engine = new WebAudioEngine();
    const mainAudio = createdAudios[0];
    engine.setVolume(0.8);

    let resolvePlay!: () => void;
    mainAudio.play = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolvePlay = () => {
            mainAudio.paused = false;
            resolve();
          };
        })
    );

    const playPromise = engine.play();
    // Mute while play() is still buffering
    engine.setMuted(true);
    resolvePlay();
    await playPromise;

    const gain = createdCtx!.lastGainNode!.gain;
    expect(gain.value).toBe(0);
    expect(gain.linearRampToValueAtTime).toHaveBeenLastCalledWith(
      0,
      expect.any(Number)
    );

    engine.dispose();
  });
});
