import { useEffect, useRef, useState } from "react";
import { GripVertical, Trash2, X } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { formatDurationMs } from "@/utils/format";

const QUEUE_ROW_HEIGHT = 56;
const QUEUE_VIRTUALIZE_THRESHOLD = 80;
const QUEUE_OVERSCAN = 10;

export function QueueDrawer() {
  const {
    queue,
    queueKeys,
    currentIndex,
    isPlaying,
    queueOpen,
    closeQueue,
    playIndex,
    reorderQueue,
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
      reorderQueue: s.reorderQueue,
      removeFromQueue: s.removeFromQueue,
      clearQueue: s.clearQueue,
    }))
  );

  const scrollRef = useRef<HTMLDivElement | null>(null);
  const activeRowRef = useRef<HTMLDivElement | null>(null);
  const [dragIndex, setDragIndex] = useState<number | null>(null);
  const [dragOverIndex, setDragOverIndex] = useState<number | null>(null);

  const shouldVirtualize = queue.length > QUEUE_VIRTUALIZE_THRESHOLD;
  const [windowRange, setWindowRange] = useState<[number, number]>([
    0,
    Math.min(queue.length, 40),
  ]);

  useEffect(() => {
    if (!queueOpen) return;
    if (!shouldVirtualize) {
      setWindowRange([0, queue.length]);
      return;
    }

    const scrollEl = scrollRef.current;
    if (!scrollEl) {
      setWindowRange([0, Math.min(queue.length, 40)]);
      return;
    }

    let rafId: number | null = null;
    const computeRange = () => {
      const top = scrollEl.scrollTop;
      const height = scrollEl.clientHeight || 600;
      const start = Math.max(
        0,
        Math.floor(top / QUEUE_ROW_HEIGHT) - QUEUE_OVERSCAN
      );
      const end = Math.min(
        queue.length,
        Math.ceil((top + height) / QUEUE_ROW_HEIGHT) + QUEUE_OVERSCAN
      );
      setWindowRange((prev) =>
        prev[0] === start && prev[1] === end ? prev : [start, end]
      );
    };

    const scheduleCompute = () => {
      if (rafId !== null) return;
      rafId = window.requestAnimationFrame(() => {
        rafId = null;
        computeRange();
      });
    };

    computeRange();
    scrollEl.addEventListener("scroll", scheduleCompute, { passive: true });
    window.addEventListener("resize", scheduleCompute);
    return () => {
      if (rafId !== null) window.cancelAnimationFrame(rafId);
      scrollEl.removeEventListener("scroll", scheduleCompute);
      window.removeEventListener("resize", scheduleCompute);
    };
  }, [queueOpen, shouldVirtualize, queue.length]);

  // Center the currently playing track when opening the queue drawer
  useEffect(() => {
    if (!queueOpen || currentIndex < 0) return;
    const raf = window.requestAnimationFrame(() => {
      if (shouldVirtualize && scrollRef.current) {
        const container = scrollRef.current;
        const targetTop =
          currentIndex * QUEUE_ROW_HEIGHT -
          container.clientHeight / 2 +
          QUEUE_ROW_HEIGHT / 2;
        container.scrollTop = Math.max(0, targetTop);
        const start = Math.max(
          0,
          Math.floor(container.scrollTop / QUEUE_ROW_HEIGHT) - QUEUE_OVERSCAN
        );
        const end = Math.min(
          queue.length,
          Math.ceil(
            (container.scrollTop + (container.clientHeight || 600)) /
              QUEUE_ROW_HEIGHT
          ) + QUEUE_OVERSCAN
        );
        setWindowRange([start, end]);
      } else {
        activeRowRef.current?.scrollIntoView({
          block: "center",
          behavior: "auto",
        });
      }
    });
    return () => window.cancelAnimationFrame(raf);
  }, [queueOpen, currentIndex, shouldVirtualize, queue.length]);

  if (!queueOpen) return null;

  const [startIdx, endIdx] = shouldVirtualize
    ? [
        Math.min(windowRange[0], queue.length),
        Math.min(windowRange[1], queue.length),
      ]
    : [0, queue.length];
  const topPadPx = startIdx * QUEUE_ROW_HEIGHT;
  const bottomPadPx = Math.max(0, (queue.length - endIdx) * QUEUE_ROW_HEIGHT);
  const visibleQueue = queue.slice(startIdx, endIdx);

  const resetDrag = () => {
    setDragIndex(null);
    setDragOverIndex(null);
  };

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
        <div
          ref={scrollRef}
          className="flex-1 overflow-y-auto divide-y divide-faint"
        >
          {queue.length === 0 ? (
            <div className="h-full flex items-center justify-center text-[12px] text-ink-muted">
              当前播放队列为空
            </div>
          ) : (
            <>
              {topPadPx > 0 && (
                <div style={{ height: topPadPx }} aria-hidden="true" />
              )}
              {visibleQueue.map((track, localIdx) => {
                const idx = startIdx + localIdx;
                const active = idx === currentIndex;
                const stableKey =
                  queueKeys[idx] ?? `fallback-${track.id}-${idx}`;
                const isDraggingRow = dragIndex === idx;
                const isDropTarget =
                  dragOverIndex === idx &&
                  dragIndex !== null &&
                  dragIndex !== idx;
                const dropIndicatorTop =
                  isDropTarget && dragIndex !== null && dragIndex > idx;
                const dropIndicatorBottom =
                  isDropTarget && dragIndex !== null && dragIndex < idx;

                return (
                  <div
                    key={stableKey}
                    ref={active ? activeRowRef : null}
                    draggable
                    onDragStart={(e) => {
                      setDragIndex(idx);
                      e.dataTransfer.effectAllowed = "move";
                      e.dataTransfer.setData("text/plain", String(idx));
                    }}
                    onDragOver={(e) => {
                      e.preventDefault();
                      e.dataTransfer.dropEffect = "move";
                      if (dragOverIndex !== idx) {
                        setDragOverIndex(idx);
                      }
                    }}
                    onDrop={(e) => {
                      e.preventDefault();
                      if (dragIndex !== null && dragIndex !== idx) {
                        reorderQueue(dragIndex, idx);
                      }
                      resetDrag();
                    }}
                    onDragEnd={resetDrag}
                    onClick={() => void playIndex(idx, true)}
                    className={`group relative h-[56px] flex items-center gap-3 px-4 cursor-pointer transition-colors ${
                      active ? "bg-white/[0.035]" : "hover:bg-white/[0.025]"
                    } ${isDraggingRow ? "opacity-40" : ""}`}
                  >
                    {dropIndicatorTop && (
                      <span className="pointer-events-none absolute top-0 left-3 right-3 h-[2px] bg-signal z-10" />
                    )}
                    {dropIndicatorBottom && (
                      <span className="pointer-events-none absolute bottom-0 left-3 right-3 h-[2px] bg-signal z-10" />
                    )}

                    {active && (
                      <span className="absolute left-0 top-2 bottom-2 w-[2px] bg-signal" />
                    )}

                    <div className="w-5 flex items-center justify-center shrink-0">
                      <GripVertical className="w-3.5 h-3.5 text-ink-muted hidden group-hover:block cursor-grab active:cursor-grabbing" />
                      {active ? (
                        <span
                          className={`w-[6px] h-[6px] rounded-full bg-signal group-hover:hidden ${
                            isPlaying ? "signal-pulse" : ""
                          }`}
                        />
                      ) : (
                        <span className="font-mono-num text-[10.5px] text-ink-muted group-hover:hidden">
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
              })}
              {bottomPadPx > 0 && (
                <div style={{ height: bottomPadPx }} aria-hidden="true" />
              )}
            </>
          )}
        </div>
      </aside>
    </>
  );
}
