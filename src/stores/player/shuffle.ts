import type { ShuffleSnapshot, Track } from "@/types/music";

/**
 * Deterministic Fisher-Yates shuffle deck keyed by stable `queueKeys`.
 * Guarantees:
 * - Zero repeats within a full round of playable tracks.
 * - Exact previous-track backtracking inside the current shuffle order.
 * - Preloading (`peekNext`) resolves the exact same track that `step(+1)` will play.
 */
export class ShuffleDeck {
  private orderKeys: string[] = [];
  private rng: () => number;

  constructor(rng: () => number = Math.random) {
    this.rng = rng;
  }

  reset(): void {
    this.orderKeys = [];
  }

  exportSnapshot(
    queueKeys: string[],
    currentIndex: number
  ): ShuffleSnapshot | null {
    if (this.orderKeys.length === 0) return null;
    const currentKey =
      currentIndex >= 0 && currentIndex < queueKeys.length
        ? queueKeys[currentIndex]
        : null;
    const cursor = currentKey ? Math.max(0, this.orderKeys.indexOf(currentKey)) : 0;
    return {
      orderKeys: [...this.orderKeys],
      cursor,
    };
  }

  restoreSnapshot(
    snapshot: ShuffleSnapshot | null | undefined,
    queue: Track[],
    queueKeys: string[],
    currentIndex: number
  ): void {
    if (
      snapshot &&
      Array.isArray(snapshot.orderKeys) &&
      snapshot.orderKeys.length > 0
    ) {
      this.orderKeys = [...new Set(snapshot.orderKeys)];
      this.sync(queue, queueKeys, currentIndex);
      return;
    }
    this.orderKeys = [];
    this.sync(queue, queueKeys, currentIndex);
  }

  setRngForTest(rng: () => number): void {
    this.rng = rng;
  }

  private fisherYatesShuffle(items: string[]): string[] {
    const arr = [...items];
    for (let i = arr.length - 1; i > 0; i--) {
      const j = Math.floor(this.rng() * (i + 1));
      const tmp = arr[i];
      arr[i] = arr[j];
      arr[j] = tmp;
    }
    return arr;
  }

  /**
   * Synchronizes the deck with the current queue and playable set.
   * Preserves existing shuffled order for surviving items and randomly splices newly added items
   * after the current position so ongoing playback and previous history stay coherent.
   */
  sync(queue: Track[], queueKeys: string[], currentIndex: number): void {
    const playableKeys: string[] = [];
    const playableSet = new Set<string>();
    for (let i = 0; i < queue.length; i++) {
      if (queue[i].playable && queueKeys[i]) {
        playableKeys.push(queueKeys[i]);
        playableSet.add(queueKeys[i]);
      }
    }

    if (playableKeys.length === 0) {
      this.orderKeys = [];
      return;
    }

    const currentKey =
      currentIndex >= 0 && currentIndex < queueKeys.length
        ? queueKeys[currentIndex]
        : null;

    if (this.orderKeys.length === 0) {
      this.rebuild(playableKeys, currentKey);
      return;
    }

    // Keep surviving playable keys in their existing shuffled order
    const kept = this.orderKeys.filter((k) => playableSet.has(k));
    const keptSet = new Set(kept);
    const added = playableKeys.filter((k) => !keptSet.has(k));

    if (kept.length === 0) {
      this.rebuild(playableKeys, currentKey);
      return;
    }

    if (added.length > 0) {
      const curPos = currentKey ? kept.indexOf(currentKey) : -1;
      const insertBase = curPos >= 0 ? curPos + 1 : 0;
      const shuffledAdded = this.fisherYatesShuffle(added);
      for (const k of shuffledAdded) {
        const span = Math.max(1, kept.length - insertBase + 1);
        const pos = insertBase + Math.floor(this.rng() * span);
        kept.splice(pos, 0, k);
      }
    }

    this.orderKeys = kept;
  }

