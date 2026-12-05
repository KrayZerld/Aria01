import type { PlayMode, Track } from "@/types/music";

/**
 * Computes the next playable index in the queue given play mode and direction.
 * Returns -1 when no playable tracks exist (prevents infinite skip loops).
 */
export function computeNextQueueIndex(
  queue: Track[],
  currentIndex: number,
  mode: PlayMode,
  direction: 1 | -1,
  fromAutoEnd: boolean
): number {
  const len = queue.length;
  if (len === 0) return -1;

  const hasAnyPlayable = queue.some((t) => t.playable);
  if (!hasAnyPlayable) return -1;

  if (mode === "loopOne" && fromAutoEnd && currentIndex >= 0 && currentIndex < len) {
    return queue[currentIndex].playable ? currentIndex : -1;
  }

  if (mode === "shuffle") {
    const playableIndices: number[] = [];
    for (let i = 0; i < len; i++) {
      if (queue[i].playable && (len === 1 || i !== currentIndex)) {
        playableIndices.push(i);
      }
    }
    if (playableIndices.length === 0) {
      return currentIndex >= 0 && queue[currentIndex]?.playable ? currentIndex : -1;
    }
    const pick = Math.floor(Math.random() * playableIndices.length);
    return playableIndices[pick];
  }

  // Sequential wrap-around, skipping unplayable gray tracks
  let cursor = currentIndex < 0 ? (direction === 1 ? -1 : 0) : currentIndex;
  for (let step = 0; step < len; step++) {
    cursor = (cursor + direction + len) % len;
    if (queue[cursor].playable) {
      return cursor;
    }
  }
  return -1;
}

export function nextPlayMode(mode: PlayMode): PlayMode {
  switch (mode) {
    case "sequence":
      return "loopOne";
    case "loopOne":
      return "shuffle";
    case "shuffle":
      return "sequence";
  }
}
