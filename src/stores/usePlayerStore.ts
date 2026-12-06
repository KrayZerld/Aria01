import { create } from "zustand";
import { listen } from "@tauri-apps/api/event";
import { audioEngine } from "@/services/audioEngine";
import {
  getAudioProxyUrl,
  getErrorMessage,
  tauriApi,
} from "@/services/tauriApi";
import { useSettingsStore } from "@/stores/useSettingsStore";
import {
  resetToastTimerForTest,
  useToastStore,
} from "@/stores/useToastStore";
import type {
  LyricLine,
  PlayMode,
  PlaybackSnapshot,
  ResolvedAudio,
  Track,
} from "@/types/music";
import { findActiveLyricIndex } from "@/utils/format";
import { computeNextQueueIndex, nextPlayMode } from "@/utils/queueLogic";

const MAX_CONSECUTIVE_PLAYBACK_ERRORS = 3;
const STREAM_STALE_THRESHOLD_MS = 12 * 60 * 1000;
const SCROBBLE_MIN_SECONDS = 30;
const FM_MIN_UPCOMING_COUNT = 4;
const FM_MAX_QUEUE_LENGTH = 100;
const FM_TRIM_TRIGGER_INDEX = 50;
const FM_KEEP_HISTORY_BEHIND = 20;

interface PlayerState {
  queue: Track[];
  queueKeys: string[];
  currentIndex: number;
  currentTrack: Track | null;
  resolvedAudio: ResolvedAudio | null;
  isFmMode: boolean;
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

  initPlayer: () => Promise<void>;
  bindMediaControlListener: () => () => void;
  showToast: (msg: string) => void;
  playTrackFromList: (tracks: Track[], index: number) => Promise<void>;
  startFmPlayback: (tracks: Track[], index?: number) => Promise<void>;
  trashCurrentFmTrack: () => Promise<void>;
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
  insertNextInQueue: (track: Track) => void;
  appendToQueue: (track: Track) => void;
  reorderQueue: (fromIndex: number, toIndex: number) => void;
  removeFromQueue: (index: number) => void;
  clearQueue: () => void;
  dismissToast: () => void;
}

let sessionSaveTimer: ReturnType<typeof setTimeout> | null = null;
let pendingSessionSnapshot: PlaybackSnapshot | null = null;
let preloadedTrackId: number | null = null;
let smtcLastSyncMs = 0;
let requestNonce = 0;
let consecutiveErrorCount = 0;
let playerBootstrapped = false;
let queueKeyCounter = 1;
let fmRefillPromise: Promise<boolean> | null = null;
let resolvedAtMs = 0;
let recoveredNonce = -1;
let activeTrackListenedSec = 0;
let lastTimeUpdateSec = 0;
let scrobbledNonce = -1;

function createQueueKeys(tracks: Track[]): string[] {
  return tracks.map((t) => `q-${queueKeyCounter++}-${t.id}`);
}

function createSingleQueueKey(track: Track): string {
  return `q-${queueKeyCounter++}-${track.id}`;
}

export function resetPlayerInternalsForTest(): void {
  if (sessionSaveTimer !== null) {
    globalThis.clearTimeout(sessionSaveTimer);
    sessionSaveTimer = null;
  }
  pendingSessionSnapshot = null;
  resetToastTimerForTest();
  preloadedTrackId = null;
  smtcLastSyncMs = 0;
  requestNonce = 0;
  consecutiveErrorCount = 0;
  playerBootstrapped = false;
  fmRefillPromise = null;
  resolvedAtMs = 0;
  recoveredNonce = -1;
  activeTrackListenedSec = 0;
  lastTimeUpdateSec = 0;
  scrobbledNonce = -1;
}

export function flushSessionPersist(): void {
  if (sessionSaveTimer !== null) {
    globalThis.clearTimeout(sessionSaveTimer);
    sessionSaveTimer = null;
  }
  if (!pendingSessionSnapshot) return;
  const snap = pendingSessionSnapshot;
  pendingSessionSnapshot = null;
  void tauriApi.sessionSave(snap).catch((err) => {
    console.warn("Failed saving playback session:", err);
  });
}

