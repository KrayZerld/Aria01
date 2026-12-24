import { beforeEach, describe, expect, it, vi } from "vitest";
import type {
  AudioCommandResult,
  AudioSnapshot,
  AudioSourceRef,
} from "@/types/music";

const apiMocks = vi.hoisted(() => ({
  audioLoad: vi.fn(),
  audioPlay: vi.fn(),
  audioPause: vi.fn(),
  audioStop: vi.fn(),
  audioFadeOutAndStop: vi.fn(),
  audioSeek: vi.fn(),
  audioSetVolume: vi.fn(),
  audioSetMuted: vi.fn(),
  audioSetTrackFade: vi.fn(),
  audioSetGaplessEnabled: vi.fn(),
  audioPrepareNext: vi.fn(),
  audioClearNext: vi.fn(),
  audioSetEqPreset: vi.fn(),
  audioSetLoudnessNormalization: vi.fn(),
  audioSetWaveformEnabled: vi.fn(),
  audioPreload: vi.fn(),
  audioClearPreload: vi.fn(),
  audioGetSnapshot: vi.fn(),
}));

const listenMock = vi.hoisted(() =>
  vi.fn(async () => () => {})
);

vi.mock("@tauri-apps/api/event", () => ({
  listen: listenMock,
}));

vi.mock("@/services/tauriApi", () => ({
  tauriApi: apiMocks,
}));

import { RustAudioEngine } from "@/services/audioEngine";

function makeSnapshot(overrides: Partial<AudioSnapshot> = {}): AudioSnapshot {
  return {
    requestId: 1,
    generation: 1,
    epoch: 1,
    eventSeq: 1,
    trackId: 1001,
    state: "Playing",
    desiredPlaying: true,
    currentSec: 0,
    durationSec: 200,
    seekable: true,
    volume: 0.78,
    muted: false,
    waveformEnabled: false,
    trackFadeEnabled: true,
    gaplessEnabled: true,
    eqPreset: "flat",
    loudnessNormalization: false,
    outputDeviceId: null,
    signalPath: null,
    ...overrides,
  };
}

function okResult(overrides: Partial<AudioSnapshot> = {}): AudioCommandResult {
  return {
    snapshot: makeSnapshot(overrides),
    errorCode: null,
    message: null,
  };
}

const sampleSource: AudioSourceRef = {
  trackId: 1001,
  qualityKey: "lossless_flac",
  isTrial: false,
  trialStartMs: null,
  trialEndMs: null,
};

