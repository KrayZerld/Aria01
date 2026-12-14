import { create } from "zustand";
import {
  useToastStore as useShellToastStore,
  type ToastKind,
} from "@/shell/lib/useToastStore";

interface ToastState {
  toastMessage: string | null;
  showToast: (msg: string, kind?: ToastKind) => void;
  dismissToast: () => void;
}

let activeShellToastId: number | null = null;

export function resetToastTimerForTest(): void {
  activeShellToastId = null;
  useShellToastStore.getState().clearToasts();
  useToastStore.setState({ toastMessage: null });
}

export const useToastStore = create<ToastState>((set) => ({
  toastMessage: null,

  showToast: (msg, kind = "info") => {
    const shell = useShellToastStore.getState();
    if (activeShellToastId !== null) {
      shell.dismissToast(activeShellToastId);
    }
    activeShellToastId = shell.pushToast(kind, msg);
    set({ toastMessage: msg });
  },

  dismissToast: () => {
    if (activeShellToastId !== null) {
      useShellToastStore.getState().dismissToast(activeShellToastId);
      activeShellToastId = null;
    }
    set({ toastMessage: null });
  },
}));
