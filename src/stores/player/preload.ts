import { audioEngine } from "@/services/audioEngine";
import { tauriApi } from "@/services/tauriApi";
import type {
  AudioSourceRef,
  QualityLevel,
  Track,
  TrackMediaMeta,
} from "@/types/music";

export interface ScheduleNextOptions {
  targetIndex?: number | null;
  targetKey?: string | null;
  gaplessEnabled?: boolean;
  skipTrialTracks?: boolean;
}

function buildTrackMeta(track: Track): TrackMediaMeta {
  const artist = track.artists.map((a) => a.name).join(" / ").trim();
  return {
    title: track.name,
    artist: artist || null,
    album: track.album?.name || null,
    coverUrl: track.coverUrl || track.album?.coverUrl || null,
    durationMs: track.durationMs > 0 ? track.durationMs : null,
  };
}

/**
 * Coordinates next-track audio preloading & Gapless pre-decoding in the native Rust engine
 * and guarantees stale preload/prepare tasks are cleared whenever playback switches or changes mode.
 */
export class PreloadController {
  private preloadedKey: string | null = null;
  private preloadedTrackQuality: string | null = null;
  private skippedTrialKey: string | null = null;
  private preloadSeq = 0;

  /** Invalidates pending async resolves without resetting the monotonic sequence counter. */
  invalidate(): void {
    this.preloadSeq += 1;
    this.preloadedKey = null;
    this.preloadedTrackQuality = null;
    this.skippedTrialKey = null;
  }

  clear(): void {
    this.invalidate();
    audioEngine.clearPreload?.();
    audioEngine.clearNext?.();
  }

  /**
   * Preserves an in-flight Rust preload download when switching directly to the preloaded track,
   * allowing the native engine to promote it seamlessly on Load.
   */
  clearUnlessMatching(trackId: number, preferredQuality: QualityLevel): void {
    const tq = `${trackId}:${preferredQuality}`;
    if (this.preloadedTrackQuality === tq) {
      this.invalidate();
      audioEngine.clearNext?.();
      return;
    }
    this.clear();
  }

  resetForTest(): void {
    this.preloadSeq = 0;
    this.preloadedKey = null;
    this.preloadedTrackQuality = null;
    this.skippedTrialKey = null;
  }

  schedule(
    nextTrack: Track | undefined,
    preferredQuality: QualityLevel,
    options?: ScheduleNextOptions
  ): void {
    if (!nextTrack || !nextTrack.playable) return;
    const ctx = audioEngine.getPlaybackContext?.() ?? {
      generation: 0,
      epoch: 0,
    };
    const gapless = Boolean(options?.gaplessEnabled);
    const skipTrial = Boolean(options?.skipTrialTracks);
    const key = [
      ctx.generation,
      ctx.epoch,
      nextTrack.id,
      options?.targetKey ?? options?.targetIndex ?? "",
      preferredQuality,
      gapless ? "g1" : "g0",
      skipTrial ? "t1" : "t0",
    ].join(":");
    if (this.preloadedKey === key || this.skippedTrialKey === key) return;

    this.preloadedKey = key;
    this.preloadedTrackQuality = `${nextTrack.id}:${preferredQuality}`;
    const mySeq = ++this.preloadSeq;

    void tauriApi
      .audioResolve(nextTrack, preferredQuality)
      .then((res) => {
        if (this.preloadSeq !== mySeq) return;
        if (res.isTrial && skipTrial) {
          this.preloadedKey = null;
          this.preloadedTrackQuality = null;
          this.skippedTrialKey = key;
          return;
        }
        const source: AudioSourceRef = {
          trackId: res.trackId,
          qualityKey: res.qualityKey,
          isTrial: res.isTrial,
          trialStartMs: res.trialStartMs,
          trialEndMs: res.trialEndMs,
        };
        if (gapless && typeof audioEngine.prepareNext === "function") {
          audioEngine.prepareNext({
            source,
            targetIndex: options?.targetIndex ?? null,
            trackMeta: buildTrackMeta(nextTrack),
            track: nextTrack,
          });
        } else {
          audioEngine.preload(source);
        }
      })
      .catch((err) => {
        if (this.preloadSeq === mySeq) {
          this.preloadedKey = null;
          this.preloadedTrackQuality = null;
        }
        console.warn("Next-track preload skipped:", err);
      });
  }
}
