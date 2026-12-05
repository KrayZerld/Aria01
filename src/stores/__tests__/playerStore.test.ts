import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AudioEngineCallbacks } from "@/services/audioEngine";
import type { ResolvedAudio, Track } from "@/types/music";

const hoisted = vi.hoisted(() => {
  let capturedCallbacks: AudioEngineCallbacks | null = null;
  const mockListen = vi.fn();
  const mockAudioEngine = {
    load: vi.fn<(...args: [string, boolean]) => Promise<void>>().mockResolvedValue(undefined),
    play: vi.fn<() => Promise<void>>().mockResolvedValue(undefined),
    pause: vi.fn(),
    seek: vi.fn(),
    setVolume: vi.fn(),
    setMuted: vi.fn(),
    preload: vi.fn(),
    getCurrentTime: vi.fn(() => 0),
    getDuration: vi.fn(() => 0),
    setCallbacks: vi.fn((cbs: AudioEngineCallbacks) => {
      capturedCallbacks = cbs;
    }),
    dispose: vi.fn(),
  };

  const mockTauriApi = {
    sessionLoad: vi.fn(),
    sessionSave: vi.fn().mockResolvedValue(undefined),
    neteaseLyric: vi.fn().mockResolvedValue([]),
    audioResolve: vi.fn(),
    mediaSyncMetadata: vi.fn().mockResolvedValue(undefined),
    mediaSyncPlayback: vi.fn().mockResolvedValue(undefined),
  };

  return {
    getCallbacks: () => capturedCallbacks,
    mockListen,
    mockAudioEngine,
    mockTauriApi,
  };
});

vi.mock("@tauri-apps/api/event", () => ({
  listen: hoisted.mockListen,
}));

vi.mock("@/services/audioEngine", () => ({
  audioEngine: hoisted.mockAudioEngine,
}));

vi.mock("@/services/tauriApi", () => ({
  tauriApi: hoisted.mockTauriApi,
  getAudioProxyUrl: (id: number, key: string) => `http://aria.localhost/audio/${id}/${key}`,
  getErrorMessage: (err: unknown) => (err instanceof Error ? err.message : String(err)),
}));

import {
  resetPlayerInternalsForTest,
  usePlayerStore,
} from "@/stores/usePlayerStore";

function makeTrack(id: number): Track {
  return {
    id,
    name: `Song ${id}`,
    artists: [{ id: 1, name: "Artist" }],
    album: { id: 10, name: "Album", coverUrl: "" },
    durationMs: 200_000,
    coverUrl: "",
    playable: true,
    isVip: false,
    maxQuality: "lossless",
  };
}

function makeResolved(trackId: number): ResolvedAudio {
  return {
    trackId,
    qualityKey: "lossless_flac",
    bitrateKbps: 900,
    format: "flac",
    qualityLevel: "lossless",
    qualityLabel: "FLAC 900kbps",
    isTrial: false,
    trialStartMs: null,
    trialEndMs: null,
    sourceName: "netease",
  };
}

describe("usePlayerStore resilience & lifecycle", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetPlayerInternalsForTest();
    usePlayerStore.setState({
      queue: [],
      queueKeys: [],
      currentIndex: -1,
      currentTrack: null,
      resolvedAudio: null,
      isPlaying: false,
      isLoadingTrack: false,
      currentTimeSec: 0,
      durationSec: 0,
      playMode: "sequence",
      lyrics: [],
      activeLyricIndex: -1,
      toastMessage: null,
    });
    hoisted.mockTauriApi.sessionLoad.mockResolvedValue({
      queue: [],
      currentIndex: -1,
      volume: 0.78,
      muted: false,
      playMode: "sequence",
      showLyrics: true,
    });
  });

  it("cleans up async listen() immediately if disposed before Promise resolves (React StrictMode)", async () => {
    let resolveFirst!: (unlisten: () => void) => void;
    const unlistenFirst = vi.fn();
    const unlistenSecond = vi.fn();

    hoisted.mockListen
      .mockImplementationOnce(
        () =>
          new Promise<() => void>((resolve) => {
            resolveFirst = resolve;
          })
      )
      .mockResolvedValueOnce(unlistenSecond);

    // Simulate StrictMode: mount -> immediate unmount -> remount
    const cleanupFirst = usePlayerStore.getState().bindMediaControlListener();
    cleanupFirst();
    const cleanupSecond = usePlayerStore.getState().bindMediaControlListener();

    // First listen resolves AFTER unmount -> must immediately invoke unlistenFirst()
    resolveFirst(unlistenFirst);
    await Promise.resolve();
    await Promise.resolve();

    expect(unlistenFirst).toHaveBeenCalledTimes(1);
    expect(unlistenSecond).not.toHaveBeenCalled();

    cleanupSecond();
    expect(unlistenSecond).toHaveBeenCalledTimes(1);
  });

  it("breaks infinite error loop after 3 consecutive audio onError events", async () => {
    const tracks = [makeTrack(1), makeTrack(2), makeTrack(3), makeTrack(4)];
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );

    await usePlayerStore.getState().initPlayer();
    await usePlayerStore.getState().playTrackFromList(tracks, 0);
    hoisted.mockTauriApi.audioResolve.mockClear();

    const cbs = hoisted.getCallbacks();
    expect(cbs).not.toBeNull();

    // Error 1 & 2 auto-advance; Error 3 trips the circuit breaker and stops auto-skipping
    cbs!.onError("decode failed");
    await new Promise((r) => setTimeout(r, 0));
    cbs!.onError("decode failed");
    await new Promise((r) => setTimeout(r, 0));
    cbs!.onError("decode failed");
    await new Promise((r) => setTimeout(r, 0));

    expect(hoisted.mockTauriApi.audioResolve).toHaveBeenCalledTimes(2);
    expect(usePlayerStore.getState().isPlaying).toBe(false);
    expect(usePlayerStore.getState().toastMessage).toContain("已暂停自动切歌");
  });

  it("stops immediately on error in loopOne mode instead of replaying broken track forever", async () => {
    const tracks = [makeTrack(1), makeTrack(2)];
    hoisted.mockTauriApi.audioResolve.mockResolvedValue(makeResolved(1));

    await usePlayerStore.getState().initPlayer();
    usePlayerStore.setState({ playMode: "loopOne" });
    await usePlayerStore.getState().playTrackFromList(tracks, 0);
    hoisted.mockTauriApi.audioResolve.mockClear();

    hoisted.getCallbacks()!.onError("stream broken");
    await new Promise((r) => setTimeout(r, 0));

    expect(hoisted.mockTauriApi.audioResolve).not.toHaveBeenCalled();
    expect(usePlayerStore.getState().isPlaying).toBe(false);
  });

  it("cancels in-flight audioResolve when clearQueue is called mid-load", async () => {
    let resolveAudio!: (v: ResolvedAudio) => void;
    hoisted.mockTauriApi.audioResolve.mockImplementation(
      () =>
        new Promise<ResolvedAudio>((resolve) => {
          resolveAudio = resolve;
        })
    );

    const playPromise = usePlayerStore
      .getState()
      .playTrackFromList([makeTrack(42)], 0);

    // User clears queue while backend is still resolving audio URL
    usePlayerStore.getState().clearQueue();

    resolveAudio(makeResolved(42));
    await playPromise;

    expect(hoisted.mockAudioEngine.load).not.toHaveBeenCalled();
    expect(usePlayerStore.getState().currentTrack).toBeNull();
    expect(usePlayerStore.getState().queue).toHaveLength(0);
  });
});
