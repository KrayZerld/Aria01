import { create } from "zustand";
import { listen } from "@tauri-apps/api/event";
import { audioEngine } from "@/services/audioEngine";
import {
  getAudioProxyUrl,
  getErrorMessage,
  tauriApi,
} from "@/services/tauriApi";
import { useSettingsStore } from "@/stores/useSettingsStore";
import type {
  LyricLine,
  PlayMode,
  ResolvedAudio,
  Track,
} from "@/types/music";
import { findActiveLyricIndex } from "@/utils/format";
import { computeNextQueueIndex, nextPlayMode } from "@/utils/queueLogic";

const MAX_CONSECUTIVE_PLAYBACK_ERRORS = 3;

interface PlayerState {
  queue: Track[];
  queueKeys: string[];
  currentIndex: number;
  currentTrack: Track | null;
  resolvedAudio: ResolvedAudio | null;
  isPlaying: boolean;
  isLoadingTrack: boolean;
  currentTimeSec: number;
  durationSec: number;
  volume: number;
  muted: boolean;
  playMode: PlayMode;
  showLyrics: boolean;
  heroOpen: boolean;
  queueOpen: boolean;
  lyrics: LyricLine[];
  activeLyricIndex: number;
  toastMessage: string | null;

  initPlayer: () => Promise<void>;
  bindMediaControlListener: () => () => void;
  showToast: (msg: string) => void;
  playTrackFromList: (tracks: Track[], index: number) => Promise<void>;
  playIndex: (
    index: number,
    autoPlay?: boolean,
    skipGuard?: number
  ) => Promise<void>;
  togglePlay: () => Promise<void>;
  playNext: (fromAutoEnd?: boolean) => Promise<void>;
  playPrev: () => Promise<void>;
  seek: (seconds: number) => void;
  setVolume: (vol: number) => void;
  toggleMute: () => void;
  cyclePlayMode: () => void;
  toggleShowLyrics: () => void;
  toggleHeroOpen: () => void;
  closeHero: () => void;
  toggleQueueOpen: () => void;
  closeQueue: () => void;
  removeFromQueue: (index: number) => void;
  clearQueue: () => void;
  dismissToast: () => void;
}

let sessionSaveTimer: ReturnType<typeof setTimeout> | null = null;
let preloadedTrackId: number | null = null;
let toastTimer: ReturnType<typeof setTimeout> | null = null;
let smtcLastSyncMs = 0;
let requestNonce = 0;
let consecutiveErrorCount = 0;
let playerBootstrapped = false;
let queueKeyCounter = 1;

function createQueueKeys(tracks: Track[]): string[] {
  return tracks.map((t) => `q-${queueKeyCounter++}-${t.id}`);
}

export function resetPlayerInternalsForTest(): void {
  if (sessionSaveTimer !== null) {
    globalThis.clearTimeout(sessionSaveTimer);
    sessionSaveTimer = null;
  }
  if (toastTimer !== null) {
    globalThis.clearTimeout(toastTimer);
    toastTimer = null;
  }
  preloadedTrackId = null;
  smtcLastSyncMs = 0;
  requestNonce = 0;
  consecutiveErrorCount = 0;
  playerBootstrapped = false;
}

function scheduleSessionPersist(state: PlayerState) {
  if (sessionSaveTimer !== null) {
    globalThis.clearTimeout(sessionSaveTimer);
  }
  sessionSaveTimer = globalThis.setTimeout(() => {
    void tauriApi
      .sessionSave({
        queue: state.queue,
        currentIndex: state.currentIndex,
        volume: state.volume,
        muted: state.muted,
        playMode: state.playMode,
        showLyrics: state.showLyrics,
      })
      .catch((err) => {
        console.warn("Failed saving playback session:", err);
      });
  }, 450);
}

