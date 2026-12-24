import {
  createSingleQueueKey,
  reorderQueueItems,
} from "@/stores/player/queueActions";
import type { PreloadController } from "@/stores/player/preload";
import type { ShuffleDeck } from "@/stores/player/shuffle";
import type { PlayMode, Track } from "@/types/music";

export interface QueueSliceState {
  queue: Track[];
  queueKeys: string[];
  currentIndex: number;
  isPlaying: boolean;
  playMode: PlayMode;
}

export interface QueueMutationDeps {
  getState: () => QueueSliceState;
  setState: (
    patch: Partial<Pick<QueueSliceState, "queue" | "queueKeys" | "currentIndex">>
  ) => void;
  preloader: PreloadController;
  shuffleDeck: ShuffleDeck;
  showToast: (msg: string) => void;
  persistSession: (immediate?: boolean) => void;
  playTrackFromList: (tracks: Track[], index: number) => Promise<void>;
  playIndex: (index: number, autoPlay?: boolean, skipGuard?: number) => Promise<void>;
  stopAndClearActiveTrack: (
    nextQueue: Track[],
    nextKeys: string[],
    resetFm: boolean
  ) => void;
}

export function createQueueMutators(deps: QueueMutationDeps) {
  return {
    insertNextInQueue: (track: Track) => {
      if (!track.playable) {
        deps.showToast("该曲目因版权限制暂不可播放");
        return;
      }
      const state = deps.getState();
      if (state.queue.length === 0 || state.currentIndex < 0) {
        void deps.playTrackFromList([track], 0);
        return;
      }
      const insertAt = Math.min(state.currentIndex + 1, state.queue.length);
      const nextQueue = [...state.queue];
      const nextKeys = [...state.queueKeys];
      const insertedKey = createSingleQueueKey(track);
      nextQueue.splice(insertAt, 0, track);
      nextKeys.splice(insertAt, 0, insertedKey);
      deps.preloader.clear();
      if (state.playMode === "shuffle") {
        deps.shuffleDeck.insertAfterCurrent(
          nextQueue,
          nextKeys,
          state.currentIndex,
          insertedKey
        );
      }
      deps.setState({ queue: nextQueue, queueKeys: nextKeys });
      deps.showToast(`已设为下一首播放：${track.name}`);
      deps.persistSession(true);
    },

    appendToQueue: (track: Track) => {
      if (!track.playable) {
        deps.showToast("该曲目因版权限制暂不可播放");
        return;
      }
      const state = deps.getState();
      if (state.queue.length === 0 || state.currentIndex < 0) {
        void deps.playTrackFromList([track], 0);
        return;
      }
      const nextQueue = [...state.queue, track];
      const nextKeys = [...state.queueKeys, createSingleQueueKey(track)];
      if (state.playMode === "shuffle") {
        deps.shuffleDeck.sync(nextQueue, nextKeys, state.currentIndex);
      }
      deps.preloader.clear();
      deps.setState({ queue: nextQueue, queueKeys: nextKeys });
      deps.showToast(`已加入播放队列：${track.name}`);
      deps.persistSession(true);
    },

    reorderQueue: (fromIndex: number, toIndex: number) => {
      const state = deps.getState();
      const reordered = reorderQueueItems(
        state.queue,
        state.queueKeys,
        state.currentIndex,
        fromIndex,
        toIndex
      );
      if (!reordered) return;
      deps.preloader.clear();
      deps.setState(reordered);
      deps.persistSession(true);
    },

    removeFromQueue: (index: number) => {
      const state = deps.getState();
      if (index < 0 || index >= state.queue.length) return;
      const nextQueue = state.queue.filter((_, i) => i !== index);
      const nextKeys = state.queueKeys.filter((_, i) => i !== index);
      deps.preloader.clear();

      if (nextQueue.length === 0) {
        deps.stopAndClearActiveTrack([], [], true);
      } else if (index === state.currentIndex) {
        const hasPlayableRemaining = nextQueue.some((t) => t.playable);
        if (!hasPlayableRemaining) {
          deps.stopAndClearActiveTrack(nextQueue, nextKeys, false);
        } else {
          const nextIdx = Math.min(index, nextQueue.length - 1);
          deps.setState({ queue: nextQueue, queueKeys: nextKeys });
          if (state.playMode === "shuffle") {
            deps.shuffleDeck.sync(nextQueue, nextKeys, nextIdx);
          }
          void deps.playIndex(nextIdx, state.isPlaying, 0);
        }
      } else {
        const adjusted =
          index < state.currentIndex
            ? state.currentIndex - 1
            : state.currentIndex;
        if (state.playMode === "shuffle") {
          deps.shuffleDeck.sync(nextQueue, nextKeys, adjusted);
        }
        deps.setState({
          queue: nextQueue,
          queueKeys: nextKeys,
          currentIndex: adjusted,
        });
      }
      deps.persistSession(true);
    },
  };
}
