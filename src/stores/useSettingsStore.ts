import { create } from "zustand";
import { audioEngine } from "@/services/audioEngine";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useToastStore } from "@/stores/useToastStore";
import type { AppSettings, CacheStats, EqPreset } from "@/types/music";

const defaultSettings: AppSettings = {
  preferredQuality: "lossless",
  skipTrialTracks: false,
  followSystemProxy: false,
  minimizeToTray: true,
  eqPreset: "flat",
  audioCacheLimitMb: 1024,
  coverCacheLimitMb: 200,
};

function normalizeEqPreset(val: string | undefined): EqPreset {
  if (val === "vocal" || val === "bass" || val === "lateNight") {
    return val;
  }
  return "flat";
}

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
  useToastStore.getState().showToast(msg);
};

let settingsSaveSeq = 0;

export const useSettingsStore = create<SettingsState>((set, get) => ({
  settings: defaultSettings,
  cacheStats: null,
  loading: false,

  loadSettings: async () => {
    const seqAtStart = settingsSaveSeq;
    try {
      const raw = await tauriApi.settingsGet();
      if (settingsSaveSeq !== seqAtStart) return;
      const settings: AppSettings = {
        ...defaultSettings,
        ...raw,
        eqPreset: normalizeEqPreset(raw.eqPreset),
      };
      audioEngine.setEqPreset(settings.eqPreset);
      set({ settings });
    } catch (err) {
      console.warn("Failed loading persisted settings:", err);
    }
  },

  updateSettings: async (patch) => {
    const mySeq = ++settingsSaveSeq;
    const merged: AppSettings = {
      ...get().settings,
      ...patch,
      eqPreset: normalizeEqPreset(patch.eqPreset ?? get().settings.eqPreset),
    };
    audioEngine.setEqPreset(merged.eqPreset);
    set({ settings: merged });
    try {
      const rawSaved = await tauriApi.settingsSave(merged);
      // Drop stale out-of-order responses so rapid consecutive edits are never overwritten
      if (settingsSaveSeq !== mySeq) return;
      const saved: AppSettings = {
        ...defaultSettings,
        ...rawSaved,
        eqPreset: normalizeEqPreset(rawSaved.eqPreset),
      };
      audioEngine.setEqPreset(saved.eqPreset);
      set({ settings: saved });
      await get().refreshCacheStats();
    } catch (err) {
      if (settingsSaveSeq !== mySeq) return;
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
