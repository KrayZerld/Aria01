import { create } from "zustand";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import type { Track } from "@/types/music";

interface LocalHistoryState {
  tracks: Track[];
  loading: boolean;
  loaded: boolean;
  error: string | null;
  loadHistory: () => Promise<void>;
  recordTrack: (track: Track) => Promise<void>;
}

export const useLocalHistoryStore = create<LocalHistoryState>((set) => {
  let pendingLoad: Promise<void> | undefined;
  let pendingWrite: Promise<void> | undefined;
  let revision = 0;

  return {
    tracks: [],
    loading: false,
    loaded: false,
    error: null,

    loadHistory: () => {
      if (pendingLoad) return pendingLoad;
      const initialRevision = revision;
      set({ loading: true, error: null });
      pendingLoad = tauriApi.localHistoryGet()
        .then((tracks) => {
          // A record response already includes the full, newer snapshot.
          if (revision === initialRevision) set({ tracks, loaded: true });
        })
        .catch((err) => {
          if (revision === initialRevision) {
            set({ error: getErrorMessage(err, "加载听歌历史失败") });
          }
        })
        .finally(() => {
          pendingLoad = undefined;
          set({ loading: false });
        });
      return pendingLoad;
    },

    recordTrack: (track) => {
      // Serialize IPC writes so playback order survives slow disk writes.
      const write = async () => {
        try {
          const tracks = await tauriApi.localHistoryRecord(track);
          revision++;
          set({ tracks, loaded: true, error: null });
        } catch (err) {
          console.warn("Failed to record listening history", err);
        }
      };
      const current = pendingWrite ? pendingWrite.then(write) : write();
      pendingWrite = current;
      return current.finally(() => {
        if (pendingWrite === current) pendingWrite = undefined;
      });
    },
  };
});
