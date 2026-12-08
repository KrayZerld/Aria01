import { create } from "zustand";

interface OverlayState {
  heroOpen: boolean;
  queueOpen: boolean;
  setHeroOpen: (open: boolean) => void;
  toggleHeroOpen: (hasCurrentTrack: boolean) => void;
  closeHero: () => void;
  setQueueOpen: (open: boolean) => void;
  toggleQueueOpen: () => void;
  closeQueue: () => void;
  resetOverlays: () => void;
}

/**
 * Isolated UI overlay visibility store for HeroPlayerOverlay & QueueDrawer.
 */
export const useOverlayStore = create<OverlayState>((set) => ({
  heroOpen: false,
  queueOpen: false,

  setHeroOpen: (open) => set({ heroOpen: open }),

  toggleHeroOpen: (hasCurrentTrack) => {
    if (!hasCurrentTrack) return;
    set((s) => ({ heroOpen: !s.heroOpen, queueOpen: false }));
  },

  closeHero: () => set({ heroOpen: false }),

  setQueueOpen: (open) => set({ queueOpen: open }),

  toggleQueueOpen: () => set((s) => ({ queueOpen: !s.queueOpen })),

  closeQueue: () => set({ queueOpen: false }),

  resetOverlays: () => set({ heroOpen: false, queueOpen: false }),
}));