export const usePlayerStore = create<PlayerState>((set, get) => {
  const showToast = (msg: string) => {
    if (toastTimer !== null) globalThis.clearTimeout(toastTimer);
    set({ toastMessage: msg });
    toastTimer = globalThis.setTimeout(() => {
      set({ toastMessage: null });
      toastTimer = null;
    }, 3200);
  };

  const preloadNextTrackIfNeeded = () => {
    const state = get();
    if (state.queue.length <= 1 || state.currentIndex < 0) return;
    const nextIdx = computeNextQueueIndex(
      state.queue,
      state.currentIndex,
      state.playMode,
      1,
      true
    );
    if (nextIdx < 0 || nextIdx === state.currentIndex) return;
    const nextTrack = state.queue[nextIdx];
    if (!nextTrack || preloadedTrackId === nextTrack.id) return;
    preloadedTrackId = nextTrack.id;

    const preferred = useSettingsStore.getState().settings.preferredQuality;
    void tauriApi
      .audioResolve(nextTrack, preferred)
      .then((res) => {
        audioEngine.preload(getAudioProxyUrl(res.trackId, res.qualityKey));
      })
      .catch(() => {});
  };

  return {
    queue: [],
    queueKeys: [],
    currentIndex: -1,
    currentTrack: null,
    resolvedAudio: null,
    isPlaying: false,
    isLoadingTrack: false,
    currentTimeSec: 0,
    durationSec: 0,
    volume: 0.78,
    muted: false,
    playMode: "sequence",
    showLyrics: true,
    heroOpen: false,
    queueOpen: false,
    lyrics: [],
    activeLyricIndex: -1,
    toastMessage: null,

    showToast,
    dismissToast: () => set({ toastMessage: null }),

    bindMediaControlListener: () => {
      let disposed = false;
      let unlisten: (() => void) | null = null;

      void listen<{ action: string; positionMs?: number }>(
        "aria://media-control",
        (event) => {
          const { action, positionMs } = event.payload;
          const st = get();
          switch (action) {
            case "play":
              if (!st.isPlaying) void st.togglePlay();
              break;
            case "pause":
            case "stop":
              if (st.isPlaying) audioEngine.pause();
              break;
            case "toggle":
              void st.togglePlay();
              break;
            case "next":
              void st.playNext(false);
              break;
            case "previous":
              void st.playPrev();
              break;
            case "seek":
              if (typeof positionMs === "number") {
                st.seek(positionMs / 1000);
              }
              break;
          }
        }
      )
        .then((fn) => {
          if (disposed) {
            fn();
          } else {
            unlisten = fn;
          }
        })
        .catch(() => {
          // Expected outside Tauri runtime (e.g. unit tests / browser preview)
        });

      return () => {
        disposed = true;
        if (unlisten) {
          unlisten();
          unlisten = null;
        }
      };
    },

    initPlayer: async () => {
      audioEngine.setCallbacks({
        onTimeUpdate: (currentSec, durSec) => {
          if (currentSec > 1) {
            consecutiveErrorCount = 0;
          }
          const state = get();
          const effectiveDur =
            durSec > 0
              ? durSec
              : (state.currentTrack?.durationMs ?? 0) / 1000;
          const activeLyricIndex = findActiveLyricIndex(
            state.lyrics,
            currentSec * 1000
          );

          set({
            currentTimeSec: currentSec,
            durationSec: effectiveDur,
            activeLyricIndex,
          });

          // Preload next track ~15s before end
          if (effectiveDur > 20 && effectiveDur - currentSec < 15) {
            preloadNextTrackIfNeeded();
          }

          // Throttle SMTC playback position sync to once every 2s
          const now = Date.now();
          if (now - smtcLastSyncMs > 2000 && state.currentTrack) {
            smtcLastSyncMs = now;
            void tauriApi
              .mediaSyncPlayback({
                playing: state.isPlaying,
                positionMs: Math.floor(currentSec * 1000),
              })
              .catch(() => {});
          }
        },
        onEnded: () => {
          consecutiveErrorCount = 0;
          void get().playNext(true);
        },
        onStateChange: (playing) => {
          set({ isPlaying: playing });
          const st = get();
          if (st.currentTrack) {
            void tauriApi
              .mediaSyncPlayback({
                playing,
                positionMs: Math.floor(st.currentTimeSec * 1000),
              })
              .catch(() => {});
          }
        },
        onError: (message) => {
          const st = get();
          consecutiveErrorCount += 1;

          // Circuit-breaker: stop infinite skip loops on network drop or loopOne failure
          if (
            st.playMode === "loopOne" ||
            consecutiveErrorCount >= MAX_CONSECUTIVE_PLAYBACK_ERRORS
          ) {
            set({ isPlaying: false, isLoadingTrack: false });
            showToast(
              consecutiveErrorCount >= MAX_CONSECUTIVE_PLAYBACK_ERRORS
                ? `${message}（连续失败已暂停自动切歌）`
                : message
            );
            return;
          }

          showToast(message);
          const nextIdx = computeNextQueueIndex(
            st.queue,
            st.currentIndex,
            st.playMode,
            1,
            false
          );
          if (nextIdx >= 0 && nextIdx !== st.currentIndex) {
            void get().playIndex(nextIdx, true, consecutiveErrorCount);
          } else {
            set({ isPlaying: false, isLoadingTrack: false });
          }
        },
      });

      if (playerBootstrapped) {
        return;
      }
      playerBootstrapped = true;

      // Restore previous session snapshot (paused on launch)
      const myNonce = requestNonce;
      try {
        const snap = await tauriApi.sessionLoad();
        if (requestNonce !== myNonce) return;

        const validIndex =
          snap.currentIndex >= 0 && snap.currentIndex < snap.queue.length
            ? snap.currentIndex
            : -1;
        const currentTrack = validIndex >= 0 ? snap.queue[validIndex] : null;
        const mode: PlayMode =
          snap.playMode === "loopOne" || snap.playMode === "shuffle"
            ? snap.playMode
            : "sequence";

        audioEngine.setVolume(snap.volume);
        audioEngine.setMuted(snap.muted);

        set({
          queue: snap.queue,
          queueKeys: createQueueKeys(snap.queue),
          currentIndex: validIndex,
          currentTrack,
          volume: snap.volume,
          muted: snap.muted,
          playMode: mode,
          showLyrics: snap.showLyrics,
          durationSec: currentTrack ? currentTrack.durationMs / 1000 : 0,
        });

        if (currentTrack) {
          void tauriApi
            .neteaseLyric(currentTrack.id)
            .then((lyrics) => {
              if (requestNonce === myNonce) {
                set({ lyrics, activeLyricIndex: -1 });
              }
            })
            .catch(() => {});
        }
      } catch (err) {
        console.warn("Session restore skipped:", err);
      }
    },

    playTrackFromList: async (tracks, index) => {
      if (index < 0 || index >= tracks.length) return;
      const target = tracks[index];
      if (!target.playable) {
        showToast("该曲目因版权限制暂不可播放");
        return;
      }
      consecutiveErrorCount = 0;
      preloadedTrackId = null;
      set({ queue: tracks, queueKeys: createQueueKeys(tracks) });
      await get().playIndex(index, true, 0);
    },

    playIndex: async (index, autoPlay = true, skipGuard = 0) => {
      const state = get();
      if (index < 0 || index >= state.queue.length) return;
      const track = state.queue[index];

      if (skipGuard === 0) {
        consecutiveErrorCount = 0;
      }

      if (!track.playable) {
        if (skipGuard < Math.min(state.queue.length, 8)) {
          const next = computeNextQueueIndex(
            state.queue,
            index,
            state.playMode,
            1,
            false
          );
          if (next >= 0 && next !== index) {
            await get().playIndex(next, autoPlay, skipGuard + 1);
            return;
          }
        }
        showToast("当前队列暂无可播放曲目");
        return;
      }

      const myNonce = ++requestNonce;
      preloadedTrackId = null;

      set({
        currentIndex: index,
        currentTrack: track,
        resolvedAudio: null,
        isLoadingTrack: true,
        currentTimeSec: 0,
        durationSec: track.durationMs / 1000,
        lyrics: [],
        activeLyricIndex: -1,
      });
      scheduleSessionPersist(get());

      // Fetch lyrics in parallel without blocking audio start
      void tauriApi
        .neteaseLyric(track.id)
        .then((lyrics) => {
          if (requestNonce === myNonce) {
            set({ lyrics, activeLyricIndex: -1 });
          }
        })
        .catch(() => {});

      try {
        const settings = useSettingsStore.getState().settings;
        const resolved = await tauriApi.audioResolve(
          track,
          settings.preferredQuality
        );
        if (requestNonce !== myNonce) return;

        // Respect "auto-skip trial tracks" setting
        if (resolved.isTrial && settings.skipTrialTracks) {
          showToast(`已跳过 VIP 试听片段：${track.name}`);
          if (skipGuard < Math.min(state.queue.length, 6)) {
            const next = computeNextQueueIndex(
              state.queue,
              index,
              state.playMode,
              1,
              false
            );
            if (next >= 0 && next !== index) {
              await get().playIndex(next, autoPlay, skipGuard + 1);
              return;
            }
          }
          set({ isLoadingTrack: false });
          return;
        }

        const proxyUrl = getAudioProxyUrl(resolved.trackId, resolved.qualityKey);
        set({ resolvedAudio: resolved, isLoadingTrack: false });

        // Sync metadata to Windows SMTC / macOS Now Playing
        void tauriApi
          .mediaSyncMetadata({
            title: track.name,
            artist: track.artists.map((a) => a.name).join(" / "),
            album: track.album.name,
            coverUrl: track.coverUrl || undefined,
            durationMs: track.durationMs,
          })
          .catch(() => {});

        await audioEngine.load(proxyUrl, autoPlay);
      } catch (err) {
        if (requestNonce !== myNonce) return;
        set({ isLoadingTrack: false, isPlaying: false });
        const msg = getErrorMessage(err);
        showToast(`无法播放「${track.name}」: ${msg}`);

        consecutiveErrorCount += 1;
        if (
          skipGuard < Math.min(state.queue.length, MAX_CONSECUTIVE_PLAYBACK_ERRORS - 1) &&
          consecutiveErrorCount < MAX_CONSECUTIVE_PLAYBACK_ERRORS
        ) {
          const next = computeNextQueueIndex(
            state.queue,
            index,
            state.playMode,
            1,
            false
          );
          if (next >= 0 && next !== index) {
            await get().playIndex(next, autoPlay, skipGuard + 1);
          }
        }
      }
    },

    togglePlay: async () => {
      const state = get();
      if (!state.currentTrack) return;

      if (state.isPlaying) {
        audioEngine.pause();
        return;
      }

      consecutiveErrorCount = 0;

      // If restored from snapshot and audio stream isn't loaded yet, resolve & play now
      if (!state.resolvedAudio) {
        await get().playIndex(state.currentIndex, true, 0);
        return;
      }

      try {
        await audioEngine.play();
      } catch {
        // Retry resolving in case URL expired
        await get().playIndex(state.currentIndex, true, 0);
      }
    },

    playNext: async (fromAutoEnd = false) => {
      const state = get();
      if (!fromAutoEnd) {
        consecutiveErrorCount = 0;
      }
      const nextIdx = computeNextQueueIndex(
        state.queue,
        state.currentIndex,
        state.playMode,
        1,
        fromAutoEnd
      );
      if (nextIdx < 0) return;

      if (nextIdx === state.currentIndex && fromAutoEnd && state.resolvedAudio) {
        audioEngine.seek(0);
        try {
          await audioEngine.play();
        } catch (err) {
          showToast(getErrorMessage(err, "重新播放失败"));
        }
        return;
      }

      await get().playIndex(nextIdx, true, 0);
    },

    playPrev: async () => {
      consecutiveErrorCount = 0;
      const state = get();
      if (state.currentTimeSec > 4) {
        audioEngine.seek(0);
        set({ currentTimeSec: 0 });
        return;
      }
      const prevIdx = computeNextQueueIndex(
        state.queue,
        state.currentIndex,
        state.playMode,
        -1,
        false
      );
      if (prevIdx < 0) return;
      await get().playIndex(prevIdx, true, 0);
    },

    seek: (seconds) => {
      audioEngine.seek(seconds);
      const activeLyricIndex = findActiveLyricIndex(
        get().lyrics,
        seconds * 1000
      );
      set({ currentTimeSec: seconds, activeLyricIndex });
      void tauriApi
        .mediaSyncPlayback({
          playing: get().isPlaying,
          positionMs: Math.floor(seconds * 1000),
        })
        .catch(() => {});
    },

    setVolume: (vol) => {
      const clamped = Math.max(0, Math.min(1, vol));
      audioEngine.setVolume(clamped);
      if (clamped > 0 && get().muted) {
        audioEngine.setMuted(false);
        set({ volume: clamped, muted: false });
      } else {
        set({ volume: clamped });
      }
      scheduleSessionPersist(get());
    },

    toggleMute: () => {
      const next = !get().muted;
      audioEngine.setMuted(next);
      set({ muted: next });
      scheduleSessionPersist(get());
    },

    cyclePlayMode: () => {
      const next = nextPlayMode(get().playMode);
      set({ playMode: next });
      scheduleSessionPersist(get());
    },

    toggleShowLyrics: () => {
      set((s) => ({ showLyrics: !s.showLyrics }));
      scheduleSessionPersist(get());
    },

    toggleHeroOpen: () => {
      if (!get().currentTrack) return;
      set((s) => ({ heroOpen: !s.heroOpen, queueOpen: false }));
    },

    closeHero: () => set({ heroOpen: false }),
    toggleQueueOpen: () => set((s) => ({ queueOpen: !s.queueOpen })),
    closeQueue: () => set({ queueOpen: false }),

    removeFromQueue: (index) => {
      const state = get();
      if (index < 0 || index >= state.queue.length) return;
      const nextQueue = state.queue.filter((_, i) => i !== index);
      const nextKeys = state.queueKeys.filter((_, i) => i !== index);

      if (nextQueue.length === 0) {
        requestNonce += 1;
        preloadedTrackId = null;
        audioEngine.pause();
        set({
          queue: [],
          queueKeys: [],
          currentIndex: -1,
          currentTrack: null,
          resolvedAudio: null,
          isPlaying: false,
          isLoadingTrack: false,
          currentTimeSec: 0,
          durationSec: 0,
          lyrics: [],
          activeLyricIndex: -1,
          heroOpen: false,
        });
      } else if (index === state.currentIndex) {
        const nextIdx = Math.min(index, nextQueue.length - 1);
        set({ queue: nextQueue, queueKeys: nextKeys });
        void get().playIndex(nextIdx, state.isPlaying, 0);
      } else {
        const adjusted =
          index < state.currentIndex ? state.currentIndex - 1 : state.currentIndex;
        set({ queue: nextQueue, queueKeys: nextKeys, currentIndex: adjusted });
      }
      scheduleSessionPersist(get());
    },

    clearQueue: () => {
      requestNonce += 1;
      preloadedTrackId = null;
      consecutiveErrorCount = 0;
      audioEngine.pause();
      set({
        queue: [],
        queueKeys: [],
        currentIndex: -1,
        currentTrack: null,
        resolvedAudio: null,
        isPlaying: false,
        isLoadingTrack: false,
        currentTimeSec: 0,
        durationSec: 0,
        lyrics: [],
        activeLyricIndex: -1,
        heroOpen: false,
        queueOpen: false,
      });
      scheduleSessionPersist(get());
    },
  };
});
