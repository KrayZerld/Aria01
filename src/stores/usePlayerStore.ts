import { create } from "zustand";
import { audioEngine } from "@/services/audioEngine";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";
import { useLocalHistoryStore } from "@/stores/useLocalHistoryStore";
import { useNavStore } from "@/stores/useNavStore";
import { useOverlayStore } from "@/stores/useOverlayStore";
import { usePlaybackProgressStore } from "@/stores/usePlaybackProgressStore";
import { useSettingsStore } from "@/stores/useSettingsStore";
import {
  resetToastTimerForTest,
  useToastStore,
} from "@/stores/useToastStore";
import {
  bindTauriMediaControlListener,
  type MediaControlBinding,
} from "@/stores/player/mediaControl";
import {
  flushSessionPersist,
  resetPersistenceForTest,
  saveHibernateSnapshotToBackend,
  scheduleSessionPersist,
} from "@/stores/player/persistence";
import { PreloadController } from "@/stores/player/preload";
import {
  FM_MIN_UPCOMING_COUNT,
  createQueueKeys,
  mergeAndTrimFmQueue,
  resetQueueKeyCounterForTest,
  restoreQueueKeys,
  uniqueFmTracks,
} from "@/stores/player/queueActions";
import { createQueueMutators } from "@/stores/player/queueMutations";
import { ListeningHistoryTracker } from "@/stores/player/history";
import { restorePlayerSession } from "@/stores/player/sessionBootstrap";
import { ShuffleDeck } from "@/stores/player/shuffle";
import type {
  AudioErrorCode,
  AudioSourceRef,
  LyricLine,
  PlayMode,
  PlaybackSnapshot,
  ResolvedAudio,
  Track,
  TrackMediaMeta,
} from "@/types/music";
import { findActiveLyricIndex } from "@/utils/format";
import { computeNextQueueIndex, nextPlayMode } from "@/utils/queueLogic";

export { flushSessionPersist };

const MAX_CONSECUTIVE_PLAYBACK_ERRORS = 3;
const STREAM_STALE_THRESHOLD_MS = 12 * 60 * 1000;

interface PlayerState {
  queue: Track[];
  queueKeys: string[];
  currentIndex: number;
  currentTrack: Track | null;
  resolvedAudio: ResolvedAudio | null;
  isFmMode: boolean;
  isPlaying: boolean;
  isLoadingTrack: boolean;
  volume: number;
  muted: boolean;
  playMode: PlayMode;
  showLyrics: boolean;
  lyrics: LyricLine[];

  initPlayer: () => Promise<void>;
  bindMediaControlListener: () => MediaControlBinding;
  showToast: (msg: string) => void;
  playTrackFromList: (tracks: Track[], index: number) => Promise<void>;
  startFmPlayback: (tracks: Track[], index?: number) => Promise<void>;
  trashCurrentFmTrack: () => Promise<void>;
  playIndex: (
    index: number,
    autoPlay?: boolean,
    skipGuard?: number,
    startAtSec?: number
  ) => Promise<void>;
  togglePlay: () => Promise<void>;
  playNext: (fromAutoEnd?: boolean) => Promise<void>;
  playPrev: () => Promise<void>;
  seek: (seconds: number) => void;
  setVolume: (vol: number) => void;
  toggleMute: () => void;
  cyclePlayMode: () => void;
  setPlayMode: (mode: PlayMode) => void;
  toggleShowLyrics: () => void;
  insertNextInQueue: (track: Track) => void;
  appendToQueue: (track: Track) => void;
  reorderQueue: (fromIndex: number, toIndex: number) => void;
  removeFromQueue: (index: number) => void;
  clearQueue: () => void;
  dismissToast: () => void;
}

const historyTracker = new ListeningHistoryTracker();
const shuffleDeck = new ShuffleDeck();
const preloader = new PreloadController();

export function invalidatePlayerPreload(): void {
  preloader.clear();
}

let requestNonce = 0;
let manualLoadNonce: number | null = null;
let pendingAutoPlay = false;
let pendingPlayIntent: boolean | null = null;
let playIntentSeq = 0;
let consecutiveErrorCount = 0;
let initPlayerPromise: Promise<void> | null = null;
const FM_RETRY_DELAY_MS = 10_000;
function createFmSession(dismissed = new Set<number>()) {
  return {
    pending: null as Promise<boolean> | null,
    retryAt: 0,
    dismissed,
  };
}
let fmSession = createFmSession();
// A new queue gets its own requests, but previews and playback share account-local exclusions.
const unsubscribeFmAccount = useAuthStore.subscribe((state, previous) => {
  if (state.profile?.userId !== previous.profile?.userId) {
    fmSession = createFmSession();
  }
});
import.meta.hot?.dispose(unsubscribeFmAccount);

