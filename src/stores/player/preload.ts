import { audioEngine } from "@/services/audioEngine";
import { getAudioProxyUrl, tauriApi } from "@/services/tauriApi";
import type { QualityLevel, Track } from "@/types/music";

/**
 * Coordinates next-track audio preloading and guarantees stale preloadAudio elements
 * are cleared whenever playback switches, clears, or changes mode.
 */
export class PreloadController {
  private preloadedTrackId: number | null = null;
  private preloadSeq = 0;

  clear(): void {
    this.preloadSeq += 1;
    this.preloadedTrackId = null;
    audioEngine.clearPreload();
  }

  resetForTest(): void {
    this.preloadSeq = 0;
    this.preloadedTrackId = null;
  }

  schedule(nextTrack: Track | undefined, preferredQuality: QualityLevel): void {
    if (!nextTrack || !nextTrack.playable) return;
    if (this.preloadedTrackId === nextTrack.id) return;

    this.preloadedTrackId = nextTrack.id;
    const mySeq = ++this.preloadSeq;

    void tauriApi
      .audioResolve(nextTrack, preferredQuality)
      .then((res) => {
        if (this.preloadSeq !== mySeq) return;
        audioEngine.preload(getAudioProxyUrl(res.trackId, res.qualityKey));
      })
      .catch((err) => {
        if (this.preloadSeq === mySeq) {
          this.preloadedTrackId = null;
        }
        console.warn("Next-track preload skipped:", err);
      });
  }
}
