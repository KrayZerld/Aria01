import { create } from "zustand";

interface PlaybackProgressState {
  currentTimeSec: number;
  durationSec: number;
  activeLyricIndex: number;
  setProgress: (patch: {
    currentTimeSec?: number;
    durationSec?: number;
    activeLyricIndex?: number;
  }) => void;
  resetProgress: (durationSec?: number, startAtSec?: number) => void;
}

/**
 * Isolated high-frequency playback timeline store.
 * Keeps 4Hz HTMLAudioElement `timeupdate` ticks decoupled from queue/track/overlay subscribers.
 */
export const usePlaybackProgressStore = create<PlaybackProgressState>((set) => ({
  currentTimeSec: 0,
  durationSec: 0,
  activeLyricIndex: -1,

  setProgress: (patch) => set(patch),

  resetProgress: (durationSec = 0, startAtSec = 0) =>
    set({
      currentTimeSec: startAtSec,
      durationSec,
      activeLyricIndex: -1,
    }),
}));
