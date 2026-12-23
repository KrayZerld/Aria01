import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AudioEngineCallbacks } from "@/services/audioEngine";
import type {
  AudioSourceRef,
  ResolvedAudio,
  Track,
  TrackMediaMeta,
} from "@/types/music";

const hoisted = vi.hoisted(() => {
  let capturedCallbacks: AudioEngineCallbacks | null = null;
  const mockListen = vi.fn();
  const mockAudioEngine = {
    load: vi
      .fn<
        (
          ...args: [
            AudioSourceRef,
            boolean,
            number?,
            (TrackMediaMeta | string)?,
          ]
        ) => Promise<void>
      >()
      .mockResolvedValue(undefined),
    play: vi.fn<() => Promise<void>>().mockResolvedValue(undefined),
    pause: vi.fn(),
    stop: vi.fn(),
    fadeOutAndStop: vi.fn<() => Promise<void>>().mockResolvedValue(undefined),
    seek: vi.fn<(sec: number) => Promise<void>>().mockResolvedValue(undefined),
    setVolume: vi.fn(),
    setMuted: vi.fn(),
    setEqPreset: vi.fn(),
    setTrackFadeEnabled: vi.fn(),
    setLoudnessNormalization: vi.fn(),
    preload: vi.fn(),
    clearPreload: vi.fn(),
    syncSnapshot: vi.fn().mockResolvedValue(null),
    adoptSnapshot: vi.fn(),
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
    localHistoryRecord: vi.fn(async (track: Track) => [track]),
    audioResolve: vi.fn(),
    sessionSaveHibernate: vi.fn().mockResolvedValue(undefined),
    sessionConsumeWakeup: vi
      .fn()
      .mockResolvedValue({ hibernateSnapshot: null, pendingMediaAction: null }),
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
  getCoverProxyUrl: (url: string, size?: number) =>
    url ? `http://aria.localhost/cover?url=${encodeURIComponent(url)}&size=${size ?? 0}` : "",
  getErrorMessage: (err: unknown) => (err instanceof Error ? err.message : String(err)),
}));

import { useAuthStore } from "@/stores/useAuthStore";
import { useNavStore } from "@/stores/useNavStore";
import { useOverlayStore } from "@/stores/useOverlayStore";
import { usePlaybackProgressStore } from "@/stores/usePlaybackProgressStore";
import { useSettingsStore } from "@/stores/useSettingsStore";
import {
  dismissFmTrack,
  filterFmRecommendations,
  resetPlayerInternalsForTest,
  setShuffleRngForTest,
  usePlayerStore,
} from "@/stores/usePlayerStore";
import { useToastStore } from "@/stores/useToastStore";

