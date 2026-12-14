import { useLocalHistoryStore } from "@/stores/useLocalHistoryStore";
import type { Track } from "@/types/music";

const HISTORY_MIN_SECONDS = 10;

export class ListeningHistoryTracker {
  private activeTrackListenedSec = 0;
  private lastTimeUpdateSec = 0;
  private lastTickWallMs = 0;
  private recordedNonce = -1;

  resetForTrack(startSec: number): void {
    this.activeTrackListenedSec = 0;
    this.syncCursor(startSec);
  }

  resetAll(): void {
    this.resetForTrack(0);
    this.recordedNonce = -1;
  }

  resume(): void {
    this.lastTickWallMs = Date.now();
  }

  syncCursor(sec: number): void {
    this.lastTimeUpdateSec = sec;
    this.lastTickWallMs = Date.now();
  }

  recordTick(currentSec: number, isPlaying: boolean): void {
    const nowMs = Date.now();
    if (isPlaying) {
      const delta = currentSec - this.lastTimeUpdateSec;
      const wallDeltaSec =
        this.lastTickWallMs > 0 ? Math.max(0, (nowMs - this.lastTickWallMs) / 1000) : 0;
      // Allow wider deltas when background WebView2 throttles `timeupdate` events,
      // while still rejecting forward seeks that outpace elapsed wall-clock time.
      const maxValidDelta = wallDeltaSec >= 0.05 ? Math.max(2.5, wallDeltaSec + 1.5) : 2.5;
      if (delta > 0 && delta <= maxValidDelta) {
        this.activeTrackListenedSec += delta;
      }
    }
    this.lastTimeUpdateSec = currentSec;
    this.lastTickWallMs = nowMs;
  }

  recordIfEligible(
    track: Track | null,
    durationSec: number,
    requestNonce: number,
    forceComplete = false
  ): void {
    if (!track || this.recordedNonce === requestNonce) return;

    const durSec = durationSec > 0 ? durationSec : track.durationMs / 1000;
    const shortTrackEligible =
      durSec > 0 &&
      durSec < 15 &&
      this.activeTrackListenedSec >= Math.max(5, durSec * 0.8);
    const qualified =
      this.activeTrackListenedSec >= HISTORY_MIN_SECONDS ||
      shortTrackEligible ||
      (forceComplete && this.activeTrackListenedSec >= 5);

    if (!qualified) return;

    this.recordedNonce = requestNonce;
    void useLocalHistoryStore.getState().recordTrack(track);
  }
}
