import { create } from "zustand";

interface ToastState {
  toastMessage: string | null;
  showToast: (msg: string) => void;
  dismissToast: () => void;
}

let toastTimer: ReturnType<typeof setTimeout> | null = null;

export function resetToastTimerForTest(): void {
  if (toastTimer !== null) {
    globalThis.clearTimeout(toastTimer);
    toastTimer = null;
  }
}

export const useToastStore = create<ToastState>((set) => ({
  toastMessage: null,

  showToast: (msg) => {
    if (toastTimer !== null) {
      globalThis.clearTimeout(toastTimer);
    }
    set({ toastMessage: msg });
    toastTimer = globalThis.setTimeout(() => {
      set({ toastMessage: null });
      toastTimer = null;
    }, 3200);
  },

  dismissToast: () => {
    if (toastTimer !== null) {
      globalThis.clearTimeout(toastTimer);
      toastTimer = null;
    }
    set({ toastMessage: null });
  },
}));
