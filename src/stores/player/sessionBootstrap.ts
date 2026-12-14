import { audioEngine } from "@/services/audioEngine";
import { tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";
import { useNavStore } from "@/stores/useNavStore";
import { useOverlayStore } from "@/stores/useOverlayStore";
import { usePlaybackProgressStore } from "@/stores/usePlaybackProgressStore";
import { createQueueKeys } from "@/stores/player/queueActions";
import type { ListeningHistoryTracker } from "@/stores/player/history";
import type { ShuffleDeck } from "@/stores/player/shuffle";
import type { DjPickMeta, LyricLine, PlayMode, Track } from "@/types/music";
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
    volume: number;
    muted: boolean;
    playMode: PlayMode;
    showLyrics: boolean;
    isFmMode: boolean;
    djPicks: Record<string, DjPickMeta>;
  }) => void;
  setLyrics: (lyrics: LyricLine[]) => void;
  onPendingAction: (action: string) => void;
}

/**
 * Restores persisted playback session + transient hibernate wakeup payload once per lifecycle.
 */
export async function restorePlayerSession(deps: BootstrapDeps): Promise<void> {
  const myNonce = deps.getNonce();
  try {
    const [snap, wakeup] = await Promise.all([
      tauriApi.sessionLoad(),
      typeof tauriApi.sessionConsumeWakeup === "function"
        ? tauriApi.sessionConsumeWakeup().catch(() => null)
        : Promise.resolve(null),
    ]);
    if (deps.getNonce() !== myNonce) return;

    const validIndex =
      snap.currentIndex >= 0 && snap.currentIndex < snap.queue.length
        ? snap.currentIndex
        : -1;
    const currentTrack = validIndex >= 0 ? snap.queue[validIndex] : null;
    const mode: PlayMode =
      snap.playMode === "loopOne" || snap.playMode === "shuffle"
        ? snap.playMode
        : "sequence";
    const durationSec = currentTrack ? currentTrack.durationMs / 1000 : 0;

    const hib = wakeup?.hibernateSnapshot ?? null;
    const restoredTimeSec =
      currentTrack &&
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
    audioEngine.setVolume(safeVolume);
    audioEngine.setMuted(snap.muted);
    deps.historyTracker.syncCursor(restoredTimeSec);

    const queueKeys = createQueueKeys(snap.queue);
    deps.shuffleDeck.reset();
    if (mode === "shuffle" && snap.queue.length > 0) {
      deps.shuffleDeck.sync(snap.queue, queueKeys, validIndex);
    }

    usePlaybackProgressStore
      .getState()
      .resetProgress(durationSec, restoredTimeSec);
    useOverlayStore.setState({
      heroOpen: Boolean(hib?.heroOpen && currentTrack),
      queueOpen: Boolean(hib?.queueOpen),
    });

    const validIds = new Set(snap.queue.map((t) => String(t.id)));
    const restoredDjPicks: Record<string, DjPickMeta> = {};
    if (snap.djPicks && typeof snap.djPicks === "object") {
      for (const [k, meta] of Object.entries(snap.djPicks)) {
        if (validIds.has(k) && meta && typeof meta.reason === "string") {
          restoredDjPicks[k] = meta;
        }
      }
    }

    deps.applyState({
      queue: snap.queue,
      queueKeys,
      currentIndex: validIndex,
      currentTrack,
      volume: safeVolume,
      muted: snap.muted,
      playMode: mode,
      showLyrics: snap.showLyrics,
      isFmMode: Boolean(hib?.isFmMode && currentTrack),
      djPicks: restoredDjPicks,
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

    const pendingAction = wakeup?.pendingMediaAction;
    if (pendingAction) {
      deps.onPendingAction(pendingAction);
    }
  } catch (err) {
    console.warn("Session restore skipped:", err);
  }
}