function makeMeta(id: number): TrackMediaMeta {
  return {
    title: `Song ${id}`,
    artist: "Artist",
    album: "Album",
    coverUrl: null,
    durationMs: 200_000,
  };
}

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
    useAuthStore.setState({ initialized: false, profile: null });
    useNavStore.setState({
      history: [{ page: "daily" }],
      index: 0,
      current: { page: "daily" },
      canGoBack: false,
      canGoForward: false,
    });
    hoisted.mockTauriApi.sessionConsumeWakeup.mockResolvedValue({
      hibernateSnapshot: null,
      pendingMediaAction: null,
      cachedProfile: null,
    });
    usePlayerStore.setState({
      queue: [],
      queueKeys: [],
      currentIndex: -1,
      currentTrack: null,
      resolvedAudio: null,
      isFmMode: false,
      isPlaying: false,
      isLoadingTrack: false,
      playMode: "sequence",
      lyrics: [],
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
    const firstBinding = usePlayerStore.getState().bindMediaControlListener();
    firstBinding.dispose();
    const secondBinding = usePlayerStore.getState().bindMediaControlListener();

    // First listen resolves AFTER unmount -> must immediately invoke unlistenFirst()
    resolveFirst(unlistenFirst);
    await Promise.all([firstBinding.ready, secondBinding.ready]);

    expect(unlistenFirst).toHaveBeenCalledTimes(1);
    expect(unlistenSecond).not.toHaveBeenCalled();

    secondBinding.dispose();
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

  it("discards a late refill after leaving and restarting FM", async () => {
    const api = hoisted.mockTauriApi;
    api.audioResolve.mockImplementation(async (t: Track) => makeResolved(t.id));
    let finishOld!: (tracks: Track[]) => void;
    const oldBatch = new Promise<Track[]>((resolve) => {
      finishOld = resolve;
    });
    api.neteasePersonalFm.mockReturnValueOnce(oldBatch).mockResolvedValueOnce([makeTrack(4)]);
    const player = usePlayerStore.getState();
    await player.startFmPlayback([makeTrack(1)]);
    await player.playTrackFromList([makeTrack(2)], 0);
    await player.startFmPlayback([makeTrack(3)]);
    finishOld([makeTrack(5)]);
    await oldBatch;
    expect(api.neteasePersonalFm).toHaveBeenCalledTimes(2);
    expect(usePlayerStore.getState().queue.map((t) => t.id)).toEqual([3, 4]);
  });

  it("backs off empty FM refills during time updates and retries after 10 seconds", async () => {
    const api = hoisted.mockTauriApi;
    api.audioResolve.mockImplementation(async (t: Track) => makeResolved(t.id));
    api.neteasePersonalFm.mockResolvedValueOnce([]).mockResolvedValueOnce([makeTrack(2)]);
    const player = usePlayerStore.getState();
    await player.initPlayer();
    const clock = vi.spyOn(Date, "now").mockReturnValue(100_000);
    try {
      await player.startFmPlayback([makeTrack(1)]);
      const callbacks = hoisted.getCallbacks()!;
      clock.mockReturnValue(109_999);
      callbacks.onTimeUpdate(190, 200);
      expect(api.neteasePersonalFm).toHaveBeenCalledTimes(1);
      clock.mockReturnValue(110_000);
      callbacks.onTimeUpdate(191, 200);
      expect(api.neteasePersonalFm).toHaveBeenCalledTimes(2);
    } finally {
      clock.mockRestore();
    }
  });

  it("allows manual next during FM error backoff", async () => {
    const api = hoisted.mockTauriApi;
    api.audioResolve.mockImplementation(async (t: Track) => makeResolved(t.id));
    api.neteasePersonalFm.mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce([makeTrack(2)]);
    const player = usePlayerStore.getState();
    await player.initPlayer();
    await player.startFmPlayback([makeTrack(1)]);
    hoisted.getCallbacks()!.onTimeUpdate(190, 200);
    expect(api.neteasePersonalFm).toHaveBeenCalledTimes(1);
    await player.playNext(false);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(2);
  });

  it("repeats the FM tail on auto-end but lets manual next fetch another track", async () => {
    const api = hoisted.mockTauriApi;
    api.audioResolve.mockImplementation(async (t: Track) => makeResolved(t.id));
    api.neteasePersonalFm.mockResolvedValueOnce([makeTrack(2)]);
    const track = makeTrack(1);
    usePlayerStore.setState({
      queue: [track],
      queueKeys: ["q-1"],
      currentIndex: 0,
      currentTrack: track,
      resolvedAudio: makeResolved(1),
      isFmMode: true,
      playMode: "loopOne",
    });
    await usePlayerStore.getState().playNext(true);
    expect(api.neteasePersonalFm).not.toHaveBeenCalled();
    expect(hoisted.mockAudioEngine.load).toHaveBeenCalledWith(
      {
        trackId: 1,
        qualityKey: "lossless_flac",
        isTrial: false,
        trialStartMs: null,
        trialEndMs: null,
      },
      true,
      undefined,
      makeMeta(1)
    );
    expect(usePlayerStore.getState().currentTrack?.id).toBe(1);
    await usePlayerStore.getState().playNext(false);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(2);
  });

  it("deduplicates the initial FM selection and new recommendations in order", async () => {
    const api = hoisted.mockTauriApi;
    api.audioResolve.mockImplementation(async (t: Track) => makeResolved(t.id));
    api.neteasePersonalFm.mockResolvedValueOnce([makeTrack(2), makeTrack(3), makeTrack(3)]);
    await usePlayerStore.getState().startFmPlayback([makeTrack(1), makeTrack(1), makeTrack(2)], 2);
    const state = usePlayerStore.getState();
    expect(state.queue.map((t) => t.id)).toEqual([1, 2, 3]);
    expect(state.currentIndex).toBe(1);
    expect(state.currentTrack?.id).toBe(2);
    expect(state.queueKeys).toHaveLength(3);
  });

  it("backs off fully duplicate FM batches without appending them", async () => {
    const api = hoisted.mockTauriApi;
    api.audioResolve.mockImplementation(async (t: Track) => makeResolved(t.id));
    api.neteasePersonalFm.mockResolvedValueOnce([makeTrack(1), makeTrack(1)]);
    const player = usePlayerStore.getState();
    await player.initPlayer();
    await player.startFmPlayback([makeTrack(1)]);
    hoisted.getCallbacks()!.onTimeUpdate(190, 200);
    expect(api.neteasePersonalFm).toHaveBeenCalledTimes(1);
    expect(usePlayerStore.getState().queue).toHaveLength(1);
  });

  it("removes the original FM entry without restarting the track selected during refill", async () => {
    const api = hoisted.mockTauriApi;
    api.audioResolve.mockImplementation(async (t: Track) => makeResolved(t.id));
    let finish!: (tracks: Track[]) => void;
    api.neteasePersonalFm.mockReturnValueOnce(
      new Promise<Track[]>((resolve) => { finish = resolve; })
    );
    const player = usePlayerStore.getState();
    await player.startFmPlayback([makeTrack(1), makeTrack(2)]);
    const nextKey = usePlayerStore.getState().queueKeys[1];
    const removal = player.trashCurrentFmTrack();
    await player.playNext(false);
    player.seek(37);
    finish([makeTrack(1), makeTrack(3)]);
    await removal;
    const state = usePlayerStore.getState();
    expect(state.queue.map((t) => t.id)).toEqual([2, 3]);
    expect(state.currentTrack?.id).toBe(2);
    expect(state.currentIndex).toBe(0);
    expect(state.queueKeys[0]).toBe(nextKey);
    expect(usePlaybackProgressStore.getState().currentTimeSec).toBe(37);
    expect(hoisted.mockAudioEngine.load).toHaveBeenCalledTimes(2);
  });

  it("does not remove the same song from a replacement playlist", async () => {
    const api = hoisted.mockTauriApi;
    api.audioResolve.mockImplementation(async (t: Track) => makeResolved(t.id));
    let finish!: (tracks: Track[]) => void;
    api.neteasePersonalFm.mockReturnValueOnce(
      new Promise<Track[]>((resolve) => { finish = resolve; })
    );
    const player = usePlayerStore.getState();
    await player.startFmPlayback([makeTrack(1)]);
    const removal = player.trashCurrentFmTrack();
    await player.playTrackFromList([makeTrack(1), makeTrack(2)], 0);
    finish([makeTrack(3)]);
    await removal;
    const state = usePlayerStore.getState();
    expect(state.isFmMode).toBe(false);
    expect(state.queue.map((t) => t.id)).toEqual([1, 2]);
    expect(state.currentTrack?.id).toBe(1);
  });

  it("carries preview dismissals into the initial FM queue and later refills", async () => {
    const api = hoisted.mockTauriApi;
    api.audioResolve.mockImplementation(async (t: Track) => makeResolved(t.id));
    api.neteasePersonalFm.mockResolvedValueOnce([makeTrack(1), makeTrack(3)]);
    dismissFmTrack(makeTrack(1));
    expect(filterFmRecommendations([makeTrack(1)])).toEqual([]);
    const batch = [makeTrack(1), makeTrack(2)];
    expect(filterFmRecommendations(batch)).toEqual([makeTrack(2)]);
    await usePlayerStore.getState().startFmPlayback(batch, 1);
    expect(usePlayerStore.getState().queue.map((t) => t.id)).toEqual([2, 3]);
    expect(api.neteaseFmTrash).toHaveBeenCalledTimes(1);
  });

  it("keeps preview dismissals on profile refresh but clears them on account change", () => {
    const profile = { userId: 1, nickname: "A", avatarUrl: "", vipType: 0 };
    useAuthStore.setState({ profile });
    dismissFmTrack(makeTrack(1));
    useAuthStore.setState({ profile: { ...profile, nickname: "B" } });
    expect(filterFmRecommendations([makeTrack(1)])).toEqual([]);
    useAuthStore.setState({ profile: { ...profile, userId: 2 } });
    expect(filterFmRecommendations([makeTrack(1)])).toEqual([makeTrack(1)]);
  });

  it("keeps a dismissed FM track out of the current and subsequent refills", async () => {
    const api = hoisted.mockTauriApi;
    api.audioResolve.mockImplementation(async (t: Track) => makeResolved(t.id));
    api.neteasePersonalFm
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce([makeTrack(1), makeTrack(2)])
      .mockResolvedValueOnce([makeTrack(1), makeTrack(3)]);
    const player = usePlayerStore.getState();
    await player.startFmPlayback([makeTrack(1), makeTrack(2)]);
    await player.trashCurrentFmTrack();
    expect(usePlayerStore.getState().queue.map((t) => t.id)).toEqual([2]);
    await player.playNext(false);
    expect(usePlayerStore.getState().queue.map((t) => t.id)).toEqual([2, 3]);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(3);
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

    // Trashing current FM track calls neteaseFmTrash, removes 201 from queue, and skips to 202
    await usePlayerStore.getState().trashCurrentFmTrack();
    expect(hoisted.mockTauriApi.neteaseFmTrash).toHaveBeenCalledWith(201);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(202);
    expect(usePlayerStore.getState().queue.map((t) => t.id)).not.toContain(201);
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
      {
        trackId: 10,
        qualityKey: "lossless_flac",
        isTrial: false,
        trialStartMs: null,
        trialEndMs: null,
      },
      true,
      42.5,
      makeMeta(10)
    );
    expect(usePlayerStore.getState().currentTrack?.id).toBe(10);
  });

  it("records immediately at ten seconds and only once across pause and track switch", async () => {
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );
    await usePlayerStore.getState().initPlayer();
    await usePlayerStore
      .getState()
      .playTrackFromList([makeTrack(77), makeTrack(88)], 0);

    const cbs = hoisted.getCallbacks()!;
    cbs.onStateChange(true);
    const record = hoisted.mockTauriApi.localHistoryRecord;
    for (let s = 1; s < 10; s++) cbs.onTimeUpdate(s, 200);
    expect(record).not.toHaveBeenCalled();
    cbs.onTimeUpdate(10, 200);
    expect(record).toHaveBeenCalledWith(makeTrack(77));
    cbs.onTimeUpdate(11, 200);
    cbs.onStateChange(false);
    hoisted.mockAudioEngine.stop.mockImplementationOnce(() => cbs.onStateChange(false));
    await usePlayerStore.getState().playIndex(1, true);
    expect(record).toHaveBeenCalledTimes(1);

    cbs.onStateChange(true);
    for (let s = 1; s <= 5; s++) cbs.onTimeUpdate(s, 200);
    cbs.onStateChange(false);
    expect(record).toHaveBeenCalledTimes(1);
    cbs.onEnded();
    expect(record).toHaveBeenCalledTimes(2);
    expect(record).toHaveBeenLastCalledWith(makeTrack(88));
  });

  it("stops playback and clears currentTrack when removing active track leaves only unplayable tracks", async () => {
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );
    const playableTrack = makeTrack(1);
    const grayTrack = { ...makeTrack(2), playable: false };

    await usePlayerStore.getState().playTrackFromList([playableTrack, grayTrack], 0);
    hoisted.mockAudioEngine.stop.mockClear();

    usePlayerStore.getState().removeFromQueue(0);

    expect(hoisted.mockAudioEngine.stop).toHaveBeenCalledTimes(1);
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
    usePlayerStore.setState({ lyrics: [] });
    usePlaybackProgressStore.getState().setProgress({ durationSec: 120 });
    usePlayerStore.getState().seek(-15);
    expect(usePlaybackProgressStore.getState().currentTimeSec).toBe(0);
    expect(hoisted.mockAudioEngine.seek).toHaveBeenLastCalledWith(0);

    usePlayerStore.getState().seek(500);
    expect(usePlaybackProgressStore.getState().currentTimeSec).toBe(120);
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
    usePlayerStore.setState({ isPlaying: false });
    usePlaybackProgressStore.getState().setProgress({ currentTimeSec: 20 });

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

  it("restores hibernate snapshot (position, FM mode, overlays, nav history) and resumes from saved position on togglePlay", async () => {
    const t1 = makeTrack(11);
    const t2 = makeTrack(12);
    hoisted.mockTauriApi.sessionLoad.mockResolvedValueOnce({
      queue: [t1, t2],
      currentIndex: 1,
      volume: 0.65,
      muted: false,
      playMode: "sequence",
      showLyrics: true,
    });
    hoisted.mockTauriApi.sessionConsumeWakeup.mockResolvedValueOnce({
      hibernateSnapshot: {
        currentTimeSec: 84.5,
        isFmMode: true,
        heroOpen: true,
        queueOpen: false,
        navHistory: [{ page: "daily" }, { page: "fm" }],
        navIndex: 1,
      },
      pendingMediaAction: null,
      cachedProfile: {
        userId: 777,
        nickname: "Captain",
        avatarUrl: "",
        vipType: 11,
      },
    });
    hoisted.mockTauriApi.audioResolve.mockResolvedValueOnce(makeResolved(12));

    await usePlayerStore.getState().initPlayer();

    const restored = usePlayerStore.getState();
    expect(restored.currentTrack?.id).toBe(12);
    expect(usePlaybackProgressStore.getState().currentTimeSec).toBeCloseTo(84.5);
    expect(restored.isFmMode).toBe(true);
    expect(useOverlayStore.getState().heroOpen).toBe(true);
    expect(useNavStore.getState().current).toEqual({ page: "fm" });
    expect(useNavStore.getState().canGoBack).toBe(true);
    expect(useAuthStore.getState().initialized).toBe(true);
    expect(useAuthStore.getState().profile?.userId).toBe(777);

    // Resuming playback after hibernate wakeup must start at 84.5s instead of resetting to 0
    await usePlayerStore.getState().togglePlay();
    expect(hoisted.mockAudioEngine.load).toHaveBeenCalledWith(
      {
        trackId: 12,
        qualityKey: "lossless_flac",
        isTrial: false,
        trialStartMs: null,
        trialEndMs: null,
      },
      true,
      84.5,
      makeMeta(12)
    );
  });

  it("executes pendingMediaAction from silent tray wakeup after restoring session", async () => {
    const t1 = makeTrack(21);
    const t2 = makeTrack(22);
    hoisted.mockTauriApi.sessionLoad.mockResolvedValueOnce({
      queue: [t1, t2],
      currentIndex: 0,
      volume: 0.78,
      muted: false,
      playMode: "sequence",
      showLyrics: true,
    });
    hoisted.mockTauriApi.sessionConsumeWakeup.mockResolvedValueOnce({
      hibernateSnapshot: {
        currentTimeSec: 30,
        isFmMode: false,
        heroOpen: false,
        queueOpen: false,
        navHistory: [{ page: "library" }],
        navIndex: 0,
      },
      pendingMediaAction: "next",
      cachedProfile: null,
    });
    hoisted.mockTauriApi.audioResolve.mockResolvedValueOnce(makeResolved(22));

    await usePlayerStore.getState().initPlayer();
    // Flush microtasks for triggered playNext -> playIndex
    await Promise.resolve();
    await Promise.resolve();

    expect(usePlayerStore.getState().currentTrack?.id).toBe(22);
    expect(hoisted.mockAudioEngine.load).toHaveBeenCalledWith(
      {
        trackId: 22,
        qualityKey: "lossless_flac",
        isTrial: false,
        trialStartMs: null,
        trialEndMs: null,
      },
      true,
      undefined,
      makeMeta(22)
    );
  });

  it("hot-adopts running native Rust playback across WebView hibernation without interrupting audio", async () => {
    const t1 = makeTrack(21);
    const t2 = makeTrack(22);
    const resolved22 = makeResolved(22);
    hoisted.mockAudioEngine.syncSnapshot.mockResolvedValueOnce({
      requestId: 15,
      generation: 5,
      epoch: 1,
      eventSeq: 88,
      trackId: 22,
      state: "Playing",
      desiredPlaying: true,
      currentSec: 61.5,
      durationSec: 200,
      seekable: true,
      volume: 0.78,
      muted: false,
      waveformEnabled: false,
      trackFadeEnabled: true,
      eqPreset: "flat",
      loudnessNormalization: false,
    });
    hoisted.mockTauriApi.sessionLoad.mockResolvedValueOnce({
      queue: [t1, t2],
      currentIndex: 1,
      volume: 0.78,
      muted: false,
      playMode: "sequence",
      showLyrics: true,
    });
    hoisted.mockTauriApi.sessionConsumeWakeup.mockResolvedValueOnce({
      hibernateSnapshot: {
        currentTimeSec: 10,
        isFmMode: false,
        heroOpen: true,
        queueOpen: false,
        navHistory: [{ page: "library" }],
        navIndex: 0,
      },
      pendingMediaAction: null,
      cachedProfile: null,
      activeResolvedAudio: resolved22,
    });

    await usePlayerStore.getState().initPlayer();

    const st = usePlayerStore.getState();
    expect(st.currentTrack?.id).toBe(22);
    expect(st.isPlaying).toBe(true);
    expect(st.resolvedAudio).toEqual(resolved22);
    expect(usePlaybackProgressStore.getState().currentTimeSec).toBeCloseTo(61.5);
    expect(hoisted.mockTauriApi.audioResolve).not.toHaveBeenCalled();
    expect(hoisted.mockAudioEngine.load).not.toHaveBeenCalled();
    expect(hoisted.mockAudioEngine.stop).not.toHaveBeenCalled();
  });

  it("prefers post-flush wakeup audioSnapshot when background coordinator advances track mid-wakeup", async () => {
    const t1 = makeTrack(21);
    const t2 = makeTrack(22);
    const resolved22 = makeResolved(22);
    // Initial syncSnapshot saw track 21 Draining right before background advanced to 22
    hoisted.mockAudioEngine.syncSnapshot.mockResolvedValueOnce({
      requestId: 15,
      generation: 5,
      epoch: 1,
      eventSeq: 88,
      trackId: 21,
      state: "Draining",
      desiredPlaying: true,
      currentSec: 199.4,
      durationSec: 200,
      seekable: true,
      volume: 0.78,
      muted: false,
      waveformEnabled: false,
      trackFadeEnabled: true,
      eqPreset: "flat",
      loudnessNormalization: false,
    });
    const postFlushSnap = {
      requestId: 16,
      generation: 6,
      epoch: 1,
      eventSeq: 3,
      trackId: 22,
      state: "Playing" as const,
      desiredPlaying: true,
      currentSec: 0.4,
      durationSec: 200,
      seekable: true,
      volume: 0.78,
      muted: false,
      waveformEnabled: false,
      trackFadeEnabled: true,
      eqPreset: "flat" as const,
      loudnessNormalization: false,
    };
    hoisted.mockTauriApi.sessionConsumeWakeup.mockResolvedValueOnce({
      hibernateSnapshot: null,
      pendingMediaAction: null,
      cachedProfile: null,
      activeResolvedAudio: resolved22,
      audioSnapshot: postFlushSnap,
    });
    hoisted.mockTauriApi.sessionLoad.mockResolvedValueOnce({
      queue: [t1, t2],
      currentIndex: 1,
      volume: 0.78,
      muted: false,
      playMode: "sequence",
      showLyrics: true,
    });

    await usePlayerStore.getState().initPlayer();

    const st = usePlayerStore.getState();
    expect(st.currentTrack?.id).toBe(22);
    expect(st.isPlaying).toBe(true);
    expect(st.resolvedAudio).toEqual(resolved22);
    expect(hoisted.mockAudioEngine.adoptSnapshot).toHaveBeenCalledWith(
      postFlushSnap
    );
    expect(usePlaybackProgressStore.getState().currentTimeSec).toBeCloseTo(0.4);
  });

  it("consumes atomic wakeup.playbackSnapshot without issuing a second sessionLoad (P1-01)", async () => {
    const t1 = makeTrack(31);
    const t2 = makeTrack(32);
    const resolved32 = makeResolved(32);
    const atomicSnap = {
      requestId: 20,
      generation: 8,
      epoch: 1,
      eventSeq: 5,
      trackId: 32,
      state: "Playing" as const,
      desiredPlaying: true,
      currentSec: 18.2,
      durationSec: 200,
      seekable: true,
      volume: 0.78,
      muted: false,
      waveformEnabled: false,
      trackFadeEnabled: true,
      eqPreset: "flat" as const,
      loudnessNormalization: false,
    };
    hoisted.mockTauriApi.sessionConsumeWakeup.mockResolvedValueOnce({
      hibernateSnapshot: null,
      pendingMediaAction: null,
      cachedProfile: null,
      activeResolvedAudio: resolved32,
      audioSnapshot: atomicSnap,
      playbackSnapshot: {
        queue: [t1, t2],
        currentIndex: 1,
        volume: 0.78,
        muted: false,
        playMode: "sequence",
        showLyrics: true,
      },
    });
    hoisted.mockTauriApi.sessionLoad.mockClear();

    await usePlayerStore.getState().initPlayer();

    expect(hoisted.mockTauriApi.sessionLoad).not.toHaveBeenCalled();
    expect(usePlayerStore.getState().currentTrack?.id).toBe(32);
    expect(usePlayerStore.getState().isPlaying).toBe(true);
    expect(usePlayerStore.getState().resolvedAudio).toEqual(resolved32);
  });

  it("resets playing state and resolvedAudio on active-generation Cancelled error without skipping (P1-02)", async () => {
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );
    await usePlayerStore.getState().initPlayer();
    await usePlayerStore
      .getState()
      .playTrackFromList([makeTrack(41), makeTrack(42)], 0);

    const callbacks = hoisted.getCallbacks()!;
    callbacks.onStateChange(true);
    hoisted.mockAudioEngine.load.mockClear();

    callbacks.onError("播放请求已取消", "Cancelled", false);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(41);
    expect(usePlayerStore.getState().isPlaying).toBe(false);
    expect(usePlayerStore.getState().resolvedAudio).toBeNull();
    expect(hoisted.mockAudioEngine.load).not.toHaveBeenCalled();
  });

  it("honors SMTC pause received mid-audioResolve so track loads paused instead of auto-playing (P1-04)", async () => {
    let mediaHandler: ((event: { payload: { action: string } }) => void) | null =
      null;
    hoisted.mockListen.mockImplementationOnce(
      async (
        _event: string,
        handler: (event: { payload: { action: string } }) => void
      ) => {
        mediaHandler = handler;
        return () => {};
      }
    );

    const binding = usePlayerStore.getState().bindMediaControlListener();
    await binding.ready;

    let resolveAudio!: (val: ResolvedAudio) => void;
    hoisted.mockTauriApi.audioResolve.mockImplementationOnce(
      () =>
        new Promise<ResolvedAudio>((resolve) => {
          resolveAudio = resolve;
        })
    );

    const playPromise = usePlayerStore
      .getState()
      .playTrackFromList([makeTrack(61)], 0);
    expect(usePlayerStore.getState().isLoadingTrack).toBe(true);

    // User presses hardware/SMTC Pause while audioResolve is still in flight
    mediaHandler!({ payload: { action: "pause" } });

    resolveAudio(makeResolved(61));
    await playPromise;

    expect(hoisted.mockAudioEngine.load).toHaveBeenCalledWith(
      {
        trackId: 61,
        qualityKey: "lossless_flac",
        isTrial: false,
        trialStartMs: null,
        trialEndMs: null,
      },
      false,
      undefined,
      makeMeta(61)
    );
    binding.dispose();
  });

  it("propagates paused intent across VIP trial skip and stops auto-skip on resolve failure (P1-04)", async () => {
    let mediaHandler: ((event: { payload: { action: string } }) => void) | null =
      null;
    hoisted.mockListen.mockImplementationOnce(
      async (
        _event: string,
        handler: (event: { payload: { action: string } }) => void
      ) => {
        mediaHandler = handler;
        return () => {};
      }
    );

    const binding = usePlayerStore.getState().bindMediaControlListener();
    await binding.ready;

    // 1. Pause mid-resolve -> trial skip must load next track paused (autoPlay=false)
    const prevSkipTrial = useSettingsStore.getState().settings.skipTrialTracks;
    useSettingsStore.setState((s) => ({
      settings: { ...s.settings, skipTrialTracks: true },
    }));
    let resolveTrial!: (val: ResolvedAudio) => void;
    hoisted.mockTauriApi.audioResolve
      .mockImplementationOnce(
        () =>
          new Promise<ResolvedAudio>((resolve) => {
            resolveTrial = resolve;
          })
      )
      .mockResolvedValueOnce(makeResolved(72));

    const trialPlay = usePlayerStore
      .getState()
      .playTrackFromList([makeTrack(71), makeTrack(72)], 0);
    mediaHandler!({ payload: { action: "pause" } });
    resolveTrial({ ...makeResolved(71), isTrial: true });
    await trialPlay;
    useSettingsStore.setState((s) => ({
      settings: { ...s.settings, skipTrialTracks: prevSkipTrial },
    }));

    expect(hoisted.mockAudioEngine.load).toHaveBeenLastCalledWith(
      expect.objectContaining({ trackId: 72 }),
      false,
      undefined,
      makeMeta(72)
    );

    // 2. Pause mid-resolve -> resolve failure must NOT auto-skip to next track
    let rejectFirst!: (err: Error) => void;
    hoisted.mockTauriApi.audioResolve.mockImplementationOnce(
      () =>
        new Promise<ResolvedAudio>((_, reject) => {
          rejectFirst = reject;
        })
    );
    hoisted.mockAudioEngine.load.mockClear();

    const failPlay = usePlayerStore
      .getState()
      .playTrackFromList([makeTrack(81), makeTrack(82)], 0);
    mediaHandler!({ payload: { action: "pause" } });
    rejectFirst(new Error("网络请求超时"));
    await failPlay;

    expect(usePlayerStore.getState().currentTrack?.id).toBe(81);
    expect(hoisted.mockAudioEngine.load).not.toHaveBeenCalled();

    binding.dispose();
  });

  it("restores shared ShuffleSnapshot order across hibernation wakeup and backtracks accurately (P2-02)", async () => {
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );
    const tracks = [makeTrack(1), makeTrack(2), makeTrack(3), makeTrack(4)];
    const queueKeys = ["k-1", "k-2", "k-3", "k-4"];
    hoisted.mockTauriApi.sessionConsumeWakeup.mockResolvedValueOnce({
      hibernateSnapshot: null,
      pendingMediaAction: null,
      pendingMediaActions: [],
      cachedProfile: null,
      activeResolvedAudio: makeResolved(4),
      audioSnapshot: {
        requestId: 5,
        generation: 2,
        epoch: 1,
        eventSeq: 10,
        trackId: 4,
        state: "Playing",
        desiredPlaying: true,
        currentSec: 2.0,
        durationSec: 200,
        seekable: true,
        volume: 0.78,
        muted: false,
        waveformEnabled: false,
        trackFadeEnabled: true,
        eqPreset: "flat",
        loudnessNormalization: false,
      },
      playbackSnapshot: {
        queue: tracks,
        queueKeys,
        // Shared shuffle order: 1 -> 4 (current) -> 2 -> 3
        shuffleState: {
          orderKeys: ["k-1", "k-4", "k-2", "k-3"],
          cursor: 1,
        },
        currentIndex: 3,
        volume: 0.78,
        muted: false,
        playMode: "shuffle",
        showLyrics: true,
      },
    });

    await usePlayerStore.getState().initPlayer();
    expect(usePlayerStore.getState().currentTrack?.id).toBe(4);

    // Next must follow shared order -> track 2
    await usePlayerStore.getState().playNext(false);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(2);

    // Prev (<4s) must backtrack to track 4, then track 1
    usePlaybackProgressStore.getState().setProgress({ currentTimeSec: 1 });
    await usePlayerStore.getState().playPrev();
    expect(usePlayerStore.getState().currentTrack?.id).toBe(4);
    usePlaybackProgressStore.getState().setProgress({ currentTimeSec: 1 });
    await usePlayerStore.getState().playPrev();
    expect(usePlayerStore.getState().currentTrack?.id).toBe(1);
  });

  it("saves hibernate snapshot on pause and does not skip tracks on DeviceLost errors", async () => {
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );
    await usePlayerStore.getState().initPlayer();
    await usePlayerStore
      .getState()
      .playTrackFromList([makeTrack(7), makeTrack(8)], 0);

    const callbacks = hoisted.getCallbacks();
    expect(callbacks).not.toBeNull();

    callbacks!.onStateChange(true);
    callbacks!.onStateChange(false);
    expect(hoisted.mockTauriApi.sessionSaveHibernate).toHaveBeenCalled();

    // DeviceLost must pause, clear resolvedAudio without advancing queue, and allow manual resume at saved progress
    usePlaybackProgressStore.getState().setProgress({ currentTimeSec: 52.5 });
    hoisted.mockAudioEngine.load.mockClear();
    callbacks!.onError("音频输出设备已断开", "DeviceLost", true);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(7);
    expect(usePlayerStore.getState().isPlaying).toBe(false);
    expect(usePlayerStore.getState().resolvedAudio).toBeNull();
    expect(hoisted.mockAudioEngine.load).not.toHaveBeenCalled();

    await usePlayerStore.getState().togglePlay();
    expect(hoisted.mockAudioEngine.load).toHaveBeenCalledWith(
      {
        trackId: 7,
        qualityKey: "lossless_flac",
        isTrial: false,
        trialStartMs: null,
        trialEndMs: null,
      },
      true,
      52.5,
      makeMeta(7)
    );
  });

  it("shares in-flight initPlayer() Promise under StrictMode so appMainReady never races ahead", async () => {
    let resolveSession!: (val: unknown) => void;
    hoisted.mockTauriApi.sessionLoad.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveSession = resolve;
        })
    );

    let secondFinished = false;
    const p1 = usePlayerStore.getState().initPlayer();
    const p2 = usePlayerStore.getState().initPlayer().then(() => {
      secondFinished = true;
    });

    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
    // Second StrictMode caller must still be awaiting the in-flight init, not resolving early
    expect(secondFinished).toBe(false);
    expect(hoisted.mockTauriApi.sessionLoad).toHaveBeenCalledTimes(1);

    resolveSession({
      queue: [makeTrack(301)],
      currentIndex: 0,
      volume: 0.78,
      muted: false,
      playMode: "sequence",
      showLyrics: true,
    });
    await Promise.all([p1, p2]);
    expect(secondFinished).toBe(true);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(301);
  });

  it("restarts and resolves stream when playPrev() runs on hibernated track with currentTimeSec > 4", async () => {
    const t1 = makeTrack(401);
    hoisted.mockTauriApi.sessionLoad.mockResolvedValueOnce({
      queue: [t1],
      currentIndex: 0,
      volume: 0.78,
      muted: false,
      playMode: "sequence",
      showLyrics: true,
    });
    hoisted.mockTauriApi.sessionConsumeWakeup.mockResolvedValueOnce({
      hibernateSnapshot: {
        currentTimeSec: 65,
        isFmMode: false,
        heroOpen: false,
        queueOpen: false,
        navHistory: [{ page: "daily" }],
        navIndex: 0,
      },
      pendingMediaAction: "previous",
      cachedProfile: null,
    });
    hoisted.mockTauriApi.audioResolve.mockResolvedValueOnce(makeResolved(401));

    await usePlayerStore.getState().initPlayer();
    await Promise.resolve();
    await Promise.resolve();

    expect(hoisted.mockTauriApi.audioResolve).toHaveBeenCalledTimes(1);
    expect(hoisted.mockAudioEngine.load).toHaveBeenCalledWith(
      {
        trackId: 401,
        qualityKey: "lossless_flac",
        isTrial: false,
        trialStartMs: null,
        trialEndMs: null,
      },
      true,
      undefined,
      makeMeta(401)
    );
    expect(usePlaybackProgressStore.getState().currentTimeSec).toBe(0);
  });

  it("uses deterministic Fisher-Yates shuffle so preload matches next track, never repeats within a round, and backtracks on playPrev", async () => {
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );
    setShuffleRngForTest(() => 0.35);

    const tracks = [makeTrack(1), makeTrack(2), makeTrack(3), makeTrack(4)];
    await usePlayerStore.getState().initPlayer();
    await usePlayerStore.getState().playTrackFromList(tracks, 0);

    // Switch to shuffle mode (sequence -> loopOne -> shuffle)
    usePlayerStore.getState().cyclePlayMode();
    usePlayerStore.getState().cyclePlayMode();
    expect(usePlayerStore.getState().playMode).toBe("shuffle");
    expect(hoisted.mockAudioEngine.clearPreload).toHaveBeenCalled();

    hoisted.mockTauriApi.audioResolve.mockClear();
    hoisted.mockAudioEngine.preload.mockClear();

    // Trigger preload near track end (<15s remaining)
    const cbs = hoisted.getCallbacks()!;
    cbs.onStateChange(true);
    cbs.onTimeUpdate(190, 200);
    await new Promise((r) => setTimeout(r, 0));

    expect(hoisted.mockAudioEngine.preload).toHaveBeenCalledTimes(1);
    const preloadedSource = hoisted.mockAudioEngine.preload.mock.calls[0][0] as AudioSourceRef;

    // Advancing must play the EXACT track that was preloaded
    await usePlayerStore.getState().playNext(true);
    const secondId = usePlayerStore.getState().currentTrack?.id;
    expect(preloadedSource.trackId).toBe(secondId);

    // Backtracking with playPrev (at <4s) must return to the first track (id=1)
    usePlaybackProgressStore.getState().setProgress({ currentTimeSec: 1 });
    await usePlayerStore.getState().playPrev();
    expect(usePlayerStore.getState().currentTrack?.id).toBe(1);

    // Complete the full round of 4 tracks without duplicates
    const visited = [1];
    for (let i = 0; i < 3; i++) {
      await usePlayerStore.getState().playNext(true);
      visited.push(usePlayerStore.getState().currentTrack!.id);
    }
    expect(new Set(visited).size).toBe(4);
  });

  it("records each loopOne playback once", async () => {
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );
    await usePlayerStore.getState().initPlayer();
    usePlayerStore.setState({ playMode: "loopOne" });
    await usePlayerStore.getState().playTrackFromList([makeTrack(90)], 0);

    const cbs = hoisted.getCallbacks()!;
    cbs.onStateChange(true);

    for (let s = 1; s <= 32; s++) {
      cbs.onTimeUpdate(s, 200);
    }
    cbs.onEnded();
    await new Promise((r) => setTimeout(r, 0));
    expect(hoisted.mockTauriApi.localHistoryRecord).toHaveBeenCalledTimes(1);

    cbs.onStateChange(true);
    for (let s = 1; s <= 31; s++) {
      cbs.onTimeUpdate(s, 200);
    }
    cbs.onEnded();
    await new Promise((r) => setTimeout(r, 0));
    expect(hoisted.mockTauriApi.localHistoryRecord).toHaveBeenCalledTimes(2);
  });

  it("stops previous track before audioResolve and never skips on resolve failure in loopOne mode", async () => {
    hoisted.mockTauriApi.audioResolve
      .mockResolvedValueOnce(makeResolved(1))
      .mockRejectedValueOnce(new Error("网络请求超时"));

    await usePlayerStore.getState().initPlayer();
    usePlayerStore.setState({ playMode: "loopOne" });
    await usePlayerStore
      .getState()
      .playTrackFromList([makeTrack(1), makeTrack(2)], 0);

    hoisted.mockAudioEngine.fadeOutAndStop.mockClear();
    hoisted.mockTauriApi.audioResolve.mockClear();

    await usePlayerStore.getState().playIndex(1, true);

    expect(hoisted.mockAudioEngine.fadeOutAndStop).toHaveBeenCalledTimes(1);
    expect(hoisted.mockTauriApi.audioResolve).toHaveBeenCalledTimes(1);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(2);
    expect(usePlayerStore.getState().isPlaying).toBe(false);
  });

  it("caps useNavStore history to 100 entries on long navigation sessions", () => {
    for (let i = 1; i <= 125; i++) {
      useNavStore.getState().navigate({ page: "playlist", id: i });
    }
    const nav = useNavStore.getState();
    expect(nav.history).toHaveLength(100);
    expect(nav.index).toBe(99);
    expect(nav.current).toEqual({ page: "playlist", id: 125 });
  });

  it("insertNextInQueue plays inserted track immediately next in shuffle mode (LIFO) and ignores NaN volume", async () => {
    setShuffleRngForTest(() => 0.99);
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );
    await usePlayerStore.getState().initPlayer();
    usePlayerStore.setState({ playMode: "shuffle", volume: 0.6 });

    const baseTracks = [makeTrack(1), makeTrack(2), makeTrack(3), makeTrack(4)];
    await usePlayerStore.getState().playTrackFromList(baseTracks, 0);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(1);

    // Consecutive "Play Next" inserts in shuffle mode follow LIFO immediately after current track
    usePlayerStore.getState().insertNextInQueue(makeTrack(101));
    usePlayerStore.getState().insertNextInQueue(makeTrack(102));

    await usePlayerStore.getState().playNext(false);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(102);

    await usePlayerStore.getState().playNext(false);
    expect(usePlayerStore.getState().currentTrack?.id).toBe(101);

    // NaN volume must be ignored cleanly
    usePlayerStore.getState().setVolume(Number.NaN);
    expect(usePlayerStore.getState().volume).toBe(0.6);
  });

  it("advances queueKeyCounter past restored queueKeys and regenerates duplicate persisted keys", async () => {
    hoisted.mockTauriApi.sessionLoad.mockResolvedValueOnce({
      queue: [makeTrack(123), makeTrack(456)],
      queueKeys: ["q-1-123", "q-10-456"],
      currentIndex: 0,
      volume: 0.78,
      muted: false,
      playMode: "sequence",
      showLyrics: true,
    });

    await usePlayerStore.getState().initPlayer();
    usePlayerStore.getState().appendToQueue(makeTrack(123));

    const keys = usePlayerStore.getState().queueKeys;
    expect(keys).toEqual(["q-1-123", "q-10-456", "q-11-123"]);
    expect(new Set(keys).size).toBe(3);

    // Duplicate persisted keys must be rejected and regenerated uniquely
    resetPlayerInternalsForTest();
    hoisted.mockTauriApi.sessionLoad.mockResolvedValueOnce({
      queue: [makeTrack(123), makeTrack(123)],
      queueKeys: ["q-1-123", "q-1-123"],
      currentIndex: 0,
      volume: 0.78,
      muted: false,
      playMode: "sequence",
      showLyrics: true,
    });

    await usePlayerStore.getState().initPlayer();
    const regenerated = usePlayerStore.getState().queueKeys;
    expect(regenerated).toHaveLength(2);
    expect(new Set(regenerated).size).toBe(2);
  });

  it("preserves final playback intent across consecutive pendingMediaActions toggles on hot-adopted playback", async () => {
    const t1 = makeTrack(701);
    hoisted.mockTauriApi.sessionConsumeWakeup.mockResolvedValueOnce({
      hibernateSnapshot: null,
      pendingMediaAction: "toggle",
      pendingMediaActions: ["toggle", "toggle"],
      cachedProfile: null,
      audioSnapshot: {
        generation: 7,
        seq: 12,
        trackId: 701,
        state: "Playing",
        currentSec: 32,
        durationSec: 200,
        bufferedSec: 80,
        volume: 0.8,
        muted: false,
        errorCode: null,
        errorMessage: null,
      },
      activeResolvedAudio: makeResolved(701),
      playbackSnapshot: {
        queue: [t1],
        queueKeys: ["q-5-701"],
        currentIndex: 0,
        volume: 0.8,
        muted: false,
        playMode: "sequence",
        showLyrics: true,
      },
    });

    await usePlayerStore.getState().initPlayer();

    // First toggle pauses, second toggle resumes instead of reading stale isPlaying === true
    expect(hoisted.mockAudioEngine.pause).toHaveBeenCalledTimes(1);
    expect(hoisted.mockAudioEngine.play).toHaveBeenCalledTimes(1);
    expect(hoisted.mockAudioEngine.pause.mock.invocationCallOrder[0]).toBeLessThan(
      hoisted.mockAudioEngine.play.mock.invocationCallOrder[0]
    );

    // Intermediate Paused callback from the first toggle must NOT clear pendingPlayIntent === true
    hoisted.getCallbacks()?.onStateChange(false);
    expect(usePlayerStore.getState().isPlaying).toBe(false);

    // Another toggle while pendingPlayIntent is still true must pause (not issue a duplicate play)
    await usePlayerStore.getState().togglePlay();
    expect(hoisted.mockAudioEngine.pause).toHaveBeenCalledTimes(2);
    expect(hoisted.mockAudioEngine.play).toHaveBeenCalledTimes(1);
  });

  it("deduplicates persisted shuffleSnapshot orderKeys on restore (P2-02)", async () => {
    const t1 = makeTrack(801);
    const t2 = makeTrack(802);
    const t3 = makeTrack(803);

    hoisted.mockTauriApi.sessionLoad.mockResolvedValueOnce({
      queue: [t1, t2, t3],
      queueKeys: ["q-1-801", "q-2-802", "q-3-803"],
      currentIndex: 0,
      volume: 0.8,
      muted: false,
      playMode: "shuffle",
      showLyrics: true,
      shuffleState: {
        orderKeys: ["q-1-801", "q-1-801", "q-2-802", "q-3-803"],
        cursor: 0,
      },
    });
    hoisted.mockTauriApi.audioResolve.mockImplementation(async (t: Track) =>
      makeResolved(t.id)
    );

    await usePlayerStore.getState().initPlayer();
    await usePlayerStore.getState().playNext(false);

    // Must advance to t2 instead of repeating t1 due to duplicate key in snapshot
    expect(usePlayerStore.getState().currentTrack?.id).toBe(802);
  });
});