export function filterFmRecommendations(tracks: Track[]): Track[] {
  return uniqueFmTracks(tracks, fmSession.dismissed);
}

export function dismissFmTrack(track: Track): void {
  fmSession.dismissed.add(track.id);
  const showToast = useToastStore.getState().showToast;
  void tauriApi.neteaseFmTrash(track.id).catch((err) => {
    showToast(`FM 移出反馈失败：${getErrorMessage(err)}`);
  });
  showToast(`已移出不喜欢：${track.name}`);
}

let resolvedAtMs = 0;
let recoveredNonce = -1;

export function setShuffleRngForTest(rng: () => number): void {
  shuffleDeck.setRngForTest(rng);
}

export function resetPlayerInternalsForTest(): void {
  resetPersistenceForTest();
  resetToastTimerForTest();
  resetQueueKeyCounterForTest();
  historyTracker.resetAll();
  shuffleDeck.reset();
  shuffleDeck.setRngForTest(Math.random);
  preloader.resetForTest();
  usePlaybackProgressStore.getState().resetProgress(0, 0);
  useOverlayStore.getState().resetOverlays();
  requestNonce = 0;
  pendingAutoPlay = false;
  pendingPlayIntent = null;
  playIntentSeq = 0;
  consecutiveErrorCount = 0;
  initPlayerPromise = null;
  fmSession = createFmSession();
  resolvedAtMs = 0;
  recoveredNonce = -1;
}

export function persistHibernateSnapshot(): void {
  const player = usePlayerStore.getState();
  const progress = usePlaybackProgressStore.getState();
  const overlay = useOverlayStore.getState();
  const nav = useNavStore.getState();
  saveHibernateSnapshotToBackend({
    currentTimeSec: progress.currentTimeSec,
    isFmMode: player.isFmMode,
    heroOpen: overlay.heroOpen,
    queueOpen: overlay.queueOpen,
    navHistory: nav.history,
    navIndex: nav.index,
  });
}

function toAudioSourceRef(resolved: ResolvedAudio): AudioSourceRef {
  return {
    trackId: resolved.trackId,
    qualityKey: resolved.qualityKey,
    isTrial: resolved.isTrial,
    trialStartMs: resolved.trialStartMs,
    trialEndMs: resolved.trialEndMs,
  };
}

function buildTrackMediaMeta(track: Track): TrackMediaMeta {
  const artist = track.artists
    .map((a) => a.name.trim())
    .filter(Boolean)
    .join(" / ");
  const coverUrl = (track.coverUrl || track.album.coverUrl || "").trim();
  return {
    title: track.name,
    artist: artist || null,
    album: track.album.name.trim() || null,
    coverUrl: coverUrl || null,
    durationMs:
      Number.isFinite(track.durationMs) && track.durationMs > 0
        ? track.durationMs
        : null,
  };
}

function snapshotFromState(state: PlayerState): PlaybackSnapshot {
  return {
    queue: state.queue,
    queueKeys: state.queueKeys,
    shuffleState:
      state.playMode === "shuffle"
        ? shuffleDeck.exportSnapshot(state.queueKeys, state.currentIndex)
        : null,
    currentIndex: state.currentIndex,
    volume: state.volume,
    muted: state.muted,
    playMode: state.playMode,
    showLyrics: state.showLyrics,
  };
}

function resolveTargetIndex(
  state: Pick<PlayerState, "queue" | "queueKeys" | "currentIndex" | "playMode">,
  direction: 1 | -1,
  fromAutoEnd: boolean,
  peekOnly: boolean
): number {
  if (state.playMode === "shuffle") {
    return peekOnly
      ? shuffleDeck.peek(state.queue, state.queueKeys, state.currentIndex, direction)
      : shuffleDeck.step(state.queue, state.queueKeys, state.currentIndex, direction);
  }
  return computeNextQueueIndex(
    state.queue,
    state.currentIndex,
    state.playMode,
    direction,
    fromAutoEnd
  );
}

