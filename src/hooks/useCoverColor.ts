import { useEffect, useState } from "react";
import { FastAverageColor } from "fast-average-color";
import { getCoverProxyUrl } from "@/services/tauriApi";

export type RgbTuple = [number, number, number];

export const DEFAULT_COVER_RGB: RgbTuple = [245, 245, 247];

const MAX_COLOR_CACHE = 64;
const colorCache = new Map<string, RgbTuple>();

function setCachedColor(key: string, rgb: RgbTuple) {
  if (colorCache.has(key)) {
    colorCache.delete(key);
  } else if (colorCache.size >= MAX_COLOR_CACHE) {
    const oldest = colorCache.keys().next().value;
    if (oldest !== undefined) colorCache.delete(oldest);
  }
  colorCache.set(key, rgb);
}

/**
 * Extracts dominant RGB from a cover URL (reusing the exact same DPR-resolved proxy URL
 * so disk/memory cache hits cleanly) with an in-memory LRU cache to prevent flicker on revisit.
 */
export function useCoverColor(
  coverUrl?: string | null,
  size = 360,
  enabled = true
): RgbTuple {
  const imgUrl = coverUrl ? getCoverProxyUrl(coverUrl, size) : "";
  const cached = imgUrl ? colorCache.get(imgUrl) : undefined;
  const [rgb, setRgb] = useState<RgbTuple>(cached ?? DEFAULT_COVER_RGB);

  useEffect(() => {
    if (!enabled || !imgUrl) {
      if (!imgUrl) setRgb(DEFAULT_COVER_RGB);
      return;
    }

    const hit = colorCache.get(imgUrl);
    if (hit) {
      setRgb(hit);
      return;
    }

    let cancelled = false;
    const fac = new FastAverageColor();

    fac
      .getColorAsync(imgUrl, {
        algorithm: "dominant",
        crossOrigin: "anonymous",
      })
      .then((color) => {
        if (cancelled) return;
        const next: RgbTuple = [color.value[0], color.value[1], color.value[2]];
        setCachedColor(imgUrl, next);
        setRgb(next);
      })
      .catch(() => {
        if (!cancelled) setRgb(DEFAULT_COVER_RGB);
      });

    return () => {
      cancelled = true;
      fac.destroy();
    };
  }, [imgUrl, enabled]);

  return rgb;
}
