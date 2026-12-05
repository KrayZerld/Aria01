import { create } from "zustand";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { usePlayerStore } from "@/stores/usePlayerStore";
import type { AppSettings, CacheStats } from "@/types/music";

const defaultSettings: AppSettings = {
  preferredQuality: "lossless",
  skipTrialTracks: false,
  followSystemProxy: false,
  audioCacheLimitMb: 1024,
  coverCacheLimitMb: 200,
};

interface SettingsState {
  settings: AppSettings;
  cacheStats: CacheStats | null;
  loading: boolean;
  loadSettings: () => Promise<void>;
  updateSettings: (patch: Partial<AppSettings>) => Promise<void>;
  refreshCacheStats: () => Promise<void>;
  clearCache: (target: "all" | "covers" | "audio") => Promise<void>;
}

const notify = (msg: string) => {
  usePlayerStore.getState().showToast(msg);
};

export const useSettingsStore = create<SettingsState>((set, get) => ({
  settings: defaultSettings,
  cacheStats: null,
  loading: false,

  loadSettings: async () => {
    try {
      const settings = await tauriApi.settingsGet();
      set({ settings });
    } catch (err) {
      console.warn("Failed loading persisted settings:", err);
    }
  },

  updateSettings: async (patch) => {
    const merged: AppSettings = { ...get().settings, ...patch };
    set({ settings: merged });
    try {
      const saved = await tauriApi.settingsSave(merged);
      set({ settings: saved });
      await get().refreshCacheStats();
    } catch (err) {
      notify(`保存设置失败：${getErrorMessage(err)}`);
      // Reload authoritative settings on failure
      await get().loadSettings();
    }
  },

  refreshCacheStats: async () => {
    try {
      const cacheStats = await tauriApi.cacheGetStats();
      set({ cacheStats });
    } catch (err) {
      console.warn("Failed reading cache stats:", err);
    }
  },

  clearCache: async (target) => {
    set({ loading: true });
    try {
      const cacheStats = await tauriApi.cacheClear(target);
      set({ cacheStats, loading: false });
    } catch (err) {
      set({ loading: false });
      notify(`清理缓存失败：${getErrorMessage(err)}`);
    }
  },
}));