  /**
   * Synchronizes the deck and places `insertedKey` immediately after the current track,
   * preserving LIFO "Play Next" semantics consistently with sequential playback.
   */
  insertAfterCurrent(
    queue: Track[],
    queueKeys: string[],
    currentIndex: number,
    insertedKey: string
  ): void {
    this.sync(queue, queueKeys, currentIndex);
    const idxInDeck = this.orderKeys.indexOf(insertedKey);
    if (idxInDeck < 0) return;

    const currentKey =
      currentIndex >= 0 && currentIndex < queueKeys.length
        ? queueKeys[currentIndex]
        : null;
    if (!currentKey || currentKey === insertedKey) return;

    this.orderKeys.splice(idxInDeck, 1);
    const curPos = this.orderKeys.indexOf(currentKey);
    const targetPos = curPos >= 0 ? curPos + 1 : 0;
    this.orderKeys.splice(targetPos, 0, insertedKey);
  }

  private rebuild(playableKeys: string[], anchorKey: string | null): void {
    if (playableKeys.length <= 1) {
      this.orderKeys = [...playableKeys];
      return;
    }
    if (anchorKey && playableKeys.includes(anchorKey)) {
      const rest = this.fisherYatesShuffle(
        playableKeys.filter((k) => k !== anchorKey)
      );
      this.orderKeys = [anchorKey, ...rest];
    } else {
      this.orderKeys = this.fisherYatesShuffle(playableKeys);
    }
  }

  /**
   * Peeks the next/previous queue index in the deterministic shuffle order WITHOUT mutating order
   * unless the deck has not yet been initialized.
   */
  peek(
    queue: Track[],
    queueKeys: string[],
    currentIndex: number,
    direction: 1 | -1
  ): number {
    this.sync(queue, queueKeys, currentIndex);
    const len = this.orderKeys.length;
    if (len === 0) return -1;

    const currentKey =
      currentIndex >= 0 && currentIndex < queueKeys.length
        ? queueKeys[currentIndex]
        : null;
    const pos = currentKey ? this.orderKeys.indexOf(currentKey) : -1;

    let targetKey: string;
    if (pos < 0) {
      targetKey = direction === 1 ? this.orderKeys[0] : this.orderKeys[len - 1];
    } else {
      const nextPos = (pos + direction + len) % len;
      targetKey = this.orderKeys[nextPos];
    }
    return queueKeys.indexOf(targetKey);
  }

  /**
   * Advances or rewinds in shuffle order. When wrapping past the end of a full round,
   * starts a fresh shuffled round whose first track never repeats the track that just finished.
   */
  step(
    queue: Track[],
    queueKeys: string[],
    currentIndex: number,
    direction: 1 | -1
  ): number {
    this.sync(queue, queueKeys, currentIndex);
    const len = this.orderKeys.length;
    if (len === 0) return -1;
    if (len === 1) return queueKeys.indexOf(this.orderKeys[0]);

    const currentKey =
      currentIndex >= 0 && currentIndex < queueKeys.length
        ? queueKeys[currentIndex]
        : null;
    const pos = currentKey ? this.orderKeys.indexOf(currentKey) : -1;

    if (pos < 0) {
      const key = direction === 1 ? this.orderKeys[0] : this.orderKeys[len - 1];
      return queueKeys.indexOf(key);
    }

    const rawNext = pos + direction;
    if (rawNext >= 0 && rawNext < len) {
      return queueKeys.indexOf(this.orderKeys[rawNext]);
    }

    // Completed a full cycle -> reshuffle while avoiding immediate back-to-back repeat
    const fresh = this.fisherYatesShuffle(this.orderKeys);
    if (direction === 1 && fresh[0] === currentKey && fresh.length > 1) {
      const swapWith = 1 + Math.floor(this.rng() * (fresh.length - 1));
      const tmp = fresh[0];
      fresh[0] = fresh[swapWith];
      fresh[swapWith] = tmp;
    } else if (
      direction === -1 &&
      fresh[fresh.length - 1] === currentKey &&
      fresh.length > 1
    ) {
      const swapWith = Math.floor(this.rng() * (fresh.length - 1));
      const tmp = fresh[fresh.length - 1];
      fresh[fresh.length - 1] = fresh[swapWith];
      fresh[swapWith] = tmp;
    }
    this.orderKeys = fresh;

    const wrappedKey =
      direction === 1 ? this.orderKeys[0] : this.orderKeys[this.orderKeys.length - 1];
    return queueKeys.indexOf(wrappedKey);
  }
}
