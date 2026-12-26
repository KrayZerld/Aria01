import { create } from "zustand";
import { audioEngine } from "@/services/audioEngine";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { invalidatePlayerPreload } from "@/stores/usePlayerStore";
import { useToastStore } from "@/stores/useToastStore";
import type {
  AppSettings,
  AppUpdateInfo,
  CacheStats,
  EqPreset,
  OutputDeviceInfo,
  SignalPath,
  UiScale,
} from "@/types/music";

const defaultSettings: AppSettings = {
  preferredQuality: "lossless",
  skipTrialTracks: false,
  followSystemProxy: false,
  minimizeToTray: true,
  eqPreset: "flat",
  trackFadeEnabled: true,
  gaplessEnabled: true,
  loudnessNormalization: false,
  outputDeviceId: null,
  audioCacheLimitMb: 1024,
  coverCacheLimitMb: 200,
  uiScale: 1,
};

function syncAudioSettings(settings: AppSettings) {
  audioEngine.setEqPreset(settings.eqPreset);
  if (typeof audioEngine.setTrackFadeEnabled === "function") {
    audioEngine.setTrackFadeEnabled(settings.trackFadeEnabled);
  }
  if (typeof audioEngine.setGaplessEnabled === "function") {
    audioEngine.setGaplessEnabled(settings.gaplessEnabled);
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
  outputDevices: OutputDeviceInfo[];
  outputDevicesLoading: boolean;
  signalPath: SignalPath | null;
  loading: boolean;
  updateInfo: AppUpdateInfo | null;
  checkingUpdate: boolean;
  updateCheckError: string | null;
  loadSettings: () => Promise<void>;
  updateSettings: (patch: Partial<AppSettings>) => Promise<void>;
  refreshCacheStats: () => Promise<void>;
  refreshOutputDevices: () => Promise<void>;
  refreshSignalPath: () => Promise<void>;
  clearCache: (target: "all" | "covers" | "audio") => Promise<void>;
  checkAppUpdate: () => Promise<void>;
  openReleaseUrl: (url: string) => Promise<void>;
}

const notify = (msg: string) => {
  useToastStore.getState().showToast(msg);
};

let settingsSaveSeq = 0;
let signalPathSeq = 0;
let outputDevicesSeq = 0;

export const useSettingsStore = create<SettingsState>((set, get) => ({
  settings: defaultSettings,
  cacheStats: null,
  outputDevices: [],
  outputDevicesLoading: false,
  signalPath: null,
  loading: false,
  updateInfo: null,
  checkingUpdate: false,
  updateCheckError: null,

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
    if (
      "skipTrialTracks" in patch ||
      "preferredQuality" in patch ||
      "gaplessEnabled" in patch ||
      "outputDeviceId" in patch
    ) {
      invalidatePlayerPreload();
    }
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
      await get().refreshCacheStats();
      if ("outputDeviceId" in patch) {
        void get().refreshSignalPath();
      }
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

  refreshOutputDevices: async () => {
    const mySeq = ++outputDevicesSeq;
    set({ outputDevicesLoading: true });
    try {
      const outputDevices = await tauriApi.audioListOutputDevices();
      if (outputDevicesSeq === mySeq) {
        set({ outputDevices });
      }
    } catch (err) {
      if (outputDevicesSeq === mySeq) {
        console.warn("Failed listing audio output devices:", err);
      }
    } finally {
      if (outputDevicesSeq === mySeq) {
        set({ outputDevicesLoading: false });
      }
    }
  },

  refreshSignalPath: async () => {
    const mySeq = ++signalPathSeq;
    try {
      const res = await tauriApi.audioGetSnapshot();
      if (signalPathSeq !== mySeq) return;
      set({ signalPath: res.snapshot?.signalPath ?? null });
    } catch (err) {
      console.warn("Failed reading audio signal path:", err);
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

  checkAppUpdate: async () => {
    if (get().checkingUpdate) return;
    set({ checkingUpdate: true, updateCheckError: null });
    try {
      const info = await tauriApi.checkAppUpdate();
      set({ updateInfo: info, checkingUpdate: false });
      if (info.hasUpdate) {
        notify(`发现新版本 v${info.latestVersion}`);
      } else {
        notify(`当前 v${info.currentVersion} 已是最新版本`);
      }
    } catch (err) {
      const msg = getErrorMessage(err);
      set({ checkingUpdate: false, updateCheckError: msg });
      notify(msg);
    }
  },

  openReleaseUrl: async (url) => {
    try {
      await tauriApi.openReleaseUrl(url);
    } catch (err) {
      notify(`打开下载页面失败：${getErrorMessage(err)}`);
    }
  },
}));
