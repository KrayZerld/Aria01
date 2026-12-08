import { tauriApi } from "@/services/tauriApi";
import type { NavRoute, PlaybackSnapshot } from "@/types/music";

let sessionSaveTimer: ReturnType<typeof setTimeout> | null = null;
let pendingSessionSnapshot: PlaybackSnapshot | null = null;

export function resetPersistenceForTest(): void {
  if (sessionSaveTimer !== null) {
    globalThis.clearTimeout(sessionSaveTimer);
    sessionSaveTimer = null;
  }
  pendingSessionSnapshot = null;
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

export function scheduleSessionPersist(
  snapshot: PlaybackSnapshot,
  immediate = false
): void {
  pendingSessionSnapshot = snapshot;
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

export function saveHibernateSnapshotToBackend(params: {
  currentTimeSec: number;
  isFmMode: boolean;
  heroOpen: boolean;
  queueOpen: boolean;
  navHistory: NavRoute[];
  navIndex: number;
}): void {
  const safeTime = Number.isFinite(params.currentTimeSec)
    ? Math.max(0, params.currentTimeSec)
    : 0;
  void tauriApi
    .sessionSaveHibernate({
      currentTimeSec: safeTime,
      isFmMode: params.isFmMode,
      heroOpen: params.heroOpen,
      queueOpen: params.queueOpen,
      navHistory: params.navHistory,
      navIndex: params.navIndex,
    })
    .catch(() => {
      // Expected outside Tauri runtime (e.g. unit tests / browser preview)
    });
}
