import { beforeEach, describe, expect, it, vi } from "vitest";

const hoisted = vi.hoisted(() => ({
  mockTauriApi: {
    sleepTimerGet: vi.fn(),
    sleepTimerSet: vi.fn(),
    sleepTimerCancel: vi.fn(),
  },
}));

vi.mock("@/services/tauriApi", () => ({
  tauriApi: hoisted.mockTauriApi,
  getErrorMessage: (err: unknown) =>
    err instanceof Error ? err.message : String(err),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

import {
  INITIAL_SLEEP_TIMER_SNAPSHOT,
  useSleepTimerStore,
} from "@/stores/useSleepTimerStore";
import {
  resetToastTimerForTest,
  useToastStore,
} from "@/stores/useToastStore";

describe("useSleepTimerStore", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetToastTimerForTest();
    useToastStore.setState({ toastMessage: null });
    useSleepTimerStore.setState({
      snapshot: INITIAL_SLEEP_TIMER_SNAPSHOT,
      busy: false,
    });
  });

  it("ignores stale snapshots with lower revision numbers", () => {
    useSleepTimerStore.getState().applySnapshot({
      revision: 5,
      mode: "countdown",
      deadlineUnixMs: 2_000_000,
      remainingSec: 900,
      boundGeneration: 2,
      fading: false,
    });
    useSleepTimerStore.getState().applySnapshot({
      revision: 4,
      mode: "off",
      deadlineUnixMs: null,
      remainingSec: null,
      boundGeneration: null,
      fading: false,
    });

    const snap = useSleepTimerStore.getState().snapshot;
    expect(snap.revision).toBe(5);
    expect(snap.mode).toBe("countdown");
  });

  it("sets countdown, sets afterCurrentTrack, and cancels cleanly", async () => {
    hoisted.mockTauriApi.sleepTimerSet
      .mockResolvedValueOnce({
        revision: 1,
        mode: "countdown",
        deadlineUnixMs: 1_800_000,
        remainingSec: 1800,
        boundGeneration: null,
        fading: false,
      })
      .mockResolvedValueOnce({
        revision: 2,
        mode: "afterCurrentTrack",
        deadlineUnixMs: null,
        remainingSec: null,
        boundGeneration: 7,
        fading: false,
      });
    hoisted.mockTauriApi.sleepTimerCancel.mockResolvedValueOnce({
      revision: 3,
      mode: "off",
      deadlineUnixMs: null,
      remainingSec: null,
      boundGeneration: null,
      fading: false,
    });

    await useSleepTimerStore.getState().setCountdown(30);
    expect(hoisted.mockTauriApi.sleepTimerSet).toHaveBeenCalledWith({
      mode: "countdown",
      minutes: 30,
    });
    expect(useSleepTimerStore.getState().snapshot.mode).toBe("countdown");

    await useSleepTimerStore.getState().setAfterCurrentTrack();
    expect(useSleepTimerStore.getState().snapshot.mode).toBe(
      "afterCurrentTrack"
    );
    expect(useSleepTimerStore.getState().snapshot.boundGeneration).toBe(7);

    await useSleepTimerStore.getState().cancel();
    expect(useSleepTimerStore.getState().snapshot.mode).toBe("off");
    expect(useSleepTimerStore.getState().snapshot.revision).toBe(3);
  });

  it("surfaces toast notification when setting sleep timer fails", async () => {
    hoisted.mockTauriApi.sleepTimerSet.mockRejectedValueOnce(
      new Error("当前没有正在播放的曲目")
    );

    await useSleepTimerStore.getState().setAfterCurrentTrack();
    expect(useToastStore.getState().toastMessage).toContain(
      "当前没有正在播放的曲目"
    );
  });
});
