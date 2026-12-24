import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useToastStore } from "@/stores/useToastStore";
import type { SleepTimerSnapshot } from "@/types/music";

export const INITIAL_SLEEP_TIMER_SNAPSHOT: SleepTimerSnapshot = {
  revision: 0,
  mode: "off",
  deadlineUnixMs: null,
  remainingSec: null,
  boundGeneration: null,
  fading: false,
};

interface SleepTimerState {
  snapshot: SleepTimerSnapshot;
  busy: boolean;
  applySnapshot: (incoming: SleepTimerSnapshot | null | undefined) => void;
  loadSleepTimer: () => Promise<void>;
  bindListener: () => { dispose: () => void };
  setCountdown: (minutes: number) => Promise<void>;
  setAfterCurrentTrack: () => Promise<void>;
  cancel: () => Promise<void>;
}

const notify = (msg: string) => {
  useToastStore.getState().showToast(msg);
};

export const useSleepTimerStore = create<SleepTimerState>((set, get) => ({
  snapshot: INITIAL_SLEEP_TIMER_SNAPSHOT,
  busy: false,

  applySnapshot: (incoming) => {
    if (!incoming) return;
    const current = get().snapshot;
    if (incoming.revision < current.revision) return;
    set({ snapshot: incoming });
  },

  loadSleepTimer: async () => {
    try {
      const snap = await tauriApi.sleepTimerGet();
      get().applySnapshot(snap);
    } catch (err) {
      console.warn("Failed loading sleep timer state:", err);
    }
  },

  bindListener: () => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void listen<SleepTimerSnapshot>("aria://sleep-timer-changed", (event) => {
      if (!disposed) {
        get().applySnapshot(event.payload);
      }
    })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch((err) => {
        console.warn("Failed binding sleep timer listener:", err);
      });

    return {
      dispose: () => {
        disposed = true;
        unlisten?.();
        unlisten = null;
      },
    };
  },

  setCountdown: async (minutes) => {
    set({ busy: true });
    try {
      const snap = await tauriApi.sleepTimerSet({
        mode: "countdown",
        minutes,
      });
      get().applySnapshot(snap);
    } catch (err) {
      notify(`设置睡眠定时失败：${getErrorMessage(err)}`);
    } finally {
      set({ busy: false });
    }
  },

  setAfterCurrentTrack: async () => {
    set({ busy: true });
    try {
      const snap = await tauriApi.sleepTimerSet({
        mode: "afterCurrentTrack",
      });
      get().applySnapshot(snap);
    } catch (err) {
      notify(`设置睡眠定时失败：${getErrorMessage(err)}`);
    } finally {
      set({ busy: false });
    }
  },

  cancel: async () => {
    set({ busy: true });
    try {
      const snap = await tauriApi.sleepTimerCancel();
      get().applySnapshot(snap);
    } catch (err) {
      notify(`取消睡眠定时失败：${getErrorMessage(err)}`);
    } finally {
      set({ busy: false });
    }
  },
}));