export const usePlayerStore = create<PlayerState>((set, get) => {
  const showToast = (msg: string) => {
    useToastStore.getState().showToast(msg);
  };

  const persistSession = (immediate = false) => {
    scheduleSessionPersist(snapshotFromState(get()), immediate);
  };

  const stopAndClearActiveTrack = (
    nextQueue: Track[],
    nextKeys: string[],
    resetFm: boolean
  ) => {
    const prev = get();
    const { durationSec } = usePlaybackProgressStore.getState();
    historyTracker.recordIfEligible(prev.currentTrack, durationSec, requestNonce, false);
    historyTracker.resetForTrack(0);
    requestNonce += 1;
    pendingPlayIntent = null;
    preloader.clear();
    shuffleDeck.reset();
    audioEngine.stop();
    usePlaybackProgressStore.getState().resetProgress(0, 0);
    useOverlayStore.getState().closeHero();
    set({
      queue: nextQueue,
      queueKeys: nextKeys,
      currentIndex: -1,
      currentTrack: null,
      resolvedAudio: null,
      ...(resetFm ? { isFmMode: false } : {}),
      isPlaying: false,
      isLoadingTrack: false,
      lyrics: [],
    });
  };

  const refillFmQueueIfNeeded = (manual = false): Promise<boolean> => {
    const state = get();
    if (!state.isFmMode) return Promise.resolve(false);
    const session = fmSession;
    if (session.pending) return session.pending;
    if (!manual && Date.now() < session.retryAt) return Promise.resolve(false);

    session.pending = (async () => {
      try {
        const batch = await tauriApi.neteasePersonalFm();
        const latest = get();
        if (session !== fmSession || !latest.isFmMode) return false;

        const merged = mergeAndTrimFmQueue(
          latest.queue,
          latest.queueKeys,
          latest.currentIndex,
          batch,
          session.dismissed
        );
        if (!merged) {
          session.retryAt = Date.now() + FM_RETRY_DELAY_MS;
          return false;
        }

        session.retryAt = 0;
        preloader.clear();
        set(merged);
        persistSession(true);
        return true;
      } catch (err) {
        if (session !== fmSession || !get().isFmMode) return false;
        session.retryAt = Date.now() + FM_RETRY_DELAY_MS;
        console.warn("Personal FM auto-refill failed:", err);
        return false;
      }
    })().finally(() => {
      session.pending = null;
    });
    return session.pending;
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
    if (state.queue.length === 0 || state.currentIndex < 0) return;

    if (state.playMode === "shuffle") {
      const snap = shuffleDeck.exportSnapshot(
        state.queueKeys,
        state.currentIndex
      );
      // At the end of a shuffle round, let normal step() reshuffle instead of repeating the old deck
      if (snap && snap.cursor >= snap.orderKeys.length - 1) {
        return;
      }
    }

    const nextIdx =
      state.playMode === "loopOne"
        ? state.currentIndex
        : resolveTargetIndex(state, 1, true, true);
    if (nextIdx < 0) return;
    if (state.playMode !== "loopOne" && nextIdx === state.currentIndex) return;

    const settings = useSettingsStore.getState().settings;
    preloader.schedule(state.queue[nextIdx], settings.preferredQuality, {
      targetIndex: nextIdx,
      targetKey: state.queueKeys[nextIdx] ?? null,
      gaplessEnabled: settings.gaplessEnabled,
      skipTrialTracks: settings.skipTrialTracks,
    });
  };

  const handlePlaybackErrorFallback = (message: string) => {
    const st = get();
    consecutiveErrorCount += 1;

    if (
      st.playMode === "loopOne" ||
      consecutiveErrorCount >= MAX_CONSECUTIVE_PLAYBACK_ERRORS
    ) {
      set({ isPlaying: false, isLoadingTrack: false, resolvedAudio: null });
      showToast(
        consecutiveErrorCount >= MAX_CONSECUTIVE_PLAYBACK_ERRORS
          ? `${message}（连续失败已暂停自动切歌）`
          : message
      );
      return;
    }

    showToast(message);
    const nextIdx = resolveTargetIndex(st, 1, false, false);
    if (nextIdx >= 0 && nextIdx !== st.currentIndex) {
      void get().playIndex(nextIdx, true, consecutiveErrorCount);
    } else {
      set({ isPlaying: false, isLoadingTrack: false, resolvedAudio: null });
    }
  };

  const attemptSeamlessStreamRecovery = async (
    track: Track,
    resumeSec: number,
    expectedNonce: number,
    shouldAutoPlay: boolean
  ): Promise<boolean> => {
    try {
      const settings = useSettingsStore.getState().settings;
      const resolved = await tauriApi.audioResolve(
        track,
        settings.preferredQuality
      );
      if (requestNonce !== expectedNonce) return true;

      if (resolved.isTrial && settings.skipTrialTracks) {
        showToast(`已跳过 VIP 试听片段：${track.name}`);
        const latest = get();
        const next = resolveTargetIndex(latest, 1, false, false);
        if (next >= 0 && next !== latest.currentIndex) {
          void get().playIndex(next, shouldAutoPlay, 1);
        } else {
          set({ isLoadingTrack: false, isPlaying: false });
        }
        return true;
      }

      resolvedAtMs = Date.now();
      set({ resolvedAudio: resolved, isLoadingTrack: false });
      await audioEngine.load(
        toAudioSourceRef(resolved),
        shouldAutoPlay,
        resumeSec,
        buildTrackMediaMeta(track)
      );
      return true;
    } catch (err) {
      console.warn("Seamless stream URL recovery failed:", err);
      return false;
    }
  };

  const registerAudioCallbacks = () => {
    audioEngine.setCallbacks({
      onTimeUpdate: (currentSec, durSec) => {
        if (currentSec > 1) {
          consecutiveErrorCount = 0;
        }
        const state = get();
        historyTracker.recordTick(currentSec, state.isPlaying);

        const effectiveDur =
          durSec > 0
            ? durSec
            : (state.currentTrack?.durationMs ?? 0) / 1000;
        historyTracker.recordIfEligible(state.currentTrack, effectiveDur, requestNonce);
        const activeLyricIndex = findActiveLyricIndex(
          state.lyrics,
          currentSec * 1000
        );

        usePlaybackProgressStore.getState().setProgress({
          currentTimeSec: currentSec,
          durationSec: effectiveDur,
          activeLyricIndex,
        });

        if (effectiveDur <= 18 || effectiveDur - currentSec < 15) {
          preloadNextTrackIfNeeded();
        }
      },
      onTransitioned: (event) => {
        // Never allow an in-flight Gapless transition to overwrite a newer manual playIndex()
        if (manualLoadNonce !== null) {
          return;
        }
        consecutiveErrorCount = 0;
        pendingPlayIntent = null;
        preloader.invalidate();

        const st = get();
        let nextQueue = st.queue;
        let nextQueueKeys = st.queueKeys;
        let nextIndex =
          event.targetIndex !== null &&
          event.targetIndex >= 0 &&
          event.targetIndex < st.queue.length &&
          st.queue[event.targetIndex]?.id === event.trackId
            ? event.targetIndex
            : st.queue.findIndex((t) => t.id === event.trackId);

        if (event.playbackSnapshot) {
          const ps = event.playbackSnapshot;
          // Only adopt backend queue wholesale when local queue identity has not diverged
          // (protects newly appended, reordered, or FM-refilled tracks from late events).
          if (
            ps.queue.length === st.queue.length &&
            ps.queueKeys?.length === st.queueKeys.length &&
            ps.queueKeys.every((key, i) => key === st.queueKeys[i]) &&
            ps.queue.length > 0 &&
            ps.currentIndex >= 0 &&
            ps.currentIndex < ps.queue.length &&
            ps.queue[ps.currentIndex]?.id === event.trackId
          ) {
            nextQueue = ps.queue;
            nextQueueKeys = restoreQueueKeys(ps.queue, ps.queueKeys);
            nextIndex = ps.currentIndex;
            shuffleDeck.restoreSnapshot(
              ps.shuffleState,
              nextQueue,
              nextQueueKeys,
              nextIndex
            );
          }
        }

        const nextTrack = nextIndex >= 0 ? nextQueue[nextIndex] : null;
        if (!nextTrack) return;

        const myNonce = ++requestNonce;
        resolvedAtMs = Date.now();
        const startSec =
          Number.isFinite(event.snapshot.currentSec) && event.snapshot.currentSec >= 0
            ? event.snapshot.currentSec
            : 0;
        historyTracker.resetForTrack(startSec);

        const nextDurationSec =
          event.snapshot.durationSec !== null &&
          Number.isFinite(event.snapshot.durationSec) &&
          event.snapshot.durationSec > 0
            ? event.snapshot.durationSec
            : nextTrack.durationMs / 1000;

        set({
          queue: nextQueue,
          queueKeys: nextQueueKeys,
          currentIndex: nextIndex,
          currentTrack: nextTrack,
          resolvedAudio: event.resolvedAudio ?? null,
          isPlaying:
            event.snapshot.state === "Playing" ||
            event.snapshot.state === "Draining",
          isLoadingTrack: false,
          lyrics: [],
        });

        // Flush immediately so any pending debounced pre-transition snapshot cannot overwrite B
        persistSession(true);

        usePlaybackProgressStore.getState().setProgress({
          currentTimeSec: startSec,
          durationSec: nextDurationSec,
          activeLyricIndex: -1,
        });

        window.setTimeout(() => {
          void useLocalHistoryStore.getState().loadHistory();
        }, 150);

        void tauriApi
          .neteaseLyric(nextTrack.id)
          .then((lyrics) => {
            if (requestNonce === myNonce) {
              const curSec = usePlaybackProgressStore.getState().currentTimeSec;
              const activeLyricIndex = findActiveLyricIndex(lyrics, curSec * 1000);
              set({ lyrics });
              usePlaybackProgressStore.getState().setProgress({ activeLyricIndex });
            }
          })
          .catch(() => {});

        if (
          st.isFmMode &&
          nextIndex >= 0 &&
          nextQueue.length - 1 - nextIndex < FM_MIN_UPCOMING_COUNT
        ) {
          void refillFmQueueIfNeeded();
        }
      },
      onEnded: () => {
        consecutiveErrorCount = 0;
        const st = get();
        const { durationSec } = usePlaybackProgressStore.getState();
        historyTracker.recordIfEligible(
          st.currentTrack,
          durationSec,
          requestNonce,
          true
        );
        void get().playNext(true);
      },
      onStateChange: (playing) => {
        if (pendingPlayIntent === null || pendingPlayIntent === playing) {
          pendingPlayIntent = null;
        }
        set({ isPlaying: playing });
        const st = get();
        if (playing) {
          historyTracker.resume();
        } else {
          const { durationSec } = usePlaybackProgressStore.getState();
          historyTracker.recordIfEligible(st.currentTrack, durationSec, requestNonce, false);
          persistHibernateSnapshot();
        }
      },
      onError: (
        message,
        errorCode?: AudioErrorCode,
        desiredPlaying?: boolean
      ) => {
        if (errorCode === "Superseded") {
          return;
        }
        if (errorCode === "Cancelled") {
          // Active generation terminated cleanly (e.g. external cancellation): reset UI state without skipping
          pendingPlayIntent = null;
          set({ isPlaying: false, isLoadingTrack: false, resolvedAudio: null });
          return;
        }
        if (errorCode === "DeviceLost" || errorCode === "DeviceUnavailable") {
          // Rust releases the failed pipeline; clear resolvedAudio so manual play re-loads at saved progress
          pendingPlayIntent = null;
          set({ isPlaying: false, isLoadingTrack: false, resolvedAudio: null });
          showToast(message);
          return;
        }

        const st = get();
        const { currentTimeSec } = usePlaybackProgressStore.getState();
        const curNonce = requestNonce;
        const isStaleLink =
          resolvedAtMs > 0 &&
          Date.now() - resolvedAtMs > STREAM_STALE_THRESHOLD_MS;
        const recoverableCode =
          errorCode === "SourceExpired" ||
          errorCode === "CacheCorrupted" ||
          errorCode === "NetworkTimeout";

        if (
          st.currentTrack &&
          st.resolvedAudio &&
          recoveredNonce !== curNonce &&
          (recoverableCode || currentTimeSec > 1 || isStaleLink)
        ) {
          recoveredNonce = curNonce;
          const shouldAutoPlay =
            desiredPlaying ?? (st.isPlaying || st.isLoadingTrack);
          void attemptSeamlessStreamRecovery(
            st.currentTrack,
            currentTimeSec,
            curNonce,
            shouldAutoPlay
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
  };

  const queueMutators = createQueueMutators({
    getState: () => get(),
    setState: (patch) => set(patch),
    preloader,
    shuffleDeck,
    showToast,
    persistSession,
    playTrackFromList: (tracks, index) => get().playTrackFromList(tracks, index),
    playIndex: (index, autoPlay, skipGuard) =>
      get().playIndex(index, autoPlay, skipGuard),
    stopAndClearActiveTrack,
  });

  const handleMediaControlAction = (action: string) => {
    switch (action) {
      case "toggle":
        if (get().isLoadingTrack) {
          pendingAutoPlay = !pendingAutoPlay;
        } else {
          void get().togglePlay();
        }
        break;
      case "play":
        if (get().isLoadingTrack) {
          pendingAutoPlay = true;
        } else if (!(pendingPlayIntent ?? get().isPlaying)) {
          void get().togglePlay();
        }
        break;
      case "pause":
        if (get().isLoadingTrack) {
          pendingAutoPlay = false;
          audioEngine.pause();
        } else if (pendingPlayIntent ?? get().isPlaying) {
          pendingPlayIntent = false;
          playIntentSeq += 1;
          audioEngine.pause();
        }
        break;
      case "stop":
        requestNonce += 1;
        pendingAutoPlay = false;
        pendingPlayIntent = null;
        preloader.clear();
        audioEngine.stop();
        usePlaybackProgressStore.getState().resetProgress(0, 0);
        set({
          isPlaying: false,
          isLoadingTrack: false,
          resolvedAudio: null,
        });
        persistHibernateSnapshot();
        break;
      case "next":
        void get().playNext(false);
        break;
      case "previous":
        void get().playPrev();
        break;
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
    volume: 0.78,
    muted: false,
    playMode: "sequence",
    showLyrics: true,
    lyrics: [],

    showToast,
    dismissToast: () => useToastStore.getState().dismissToast(),

    bindMediaControlListener: () =>
      bindTauriMediaControlListener(() => ({
        onToggle: () => handleMediaControlAction("toggle"),
        onPlay: () => handleMediaControlAction("play"),
        onPause: () => handleMediaControlAction("pause"),
        onStop: () => handleMediaControlAction("stop"),
        onNext: () => handleMediaControlAction("next"),
        onPrevious: () => handleMediaControlAction("previous"),
      })),

    initPlayer: () => {
      registerAudioCallbacks();
      if (initPlayerPromise) {
        return initPlayerPromise;
      }

      initPlayerPromise = restorePlayerSession({
        getNonce: () => requestNonce,
        historyTracker,
        shuffleDeck,
        applyState: (patch) => set(patch),
        setLyrics: (lyrics) => set({ lyrics }),
        onPendingAction: handleMediaControlAction,
      });

      return initPlayerPromise;
    },

    playTrackFromList: async (tracks, index) => {
      if (index < 0 || index >= tracks.length) return;
      const target = tracks[index];
      if (!target.playable) {
        showToast("该曲目因版权限制暂不可播放");
        return;
      }
      consecutiveErrorCount = 0;
      preloader.clear();
      const queueKeys = createQueueKeys(tracks);
      shuffleDeck.reset();
      if (get().playMode === "shuffle") {
        shuffleDeck.sync(tracks, queueKeys, index);
      }
      set({ queue: tracks, queueKeys, isFmMode: false });
      await get().playIndex(index, true, 0);
    },

    startFmPlayback: async (tracks, index = 0) => {
      if (tracks.length === 0) return;
      const queue = filterFmRecommendations(tracks);
      if (queue.length === 0) {
        showToast("当前 FM 批次暂无可播放曲目");
        return;
      }
      consecutiveErrorCount = 0;
      preloader.clear();
      shuffleDeck.reset();
      fmSession = createFmSession(fmSession.dismissed);
      const targetIdx = Math.max(0, queue.findIndex((t) => t.id === tracks[index]?.id));
      set({
        queue,
        queueKeys: createQueueKeys(queue),
        isFmMode: true,
        playMode: "sequence",
      });
      await get().playIndex(targetIdx, true, 0);
    },

    trashCurrentFmTrack: async () => {
      const state = get();
      const track = state.currentTrack;
      const key = state.queueKeys[state.currentIndex];
      if (!state.isFmMode || !track || !key) return;

      const session = fmSession;
      dismissFmTrack(track);

      if (state.queue.length - 1 - state.currentIndex < FM_MIN_UPCOMING_COUNT) {
        await refillFmQueueIfNeeded(true);
      }

      const latest = get();
      if (session !== fmSession || !latest.isFmMode) return;
      const removeIdx = latest.queueKeys.indexOf(key);
      if (removeIdx < 0) return;
      if (removeIdx !== latest.currentIndex) {
        queueMutators.removeFromQueue(removeIdx);
        return;
      }

      const nextQueue = latest.queue.filter((_, i) => i !== removeIdx);
      const nextKeys = latest.queueKeys.filter((_, i) => i !== removeIdx);
      const hasPlayable = nextQueue.some((t) => t.playable);

      if (nextQueue.length === 0 || !hasPlayable) {
        stopAndClearActiveTrack(nextQueue, nextKeys, false);
        persistSession(true);
        return;
      }

      const nextIdx = Math.min(removeIdx, nextQueue.length - 1);
      set({ queue: nextQueue, queueKeys: nextKeys });
      await get().playIndex(nextIdx, true, 0);
    },

    playIndex: async (index, autoPlay = true, skipGuard = 0, startAtSec = 0) => {
      const state = get();
      if (index < 0 || index >= state.queue.length) return;
      const track = state.queue[index];

      const { durationSec } = usePlaybackProgressStore.getState();
      historyTracker.recordIfEligible(state.currentTrack, durationSec, requestNonce, false);

      if (skipGuard === 0) {
        consecutiveErrorCount = 0;
      }

      if (!track.playable) {
        if (skipGuard < Math.min(state.queue.length, 8)) {
          const next = resolveTargetIndex(
            { ...state, currentIndex: index },
            1,
            false,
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

      const safeStartSec =
        Number.isFinite(startAtSec) && startAtSec > 0 ? startAtSec : 0;
      // Reset tracker and start fading out previous track BEFORE bumping requestNonce so
      // synchronous onStateChange(false) cannot record the old track under the new nonce.
      historyTracker.resetForTrack(safeStartSec);
      const fadeOutPromise = audioEngine.fadeOutAndStop();
      const myNonce = ++requestNonce;
      manualLoadNonce = myNonce;
      pendingAutoPlay = autoPlay;
      pendingPlayIntent = null;
      const preferredQuality =
        useSettingsStore.getState().settings.preferredQuality;
      preloader.clearUnlessMatching(track.id, preferredQuality);
      resolvedAtMs = 0;

      usePlaybackProgressStore
        .getState()
        .resetProgress(track.durationMs / 1000, safeStartSec);

      set({
        currentIndex: index,
        currentTrack: track,
        resolvedAudio: null,
        isPlaying: false,
        isLoadingTrack: true,
        lyrics: [],
      });
      persistSession(true);

      void tauriApi
        .neteaseLyric(track.id)
        .then((lyrics) => {
          if (requestNonce === myNonce) {
            const curSec = usePlaybackProgressStore.getState().currentTimeSec;
            const activeLyricIndex = findActiveLyricIndex(lyrics, curSec * 1000);
            set({ lyrics });
            usePlaybackProgressStore.getState().setProgress({ activeLyricIndex });
          }
        })
        .catch(() => {});

      try {
        const settings = useSettingsStore.getState().settings;
        const resolved = await tauriApi.audioResolve(
          track,
          settings.preferredQuality
        );
        await fadeOutPromise;
        if (requestNonce !== myNonce) return;

        if (resolved.isTrial && settings.skipTrialTracks) {
          showToast(`已跳过 VIP 试听片段：${track.name}`);
          const latest = get();
          if (skipGuard < Math.min(latest.queue.length, 6)) {
            const next = resolveTargetIndex(latest, 1, false, false);
            if (next >= 0 && next !== latest.currentIndex) {
              await get().playIndex(next, pendingAutoPlay, skipGuard + 1);
              return;
            }
          }
          set({ isLoadingTrack: false, isPlaying: false });
          return;
        }

        resolvedAtMs = Date.now();
        const effectiveAutoPlay = pendingAutoPlay;
        set({ resolvedAudio: resolved, isLoadingTrack: false });

        await audioEngine.load(
          toAudioSourceRef(resolved),
          effectiveAutoPlay,
          safeStartSec > 0 ? safeStartSec : undefined,
          buildTrackMediaMeta(track)
        );

        const post = get();
        if (
          post.isFmMode &&
          post.playMode !== "loopOne" &&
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
          pendingAutoPlay &&
          latest.playMode !== "loopOne" &&
          skipGuard <
            Math.min(latest.queue.length, MAX_CONSECUTIVE_PLAYBACK_ERRORS - 1) &&
          consecutiveErrorCount < MAX_CONSECUTIVE_PLAYBACK_ERRORS
        ) {
          const next = resolveTargetIndex(latest, 1, false, false);
          if (next >= 0 && next !== latest.currentIndex) {
            await get().playIndex(next, pendingAutoPlay, skipGuard + 1);
          }
        }
      } finally {
        if (manualLoadNonce === myNonce) {
          manualLoadNonce = null;
        }
      }
    },

    togglePlay: async () => {
      const state = get();
      if (!state.currentTrack || state.isLoadingTrack) return;

      const effectivePlaying = pendingPlayIntent ?? state.isPlaying;
      if (effectivePlaying) {
        pendingPlayIntent = false;
        playIntentSeq += 1;
        audioEngine.pause();
        return;
      }

      consecutiveErrorCount = 0;
      const { currentTimeSec } = usePlaybackProgressStore.getState();

      if (!state.resolvedAudio) {
        pendingPlayIntent = null;
        playIntentSeq += 1;
        await get().playIndex(
          state.currentIndex,
          true,
          0,
          currentTimeSec > 0 ? currentTimeSec : 0
        );
        return;
      }

      pendingPlayIntent = true;
      const myIntentSeq = ++playIntentSeq;
      const myNonce = requestNonce;
      try {
        await audioEngine.play();
      } catch {
        if (requestNonce !== myNonce || playIntentSeq !== myIntentSeq) return;
        pendingPlayIntent = null;
        const latestTimeSec = usePlaybackProgressStore.getState().currentTimeSec;
        if (latestTimeSec > 1 && recoveredNonce !== myNonce) {
          recoveredNonce = myNonce;
          const ok = await attemptSeamlessStreamRecovery(
            state.currentTrack,
            latestTimeSec,
            myNonce,
            true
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

      if (
        state.isFmMode &&
        !(fromAutoEnd && state.playMode === "loopOne") &&
        state.currentIndex >= state.queue.length - 1
      ) {
        const myNonce = requestNonce;
        await refillFmQueueIfNeeded(!fromAutoEnd);
        if (requestNonce !== myNonce) return;
      }

      const latest = get();
      const nextIdx = resolveTargetIndex(latest, 1, fromAutoEnd, false);
      if (nextIdx < 0) return;

      if (
        nextIdx === latest.currentIndex &&
        fromAutoEnd &&
        latest.resolvedAudio
      ) {
        // Native Rust engine releases the playback instance on Ended; reload cleanly from 0
        await get().playIndex(nextIdx, true, 0, 0);
        return;
      }

      await get().playIndex(nextIdx, true, 0);
    },

    playPrev: async () => {
      consecutiveErrorCount = 0;
      const state = get();
      const { currentTimeSec } = usePlaybackProgressStore.getState();
      if (currentTimeSec > 4 && state.currentTrack) {
        if (!state.resolvedAudio) {
          await get().playIndex(state.currentIndex, true, 0, 0);
          return;
        }
        get().seek(0);
        return;
      }
      const prevIdx = resolveTargetIndex(state, -1, false, false);
      if (prevIdx < 0) return;
      await get().playIndex(prevIdx, true, 0);
    },

    seek: (seconds) => {
      const st = get();
      const { durationSec } = usePlaybackProgressStore.getState();
      const maxSec = durationSec > 0 ? durationSec : Number.POSITIVE_INFINITY;
      const clamped = Number.isFinite(seconds)
        ? Math.max(0, Math.min(seconds, maxSec))
        : 0;
      historyTracker.syncCursor(clamped);
      preloader.clear();
      void audioEngine.seek(clamped).catch(() => {});
      const activeLyricIndex = findActiveLyricIndex(st.lyrics, clamped * 1000);
      usePlaybackProgressStore
        .getState()
        .setProgress({ currentTimeSec: clamped, activeLyricIndex });
      if (!st.isPlaying) {
        persistHibernateSnapshot();
      }
    },

    setVolume: (vol) => {
      if (!Number.isFinite(vol)) return;
      const clamped = Math.max(0, Math.min(1, vol));
      audioEngine.setVolume(clamped);
      if (clamped > 0 && get().muted) {
        audioEngine.setMuted(false);
        set({ volume: clamped, muted: false });
      } else {
        set({ volume: clamped });
      }
      persistSession(false);
    },

    toggleMute: () => {
      const next = !get().muted;
      audioEngine.setMuted(next);
      set({ muted: next });
      persistSession(true);
    },

    cyclePlayMode: () => {
      const next = nextPlayMode(get().playMode);
      get().setPlayMode(next);
    },

    setPlayMode: (mode) => {
      const state = get();
      if (state.playMode === mode) return;
      preloader.clear();
      shuffleDeck.reset();
      if (mode === "shuffle" && state.queue.length > 0) {
        shuffleDeck.sync(state.queue, state.queueKeys, state.currentIndex);
      }
      set({ playMode: mode });
      persistSession(true);
    },

    toggleShowLyrics: () => {
      set((s) => ({ showLyrics: !s.showLyrics }));
      persistSession(true);
    },

    ...queueMutators,

    clearQueue: () => {
      consecutiveErrorCount = 0;
      stopAndClearActiveTrack([], [], true);
      useOverlayStore.getState().closeQueue();
      persistSession(true);
      persistHibernateSnapshot();
    },
  };
});
