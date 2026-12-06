import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

class MockAudioElement {
  crossOrigin = "";
  preload = "";
  src = "";
  volume = 1;
  currentTime = 0;
  duration = 180;
  paused = true;
  error: { code: number } | null = null;
  playImpl: () => Promise<void> = async () => {
    this.paused = false;
  };
  pauseSpy = vi.fn(() => {
    this.paused = true;
  });
  loadSpy = vi.fn();
  removeAttribute = vi.fn();
  addEventListener = vi.fn();
  removeEventListener = vi.fn();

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

class MockAudioContext {
  state = "running";
  currentTime = 1.0;
  destination = new MockAudioNode();
  lastGainNode: MockAudioNode | null = null;

  createMediaElementSource = vi.fn(() => new MockAudioNode());
  createBiquadFilter = vi.fn(() => new MockAudioNode());
  createGain = vi.fn(() => {
    const node = new MockAudioNode();
    this.lastGainNode = node;
    return node;
  });
  resume = vi.fn().mockResolvedValue(undefined);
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

    mainAudio.duration = 0.02;
    engine.seek(1);
    expect(mainAudio.currentTime).toBe(0);

    engine.dispose();
    expect(mainAudio.removeEventListener).toHaveBeenCalledTimes(6);
    expect(mainAudio.removeEventListener.mock.calls.map((c) => c[0]).sort()).toEqual(
      mainAudio.addEventListener.mock.calls.map((c) => c[0]).sort()
    );
  });
});
