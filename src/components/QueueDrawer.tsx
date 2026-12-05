import { Trash2, X } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { formatDurationMs } from "@/utils/format";

export function QueueDrawer() {
  const {
    queue,
    queueKeys,
    currentIndex,
    isPlaying,
    queueOpen,
    closeQueue,
    playIndex,
    removeFromQueue,
    clearQueue,
  } = usePlayerStore(
    useShallow((s) => ({
      queue: s.queue,
      queueKeys: s.queueKeys,
      currentIndex: s.currentIndex,
      isPlaying: s.isPlaying,
      queueOpen: s.queueOpen,
      closeQueue: s.closeQueue,
      playIndex: s.playIndex,
      removeFromQueue: s.removeFromQueue,
      clearQueue: s.clearQueue,
    }))
  );

  if (!queueOpen) return null;

  return (
    <>
      <div
        onClick={closeQueue}
        className="fixed top-[48px] left-0 right-0 bottom-[68px] z-30 bg-black/50"
      />
      <aside className="fixed top-[48px] right-0 bottom-[68px] z-30 w-[360px] max-w-[90vw] bg-surface border-l border-hairline flex flex-col overflow-hidden select-none">
        {/* Header */}
        <div className="h-12 px-5 flex items-center justify-between border-b border-hairline shrink-0">
          <div className="flex items-center gap-2.5">
            <span className="font-mono-num text-[10.5px] tracking-[0.14em] uppercase text-ink-secondary">
              PLAYBACK QUEUE
            </span>
            <span className="font-mono-num text-[11px] text-ink-muted">
              {String(queue.length).padStart(2, "0")}
            </span>
          </div>
          <div className="flex items-center gap-1">
            {queue.length > 0 && (
              <button
                type="button"
                onClick={clearQueue}
                aria-label="清空队列"
                className="px-2 py-1 rounded-control text-[11px] text-ink-secondary hover:text-signal hover:bg-white/[0.04] flex items-center gap-1 transition-colors"
              >
                <Trash2 className="w-3 h-3" />
                <span>清空</span>
              </button>
            )}
            <button
              type="button"
              onClick={closeQueue}
              aria-label="关闭队列"
              className="w-7 h-7 flex items-center justify-center rounded-control text-ink-secondary hover:text-ink-primary hover:bg-white/[0.05] transition-colors"
            >
              <X className="w-4 h-4" />
            </button>
          </div>
        </div>

        {/* Queue Rows */}
        <div className="flex-1 overflow-y-auto divide-y divide-faint">
          {queue.length === 0 ? (
            <div className="h-full flex items-center justify-center text-[12px] text-ink-muted">
              当前播放队列为空
            </div>
          ) : (
            queue.map((track, idx) => {
              const active = idx === currentIndex;
              const stableKey = queueKeys[idx] ?? `fallback-${track.id}-${idx}`;
              return (
                <div
                  key={stableKey}
                  onClick={() => void playIndex(idx, true)}
                  className={`group relative flex items-center gap-3 px-5 py-2.5 cursor-pointer transition-colors ${
                    active ? "bg-white/[0.035]" : "hover:bg-white/[0.025]"
                  }`}
                >
                  {active && (
                    <span className="absolute left-0 top-2 bottom-2 w-[2px] bg-signal" />
                  )}

                  <div className="w-5 flex items-center justify-center shrink-0">
                    {active ? (
                      <span
                        className={`w-[6px] h-[6px] rounded-full bg-signal ${
                          isPlaying ? "signal-pulse" : ""
                        }`}
                      />
                    ) : (
                      <span className="font-mono-num text-[10.5px] text-ink-muted">
                        {String(idx + 1).padStart(2, "0")}
                      </span>
                    )}
                  </div>

                  <div className="min-w-0 flex-1">
                    <div
                      className={`text-[12.5px] truncate ${
                        active
                          ? "text-ink-primary font-medium"
                          : "text-ink-primary/85"
                      }`}
                    >
                      {track.name}
                    </div>
                    <div className="text-[11px] text-ink-secondary truncate mt-0.5">
                      {track.artists.map((a) => a.name).join(" / ")}
                    </div>
                  </div>

                  <span className="font-mono-num text-[10.5px] text-ink-muted group-hover:hidden">
                    {formatDurationMs(track.durationMs)}
                  </span>

                  <button
                    type="button"
                    onClick={(e) => {
                      e.stopPropagation();
                      removeFromQueue(idx);
                    }}
                    aria-label="移出队列"
                    className="hidden group-hover:flex w-6 h-6 items-center justify-center rounded-control text-ink-secondary hover:text-signal transition-colors"
                  >
                    <X className="w-3.5 h-3.5" />
                  </button>
                </div>
              );
            })
          )}
        </div>
      </aside>
    </>
  );
}
