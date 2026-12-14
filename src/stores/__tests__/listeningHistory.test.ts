import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { tauriApi } from "@/services/tauriApi";
import { ListeningHistoryTracker } from "@/stores/player/history";
import { useLocalHistoryStore } from "@/stores/useLocalHistoryStore";
import type { Track } from "@/types/music";

const song: Track = {
  id: 1,
  name: "Song",
  album: { id: 2, name: "Album", coverUrl: "" },
  artists: [],
  durationMs: 180_000,
  coverUrl: "",
  playable: true,
  isVip: false,
  maxQuality: "lossless",
};
const next = { ...song, id: 2 };
const state = useLocalHistoryStore.getState;

beforeEach(() => {
  useLocalHistoryStore.setState(useLocalHistoryStore.getInitialState(), true);
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

describe("ListeningHistoryTracker", () => {
  const tracker = new ListeningHistoryTracker();
  const record = vi.fn().mockResolvedValue(undefined);

  beforeEach(() => {
    record.mockClear();
    useLocalHistoryStore.setState({ recordTrack: record });
    tracker.resetAll();
  });

  it.each([
    [200, 9, false, 0],
    [200, 10, false, 1],
    [200, 4, true, 0],
    [200, 5, true, 1],
    [10, 7, false, 0],
    [10, 8, false, 1],
    [6, 4, false, 0],
    [6, 5, false, 1],
    [15, 9, false, 0],
  ] as const)("duration %i listened %i ended %s", (duration, seconds, ended, count) => {
    for (let i = 1; i <= seconds; i++) tracker.recordTick(i, true);
    tracker.recordIfEligible(song, duration, 1, ended);
    tracker.recordIfEligible(song, duration, 1, ended);
    expect(record).toHaveBeenCalledTimes(count);
  });

  it("accepts a throttled first tick and falls back to metadata", () => {
    vi.useFakeTimers();
    tracker.resetForTrack(1);
    vi.advanceTimersByTime(8000);
    tracker.recordTick(9, true);
    const short = { ...song, durationMs: 10000 };
    tracker.recordIfEligible(short, 0, 1);
    expect(record).toHaveBeenCalledWith(short);
  });

  it("excludes pause and seek jumps while retaining actual playback", () => {
    vi.useFakeTimers();
    tracker.resetForTrack(0);
    tracker.recordTick(2, true);
    tracker.recordTick(3, false);
    vi.advanceTimersByTime(60000);
    tracker.resume();
    tracker.recordTick(50, true);
    tracker.syncCursor(90);
    tracker.recordTick(92, true);
    tracker.recordIfEligible(song, 180, 1, true);
    expect(record).not.toHaveBeenCalled();
    tracker.recordTick(93, true);
    tracker.recordIfEligible(song, 180, 1, true);
    expect(record).toHaveBeenCalledOnce();
  });
});

describe("useLocalHistoryStore", () => {
  it("shares loads and discards a stale response after a write", async () => {
    let resolve!: (tracks: Track[]) => void;
    const read = vi.spyOn(tauriApi, "localHistoryGet").mockReturnValue(
      new Promise<Track[]>((done) => { resolve = done; })
    );
    vi.spyOn(tauriApi, "localHistoryRecord").mockResolvedValue([song]);
    const load = state().loadHistory();
    expect(state().loadHistory()).toBe(load);
    expect(read).toHaveBeenCalledOnce();
    expect(state().loading).toBe(true);
    await state().recordTrack(song);
    resolve([]);
    await load;
    expect(state()).toMatchObject({ tracks: [song], loaded: true, loading: false, error: null });
  });

  it("reports load failure and supports retry", async () => {
    vi.spyOn(tauriApi, "localHistoryGet")
      .mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValueOnce([song]);
    await state().loadHistory();
    expect(state()).toMatchObject({ loaded: false, loading: false, error: "offline" });
    await state().loadHistory();
    expect(state()).toMatchObject({ loaded: true, error: null, tracks: [song] });
  });

  it("serializes writes and recovers after a failed write", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const write = vi.spyOn(tauriApi, "localHistoryRecord")
      .mockRejectedValueOnce(new Error("disk full"))
      .mockResolvedValueOnce([next]);
    const first = state().recordTrack(song);
    const second = state().recordTrack(next);
    expect(write).toHaveBeenCalledOnce();
    await Promise.all([first, second]);
    expect(warn).toHaveBeenCalledOnce();
    expect(write).toHaveBeenLastCalledWith(next);
    expect(state()).toMatchObject({ tracks: [next], loaded: true, error: null });
  });
});
