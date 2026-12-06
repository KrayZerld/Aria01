import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AudioEngineCallbacks } from "@/services/audioEngine";
import type { ResolvedAudio, Track } from "@/types/music";

const hoisted = vi.hoisted(() => {
  let capturedCallbacks: AudioEngineCallbacks | null = null;
  const mockListen = vi.fn();
  const mockAudioEngine = {
    load: vi
      .fn<(...args: [string, boolean, number?]) => Promise<void>>()
      .mockResolvedValue(undefined),
    play: vi.fn<() => Promise<void>>().mockResolvedValue(undefined),
    pause: vi.fn(),
    seek: vi.fn(),
    setVolume: vi.fn(),
    setMuted: vi.fn(),
    setEqPreset: vi.fn(),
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
    neteasePersonalFm: vi.fn().mockResolvedValue([]),
    neteaseFmTrash: vi.fn().mockResolvedValue(undefined),
    neteaseScrobble: vi.fn().mockResolvedValue(undefined),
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
  getAudioProxyUrl: (id: number, key: string, bust?: number) =>
    bust !== undefined
      ? `http://aria.localhost/audio/${id}/${key}?r=${bust}`
      : `http://aria.localhost/audio/${id}/${key}`,
  getErrorMessage: (err: unknown) => (err instanceof Error ? err.message : String(err)),
}));

