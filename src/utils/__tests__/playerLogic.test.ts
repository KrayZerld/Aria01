import { describe, expect, it } from "vitest";
import { useNavStore } from "@/stores/useNavStore";
import type { LyricLine, Track } from "@/types/music";
import {
  findActiveLyricIndex,
  formatBytes,
  formatDurationMs,
  qualityShortBadge,
} from "@/utils/format";
import { computeNextQueueIndex, nextPlayMode } from "@/utils/queueLogic";

function mockTrack(id: number, playable = true): Track {
  return {
    id,
    name: `Track ${id}`,
    artists: [{ id: 1, name: "Artist" }],
    album: { id: 10, name: "Album", coverUrl: "" },
    durationMs: 215000,
    coverUrl: "",
    playable,
    isVip: false,
    maxQuality: "lossless",
  };
}

describe("format utilities & lyric sync", () => {
  it("formats durations and byte sizes cleanly", () => {
    expect(formatDurationMs(0)).toBe("00:00");
    expect(formatDurationMs(65_000)).toBe("01:05");
    expect(formatDurationMs(215_400)).toBe("03:35");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(2048)).toBe("2.0 KB");
    expect(qualityShortBadge("hires")).toBe("HR");
    expect(qualityShortBadge("lossless")).toBe("SQ");
    expect(qualityShortBadge("exhigh")).toBeNull();
  });

  it("binary-searches active lyric line accurately", () => {
    const lyrics: LyricLine[] = [
      { timeMs: 3000, text: "First" },
      { timeMs: 10000, text: "Second" },
      { timeMs: 25000, text: "Third" },
    ];
    expect(findActiveLyricIndex(lyrics, 0)).toBe(-1);
    expect(findActiveLyricIndex(lyrics, 3000)).toBe(0);
    expect(findActiveLyricIndex(lyrics, 12500)).toBe(1);
    expect(findActiveLyricIndex(lyrics, 40000)).toBe(2);
    expect(findActiveLyricIndex([], 5000)).toBe(-1);
  });
});

describe("queue navigation & play modes", () => {
  it("skips unplayable gray tracks in sequence mode and wraps around", () => {
    const queue = [
      mockTrack(1, true),
      mockTrack(2, false),
      mockTrack(3, true),
      mockTrack(4, false),
    ];
    expect(computeNextQueueIndex(queue, 0, "sequence", 1, false)).toBe(2);
    expect(computeNextQueueIndex(queue, 2, "sequence", 1, false)).toBe(0);
    expect(computeNextQueueIndex(queue, 0, "sequence", -1, false)).toBe(2);
  });

  it("returns -1 when all tracks are unplayable (prevents infinite loops)", () => {
    const queue = [mockTrack(1, false), mockTrack(2, false)];
    expect(computeNextQueueIndex(queue, 0, "sequence", 1, false)).toBe(-1);
    expect(computeNextQueueIndex(queue, 0, "shuffle", 1, false)).toBe(-1);
  });

  it("repeats current track on auto-end in loopOne mode, advances on manual next", () => {
    const queue = [mockTrack(1, true), mockTrack(2, true)];
    expect(computeNextQueueIndex(queue, 0, "loopOne", 1, true)).toBe(0);
    expect(computeNextQueueIndex(queue, 0, "loopOne", 1, false)).toBe(1);
    expect(nextPlayMode("sequence")).toBe("loopOne");
    expect(nextPlayMode("loopOne")).toBe("shuffle");
    expect(nextPlayMode("shuffle")).toBe("sequence");
  });
});

describe("navigation history stack", () => {
  it("supports navigate, back, forward, and branch truncation", () => {
    const store = useNavStore;
    store.setState({
      history: [{ page: "daily" }],
      index: 0,
      current: { page: "daily" },
      canGoBack: false,
      canGoForward: false,
    });

    store.getState().navigate({ page: "fm" });
    store.getState().navigate({ page: "search", query: "bach" });
    expect(store.getState().current).toEqual({ page: "search", query: "bach" });
    expect(store.getState().canGoBack).toBe(true);
    expect(store.getState().canGoForward).toBe(false);

    store.getState().goBack();
    expect(store.getState().current).toEqual({ page: "fm" });
    expect(store.getState().canGoForward).toBe(true);

    store.getState().navigate({ page: "settings" });
    expect(store.getState().canGoForward).toBe(false);
    expect(store.getState().history.length).toBe(3);
  });
});
