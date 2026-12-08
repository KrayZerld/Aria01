import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { GripVertical, Trash2, X } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { DjSparkleIcon } from "@/components/DjSparkleIcon";
import { useAnimatedPresence } from "@/hooks/useAnimatedPresence";
import { useOverlayStore } from "@/stores/useOverlayStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { formatDurationMs } from "@/utils/format";
import { computeVirtualWindow } from "@/utils/virtualWindow";

const QUEUE_ROW_HEIGHT = 56;
const QUEUE_VIRTUALIZE_THRESHOLD = 80;
const QUEUE_OVERSCAN = 10;
const AUTO_SCROLL_EDGE_PX = 48;
const AUTO_SCROLL_MAX_STEP_PX = 14;

interface DragOverlayState {
  top: number;
  left: number;
  width: number;
}

export function QueueDrawer() {
  const {
    queue,
    queueKeys,
    currentIndex,
    isPlaying,
    djPicks,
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
      djPicks: s.djPicks,
      playIndex: s.playIndex,
      reorderQueue: s.reorderQueue,
      removeFromQueue: s.removeFromQueue,
      clearQueue: s.clearQueue,
    }))
  );
  const { queueOpen, closeQueue } = useOverlayStore(
    useShallow((s) => ({
      queueOpen: s.queueOpen,
      closeQueue: s.closeQueue,
    }))
  );
  const { shouldRender, visible } = useAnimatedPresence(queueOpen, 220);

  const scrollRef = useRef<HTMLDivElement | null>(null);
  const activeRowRef = useRef<HTMLDivElement | null>(null);
  const [dragIndex, setDragIndex] = useState<number | null>(null);
  const [dragOverIndex, setDragOverIndex] = useState<number | null>(null);
  const [dragOverlay, setDragOverlay] = useState<DragOverlayState | null>(null);

  const dragIndexRef = useRef<number | null>(null);
  const dragOverIndexRef = useRef<number | null>(null);
  const activePointerIdRef = useRef<number | null>(null);
  const pointerYRef = useRef(0);
  const pointerOffsetYRef = useRef(QUEUE_ROW_HEIGHT / 2);
  const justDraggedRef = useRef(false);

  const shouldVirtualize = queue.length > QUEUE_VIRTUALIZE_THRESHOLD;
  const [windowRange, setWindowRange] = useState<[number, number]>([
    0,
    Math.min(queue.length, 40),
  ]);

  const computeTargetIndex = useCallback((clientY: number, itemCount: number): number => {
    const scrollEl = scrollRef.current;
    if (!scrollEl || itemCount <= 1) return 0;
    const rect = scrollEl.getBoundingClientRect();
    const contentY = clientY - rect.top + scrollEl.scrollTop;
    return Math.max(0, Math.min(itemCount - 1, Math.floor(contentY / QUEUE_ROW_HEIGHT)));
  }, []);

  const resetDrag = useCallback(() => {
    const scrollEl = scrollRef.current;
    const pointerId = activePointerIdRef.current;
    if (scrollEl && pointerId !== null) {
      try {
        if (scrollEl.hasPointerCapture(pointerId)) {
          scrollEl.releasePointerCapture(pointerId);
        }
      } catch {
        // Ignore if element is already detached
      }
    }
    activePointerIdRef.current = null;
    dragIndexRef.current = null;
    dragOverIndexRef.current = null;
    setDragIndex(null);
    setDragOverIndex(null);
    setDragOverlay(null);
  }, []);

  useEffect(() => {
    if (!queueOpen) {
      resetDrag();
      return;
    }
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
      const win = computeVirtualWindow({
        itemCount: queue.length,
        rowHeight: QUEUE_ROW_HEIGHT,
        overscan: QUEUE_OVERSCAN,
        visibleTop: scrollEl.scrollTop,
        viewportHeight: scrollEl.clientHeight || 600,
        threshold: QUEUE_VIRTUALIZE_THRESHOLD,
      });
      setWindowRange((prev) =>
        prev[0] === win.startIndex && prev[1] === win.endIndex
          ? prev
          : [win.startIndex, win.endIndex]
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
  }, [queueOpen, shouldVirtualize, queue, resetDrag]);

  // Cancel active drag if the queue shrinks underneath the dragged index
  useEffect(() => {
    if (dragIndex !== null && dragIndex >= queue.length) {
      resetDrag();
    }
  }, [dragIndex, queue.length, resetDrag]);

  const latestCurrentIndexRef = useRef(currentIndex);
  const latestQueueLengthRef = useRef(queue.length);
  const latestShouldVirtualizeRef = useRef(shouldVirtualize);
  latestCurrentIndexRef.current = currentIndex;
  latestQueueLengthRef.current = queue.length;
  latestShouldVirtualizeRef.current = shouldVirtualize;

  // Pointer-event drag lifecycle (immune to WebView2 native DnD interception & virtualization unmounts)
  useEffect(() => {
    if (dragIndex === null) return;

    const prevCursor = document.body.style.cursor;
    document.body.style.cursor = "grabbing";

    let rafId: number | null = null;

    const updateTargetFromPointer = (clientY: number) => {
      const scrollEl = scrollRef.current;
      const count = latestQueueLengthRef.current;
      const targetIdx = computeTargetIndex(clientY, count);
      if (dragOverIndexRef.current !== targetIdx) {
        dragOverIndexRef.current = targetIdx;
        setDragOverIndex(targetIdx);
      }
      if (scrollEl) {
        const rect = scrollEl.getBoundingClientRect();
        const clampedTop = Math.max(
          rect.top - 8,
          Math.min(
            rect.bottom - QUEUE_ROW_HEIGHT + 8,
            clientY - pointerOffsetYRef.current
          )
        );
        setDragOverlay({
          top: clampedTop,
          left: rect.left,
          width: rect.width,
        });
      }
    };

    const autoScrollStep = () => {
      rafId = null;
      if (dragIndexRef.current === null) return;
      const scrollEl = scrollRef.current;
      if (scrollEl) {
        const rect = scrollEl.getBoundingClientRect();
        const y = pointerYRef.current;
        let delta = 0;
        if (y < rect.top + AUTO_SCROLL_EDGE_PX) {
          const ratio = Math.min(1, (rect.top + AUTO_SCROLL_EDGE_PX - y) / AUTO_SCROLL_EDGE_PX);
          delta = -Math.max(2, Math.round(ratio * AUTO_SCROLL_MAX_STEP_PX));
        } else if (y > rect.bottom - AUTO_SCROLL_EDGE_PX) {
          const ratio = Math.min(1, (y - (rect.bottom - AUTO_SCROLL_EDGE_PX)) / AUTO_SCROLL_EDGE_PX);
          delta = Math.max(2, Math.round(ratio * AUTO_SCROLL_MAX_STEP_PX));
        }
        if (delta !== 0) {
          const prevTop = scrollEl.scrollTop;
          scrollEl.scrollTop = Math.max(
            0,
            Math.min(scrollEl.scrollHeight - scrollEl.clientHeight, prevTop + delta)
          );
          if (scrollEl.scrollTop !== prevTop) {
            const targetIdx = computeTargetIndex(y, latestQueueLengthRef.current);
            if (dragOverIndexRef.current !== targetIdx) {
              dragOverIndexRef.current = targetIdx;
              setDragOverIndex(targetIdx);
            }
          }
        }
      }
      rafId = window.requestAnimationFrame(autoScrollStep);
    };

    rafId = window.requestAnimationFrame(autoScrollStep);

    const handlePointerMove = (e: PointerEvent) => {
      if (activePointerIdRef.current !== null && e.pointerId !== activePointerIdRef.current) {
        return;
      }
      pointerYRef.current = e.clientY;
      updateTargetFromPointer(e.clientY);
    };

    const finishDrag = (commit: boolean, e?: PointerEvent) => {
      if (
        e &&
        activePointerIdRef.current !== null &&
        e.pointerId !== activePointerIdRef.current
      ) {
        return;
      }
      const fromIdx = dragIndexRef.current;
      const toIdx =
        commit && e
          ? computeTargetIndex(e.clientY, latestQueueLengthRef.current)
          : dragOverIndexRef.current;

      if (commit && fromIdx !== null && toIdx !== null && fromIdx !== toIdx) {
        reorderQueue(fromIdx, toIdx);
      }

      justDraggedRef.current = true;
      window.setTimeout(() => {
        justDraggedRef.current = false;
      }, 80);
      resetDrag();
    };

    const handlePointerUp = (e: PointerEvent) => finishDrag(true, e);
    const handlePointerCancel = (e: PointerEvent) => finishDrag(false, e);
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        finishDrag(false);
      }
    };

    window.addEventListener("pointermove", handlePointerMove);
    window.addEventListener("pointerup", handlePointerUp);
    window.addEventListener("pointercancel", handlePointerCancel);
    window.addEventListener("keydown", handleKeyDown, true);

    return () => {
      document.body.style.cursor = prevCursor;
      if (rafId !== null) window.cancelAnimationFrame(rafId);
      window.removeEventListener("pointermove", handlePointerMove);
      window.removeEventListener("pointerup", handlePointerUp);
      window.removeEventListener("pointercancel", handlePointerCancel);
      window.removeEventListener("keydown", handleKeyDown, true);
    };
  }, [dragIndex, computeTargetIndex, reorderQueue, resetDrag]);

  // Center the currently playing track ONLY when opening the queue drawer
  useEffect(() => {
    if (!queueOpen) return;
    const idx = latestCurrentIndexRef.current;
    if (idx < 0) return;

    const raf = window.requestAnimationFrame(() => {
      if (latestShouldVirtualizeRef.current && scrollRef.current) {
        const container = scrollRef.current;
        const targetTop =
          idx * QUEUE_ROW_HEIGHT -
          container.clientHeight / 2 +
          QUEUE_ROW_HEIGHT / 2;
        container.scrollTop = Math.max(0, targetTop);
        const win = computeVirtualWindow({
          itemCount: latestQueueLengthRef.current,
          rowHeight: QUEUE_ROW_HEIGHT,
          overscan: QUEUE_OVERSCAN,
          visibleTop: container.scrollTop,
          viewportHeight: container.clientHeight || 600,
          threshold: QUEUE_VIRTUALIZE_THRESHOLD,
        });
        setWindowRange([win.startIndex, win.endIndex]);
      } else {
        activeRowRef.current?.scrollIntoView({
          block: "center",
          behavior: "auto",
        });
      }
    });
    return () => window.cancelAnimationFrame(raf);
  }, [queueOpen]);

  if (!shouldRender) return null;

  const [startIdx, endIdx] = shouldVirtualize
    ? [
        Math.min(windowRange[0], queue.length),
        Math.min(windowRange[1], queue.length),
      ]
    : [0, queue.length];
  const topPadPx = startIdx * QUEUE_ROW_HEIGHT;
  const bottomPadPx = Math.max(0, (queue.length - endIdx) * QUEUE_ROW_HEIGHT);
  const visibleQueue = queue.slice(startIdx, endIdx);
  const draggedTrack =
    dragIndex !== null && dragIndex >= 0 && dragIndex < queue.length
      ? queue[dragIndex]
      : null;

  const handleGripPointerDown = (
    idx: number,
    e: ReactPointerEvent<HTMLDivElement>
  ) => {
    if (e.button !== 0 || queue.length <= 1) return;
    e.preventDefault();
    e.stopPropagation();

    const rowEl = e.currentTarget.closest("[data-queue-row]") as HTMLElement | null;
    const rowRect = rowEl?.getBoundingClientRect();
    const scrollRect = scrollRef.current?.getBoundingClientRect();
    const offsetY = rowRect
      ? Math.max(0, Math.min(QUEUE_ROW_HEIGHT, e.clientY - rowRect.top))
      : QUEUE_ROW_HEIGHT / 2;

    activePointerIdRef.current = e.pointerId;
    pointerYRef.current = e.clientY;
    pointerOffsetYRef.current = offsetY;
    dragIndexRef.current = idx;
    dragOverIndexRef.current = idx;

    try {
      scrollRef.current?.setPointerCapture(e.pointerId);
    } catch {
      // Fallback to window pointer listeners if capture is unavailable
    }

    setDragIndex(idx);
    setDragOverIndex(idx);
    if (scrollRect) {
      const clampedTop = Math.max(
        scrollRect.top - 8,
        Math.min(
          scrollRect.bottom - QUEUE_ROW_HEIGHT + 8,
          e.clientY - offsetY
        )
      );
      setDragOverlay({
        top: clampedTop,
        left: scrollRect.left,
        width: scrollRect.width,
      });
    }
  };

  return (
    <>
      <div
        onClick={closeQueue}
        className={`fixed top-[var(--masthead-h)] left-0 right-0 bottom-[var(--console-h)] z-[35] bg-black/50 transition-opacity duration-[220ms] ease-[cubic-bezier(0.22,1,0.36,1)] ${
          visible ? "opacity-100" : "opacity-0 pointer-events-none"
        }`}
      />
      <aside
        className={`fixed top-[var(--masthead-h)] right-0 bottom-[var(--console-h)] z-[35] w-[360px] xl:w-[400px] 2xl:w-[432px] max-w-[90vw] bg-surface border-l border-hairline flex flex-col overflow-hidden select-none transition-transform duration-[220ms] ease-[cubic-bezier(0.22,1,0.36,1)] ${
          visible ? "translate-x-0" : "translate-x-full pointer-events-none"
        }`}
      >
        {/* Header */}
        <div className="h-12 px-5 flex items-center justify-between border-b border-hairline shrink-0">
          <div className="flex items-center gap-2.5">
            <span className="font-mono-num text-micro tracking-[0.14em] uppercase text-ink-secondary">
              PLAYBACK QUEUE
            </span>
            <span className="font-mono-num text-caption text-ink-muted">
              {String(queue.length).padStart(2, "0")}
            </span>
          </div>
          <div className="flex items-center gap-1">
            {queue.length > 0 && (
              <button
                type="button"
                onClick={clearQueue}
                aria-label="清空队列"
                data-tooltip="清空播放队列"
                data-tooltip-side="bottom"
                className="px-2 py-1 rounded-control text-caption text-ink-secondary hover:text-signal hover:bg-white/[0.04] flex items-center gap-1 transition-colors"
              >
                <Trash2 className="w-3 h-3" />
                <span>清空</span>
              </button>
            )}
            <button
              type="button"
              onClick={closeQueue}
              aria-label="关闭队列"
              data-tooltip="关闭队列"
              data-tooltip-kbd="Esc"
              data-tooltip-side="bottom"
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
            <div className="h-full flex items-center justify-center text-body-sm text-ink-muted">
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
                const djPick = djPicks[String(track.id)];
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
                    data-queue-row
                    ref={active ? activeRowRef : null}
                    onClick={() => {
                      if (justDraggedRef.current || dragIndexRef.current !== null) return;
                      // Do not switch tracks when the user just dragged to select title/artist text
                      if (window.getSelection()?.toString()) return;
                      void playIndex(idx, true);
                    }}
                    className={`group relative h-[56px] flex items-center gap-3 px-4 transition-colors ${
                      dragIndex !== null ? "cursor-grabbing" : "cursor-pointer"
                    } ${
                      active ? "bg-white/[0.035]" : "hover:bg-white/[0.025]"
                    } ${isDraggingRow ? "opacity-35 bg-white/[0.02]" : ""}`}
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

                    <div
                      onPointerDown={(e) => handleGripPointerDown(idx, e)}
                      onClick={(e) => e.stopPropagation()}
                      data-tooltip="按住拖拽排序"
                      data-tooltip-side="left"
                      className="w-5 h-7 flex items-center justify-center shrink-0 touch-none cursor-grab active:cursor-grabbing"
                    >
                      <GripVertical className="w-3.5 h-3.5 text-ink-muted hidden group-hover:block" />
                      {active ? (
                        <span
                          className={`w-[6px] h-[6px] rounded-full bg-signal group-hover:hidden ${
                            isPlaying ? "signal-pulse" : ""
                          }`}
                        />
                      ) : (
                        <span className="font-mono-num text-micro text-ink-muted group-hover:hidden">
                          {String(idx + 1).padStart(2, "0")}
                        </span>
                      )}
                    </div>

                    <div
                      className={`min-w-0 flex-1 ${
                        dragIndex !== null ? "select-none" : "select-text"
                      }`}
                    >
                      <div className="flex items-center gap-1.5 min-w-0">
                        <div
                          className={`text-body truncate ${
                            active
                              ? "text-ink-primary font-medium"
                              : "text-ink-primary/85"
                          }`}
                        >
                          {track.name}
                        </div>
                        {djPick && (
                          <span
                            data-tooltip={djPick.reason || "星霓喵选曲"}
                            aria-label={djPick.reason || "星霓喵选曲"}
                            className="shrink-0 inline-flex items-center justify-center text-signal select-none"
                          >
                            <DjSparkleIcon className="w-[17px] h-[17px]" />
                          </span>
                        )}
                      </div>
                      <div className="text-caption text-ink-secondary truncate mt-0.5">
                        {track.artists.map((a) => a.name).join(" / ")}
                      </div>
                    </div>

                    <span className="font-mono-num text-micro text-ink-muted group-hover:hidden">
                      {formatDurationMs(track.durationMs)}
                    </span>

                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        removeFromQueue(idx);
                      }}
                      aria-label="移出队列"
                      data-tooltip="移出队列"
                      data-tooltip-side="left"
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

      {/* Clean Floating Drag Row Preview (Zero Browser Translucent Ghost) */}
      {draggedTrack && dragOverlay && (
        <div
          aria-hidden="true"
          className="pointer-events-none fixed z-[45] h-[56px] px-4 flex items-center gap-3 bg-elevated/95 border border-strong shadow-[0_14px_36px_rgba(0,0,0,0.65)] backdrop-blur-sm select-none"
          style={{
            left: dragOverlay.left,
            width: dragOverlay.width,
            top: dragOverlay.top,
          }}
        >
          <div className="w-5 h-7 flex items-center justify-center shrink-0 text-signal">
            <GripVertical className="w-3.5 h-3.5" />
          </div>
          <div className="min-w-0 flex-1">
            <div className="text-body font-medium text-ink-primary truncate">
              {draggedTrack.name}
            </div>
            <div className="text-caption text-ink-secondary truncate mt-0.5">
              {draggedTrack.artists.map((a) => a.name).join(" / ")}
            </div>
          </div>
          <span className="font-mono-num text-micro text-ink-muted shrink-0">
            {formatDurationMs(draggedTrack.durationMs)}
          </span>
        </div>
      )}
    </>
  );
}
