import { beforeEach, describe, expect, it, vi } from "vitest";

const hoisted = vi.hoisted(() => ({
  mockTauriApi: {
    authGetAccount: vi.fn(),
    authLogout: vi.fn().mockResolvedValue(undefined),
    neteaseUserPlaylists: vi.fn(),
    neteaseLikedIds: vi.fn(),
    neteaseUserAlbums: vi.fn(),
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
    setEqPreset: vi.fn(),
    preload: vi.fn(),
    getCurrentTime: vi.fn(() => 0),
    getDuration: vi.fn(() => 0),
    setCallbacks: vi.fn(),
    dispose: vi.fn(),
  },
}));

import {
  resetAuthInternalsForTest,
  useAuthStore,
} from "@/stores/useAuthStore";
import { useSettingsStore } from "@/stores/useSettingsStore";
import {
  resetToastTimerForTest,
  useToastStore,
} from "@/stores/useToastStore";

describe("useAuthStore & useSettingsStore error handling", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    resetAuthInternalsForTest();
    resetToastTimerForTest();
    useToastStore.setState({ toastMessage: null });
    useAuthStore.setState({
      initialized: false,
      profile: { userId: 100, nickname: "Tester", avatarUrl: "", vipType: 1 },
      likedIds: new Set<number>(),
      likedPlaylistId: 999888,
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
    expect(hoisted.mockTauriApi.neteaseLikeTrack).toHaveBeenCalledWith(
      101,
      true,
      999888
    );
    expect(useToastStore.getState().toastMessage).toContain("网络请求超时");
  });

  it("surfaces toast notification and reloads settings when settingsSave fails", async () => {
    hoisted.mockTauriApi.settingsSave.mockRejectedValue(
      new Error("保存应用设置失败")
    );
    hoisted.mockTauriApi.settingsGet.mockResolvedValue({
      preferredQuality: "lossless",
      skipTrialTracks: false,
      followSystemProxy: false,
      minimizeToTray: true,
      eqPreset: "flat",
      audioCacheLimitMb: 1024,
      coverCacheLimitMb: 200,
    });

    await useSettingsStore
      .getState()
      .updateSettings({ skipTrialTracks: true });

    expect(useSettingsStore.getState().settings.skipTrialTracks).toBe(false);
    expect(useToastStore.getState().toastMessage).toContain("保存应用设置失败");
  });

  it("drops stale out-of-order settingsSave responses so newer edits win", async () => {
    let resolveFirst!: (val: unknown) => void;
    let resolveSecond!: (val: unknown) => void;

    const baseSettings = {
      preferredQuality: "lossless" as const,
      skipTrialTracks: false,
      followSystemProxy: false,
      minimizeToTray: true,
      eqPreset: "flat" as const,
      audioCacheLimitMb: 1024,
      coverCacheLimitMb: 200,
    };
    useSettingsStore.setState({ settings: baseSettings });

    hoisted.mockTauriApi.settingsSave
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolveFirst = resolve;
          })
      )
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolveSecond = resolve;
          })
      );
    hoisted.mockTauriApi.cacheGetStats.mockResolvedValue(null);

    const p1 = useSettingsStore
      .getState()
      .updateSettings({ eqPreset: "vocal" });
    const p2 = useSettingsStore
      .getState()
      .updateSettings({ eqPreset: "bass" });

    // Second save finishes first, then stale first save resolves later
    resolveSecond({ ...baseSettings, eqPreset: "bass" });
    await p2;
    resolveFirst({ ...baseSettings, eqPreset: "vocal" });
    await p1;

    expect(useSettingsStore.getState().settings.eqPreset).toBe("bass");
  });

  it("deduplicates concurrent bootstrap() calls under React StrictMode", async () => {
    hoisted.mockTauriApi.authGetAccount.mockResolvedValue(null);

    await Promise.all([
      useAuthStore.getState().bootstrap(),
      useAuthStore.getState().bootstrap(),
    ]);

    expect(hoisted.mockTauriApi.authGetAccount).toHaveBeenCalledTimes(1);
    expect(useAuthStore.getState().initialized).toBe(true);
  });

  it("drops stale refreshLibrary response when logout() happens mid-flight", async () => {
    let resolvePlaylists!: (val: unknown[]) => void;
    hoisted.mockTauriApi.neteaseUserPlaylists.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolvePlaylists = resolve;
        })
    );
    hoisted.mockTauriApi.neteaseLikedIds.mockResolvedValueOnce([11, 22]);
    hoisted.mockTauriApi.neteaseUserAlbums.mockResolvedValueOnce([]);

    const refreshPromise = useAuthStore.getState().refreshLibrary(100);
    await useAuthStore.getState().logout();

    resolvePlaylists([
      {
        id: 1,
        name: "My Liked",
        coverUrl: "",
        trackCount: 2,
        creatorId: 100,
        creatorName: "Tester",
        subscribed: false,
        isLikedPlaylist: true,
      },
    ]);
    await refreshPromise;

    expect(useAuthStore.getState().profile).toBeNull();
    expect(useAuthStore.getState().playlists).toHaveLength(0);
    expect(useAuthStore.getState().likedIds.size).toBe(0);
  });

  it("ignores rapid duplicate toggleLikeTrack calls for the same trackId while in flight", async () => {
    let resolveLike!: () => void;
    hoisted.mockTauriApi.neteaseLikeTrack.mockImplementationOnce(
      () =>
        new Promise<void>((resolve) => {
          resolveLike = resolve;
        })
    );

    const p1 = useAuthStore.getState().toggleLikeTrack(555);
    const p2 = useAuthStore.getState().toggleLikeTrack(555);

    expect(hoisted.mockTauriApi.neteaseLikeTrack).toHaveBeenCalledTimes(1);
    expect(useAuthStore.getState().likedIds.has(555)).toBe(true);

    resolveLike();
    await Promise.all([p1, p2]);
    expect(useAuthStore.getState().likedIds.has(555)).toBe(true);
  });
});