import {
  resetPlayerInternalsForTest,
  usePlayerStore,
} from "@/stores/usePlayerStore";
import { useToastStore } from "@/stores/useToastStore";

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
    useToastStore.setState({ toastMessage: null });
    usePlayerStore.setState({
      queue: [],
      queueKeys: [],
      currentIndex: -1,
      currentTrack: null,
      resolvedAudio: null,
      isFmMode: false,
      isPlaying: false,
      isLoadingTrack: false,
      currentTimeSec: 0,
      durationSec: 0,
      playMode: "sequence",
      lyrics: [],
      activeLyricIndex: -1,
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
    expect(useToastStore.getState().toastMessage).toContain("已暂停自动切歌");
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

  it("supports insertNextInQueue, appendToQueue, and reorderQueue while tracking currentIndex accurately", async () => {
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );
    await usePlayerStore
      .getState()
      .playTrackFromList([makeTrack(1), makeTrack(2), makeTrack(3)], 1);

    // Insert track 99 right after current index (1 -> inserted at 2)
    usePlayerStore.getState().insertNextInQueue(makeTrack(99));
    // Append track 100 at the tail
    usePlayerStore.getState().appendToQueue(makeTrack(100));

    expect(usePlayerStore.getState().queue.map((t) => t.id)).toEqual([
      1, 2, 99, 3, 100,
    ]);
    expect(usePlayerStore.getState().currentIndex).toBe(1);

    // Drag track from index 0 (before current) to index 3 (after current) -> currentIndex shifts left to 0
    usePlayerStore.getState().reorderQueue(0, 3);
    expect(usePlayerStore.getState().queue.map((t) => t.id)).toEqual([
      2, 99, 3, 1, 100,
    ]);
    expect(usePlayerStore.getState().currentIndex).toBe(0);

    // Drag active track (index 0) to index 2 -> currentIndex follows to 2
    usePlayerStore.getState().reorderQueue(0, 2);
    expect(usePlayerStore.getState().queue.map((t) => t.id)).toEqual([
      99, 3, 2, 1, 100,
    ]);
    expect(usePlayerStore.getState().currentIndex).toBe(2);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(2);
  });

  it("auto-refills Personal FM queue to keep 4 upcoming tracks and supports fm_trash skip", async () => {
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );
    hoisted.mockTauriApi.neteasePersonalFm.mockResolvedValueOnce([
      makeTrack(201),
      makeTrack(202),
      makeTrack(203),
      makeTrack(204),
    ]);

    await usePlayerStore.getState().initPlayer();
    await usePlayerStore.getState().startFmPlayback([makeTrack(101)], 0);
    await new Promise((r) => setTimeout(r, 0));

    expect(usePlayerStore.getState().isFmMode).toBe(true);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(101);
    // Starting with < 4 upcoming tracks proactively refills once to fill the 4-slot upcoming bar
    expect(hoisted.mockTauriApi.neteasePersonalFm).toHaveBeenCalledTimes(1);
    expect(usePlayerStore.getState().queue.map((t) => t.id)).toEqual([
      101, 201, 202, 203, 204,
    ]);

    // Advancing moves into the prefetched batch
    await usePlayerStore.getState().playNext(true);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(201);

    // Trashing current FM track calls neteaseFmTrash and skips to 202
    await usePlayerStore.getState().trashCurrentFmTrack();
    expect(hoisted.mockTauriApi.neteaseFmTrash).toHaveBeenCalledWith(201);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(202);
  });

  it("recovers expired stream URL once at current playback position without skipping", async () => {
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );
    await usePlayerStore.getState().initPlayer();
    await usePlayerStore
      .getState()
      .playTrackFromList([makeTrack(10), makeTrack(20)], 0);

    const cbs = hoisted.getCallbacks()!;
    cbs.onStateChange(true);
    cbs.onTimeUpdate(42.5, 200);

    hoisted.mockTauriApi.audioResolve.mockClear();
    hoisted.mockAudioEngine.load.mockClear();

    // First error mid-track should re-resolve and reload at 42.5s instead of skipping to track 20
    cbs.onError("stream expired (code=4)");
    await new Promise((r) => setTimeout(r, 0));

    expect(hoisted.mockTauriApi.audioResolve).toHaveBeenCalledTimes(1);
    expect(hoisted.mockAudioEngine.load).toHaveBeenCalledWith(
      expect.stringContaining("http://aria.localhost/audio/10/lossless_flac?r="),
      true,
      42.5
    );
    expect(usePlayerStore.getState().currentTrack?.id).toBe(10);
  });

  it("reports scrobble once when listened duration crosses 30 seconds", async () => {
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );
    await usePlayerStore.getState().initPlayer();
    await usePlayerStore
      .getState()
      .playTrackFromList([makeTrack(77), makeTrack(88)], 0);

    const cbs = hoisted.getCallbacks()!;
    cbs.onStateChange(true);
    // Simulate 32 seconds of steady playback (1s ticks)
    for (let s = 1; s <= 32; s++) {
      cbs.onTimeUpdate(s, 200);
    }

    // Switching to next track triggers scrobble for track 77
    await usePlayerStore.getState().playIndex(1, true);
    expect(hoisted.mockTauriApi.neteaseScrobble).toHaveBeenCalledTimes(1);
    expect(hoisted.mockTauriApi.neteaseScrobble).toHaveBeenCalledWith(77, 10, 32);
  });

  it("stops playback and clears currentTrack when removing active track leaves only unplayable tracks", async () => {
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );
    const playableTrack = makeTrack(1);
    const grayTrack = { ...makeTrack(2), playable: false };

    await usePlayerStore.getState().playTrackFromList([playableTrack, grayTrack], 0);
    hoisted.mockAudioEngine.pause.mockClear();

    usePlayerStore.getState().removeFromQueue(0);

    expect(hoisted.mockAudioEngine.pause).toHaveBeenCalledTimes(1);
    expect(usePlayerStore.getState().currentTrack).toBeNull();
    expect(usePlayerStore.getState().currentIndex).toBe(-1);
    expect(usePlayerStore.getState().isPlaying).toBe(false);
  });

  it("ignores togglePlay while audioResolve is still in flight", async () => {
    let resolveAudio!: (v: ResolvedAudio) => void;
    hoisted.mockTauriApi.audioResolve.mockImplementation(
      () =>
        new Promise<ResolvedAudio>((resolve) => {
          resolveAudio = resolve;
        })
    );

    const playPromise = usePlayerStore
      .getState()
      .playTrackFromList([makeTrack(55)], 0);

    expect(usePlayerStore.getState().isLoadingTrack).toBe(true);
    await usePlayerStore.getState().togglePlay();
    expect(hoisted.mockTauriApi.audioResolve).toHaveBeenCalledTimes(1);

    resolveAudio(makeResolved(55));
    await playPromise;
  });

  it("clamps negative or out-of-bounds seek values safely", () => {
    usePlayerStore.setState({ durationSec: 120, lyrics: [] });
    usePlayerStore.getState().seek(-15);
    expect(usePlayerStore.getState().currentTimeSec).toBe(0);
    expect(hoisted.mockAudioEngine.seek).toHaveBeenLastCalledWith(0);

    usePlayerStore.getState().seek(500);
    expect(usePlayerStore.getState().currentTimeSec).toBe(120);
    expect(hoisted.mockAudioEngine.seek).toHaveBeenLastCalledWith(120);
  });

  it("ignores stale togglePlay failure if user switched tracks while audioEngine.play() was pending", async () => {
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );
    await usePlayerStore.getState().initPlayer();
    await usePlayerStore
      .getState()
      .playTrackFromList([makeTrack(1), makeTrack(2)], 0);

    // Pause track 1 so togglePlay() attempts to resume it
    usePlayerStore.setState({ isPlaying: false, currentTimeSec: 20 });

    let rejectOldPlay!: (err: Error) => void;
    hoisted.mockAudioEngine.play.mockImplementationOnce(
      () =>
        new Promise<void>((_, reject) => {
          rejectOldPlay = reject;
        })
    );

    const staleToggle = usePlayerStore.getState().togglePlay();
    // User switches to track 2 while track 1's play() is still pending
    await usePlayerStore.getState().playIndex(1, true);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(2);

    hoisted.mockTauriApi.audioResolve.mockClear();
    rejectOldPlay(new Error("expired stream"));
    await staleToggle;

    // Must remain on track 2 without rolling back or re-resolving track 1
    expect(usePlayerStore.getState().currentTrack?.id).toBe(2);
    expect(hoisted.mockTauriApi.audioResolve).not.toHaveBeenCalled();
  });

  it("shares a single FM refill request on concurrent playNext calls at queue tail without wrapping to index 0", async () => {
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );
    let resolveRefill!: (tracks: Track[]) => void;
    hoisted.mockTauriApi.neteasePersonalFm.mockImplementationOnce(
      () =>
        new Promise<Track[]>((resolve) => {
          resolveRefill = resolve;
        })
    );

    usePlayerStore.setState({
      queue: [makeTrack(1), makeTrack(2)],
      queueKeys: ["q-1", "q-2"],
      currentIndex: 1,
      currentTrack: makeTrack(2),
      isFmMode: true,
      playMode: "sequence",
    });

    const p1 = usePlayerStore.getState().playNext(false);
    const p2 = usePlayerStore.getState().playNext(false);

    expect(hoisted.mockTauriApi.neteasePersonalFm).toHaveBeenCalledTimes(1);

    resolveRefill([makeTrack(3), makeTrack(4)]);
    await Promise.all([p1, p2]);

    expect(usePlayerStore.getState().currentTrack?.id).toBe(3);
    expect(usePlayerStore.getState().currentIndex).toBe(2);
  });

  it("trims old played history in long-running FM queues while keeping currentIndex accurate", async () => {
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );
    const longQueue = Array.from({ length: 100 }, (_, i) => makeTrack(i + 1));
    const longKeys = longQueue.map((t, i) => `k-${i}-${t.id}`);

    hoisted.mockTauriApi.neteasePersonalFm.mockResolvedValueOnce([
      makeTrack(201),
      makeTrack(202),
      makeTrack(203),
      makeTrack(204),
    ]);

    usePlayerStore.setState({
      queue: longQueue,
      queueKeys: longKeys,
      currentIndex: 99,
      currentTrack: longQueue[99],
      isFmMode: true,
      playMode: "sequence",
    });

    await usePlayerStore.getState().playNext(false);

    const st = usePlayerStore.getState();
    // 104 tracks trimmed by (99 - 20) = 79 -> 25 tracks left; current moved from 20 -> 21 (track 201)
    expect(st.queue.length).toBeLessThan(40);
    expect(st.currentTrack?.id).toBe(201);
    expect(st.queue[st.currentIndex]?.id).toBe(201);
  });
});
