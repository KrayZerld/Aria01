import { beforeEach, describe, expect, it, vi } from "vitest";

const hoisted = vi.hoisted(() => ({
  mockTauriApi: {
    neteaseLikeTrack: vi.fn(),
    settingsSave: vi.fn(),
    settingsGet: vi.fn(),
    cacheGetStats: vi.fn(),
  },
}));

vi.mock("@/services/tauriApi", () => ({
  tauriApi: hoisted.mockTauriApi,
  getErrorMessage: (err: unknown) =>
    err instanceof Error ? err.message : String(err),
  getAudioProxyUrl: (id: number, key: string) =>
    `http://aria.localhost/audio/${id}/${key}`,
}));

vi.mock("@/services/audioEngine", () => ({
  audioEngine: {
    load: vi.fn(),
    play: vi.fn(),
    pause: vi.fn(),
    seek: vi.fn(),
    setVolume: vi.fn(),
    setMuted: vi.fn(),
    preload: vi.fn(),
    getCurrentTime: vi.fn(() => 0),
    getDuration: vi.fn(() => 0),
    setCallbacks: vi.fn(),
    dispose: vi.fn(),
  },
}));

import { useAuthStore } from "@/stores/useAuthStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useSettingsStore } from "@/stores/useSettingsStore";

describe("useAuthStore & useSettingsStore error handling", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    usePlayerStore.setState({ toastMessage: null });
    useAuthStore.setState({
      profile: { userId: 100, nickname: "Tester", avatarUrl: "", vipType: 1 },
      likedIds: new Set<number>(),
      loginModalOpen: false,
    });
  });

  it("reverts only the failed trackId during concurrent toggleLikeTrack calls and shows toast", async () => {
    let rejectTrackA!: (err: Error) => void;
    let resolveTrackB!: () => void;

    hoisted.mockTauriApi.neteaseLikeTrack
      .mockImplementationOnce(
        () =>
          new Promise<void>((_, reject) => {
            rejectTrackA = reject;
          })
      )
      .mockImplementationOnce(
        () =>
          new Promise<void>((resolve) => {
            resolveTrackB = resolve;
          })
      );

    const pA = useAuthStore.getState().toggleLikeTrack(101);
    const pB = useAuthStore.getState().toggleLikeTrack(202);

    // Both optimistically liked
    expect(useAuthStore.getState().likedIds.has(101)).toBe(true);
    expect(useAuthStore.getState().likedIds.has(202)).toBe(true);

    // Track B succeeds, Track A fails
    resolveTrackB();
    rejectTrackA(new Error("网络请求超时"));
    await Promise.all([pA, pB]);

    // Track A reverted, Track B preserved, and user notified via toast
    expect(useAuthStore.getState().likedIds.has(101)).toBe(false);
    expect(useAuthStore.getState().likedIds.has(202)).toBe(true);
    expect(usePlayerStore.getState().toastMessage).toContain("网络请求超时");
  });

  it("surfaces toast notification and reloads settings when settingsSave fails", async () => {
    hoisted.mockTauriApi.settingsSave.mockRejectedValue(
      new Error("保存应用设置失败")
    );
    hoisted.mockTauriApi.settingsGet.mockResolvedValue({
      preferredQuality: "lossless",
      skipTrialTracks: false,
      followSystemProxy: false,
      audioCacheLimitMb: 1024,
      coverCacheLimitMb: 200,
    });

    await useSettingsStore
      .getState()
      .updateSettings({ skipTrialTracks: true });

    expect(useSettingsStore.getState().settings.skipTrialTracks).toBe(false);
    expect(usePlayerStore.getState().toastMessage).toContain("保存应用设置失败");
  });
});