function scheduleSessionPersist(state: PlayerState, immediate = false) {
  pendingSessionSnapshot = {
    queue: state.queue,
    currentIndex: state.currentIndex,
    volume: state.volume,
    muted: state.muted,
    playMode: state.playMode,
    showLyrics: state.showLyrics,
  };
  if (immediate) {
    flushSessionPersist();
    return;
  }
  if (sessionSaveTimer !== null) {
    globalThis.clearTimeout(sessionSaveTimer);
  }
  sessionSaveTimer = globalThis.setTimeout(() => {
    flushSessionPersist();
  }, 450);
}

export const usePlayerStore = create<PlayerState>((set, get) => {
  const showToast = (msg: string) => {
    useToastStore.getState().showToast(msg);
  };

  const reportScrobbleIfEligible = (forceComplete = false) => {
    const state = get();
    const track = state.currentTrack;
    if (!track || scrobbledNonce === requestNonce) return;

    const durSec =
      state.durationSec > 0 ? state.durationSec : track.durationMs / 1000;
    const shortTrackEligible =
      durSec > 0 &&
      durSec < SCROBBLE_MIN_SECONDS + 10 &&
      activeTrackListenedSec >= Math.max(5, durSec * 0.8);
    const qualified =
      activeTrackListenedSec >= SCROBBLE_MIN_SECONDS ||
      shortTrackEligible ||
      (forceComplete && activeTrackListenedSec >= 5);

    if (!qualified) return;

    scrobbledNonce = requestNonce;
    const playedSecs = Math.max(1, Math.floor(activeTrackListenedSec));
    const sourceId = track.album.id || 0;
    void tauriApi.neteaseScrobble(track.id, sourceId, playedSecs).catch(() => {
      // Unauthenticated or transient network failure; never interrupt playback
    });
  };

  const refillFmQueueIfNeeded = (): Promise<boolean> => {
    const state = get();
    if (!state.isFmMode) return Promise.resolve(false);
    if (fmRefillPromise) return fmRefillPromise;

    let currentPromise: Promise<boolean> | null = null;
    currentPromise = (async () => {
      try {
        const batch = await tauriApi.neteasePersonalFm();
        const latest = get();
        if (!latest.isFmMode) return false;

        const existingIds = new Set(latest.queue.map((t) => t.id));
        const fresh = batch.filter((t) => t.playable && !existingIds.has(t.id));
        const additions =
          fresh.length > 0 ? fresh : batch.filter((t) => t.playable);
        if (additions.length === 0) return false;

        let mergedQueue = [...latest.queue, ...additions];
        let mergedKeys = [...latest.queueKeys, ...createQueueKeys(additions)];
        let nextCurrentIndex = latest.currentIndex;

        // Bound long-running FM queue growth by trimming played history behind the cursor
        if (
          mergedQueue.length > FM_MAX_QUEUE_LENGTH &&
          nextCurrentIndex > FM_TRIM_TRIGGER_INDEX
        ) {
          const dropCount = nextCurrentIndex - FM_KEEP_HISTORY_BEHIND;
          mergedQueue = mergedQueue.slice(dropCount);
          mergedKeys = mergedKeys.slice(dropCount);
          nextCurrentIndex -= dropCount;
        }

        set({
          queue: mergedQueue,
          queueKeys: mergedKeys,
          currentIndex: nextCurrentIndex,
        });
        scheduleSessionPersist(get(), true);
        return true;
      } catch (err) {
        console.warn("Personal FM auto-refill failed:", err);
        return false;
      } finally {
        if (fmRefillPromise === currentPromise) {
          fmRefillPromise = null;
        }
      }
    })();

    fmRefillPromise = currentPromise;
    return currentPromise;
  };

  const preloadNextTrackIfNeeded = () => {
    const state = get();
    if (
      state.isFmMode &&
      state.currentIndex >= 0 &&
      state.queue.length - 1 - state.currentIndex < FM_MIN_UPCOMING_COUNT
    ) {
      void refillFmQueueIfNeeded();
    }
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

  const handlePlaybackErrorFallback = (message: string) => {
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
  };

  const attemptSeamlessStreamRecovery = async (
    track: Track,
    resumeSec: number,
    expectedNonce: number
  ): Promise<boolean> => {
    try {
      const preferred = useSettingsStore.getState().settings.preferredQuality;
      const resolved = await tauriApi.audioResolve(track, preferred);
      if (requestNonce !== expectedNonce) return true;

      resolvedAtMs = Date.now();
      const refreshedUrl = getAudioProxyUrl(
        resolved.trackId,
        resolved.qualityKey,
        resolvedAtMs
      );
      set({ resolvedAudio: resolved, isLoadingTrack: false });
      await audioEngine.load(refreshedUrl, true, resumeSec);
      return true;
    } catch (err) {
      console.warn("Seamless stream URL recovery failed:", err);
      return false;
    }
  };

  return {
    queue: [],
    queueKeys: [],
    currentIndex: -1,
    currentTrack: null,
    resolvedAudio: null,
    isFmMode: false,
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

    showToast,
    dismissToast: () => useToastStore.getState().dismissToast(),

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
          if (state.isPlaying) {
            const delta = currentSec - lastTimeUpdateSec;
            if (delta > 0 && delta <= 2.5) {
              activeTrackListenedSec += delta;
            }
          }
          lastTimeUpdateSec = currentSec;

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
          reportScrobbleIfEligible(true);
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
          const curNonce = requestNonce;
          const isStaleLink =
            resolvedAtMs > 0 && Date.now() - resolvedAtMs > STREAM_STALE_THRESHOLD_MS;

          // Seamless URL renewal if paused for a long time or stream expired mid-track
          if (
            st.currentTrack &&
            st.resolvedAudio &&
            recoveredNonce !== curNonce &&
            (st.currentTimeSec > 1 || isStaleLink)
          ) {
            recoveredNonce = curNonce;
            const trackToRecover = st.currentTrack;
            const resumeSec = st.currentTimeSec;
            void attemptSeamlessStreamRecovery(
              trackToRecover,
              resumeSec,
              curNonce
            ).then((ok) => {
              if (!ok && requestNonce === curNonce) {
                handlePlaybackErrorFallback(message);
              }
            });
            return;
          }

          handlePlaybackErrorFallback(message);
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
      set({
        queue: tracks,
        queueKeys: createQueueKeys(tracks),
        isFmMode: false,
      });
      await get().playIndex(index, true, 0);
    },

    startFmPlayback: async (tracks, index = 0) => {
      if (tracks.length === 0) return;
      const targetIdx =
        index >= 0 && index < tracks.length && tracks[index].playable
          ? index
          : tracks.findIndex((t) => t.playable);
      if (targetIdx < 0) {
        showToast("当前 FM 批次暂无可播放曲目");
        return;
      }
      consecutiveErrorCount = 0;
      preloadedTrackId = null;
      set({
        queue: tracks,
        queueKeys: createQueueKeys(tracks),
        isFmMode: true,
        playMode: "sequence",
      });
      await get().playIndex(targetIdx, true, 0);
    },

    trashCurrentFmTrack: async () => {
      const state = get();
      const track = state.currentTrack;
      if (!track) return;

      void tauriApi.neteaseFmTrash(track.id).catch((err) => {
        showToast(`FM 移出反馈失败：${getErrorMessage(err)}`);
      });
      showToast(`已移出不喜欢：${track.name}`);

      if (state.isFmMode && state.currentIndex >= state.queue.length - 1) {
        await refillFmQueueIfNeeded();
      }
      await get().playNext(false);
    },

    playIndex: async (index, autoPlay = true, skipGuard = 0) => {
      const state = get();
      if (index < 0 || index >= state.queue.length) return;
      const track = state.queue[index];

      reportScrobbleIfEligible(false);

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
      activeTrackListenedSec = 0;
      lastTimeUpdateSec = 0;
      resolvedAtMs = 0;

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
      scheduleSessionPersist(get(), true);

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

        // Respect "auto-skip trial tracks" setting (re-read live queue after await)
        if (resolved.isTrial && settings.skipTrialTracks) {
          showToast(`已跳过 VIP 试听片段：${track.name}`);
          const latest = get();
          if (skipGuard < Math.min(latest.queue.length, 6)) {
            const next = computeNextQueueIndex(
              latest.queue,
              latest.currentIndex,
              latest.playMode,
              1,
              false
            );
            if (next >= 0 && next !== latest.currentIndex) {
              await get().playIndex(next, autoPlay, skipGuard + 1);
              return;
            }
          }
          set({ isLoadingTrack: false });
          return;
        }

        resolvedAtMs = Date.now();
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

        const post = get();
        if (
          post.isFmMode &&
          post.currentIndex >= 0 &&
          post.queue.length - 1 - post.currentIndex < FM_MIN_UPCOMING_COUNT
        ) {
          void refillFmQueueIfNeeded();
        }
      } catch (err) {
        if (requestNonce !== myNonce) return;
        set({ isLoadingTrack: false, isPlaying: false });
        const msg = getErrorMessage(err);
        showToast(`无法播放「${track.name}」: ${msg}`);

        consecutiveErrorCount += 1;
        const latest = get();
        if (
          skipGuard <
            Math.min(latest.queue.length, MAX_CONSECUTIVE_PLAYBACK_ERRORS - 1) &&
          consecutiveErrorCount < MAX_CONSECUTIVE_PLAYBACK_ERRORS
        ) {
          const next = computeNextQueueIndex(
            latest.queue,
            latest.currentIndex,
            latest.playMode,
            1,
            false
          );
          if (next >= 0 && next !== latest.currentIndex) {
            await get().playIndex(next, autoPlay, skipGuard + 1);
          }
        }
      }
    },

    togglePlay: async () => {
      const state = get();
      if (!state.currentTrack || state.isLoadingTrack) return;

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

      const myNonce = requestNonce;
      try {
        await audioEngine.play();
      } catch {
        // Ignore stale failure if user already switched tracks or cleared queue while play() was pending
        if (requestNonce !== myNonce) return;
        // Retry seamlessly preserving current position in case direct URL expired while paused
        if (state.currentTimeSec > 1 && recoveredNonce !== myNonce) {
          recoveredNonce = myNonce;
          const ok = await attemptSeamlessStreamRecovery(
            state.currentTrack,
            state.currentTimeSec,
            myNonce
          );
          if (ok || requestNonce !== myNonce) return;
        }
        if (requestNonce !== myNonce) return;
        await get().playIndex(state.currentIndex, true, 0);
      }
    },

    playNext: async (fromAutoEnd = false) => {
      const state = get();
      if (!fromAutoEnd) {
        consecutiveErrorCount = 0;
      }

      // In Personal FM mode, seamlessly fetch the next batch before wrapping around
      if (state.isFmMode && state.currentIndex >= state.queue.length - 1) {
        const myNonce = requestNonce;
        const refilled = await refillFmQueueIfNeeded();
        if (requestNonce !== myNonce) return;
        if (refilled) {
          const updated = get();
          const nextFmIdx = updated.currentIndex + 1;
          if (nextFmIdx < updated.queue.length) {
            await get().playIndex(nextFmIdx, true, 0);
            return;
          }
        }
      }

      const latest = get();
      const nextIdx = computeNextQueueIndex(
        latest.queue,
        latest.currentIndex,
        latest.playMode,
        1,
        fromAutoEnd
      );
      if (nextIdx < 0) return;

      if (nextIdx === latest.currentIndex && fromAutoEnd && latest.resolvedAudio) {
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
      const st = get();
      const maxSec = st.durationSec > 0 ? st.durationSec : Number.POSITIVE_INFINITY;
      const clamped = Number.isFinite(seconds)
        ? Math.max(0, Math.min(seconds, maxSec))
        : 0;
      lastTimeUpdateSec = clamped;
      audioEngine.seek(clamped);
      const activeLyricIndex = findActiveLyricIndex(st.lyrics, clamped * 1000);
      set({ currentTimeSec: clamped, activeLyricIndex });
      void tauriApi
        .mediaSyncPlayback({
          playing: st.isPlaying,
          positionMs: Math.floor(clamped * 1000),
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
      scheduleSessionPersist(get(), true);
    },

    cyclePlayMode: () => {
      const next = nextPlayMode(get().playMode);
      set({ playMode: next });
      scheduleSessionPersist(get(), true);
    },

    toggleShowLyrics: () => {
      set((s) => ({ showLyrics: !s.showLyrics }));
      scheduleSessionPersist(get(), true);
    },

    toggleHeroOpen: () => {
      if (!get().currentTrack) return;
      set((s) => ({ heroOpen: !s.heroOpen, queueOpen: false }));
    },

    closeHero: () => set({ heroOpen: false }),
    toggleQueueOpen: () => set((s) => ({ queueOpen: !s.queueOpen })),
    closeQueue: () => set({ queueOpen: false }),

    insertNextInQueue: (track) => {
      if (!track.playable) {
        showToast("该曲目因版权限制暂不可播放");
        return;
      }
      const state = get();
      if (state.queue.length === 0 || state.currentIndex < 0) {
        void get().playTrackFromList([track], 0);
        return;
      }
      const insertAt = Math.min(state.currentIndex + 1, state.queue.length);
      const nextQueue = [...state.queue];
      const nextKeys = [...state.queueKeys];
      nextQueue.splice(insertAt, 0, track);
      nextKeys.splice(insertAt, 0, createSingleQueueKey(track));
      set({ queue: nextQueue, queueKeys: nextKeys });
      showToast(`已设为下一首播放：${track.name}`);
      scheduleSessionPersist(get(), true);
    },

    appendToQueue: (track) => {
      if (!track.playable) {
        showToast("该曲目因版权限制暂不可播放");
        return;
      }
      const state = get();
      if (state.queue.length === 0 || state.currentIndex < 0) {
        void get().playTrackFromList([track], 0);
        return;
      }
      set({
        queue: [...state.queue, track],
        queueKeys: [...state.queueKeys, createSingleQueueKey(track)],
      });
      showToast(`已加入播放队列：${track.name}`);
      scheduleSessionPersist(get(), true);
    },

    reorderQueue: (fromIndex, toIndex) => {
      const state = get();
      const len = state.queue.length;
      if (
        fromIndex === toIndex ||
        fromIndex < 0 ||
        toIndex < 0 ||
        fromIndex >= len ||
        toIndex >= len
      ) {
        return;
      }

      const nextQueue = [...state.queue];
      const nextKeys = [...state.queueKeys];
      const [movedTrack] = nextQueue.splice(fromIndex, 1);
      const [movedKey] = nextKeys.splice(fromIndex, 1);
      nextQueue.splice(toIndex, 0, movedTrack);
      nextKeys.splice(toIndex, 0, movedKey);

      let nextCurrentIndex = state.currentIndex;
      if (state.currentIndex === fromIndex) {
        nextCurrentIndex = toIndex;
      } else if (fromIndex < state.currentIndex && toIndex >= state.currentIndex) {
        nextCurrentIndex = state.currentIndex - 1;
      } else if (fromIndex > state.currentIndex && toIndex <= state.currentIndex) {
        nextCurrentIndex = state.currentIndex + 1;
      }

      set({
        queue: nextQueue,
        queueKeys: nextKeys,
        currentIndex: nextCurrentIndex,
      });
      scheduleSessionPersist(get(), true);
    },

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
          isFmMode: false,
          isPlaying: false,
          isLoadingTrack: false,
          currentTimeSec: 0,
          durationSec: 0,
          lyrics: [],
          activeLyricIndex: -1,
          heroOpen: false,
        });
      } else if (index === state.currentIndex) {
        const hasPlayableRemaining = nextQueue.some((t) => t.playable);
        if (!hasPlayableRemaining) {
          requestNonce += 1;
          preloadedTrackId = null;
          audioEngine.pause();
          set({
            queue: nextQueue,
            queueKeys: nextKeys,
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
        } else {
          const nextIdx = Math.min(index, nextQueue.length - 1);
          set({ queue: nextQueue, queueKeys: nextKeys });
          void get().playIndex(nextIdx, state.isPlaying, 0);
        }
      } else {
        const adjusted =
          index < state.currentIndex ? state.currentIndex - 1 : state.currentIndex;
        set({ queue: nextQueue, queueKeys: nextKeys, currentIndex: adjusted });
      }
      scheduleSessionPersist(get(), true);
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
        isFmMode: false,
        isPlaying: false,
        isLoadingTrack: false,
        currentTimeSec: 0,
        durationSec: 0,
        lyrics: [],
        activeLyricIndex: -1,
        heroOpen: false,
        queueOpen: false,
      });
      scheduleSessionPersist(get(), true);
    },
  };
});