describe("RustAudioEngine", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    apiMocks.audioLoad.mockResolvedValue(okResult());
    apiMocks.audioPlay.mockResolvedValue(okResult());
    apiMocks.audioPause.mockResolvedValue(okResult({ state: "Paused" }));
    apiMocks.audioStop.mockResolvedValue(okResult({ state: "Idle" }));
    apiMocks.audioFadeOutAndStop.mockResolvedValue(okResult({ state: "Stopping" }));
    apiMocks.audioSeek.mockResolvedValue(okResult());
    apiMocks.audioSetVolume.mockResolvedValue(okResult());
    apiMocks.audioSetMuted.mockResolvedValue(okResult());
    apiMocks.audioSetTrackFade.mockResolvedValue(okResult());
    apiMocks.audioSetEqPreset.mockResolvedValue(okResult());
    apiMocks.audioSetLoudnessNormalization.mockResolvedValue(okResult());
    apiMocks.audioSetWaveformEnabled.mockResolvedValue(okResult());
    apiMocks.audioPreload.mockResolvedValue(okResult());
    apiMocks.audioClearPreload.mockResolvedValue(okResult());
    apiMocks.audioGetSnapshot.mockResolvedValue(
      okResult({ requestId: 0, generation: 0, eventSeq: 0, state: "Idle" })
    );
  });

  it("loads AudioSourceRef via native IPC and tracks generation for transport commands", async () => {
    const engine = new RustAudioEngine();
    apiMocks.audioLoad.mockResolvedValueOnce(
      okResult({ requestId: 1, generation: 7, eventSeq: 1 })
    );

    await engine.load(sampleSource, true, 12.5, "Test Song");

    expect(apiMocks.audioLoad).toHaveBeenCalledWith(
      1,
      sampleSource,
      true,
      12500,
      "Test Song",
      null
    );

    await engine.seek(45.2);
    expect(apiMocks.audioSeek).toHaveBeenCalledWith(7, 45200);

    engine.pause();
    expect(apiMocks.audioPause).toHaveBeenCalledWith(7);

    await engine.play();
    expect(apiMocks.audioPlay).toHaveBeenCalledWith(7);

    engine.dispose();
  });

  it("filters stale generation, stale requestId, and out-of-order eventSeq events", async () => {
    const engine = new RustAudioEngine();
    const onTimeUpdate = vi.fn();
    const onStateChange = vi.fn();
    const onEnded = vi.fn();
    const onError = vi.fn();
    engine.setCallbacks({ onTimeUpdate, onStateChange, onEnded, onError });

    apiMocks.audioLoad.mockResolvedValueOnce(
      okResult({ requestId: 1, generation: 2, eventSeq: 1 })
    );
    await engine.load(sampleSource, true, 0, "Track A");

    // Stale generation=1 event must be dropped
    engine.handleStateEvent({
      requestId: 1,
      generation: 1,
      epoch: 1,
      eventSeq: 99,
      state: "Ended",
      errorCode: null,
      message: null,
    });
    expect(onEnded).not.toHaveBeenCalled();

    // Valid Playing state event
    engine.handleStateEvent({
      requestId: 1,
      generation: 2,
      epoch: 1,
      eventSeq: 2,
      state: "Playing",
      errorCode: null,
      message: null,
    });
    expect(onStateChange).toHaveBeenCalledWith(true);

    // Valid progress event
    engine.handleProgressEvent({
      requestId: 1,
      generation: 2,
      epoch: 1,
      eventSeq: 5,
      currentSec: 30,
      durationSec: 210,
    });
    expect(onTimeUpdate).toHaveBeenCalledWith(30, 210);

    // Out-of-order lower eventSeq must be ignored
    engine.handleProgressEvent({
      requestId: 1,
      generation: 2,
      epoch: 1,
      eventSeq: 4,
      currentSec: 12,
      durationSec: 210,
    });
    expect(onTimeUpdate).toHaveBeenCalledTimes(1);

    // Real Ended event fires onStateChange(false) + onEnded()
    engine.handleStateEvent({
      requestId: 1,
      generation: 2,
      epoch: 1,
      eventSeq: 6,
      state: "Ended",
      errorCode: null,
      message: null,
    });
    expect(onStateChange).toHaveBeenLastCalledWith(false);
    expect(onEnded).toHaveBeenCalledTimes(1);

    engine.dispose();
  });

  it("ignores Cancelled/Superseded errors and forwards structured errorCode for real failures", async () => {
    const engine = new RustAudioEngine();
    const onError = vi.fn();
    const onStateChange = vi.fn();
    engine.setCallbacks({
      onTimeUpdate: vi.fn(),
      onStateChange,
      onEnded: vi.fn(),
      onError,
    });

    apiMocks.audioLoad.mockResolvedValueOnce(
      okResult({ requestId: 1, generation: 3, eventSeq: 1 })
    );
    await engine.load(sampleSource, true);

    engine.handleStateEvent({
      requestId: 1,
      generation: 3,
      epoch: 1,
      eventSeq: 2,
      state: "Error",
      errorCode: "Superseded",
      message: "superseded",
    });
    expect(onError).not.toHaveBeenCalled();

    engine.handleStateEvent({
      requestId: 1,
      generation: 3,
      epoch: 1,
      eventSeq: 3,
      state: "Error",
      errorCode: "DeviceLost",
      message: "音频输出设备已断开",
    });
    expect(onError).toHaveBeenCalledWith(
      "音频输出设备已断开",
      "DeviceLost",
      true
    );

    // Active-generation Cancelled must reset state and notify Store (P1-02)
    onError.mockClear();
    engine.handleStateEvent({
      requestId: 1,
      generation: 3,
      epoch: 1,
      eventSeq: 4,
      state: "Error",
      errorCode: "Cancelled",
      message: "播放请求已取消",
    });
    expect(onError).toHaveBeenCalledWith("播放请求已取消", "Cancelled", false);

    engine.dispose();
  });

  it("resumes requestId above Rust snapshot after WebView rebuild (P0-01)", async () => {
    apiMocks.audioGetSnapshot.mockResolvedValueOnce(
      okResult({ requestId: 20, generation: 9, eventSeq: 40, state: "Paused" })
    );
    apiMocks.audioLoad.mockResolvedValueOnce(
      okResult({ requestId: 21, generation: 10, eventSeq: 1, state: "Loading" })
    );

    const engine = new RustAudioEngine();
    await engine.load(sampleSource, true, 0, "Resumed Song");

    expect(apiMocks.audioLoad).toHaveBeenCalledWith(
      21,
      sampleSource,
      true,
      0,
      "Resumed Song",
      null
    );
    engine.dispose();
  });

  it("does not swallow authoritative state events when command snapshot arrives first (P1-04)", async () => {
    const engine = new RustAudioEngine();
    const onStateChange = vi.fn();
    engine.setCallbacks({
      onTimeUpdate: vi.fn(),
      onStateChange,
      onEnded: vi.fn(),
      onError: vi.fn(),
    });

    apiMocks.audioLoad.mockResolvedValueOnce(
      okResult({ requestId: 1, generation: 2, eventSeq: 1, state: "Loading" })
    );
    await engine.load(sampleSource, true);

    engine.handleStateEvent({
      requestId: 1,
      generation: 2,
      epoch: 1,
      eventSeq: 2,
      state: "Playing",
      errorCode: null,
      message: null,
    });
    expect(onStateChange).toHaveBeenLastCalledWith(true);

    // Pause command returns snapshot with eventSeq=3 BEFORE the Paused event arrives
    apiMocks.audioPause.mockResolvedValueOnce(
      okResult({ requestId: 1, generation: 2, eventSeq: 3, state: "Paused" })
    );
    engine.pause();
    await Promise.resolve();

    // Authoritative Paused event with eventSeq=3 must NOT be dropped
    engine.handleStateEvent({
      requestId: 1,
      generation: 2,
      epoch: 1,
      eventSeq: 3,
      state: "Paused",
      errorCode: null,
      message: null,
    });
    expect(onStateChange).toHaveBeenLastCalledWith(false);

    engine.dispose();
  });

  it("sends fadeOutAndStop with expectedGeneration and honors trackFadeEnabled", async () => {
    const engine = new RustAudioEngine();
    engine.setCallbacks({
      onTimeUpdate: vi.fn(),
      onStateChange: vi.fn(),
      onEnded: vi.fn(),
      onError: vi.fn(),
    });
    apiMocks.audioLoad.mockResolvedValueOnce(
      okResult({ requestId: 1, generation: 4, eventSeq: 1 })
    );
    await engine.load(sampleSource, true);
    engine.handleStateEvent({
      requestId: 1,
      generation: 4,
      epoch: 1,
      eventSeq: 2,
      state: "Playing",
      errorCode: null,
      message: null,
    });

    await engine.fadeOutAndStop();
    expect(apiMocks.audioFadeOutAndStop).toHaveBeenCalledWith(4, 180);

    engine.setTrackFadeEnabled(false);
    expect(apiMocks.audioSetTrackFade).toHaveBeenCalledWith(false);
    await engine.fadeOutAndStop();
    expect(apiMocks.audioFadeOutAndStop).toHaveBeenLastCalledWith(4, 0);

    engine.dispose();
  });

  it("forwards preload, clearPreload, and syncSnapshot cleanly", async () => {
    const engine = new RustAudioEngine();
    engine.preload(sampleSource);
    expect(apiMocks.audioPreload).toHaveBeenCalledWith(sampleSource);

    engine.clearPreload();
    expect(apiMocks.audioClearPreload).toHaveBeenCalledTimes(1);

    apiMocks.audioGetSnapshot.mockResolvedValueOnce(
      okResult({ state: "Paused" })
    );
    const snap = await engine.syncSnapshot();
    expect(snap?.state).toBe("Paused");

    engine.dispose();
  });

  it("forwards EQ, loudness normalization, and waveform probe events cleanly", () => {
    const engine = new RustAudioEngine();

    engine.setEqPreset("vocal");
    expect(apiMocks.audioSetEqPreset).toHaveBeenCalledWith("vocal");

    engine.setLoudnessNormalization(true);
    expect(apiMocks.audioSetLoudnessNormalization).toHaveBeenCalledWith(true);

    engine.setWaveformEnabled(true);
    expect(apiMocks.audioSetWaveformEnabled).toHaveBeenCalledWith(true);
    // Deduplicates redundant identical state
    engine.setWaveformEnabled(true);
    expect(apiMocks.audioSetWaveformEnabled).toHaveBeenCalledTimes(1);

    const out = new Float32Array(128);
    expect(engine.sampleWaveform(out).active).toBe(false);

    const samples = Array.from({ length: 128 }, (_, i) => (i % 2 === 0 ? 0.5 : -0.5));
    engine.handleWaveformEvent({
      active: true,
      peak: 0.5,
      rms: 0.35,
      samples,
    });
    const activeSample = engine.sampleWaveform(out);
    expect(activeSample).toEqual({ active: true, peak: 0.5, rms: 0.35 });
    expect(out[0]).toBeCloseTo(0.5);
    expect(out[1]).toBeCloseTo(-0.5);

    engine.handleWaveformEvent({
      active: false,
      peak: 0,
      rms: 0,
      samples: [],
    });
    expect(engine.sampleWaveform(out)).toEqual({ active: false, peak: 0, rms: 0 });
    expect(out[0]).toBe(0);

    // Late active waveform frame after disabling must be ignored
    engine.setWaveformEnabled(false);
    engine.handleWaveformEvent({
      active: true,
      peak: 0.8,
      rms: 0.5,
      samples,
    });
    expect(engine.sampleWaveform(out).active).toBe(false);

    engine.dispose();
  });

  it("rejects stale initial syncSnapshot when newer events already arrived (P2-06)", async () => {
    let resolveSnap!: (res: AudioCommandResult) => void;
    apiMocks.audioGetSnapshot.mockImplementationOnce(
      () =>
        new Promise<AudioCommandResult>((resolve) => {
          resolveSnap = resolve;
        })
    );

    const engine = new RustAudioEngine();
    const onStateChange = vi.fn();
    engine.setCallbacks({
      onTimeUpdate: vi.fn(),
      onStateChange,
      onEnded: vi.fn(),
      onError: vi.fn(),
    });

    const syncPromise = engine.syncSnapshot();
    await new Promise((r) => setTimeout(r, 0));
    // Newer Playing event (gen=4, seq=12) arrives before initial snapshot (gen=4, seq=10) resolves
    engine.handleStateEvent({
      requestId: 3,
      generation: 4,
      epoch: 1,
      eventSeq: 12,
      state: "Playing",
      errorCode: null,
      message: null,
    });
    expect(onStateChange).toHaveBeenLastCalledWith(true);

    resolveSnap(
      okResult({
        requestId: 3,
        generation: 4,
        eventSeq: 10,
        state: "Paused",
        desiredPlaying: false,
      })
    );
    const snap = await syncPromise;
    expect(snap).toBeNull();
    // Must stay Playing without regressing to stale Paused snapshot
    expect(onStateChange).toHaveBeenCalledTimes(1);

    engine.dispose();
  });

  it("serializes pause and play IPC commands so slow pause never overtakes later play (P1-03)", async () => {
    const engine = new RustAudioEngine();
    const order: string[] = [];

    apiMocks.audioLoad.mockResolvedValueOnce(
      okResult({ requestId: 1, generation: 5, eventSeq: 1, state: "Playing" })
    );
    await engine.load(sampleSource, true);

    let resolvePause!: (res: AudioCommandResult) => void;
    apiMocks.audioPause.mockImplementationOnce(
      () =>
        new Promise<AudioCommandResult>((resolve) => {
          order.push("pause:start");
          resolvePause = resolve;
        })
    );
    apiMocks.audioPlay.mockImplementationOnce(async () => {
      order.push("play:start");
      return okResult({
        requestId: 1,
        generation: 5,
        eventSeq: 3,
        state: "Playing",
        desiredPlaying: true,
      });
    });

    engine.pause();
    const playPromise = engine.play();
    await new Promise((r) => setTimeout(r, 0));

    // audioPlay must not be dispatched until audioPause completes
    expect(order).toEqual(["pause:start"]);
    expect(apiMocks.audioPlay).not.toHaveBeenCalled();

    resolvePause(
      okResult({
        requestId: 1,
        generation: 5,
        eventSeq: 2,
        state: "Paused",
        desiredPlaying: false,
      })
    );
    await playPromise;

    expect(order).toEqual(["pause:start", "play:start"]);
    expect(apiMocks.audioPause).toHaveBeenCalledTimes(1);
    expect(apiMocks.audioPlay).toHaveBeenCalledTimes(1);

    engine.dispose();
  });

  it("buffers early next-generation progress/state until transitioned confirms track identity (P1-02)", () => {
    const engine = new RustAudioEngine();
    const events: string[] = [];
    engine.setCallbacks({
      onTimeUpdate: (sec) => events.push(`time:${sec}`),
      onEnded: () => events.push("ended"),
      onError: () => events.push("error"),
      onStateChange: (playing) => events.push(`playing:${playing}`),
      onTransitioned: (ev) => events.push(`transition:${ev.trackId}`),
    });

    engine.adoptSnapshot(
      makeSnapshot({
        requestId: 1,
        generation: 1,
        epoch: 1,
        eventSeq: 1,
        trackId: 1001,
        state: "Playing",
        desiredPlaying: true,
        currentSec: 199,
      })
    );
    events.length = 0;

    // Next-generation progress and pause arrive BEFORE transitioned
    engine.handleProgressEvent({
      requestId: 2,
      generation: 2,
      epoch: 1,
      eventSeq: 2,
      currentSec: 3.5,
      durationSec: 180,
    });
    engine.handleStateEvent({
      requestId: 2,
      generation: 2,
      epoch: 1,
      eventSeq: 3,
      state: "Paused",
      errorCode: null,
      message: null,
    });

    // Must not pollute track A before transitioned arrives
    expect(events).toEqual([]);

    engine.handleTransitionEvent({
      transitionSeq: 1,
      prepareId: 10,
      fromGeneration: 1,
      toGeneration: 2,
      trackId: 2002,
      targetIndex: 1,
      snapshot: makeSnapshot({
        requestId: 2,
        generation: 2,
        epoch: 1,
        eventSeq: 1,
        trackId: 2002,
        state: "Playing",
        desiredPlaying: true,
        currentSec: 0,
        durationSec: 180,
      }),
      playbackSnapshot: null,
      resolvedAudio: null,
    });

    // Transition fires first, then buffered progress and paused state replay in order
    expect(events).toEqual(["transition:2002", "time:3.5", "playing:false"]);
    expect(engine.getCurrentTime()).toBe(3.5);

    engine.dispose();
  });

  it("rejects stale transitioned events from older generation/requestId (P1-01)", () => {
    const engine = new RustAudioEngine();
    const transitioned = vi.fn();
    engine.setCallbacks({
      onTimeUpdate: vi.fn(),
      onEnded: vi.fn(),
      onError: vi.fn(),
      onStateChange: vi.fn(),
      onTransitioned: transitioned,
    });

    engine.adoptSnapshot(
      makeSnapshot({
        requestId: 5,
        generation: 4,
        epoch: 1,
        eventSeq: 2,
        trackId: 3003,
        state: "Playing",
        desiredPlaying: true,
      })
    );

    engine.handleTransitionEvent({
      transitionSeq: 1,
      prepareId: 9,
      fromGeneration: 2,
      toGeneration: 3,
      trackId: 2002,
      targetIndex: 1,
      snapshot: makeSnapshot({
        requestId: 4,
        generation: 3,
        epoch: 1,
        eventSeq: 1,
        trackId: 2002,
      }),
      playbackSnapshot: null,
      resolvedAudio: null,
    });

    expect(transitioned).not.toHaveBeenCalled();
    engine.dispose();
  });

  it("retries manual load once above native snapshot when gapless consumes the same requestId (P1-01)", async () => {
    const engine = new RustAudioEngine();
    apiMocks.audioGetSnapshot
      .mockResolvedValueOnce(
        okResult({ requestId: 10, generation: 1, eventSeq: 1, trackId: 1001 })
      )
      .mockResolvedValueOnce(
        okResult({ requestId: 11, generation: 2, eventSeq: 1, trackId: 2002 })
      );
    apiMocks.audioLoad
      .mockResolvedValueOnce({
        snapshot: null,
        errorCode: "Superseded",
        message: "Superseded",
      })
      .mockResolvedValueOnce(
        okResult({ requestId: 12, generation: 3, eventSeq: 1, trackId: 3003 })
      );

    await engine.load(
      {
        trackId: 3003,
        qualityKey: "lossless",
        isTrial: false,
        trialStartMs: null,
        trialEndMs: null,
      },
      true
    );

    expect(apiMocks.audioLoad).toHaveBeenCalledTimes(2);
    expect(apiMocks.audioLoad.mock.calls[0][0]).toBe(11);
    expect(apiMocks.audioLoad.mock.calls[1][0]).toBe(12);
    engine.dispose();
  });

  it("replays early Playing event after manual load command snapshot arrives (P1-02)", async () => {
    const engine = new RustAudioEngine();
    const states: boolean[] = [];
    engine.setCallbacks({
      onTimeUpdate: vi.fn(),
      onEnded: vi.fn(),
      onError: vi.fn(),
      onStateChange: (playing) => states.push(playing),
    });

    engine.adoptSnapshot(
      makeSnapshot({
        requestId: 1,
        generation: 1,
        epoch: 1,
        eventSeq: 1,
        state: "Paused",
        desiredPlaying: false,
      })
    );
    states.length = 0;

    let resolveLoad!: (res: AudioCommandResult) => void;
    apiMocks.audioLoad.mockImplementationOnce(
      () =>
        new Promise<AudioCommandResult>((resolve) => {
          resolveLoad = resolve;
        })
    );

    const loadPromise = engine.load(
      {
        trackId: 2002,
        qualityKey: "lossless",
        isTrial: false,
        trialStartMs: null,
        trialEndMs: null,
      },
      true
    );
    await new Promise((r) => setTimeout(r, 0));

    // Playing event for generation 2 arrives BEFORE audioLoad IPC reply
    engine.handleStateEvent({
      requestId: 2,
      generation: 2,
      epoch: 1,
      eventSeq: 2,
      state: "Playing",
      errorCode: null,
      message: null,
    });
    expect(states).toEqual([]);

    resolveLoad(
      okResult({
        requestId: 2,
        generation: 2,
        epoch: 1,
        eventSeq: 1,
        trackId: 2002,
        state: "Loading",
        desiredPlaying: true,
      })
    );
    await loadPromise;

    expect(states).toEqual([true]);
    engine.dispose();
  });

  it("replays buffered state before newer progress strictly by eventSeq (P2-01)", () => {
    const engine = new RustAudioEngine();
    const order: string[] = [];
    engine.setCallbacks({
      onTimeUpdate: (sec) => order.push(`time:${sec}`),
      onEnded: () => order.push("ended"),
      onError: () => order.push("error"),
      onStateChange: (playing) => order.push(`playing:${playing}`),
      onTransitioned: (ev) => order.push(`transition:${ev.trackId}`),
    });

    engine.adoptSnapshot(
      makeSnapshot({ requestId: 1, generation: 1, eventSeq: 1, state: "Playing" })
    );
    order.length = 0;

    // Paused is seq 2, Progress is seq 3 (state MUST replay before progress!)
    engine.handleStateEvent({
      requestId: 2,
      generation: 2,
      epoch: 1,
      eventSeq: 2,
      state: "Paused",
      errorCode: null,
      message: null,
    });
    engine.handleProgressEvent({
      requestId: 2,
      generation: 2,
      epoch: 1,
      eventSeq: 3,
      currentSec: 1.25,
      durationSec: 180,
    });

    engine.handleTransitionEvent({
      transitionSeq: 1,
      prepareId: 5,
      fromGeneration: 1,
      toGeneration: 2,
      trackId: 2002,
      targetIndex: 1,
      snapshot: makeSnapshot({
        requestId: 2,
        generation: 2,
        epoch: 1,
        eventSeq: 1,
        trackId: 2002,
        state: "Playing",
      }),
      playbackSnapshot: null,
      resolvedAudio: null,
    });

    expect(order).toEqual(["transition:2002", "playing:false", "time:1.25"]);
    engine.dispose();
  });
});
