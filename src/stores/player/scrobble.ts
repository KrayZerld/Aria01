import { tauriApi } from "@/services/tauriApi";
import type { Track } from "@/types/music";

const SCROBBLE_MIN_SECONDS = 30;

export class ScrobbleTracker {
  private activeTrackListenedSec = 0;
  private lastTimeUpdateSec = 0;
  private scrobbledNonce = -1;

  resetForTrack(startSec: number): void {
    this.activeTrackListenedSec = 0;
    this.lastTimeUpdateSec = startSec;
  }

  resetAll(): void {
    this.activeTrackListenedSec = 0;
    this.lastTimeUpdateSec = 0;
    this.scrobbledNonce = -1;
  }

  syncCursor(sec: number): void {
    this.lastTimeUpdateSec = sec;
  }

  recordTick(currentSec: number, isPlaying: boolean): void {
    if (isPlaying) {
      const delta = currentSec - this.lastTimeUpdateSec;
      if (delta > 0 && delta <= 2.5) {
        this.activeTrackListenedSec += delta;
      }
    }
    this.lastTimeUpdateSec = currentSec;
  }

  reportIfEligible(
    track: Track | null,
    durationSec: number,
    requestNonce: number,
    forceComplete = false
  ): void {
    if (!track || this.scrobbledNonce === requestNonce) return;

    const durSec = durationSec > 0 ? durationSec : track.durationMs / 1000;
    const shortTrackEligible =
      durSec > 0 &&
      durSec < SCROBBLE_MIN_SECONDS + 10 &&
      this.activeTrackListenedSec >= Math.max(5, durSec * 0.8);
    const qualified =
      this.activeTrackListenedSec >= SCROBBLE_MIN_SECONDS ||
      shortTrackEligible ||
      (forceComplete && this.activeTrackListenedSec >= 5);

    if (!qualified) return;

    this.scrobbledNonce = requestNonce;
    const playedSecs = Math.max(1, Math.floor(this.activeTrackListenedSec));
    const sourceId = track.album.id || 0;
    void tauriApi.neteaseScrobble(track.id, sourceId, playedSecs).catch(() => {
      // Unauthenticated or transient network failure; never interrupt playback
    });
  }
}
