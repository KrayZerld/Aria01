import type { LyricLine, QualityLevel } from "@/types/music";

export function formatDurationMs(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return "00:00";
  const totalSec = Math.floor(ms / 1000);
  const mins = Math.floor(totalSec / 60);
  const secs = totalSec % 60;
  return `${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}`;
}

export function formatSeconds(sec: number): string {
  if (!Number.isFinite(sec) || sec <= 0) return "00:00";
  return formatDurationMs(sec * 1000);
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let idx = 0;
  let value = bytes;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx++;
  }
  return `${value.toFixed(idx === 0 ? 0 : 1)} ${units[idx]}`;
}

export function formatYear(timestampMs: number): string {
  if (!timestampMs || timestampMs <= 0) return "";
  return String(new Date(timestampMs).getFullYear());
}

export function qualityShortBadge(level: QualityLevel): "HR" | "SQ" | null {
  if (level === "hires") return "HR";
  if (level === "lossless") return "SQ";
  return null;
}

export function qualityDisplayName(level: QualityLevel): string {
  switch (level) {
    case "hires":
      return "Hi-Res 无损 (HR)";
    case "lossless":
      return "无损 FLAC (SQ)";
    case "exhigh":
      return "极高音质 (320kbps)";
    case "standard":
      return "标准音质 (128kbps)";
  }
}

/**
 * Binary-search the active lyric line index for a given playback time in ms.
 * Returns -1 before the first timestamped lyric line.
 */
export function findActiveLyricIndex(
  lyrics: LyricLine[],
  currentTimeMs: number
): number {
  if (lyrics.length === 0) return -1;
  // Slight 120ms lead makes fade-in feel tighter against vocal onset
  const target = currentTimeMs + 120;
  if (target < lyrics[0].timeMs) return -1;

  let lo = 0;
  let hi = lyrics.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >>> 1;
    if (lyrics[mid].timeMs <= target) {
      lo = mid + 1;
    } else {
      hi = mid - 1;
    }
  }
  return hi;
}
