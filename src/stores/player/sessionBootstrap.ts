import { audioEngine } from "@/services/audioEngine";
import { tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";
import { useNavStore } from "@/stores/useNavStore";
import { useOverlayStore } from "@/stores/useOverlayStore";
import { usePlaybackProgressStore } from "@/stores/usePlaybackProgressStore";
import { useSleepTimerStore } from "@/stores/useSleepTimerStore";
import { restoreQueueKeys } from "@/stores/player/queueActions";
import type { ListeningHistoryTracker } from "@/stores/player/history";
import type { ShuffleDeck } from "@/stores/player/shuffle";
import type {
  AudioSnapshot,
  LyricLine,
  PlayMode,
  ResolvedAudio,
  Track,
} from "@/types/music";
import { findActiveLyricIndex } from "@/utils/format";

export interface BootstrapDeps {
  getNonce: () => number;
  historyTracker: ListeningHistoryTracker;
  shuffleDeck: ShuffleDeck;
  applyState: (patch: {
    queue: Track[];
    queueKeys: string[];
    currentIndex: number;
    currentTrack: Track | null;
    resolvedAudio?: ResolvedAudio | null;
    isPlaying?: boolean;
    volume: number;
    muted: boolean;
    playMode: PlayMode;
    showLyrics: boolean;
    isFmMode: boolean;
  }) => void;
  setLyrics: (lyrics: LyricLine[]) => void;
  onPendingAction: (action: string) => void;
}

function isActiveNativeSnapshot(snap: AudioSnapshot | null): snap is AudioSnapshot {
  if (!snap) return false;
  if (snap.generation <= 0 || snap.trackId === null) return false;
  return (
    snap.state !== "Idle" &&
    snap.state !== "Ended" &&
    snap.state !== "Error"
  );
}

/**
 * Restores persisted playback session + transient hibernate wakeup payload once per lifecycle.
 * When native Rust audio is already alive across WebView hibernation, hot-adopts the running
 * playback instance seamlessly without interrupting or reloading audio.
 */
export async function restorePlayerSession(deps: BootstrapDeps): Promise<void> {
  const myNonce = deps.getNonce();
  try {
    const initialSnap = (await audioEngine.syncSnapshot?.()) ?? null;
    const wakeup =
      typeof tauriApi.sessionConsumeWakeup === "function"
        ? await tauriApi.sessionConsumeWakeup().catch(() => null)
        : null;
    // Prefer the atomic playbackSnapshot bundled in WakeupPayload (P1-01) and only
    // fall back to sessionLoad() when absent (e.g. cold boot or mock tests).
    const snap = wakeup?.playbackSnapshot ?? (await tauriApi.sessionLoad());
    if (deps.getNonce() !== myNonce) return;

    // Prefer the post-flush wakeup audioSnapshot to avoid Draining -> Ended -> nextTrack races
    const nativeSnap = wakeup?.audioSnapshot ?? initialSnap;
    if (wakeup?.audioSnapshot) {
      audioEngine.adoptSnapshot?.(wakeup.audioSnapshot);
    }
    if (typeof wakeup?.transitionSeq === "number" && wakeup.transitionSeq > 0) {
      audioEngine.adoptTransitionSeq?.(wakeup.transitionSeq);
    }
    if (wakeup?.sleepTimer) {
      useSleepTimerStore.getState().applySnapshot(wakeup.sleepTimer);
    }

    let validIndex =
      snap.currentIndex >= 0 && snap.currentIndex < snap.queue.length
        ? snap.currentIndex
        : -1;

    const nativeActive = isActiveNativeSnapshot(nativeSnap);
    if (nativeActive) {
      const currentMatches =
        validIndex >= 0 && snap.queue[validIndex]?.id === nativeSnap.trackId;
      if (!currentMatches) {
        const matchedIdx = snap.queue.findIndex(
          (t) => t.id === nativeSnap.trackId
        );
        if (matchedIdx >= 0) {
          validIndex = matchedIdx;
        }
      }
    }

    const currentTrack = validIndex >= 0 ? snap.queue[validIndex] : null;
    const hotAdopt = Boolean(
      nativeActive && currentTrack && currentTrack.id === nativeSnap.trackId
    );
    const isNativePlaying = Boolean(
      hotAdopt &&
        (nativeSnap!.state === "Playing" || nativeSnap!.state === "Draining")
    );
    const mode: PlayMode =
      snap.playMode === "loopOne" || snap.playMode === "shuffle"
        ? snap.playMode
        : "sequence";

    const fallbackDurSec = currentTrack ? currentTrack.durationMs / 1000 : 0;
    const durationSec =
      hotAdopt &&
      nativeSnap!.durationSec !== null &&
      Number.isFinite(nativeSnap!.durationSec) &&
      nativeSnap!.durationSec > 0
        ? nativeSnap!.durationSec
        : fallbackDurSec;

    const hib = wakeup?.hibernateSnapshot ?? null;
    const restoredTimeSec = hotAdopt
      ? Number.isFinite(nativeSnap!.currentSec) && nativeSnap!.currentSec >= 0
        ? nativeSnap!.currentSec
        : 0
      : currentTrack &&
          hib &&
          Number.isFinite(hib.currentTimeSec) &&
          hib.currentTimeSec > 0
        ? durationSec > 0
          ? Math.min(hib.currentTimeSec, Math.max(0, durationSec - 0.5))
          : hib.currentTimeSec
        : 0;

    const safeVolume = Number.isFinite(snap.volume)
      ? Math.max(0, Math.min(1, snap.volume))
      : 0.78;
    if (!hotAdopt) {
      audioEngine.setVolume(safeVolume);
      audioEngine.setMuted(snap.muted);
    }
    deps.historyTracker.syncCursor(restoredTimeSec);
    if (isNativePlaying) {
      deps.historyTracker.resume();
    }

    const queueKeys = restoreQueueKeys(snap.queue, snap.queueKeys);
    if (mode === "shuffle" && snap.queue.length > 0) {
      deps.shuffleDeck.restoreSnapshot(
        snap.shuffleState,
        snap.queue,
        queueKeys,
        validIndex
      );
    } else {
      deps.shuffleDeck.reset();
    }

    usePlaybackProgressStore
      .getState()
      .resetProgress(durationSec, restoredTimeSec);
    useOverlayStore.setState({
      heroOpen: Boolean(hib?.heroOpen && currentTrack),
      queueOpen: Boolean(hib?.queueOpen),
    });

    const restoredResolvedAudio =
      hotAdopt &&
      wakeup?.activeResolvedAudio &&
      wakeup.activeResolvedAudio.trackId === currentTrack?.id
        ? wakeup.activeResolvedAudio
        : null;

    deps.applyState({
      queue: snap.queue,
      queueKeys,
      currentIndex: validIndex,
      currentTrack,
      ...(hotAdopt
        ? {
            resolvedAudio: restoredResolvedAudio,
            isPlaying: isNativePlaying,
          }
        : {}),
      volume: safeVolume,
      muted: snap.muted,
      playMode: mode,
      showLyrics: snap.showLyrics,
      isFmMode: Boolean(hib?.isFmMode && currentTrack),
    });

    if (wakeup?.cachedProfile) {
      useAuthStore.getState().hydrateCachedProfile(wakeup.cachedProfile);
    }

    if (hib && Array.isArray(hib.navHistory) && hib.navHistory.length > 0) {
      useNavStore
        .getState()
        .restoreHistory(hib.navHistory, hib.navIndex ?? 0);
    }

    if (currentTrack) {
      void tauriApi
        .neteaseLyric(currentTrack.id)
        .then((lyrics) => {
          if (deps.getNonce() === myNonce) {
            const curTime = usePlaybackProgressStore.getState().currentTimeSec;
            const activeLyricIndex = findActiveLyricIndex(lyrics, curTime * 1000);
            deps.setLyrics(lyrics);
            usePlaybackProgressStore.getState().setProgress({ activeLyricIndex });
          }
        })
        .catch(() => {});
    }

    const pendingActions = Array.isArray(wakeup?.pendingMediaActions)
      ? wakeup.pendingMediaActions
      : wakeup?.pendingMediaAction
        ? [wakeup.pendingMediaAction]
        : [];
    for (const action of pendingActions) {
      deps.onPendingAction(action);
    }
  } catch (err) {
    console.warn("Session restore skipped:", err);
  }
}
