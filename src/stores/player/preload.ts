import { audioEngine } from "@/services/audioEngine";
import { tauriApi } from "@/services/tauriApi";
import type { AudioSourceRef, QualityLevel, Track } from "@/types/music";

/**
 * Coordinates next-track audio preloading in the native Rust cache/engine
 * and guarantees stale preload tasks are cleared whenever playback switches or changes mode.
 */
export class PreloadController {
  private preloadedKey: string | null = null;
  private preloadSeq = 0;

  clear(): void {
    this.preloadSeq += 1;
    this.preloadedKey = null;
    audioEngine.clearPreload();
  }

  /**
   * Preserves an in-flight Rust preload download when switching directly to the preloaded track,
   * allowing the native engine to promote it seamlessly on Load.
   */
  clearUnlessMatching(trackId: number, preferredQuality: QualityLevel): void {
    const key = `${trackId}:${preferredQuality}`;
    if (this.preloadedKey === key) {
      this.preloadSeq += 1;
      this.preloadedKey = null;
      return;
    }
    this.clear();
  }

  resetForTest(): void {
    this.preloadSeq = 0;
    this.preloadedKey = null;
  }

  schedule(nextTrack: Track | undefined, preferredQuality: QualityLevel): void {
    if (!nextTrack || !nextTrack.playable) return;
    const key = `${nextTrack.id}:${preferredQuality}`;
    if (this.preloadedKey === key) return;

    this.preloadedKey = key;
    const mySeq = ++this.preloadSeq;

    void tauriApi
      .audioResolve(nextTrack, preferredQuality)
      .then((res) => {
        if (this.preloadSeq !== mySeq) return;
        const source: AudioSourceRef = {
          trackId: res.trackId,
          qualityKey: res.qualityKey,
          isTrial: res.isTrial,
          trialStartMs: res.trialStartMs,
          trialEndMs: res.trialEndMs,
        };
        audioEngine.preload(source);
      })
      .catch((err) => {
        if (this.preloadSeq === mySeq) {
          this.preloadedKey = null;
        }
        console.warn("Next-track preload skipped:", err);
      });
  }
}
