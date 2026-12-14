import { create } from "zustand";
import { audioEngine } from "@/services/audioEngine";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useToastStore } from "@/stores/useToastStore";
import type {
  AppSettings,
  CacheStats,
  EqPreset,
  McpBridgeStatus,
  UiScale,
} from "@/types/music";

const defaultSettings: AppSettings = {
  preferredQuality: "lossless",
  skipTrialTracks: false,
  followSystemProxy: false,
  minimizeToTray: true,
  eqPreset: "flat",
  trackFadeEnabled: true,
  loudnessNormalization: false,
  audioCacheLimitMb: 1024,
  coverCacheLimitMb: 200,
  mcpBridgeEnabled: false,
  uiScale: 1,
};

function syncAudioSettings(settings: AppSettings) {
  audioEngine.setEqPreset(settings.eqPreset);
  if (typeof audioEngine.setTrackFadeEnabled === "function") {
    audioEngine.setTrackFadeEnabled(settings.trackFadeEnabled);
  }
  if (typeof audioEngine.setLoudnessNormalization === "function") {
    audioEngine.setLoudnessNormalization(settings.loudnessNormalization);
  }
}

function normalizeEqPreset(val: string | undefined): EqPreset {
  if (val === "vocal" || val === "bass" || val === "lateNight") {
    return val;
  }
  return "flat";
}

function normalizeUiScale(val: number | undefined): UiScale {
  if (typeof val !== "number" || !Number.isFinite(val)) return 1;
  if (val >= 1.15) return 1.2;
  if (val >= 1.05) return 1.1;
  return 1;
}

interface SettingsState {
  settings: AppSettings;
  cacheStats: CacheStats | null;
  mcpStatus: McpBridgeStatus | null;
  loading: boolean;
  loadSettings: () => Promise<void>;
  updateSettings: (patch: Partial<AppSettings>) => Promise<void>;
  refreshCacheStats: () => Promise<void>;
  refreshMcpStatus: () => Promise<void>;
  rotateMcpToken: () => Promise<void>;
  clearCache: (target: "all" | "covers" | "audio") => Promise<void>;
}

const notify = (msg: string) => {
  useToastStore.getState().showToast(msg);
};

let settingsSaveSeq = 0;

export const useSettingsStore = create<SettingsState>((set, get) => ({
  settings: defaultSettings,
  cacheStats: null,
  mcpStatus: null,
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
        uiScale: normalizeUiScale(raw.uiScale),
      };
      syncAudioSettings(settings);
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
      uiScale: normalizeUiScale(patch.uiScale ?? get().settings.uiScale),
    };
    syncAudioSettings(merged);
    set({ settings: merged });
    try {
      const rawSaved = await tauriApi.settingsSave(merged);
      // Drop stale out-of-order responses so rapid consecutive edits are never overwritten
      if (settingsSaveSeq !== mySeq) return;
      const saved: AppSettings = {
        ...defaultSettings,
        ...rawSaved,
        eqPreset: normalizeEqPreset(rawSaved.eqPreset),
        uiScale: normalizeUiScale(rawSaved.uiScale),
      };
      syncAudioSettings(saved);
      set({ settings: saved });
      await Promise.all([get().refreshCacheStats(), get().refreshMcpStatus()]);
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

  refreshMcpStatus: async () => {
    try {
      if (typeof tauriApi.mcpGetStatus !== "function") return;
      const mcpStatus = await tauriApi.mcpGetStatus();
      set({ mcpStatus });
    } catch (err) {
      console.warn("Failed reading MCP bridge status:", err);
    }
  },

  rotateMcpToken: async () => {
    try {
      const mcpStatus = await tauriApi.mcpRotateToken();
      set({ mcpStatus });
      notify("已重置本地 MCP 访问令牌");
    } catch (err) {
      notify(`重置令牌失败：${getErrorMessage(err)}`);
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
