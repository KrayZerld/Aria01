import type { Track } from "@/types/music";

export const FM_MIN_UPCOMING_COUNT = 4;
const FM_MAX_QUEUE_LENGTH = 100;
const FM_TRIM_TRIGGER_INDEX = 50;
const FM_KEEP_HISTORY_BEHIND = 20;

let queueKeyCounter = 1;
const QUEUE_KEY_SEQ_RE = /^q-(\d+)-/;

export function resetQueueKeyCounterForTest(): void {
  queueKeyCounter = 1;
}

export function createQueueKeys(tracks: Track[]): string[] {
  return tracks.map((t) => `q-${queueKeyCounter++}-${t.id}`);
}

export function createSingleQueueKey(track: Track): string {
  return `q-${queueKeyCounter++}-${track.id}`;
}

export function restoreQueueKeys(
  tracks: Track[],
  persistedKeys?: string[] | null
): string[] {
  if (
    Array.isArray(persistedKeys) &&
    persistedKeys.length === tracks.length
  ) {
    const seen = new Set<string>();
    let maxSeq = 0;
    let allValid = true;
    for (const key of persistedKeys) {
      if (typeof key !== "string" || key.length === 0 || seen.has(key)) {
        allValid = false;
        break;
      }
      seen.add(key);
      const match = QUEUE_KEY_SEQ_RE.exec(key);
      if (match) {
        const seq = Number.parseInt(match[1], 10);
        if (Number.isSafeInteger(seq) && seq > maxSeq) {
          maxSeq = seq;
        }
      }
    }
    if (allValid) {
      if (maxSeq >= queueKeyCounter) {
        queueKeyCounter = maxSeq + 1;
      }
      return [...persistedKeys];
    }
  }
  return createQueueKeys(tracks);
}

export function uniqueFmTracks(batch: Track[], excluded?: ReadonlySet<number>): Track[] {
  const seen = new Set<number>();
  return batch.filter((track) => {
    if (!track.playable || excluded?.has(track.id) || seen.has(track.id)) return false;
    seen.add(track.id);
    return true;
  });
}

export function mergeAndTrimFmQueue(
  currentQueue: Track[],
  currentKeys: string[],
  currentIndex: number,
  batch: Track[],
  dismissed?: ReadonlySet<number>
): {
  queue: Track[];
  queueKeys: string[];
  currentIndex: number;
} | null {
  const existingIds = new Set(currentQueue.map((t) => t.id));
  const additions = uniqueFmTracks(batch, dismissed).filter((t) => !existingIds.has(t.id));
  if (additions.length === 0) return null;

  let mergedQueue = [...currentQueue, ...additions];
  let mergedKeys = [...currentKeys, ...createQueueKeys(additions)];
  let nextCurrentIndex = currentIndex;

  if (
    mergedQueue.length > FM_MAX_QUEUE_LENGTH &&
    nextCurrentIndex > FM_TRIM_TRIGGER_INDEX
  ) {
    const dropCount = nextCurrentIndex - FM_KEEP_HISTORY_BEHIND;
    mergedQueue = mergedQueue.slice(dropCount);
    mergedKeys = mergedKeys.slice(dropCount);
    nextCurrentIndex -= dropCount;
  }

  return {
    queue: mergedQueue,
    queueKeys: mergedKeys,
    currentIndex: nextCurrentIndex,
  };
}

export function reorderQueueItems(
  queue: Track[],
  queueKeys: string[],
  currentIndex: number,
  fromIndex: number,
  toIndex: number
): {
  queue: Track[];
  queueKeys: string[];
  currentIndex: number;
} | null {
  const len = queue.length;
  if (
    fromIndex === toIndex ||
    fromIndex < 0 ||
    toIndex < 0 ||
    fromIndex >= len ||
    toIndex >= len
  ) {
    return null;
  }

  const nextQueue = [...queue];
  const nextKeys = [...queueKeys];
  const [movedTrack] = nextQueue.splice(fromIndex, 1);
  const [movedKey] = nextKeys.splice(fromIndex, 1);
  nextQueue.splice(toIndex, 0, movedTrack);
  nextKeys.splice(toIndex, 0, movedKey);

  let nextCurrentIndex = currentIndex;
  if (currentIndex === fromIndex) {
    nextCurrentIndex = toIndex;
  } else if (fromIndex < currentIndex && toIndex >= currentIndex) {
    nextCurrentIndex = currentIndex - 1;
  } else if (fromIndex > currentIndex && toIndex <= currentIndex) {
    nextCurrentIndex = currentIndex + 1;
  }

  return {
    queue: nextQueue,
    queueKeys: nextKeys,
    currentIndex: nextCurrentIndex,
  };
}
