import { useEffect, useRef, useState } from "react";
import { Heart, ListPlus, ListStart, Pause, Play, Plus, Trash2 } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { useAuthStore } from "@/stores/useAuthStore";
import { useLocalLibraryStore } from "@/stores/useLocalLibraryStore";
import { useNavStore } from "@/stores/useNavStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import type { QualityLevel, Track } from "@/types/music";
import { formatDurationMs } from "@/utils/format";
import { computeVirtualWindow } from "@/utils/virtualWindow";

const ROW_HEIGHT = 56;
const VIRTUALIZE_THRESHOLD = 80;
const OVERSCAN = 12;

interface TrackTableProps {
  tracks: Track[];
  emptyText?: string;
  onRemoveTrack?: (track: Track) => void;
}

function qualitySpecTag(level: QualityLevel): { label: string; highRes: boolean } {
  switch (level) {
    case "hires":
      return { label: "HR", highRes: true };
    case "lossless":
      return { label: "SQ", highRes: true };
    case "exhigh":
      return { label: "HQ", highRes: false };
    case "standard":
      return { label: "STD", highRes: false };
  }
}

export function TrackTable({
  tracks,
  emptyText = "暂无曲目",
  onRemoveTrack,
}: TrackTableProps) {
  const {
    currentTrackId,
    isPlaying,
    playTrackFromList,
    togglePlay,
    insertNextInQueue,
    appendToQueue,
  } = usePlayerStore(
    useShallow((s) => ({
      currentTrackId: s.currentTrack?.id ?? null,
      isPlaying: s.isPlaying,
      playTrackFromList: s.playTrackFromList,
      togglePlay: s.togglePlay,
      insertNextInQueue: s.insertNextInQueue,
      appendToQueue: s.appendToQueue,
    }))
  );
  const { likedIds, toggleLikeTrack } = useAuthStore(
    useShallow((s) => ({
      likedIds: s.likedIds,
      toggleLikeTrack: s.toggleLikeTrack,
    }))
  );
  const openAddToPlaylist = useLocalLibraryStore((s) => s.openAddToPlaylist);
  const navigate = useNavStore((s) => s.navigate);

  const listRef = useRef<HTMLDivElement | null>(null);
  const shouldVirtualize = tracks.length > VIRTUALIZE_THRESHOLD;
  const [windowRange, setWindowRange] = useState<[number, number]>([
    0,
    Math.min(tracks.length, 60),
  ]);

  // Lightweight zero-dependency windowing bound to the scrolling <main> container
  useEffect(() => {
    if (!shouldVirtualize) {
      setWindowRange([0, tracks.length]);
      return;
    }

    const listEl = listRef.current;
    const scrollEl = listEl?.closest("main");
    if (!listEl || !scrollEl) {
      setWindowRange([0, tracks.length]);
      return;
    }

    let rafId: number | null = null;

    const computeRange = () => {
      const scrollRect = scrollEl.getBoundingClientRect();
      const listRect = listEl.getBoundingClientRect();
      const visibleTop = Math.max(0, scrollRect.top - listRect.top);

      const win = computeVirtualWindow({
        itemCount: tracks.length,
        rowHeight: ROW_HEIGHT,
        overscan: OVERSCAN,
        visibleTop,
        viewportHeight: scrollRect.height,
        threshold: VIRTUALIZE_THRESHOLD,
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
  }, [shouldVirtualize, tracks]);

  if (tracks.length === 0) {
    return (
      <div className="py-16 text-center text-body-md text-ink-muted">
        {emptyText}
      </div>
    );
  }

  const [startIdx, endIdx] = shouldVirtualize
    ? [
        Math.min(windowRange[0], tracks.length),
        Math.min(windowRange[1], tracks.length),
      ]
    : [0, tracks.length];

  const topPadPx = startIdx * ROW_HEIGHT;
  const bottomPadPx = Math.max(0, (tracks.length - endIdx) * ROW_HEIGHT);
  const visibleTracks = tracks.slice(startIdx, endIdx);

  return (
    <div className="w-full">
      {/* Swiss Grid Sticky Header */}
      <div className="sticky top-0 z-10 grid grid-cols-[44px_minmax(0,1.5fr)_minmax(0,1fr)_64px_164px] xl:grid-cols-[48px_minmax(0,1.65fr)_minmax(0,1fr)_76px_184px] items-center h-9 px-3 bg-canvas/95 backdrop-blur-sm border-b border-hairline text-caption font-medium tracking-[0.06em] text-ink-muted select-none">
        <div className="text-center font-mono-num">#</div>
        <div className="pr-4">曲目</div>
        <div className="pr-4">专辑</div>
        <div className="text-center">规格</div>
        <div className="text-right">时长</div>
      </div>

      {/* Architectural Hairline Track Rows */}
      <div ref={listRef} className="divide-y divide-faint">
        {topPadPx > 0 && <div style={{ height: topPadPx }} aria-hidden="true" />}

        {visibleTracks.map((track, localIdx) => {
          const idx = startIdx + localIdx;
          const isCurrent = currentTrackId === track.id;
          const isLiked = likedIds.has(track.id);
          const spec = qualitySpecTag(track.maxQuality);

          const handleRowClick = () => {
            if (!track.playable) return;
            if (isCurrent) {
              void togglePlay();
            } else {
              void playTrackFromList(tracks, idx);
            }
          };

          return (
            <div
              key={`${track.id}-${idx}`}
              onClick={handleRowClick}
              className={`group relative grid grid-cols-[44px_minmax(0,1.5fr)_minmax(0,1fr)_64px_164px] xl:grid-cols-[48px_minmax(0,1.65fr)_minmax(0,1fr)_76px_184px] items-center h-[56px] px-3 transition-colors ${
                !track.playable
                  ? "opacity-35 cursor-not-allowed"
                  : isCurrent
                    ? "bg-white/[0.035] cursor-pointer"
                    : "hover:bg-white/[0.025] cursor-pointer"
              }`}
            >
              {/* Swiss Signal Active Rail */}
              {isCurrent && (
                <span className="absolute left-0 top-2 bottom-2 w-[2px] bg-signal" />
              )}

              {/* Index / Active Signal Dot / Hover Transport */}
              <div className="flex items-center justify-center select-none">
                {isCurrent ? (
                  <>
                    <span
                      className={`w-[6px] h-[6px] rounded-full bg-signal group-hover:hidden ${
                        isPlaying ? "signal-pulse" : ""
                      }`}
                    />
                    {isPlaying ? (
                      <Pause className="w-3.5 h-3.5 text-ink-primary fill-current hidden group-hover:block" />
                    ) : (
                      <Play className="w-3.5 h-3.5 text-ink-primary fill-current hidden group-hover:block" />
                    )}
                  </>
                ) : (
                  <>
                    <span className="font-mono-num text-label text-ink-muted group-hover:hidden">
                      {String(idx + 1).padStart(2, "0")}
                    </span>
                    {track.playable ? (
                      <Play className="w-3.5 h-3.5 text-ink-primary fill-current hidden group-hover:block" />
                    ) : (
                      <span className="font-mono-num text-label text-ink-muted hidden group-hover:inline">
                        --
                      </span>
                    )}
                  </>
                )}
              </div>

              {/* Sharp 38px Cover + Title + Artists */}
              <div className="flex items-center gap-3.5 min-w-0 pr-4">
                <div className="w-[38px] h-[38px] rounded-cover shrink-0 overflow-hidden cover-frame">
                  <CoverImage
                    src={track.coverUrl}
                    alt={track.name}
                    size={96}
                    className="w-full h-full"
                  />
                </div>
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-1.5 min-w-0">
                    <span
                      className={`text-title-sm truncate ${
                        isCurrent
                          ? "text-ink-primary font-medium"
                          : track.playable
                            ? "text-ink-primary/90 font-medium"
                            : "text-ink-muted"
                      }`}
                    >
                      {track.name}
                    </span>
                    {track.isVip && (
                      <span className="shrink-0 px-1 py-[1px] rounded-control border border-hairline text-[9px] font-mono-num leading-none text-ink-muted select-none">
                        VIP
                      </span>
                    )}
                  </div>
                  <div className="text-body-sm text-ink-secondary truncate leading-tight mt-0.5">
                    {track.artists.map((artist, aIdx) => (
                      <span
                        key={artist.id > 0 ? artist.id : `${artist.name}-${aIdx}`}
                      >
                        {aIdx > 0 && " / "}
                        <button
                          type="button"
                          onClick={(e) => {
                            e.stopPropagation();
                            if (artist.id > 0) {
                              navigate({ page: "artist", id: artist.id });
                            }
                          }}
                          className="hover:text-ink-primary hover:underline transition-colors"
                        >
                          {artist.name}
                        </button>
                      </span>
                    ))}
                  </div>
                </div>
              </div>

              {/* Album */}
              <div className="min-w-0 pr-4">
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    if (track.album.id > 0) {
                      navigate({ page: "album", id: track.album.id });
                    }
                  }}
                  className="text-body text-ink-secondary hover:text-ink-primary truncate max-w-full block text-left transition-colors"
                >
                  {track.album.name || "—"}
                </button>
              </div>

              {/* Etched Quality Spec Placard */}
              <div className="flex items-center justify-center select-none">
                {spec.highRes ? (
                  <span
                    className={`px-1.5 py-0.5 rounded-control border font-mono-num text-2xs leading-none tracking-[0.06em] transition-colors ${
                      isCurrent
                        ? "border-strong text-ink-primary"
                        : "border-hairline text-ink-muted group-hover:text-ink-secondary"
                    }`}
                  >
                    {spec.label}
                  </span>
                ) : (
                  <span className="font-mono-num text-2xs text-ink-muted/70">
                    {spec.label}
                  </span>
                )}
              </div>

              {/* Queue Actions + Signal Heart + Tabular Duration */}
              <div className="flex items-center justify-end gap-2.5 select-none">
                {track.playable && (
                  <>
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        insertNextInQueue(track);
                      }}
                      data-tooltip="下一首播放"
                      aria-label="下一首播放"
                      className="text-ink-muted opacity-0 group-hover:opacity-100 focus-visible:opacity-100 focus-visible:outline-none focus-visible:text-ink-primary hover:text-ink-primary transition-opacity"
                    >
                      <ListStart className="w-3.5 h-3.5" />
                    </button>
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        appendToQueue(track);
                      }}
                      data-tooltip="加入播放队列"
                      aria-label="加入播放队列"
                      className="text-ink-muted opacity-0 group-hover:opacity-100 focus-visible:opacity-100 focus-visible:outline-none focus-visible:text-ink-primary hover:text-ink-primary transition-opacity"
                    >
                      <Plus className="w-3.5 h-3.5" />
                    </button>
                  </>
                )}
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    openAddToPlaylist(track);
                  }}
                  data-tooltip="收藏到本地歌单"
                  aria-label="收藏到本地歌单"
                  className="text-ink-muted opacity-0 group-hover:opacity-100 focus-visible:opacity-100 focus-visible:outline-none focus-visible:text-ink-primary hover:text-ink-primary transition-opacity"
                >
                  <ListPlus className="w-3.5 h-3.5" />
                </button>
                {onRemoveTrack && (
                  <button
                    type="button"
                    onClick={(e) => {
                      e.stopPropagation();
                      onRemoveTrack(track);
                    }}
                    data-tooltip="从本地歌单移出"
                    aria-label="从本地歌单移出"
                    className="text-ink-muted opacity-0 group-hover:opacity-100 focus-visible:opacity-100 focus-visible:outline-none focus-visible:text-signal hover:text-signal transition-opacity"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                )}
                <button
                  type="button"
                  onClick={(e) => {
                    e.stopPropagation();
                    void toggleLikeTrack(track.id);
                  }}
                  data-tooltip={isLiked ? "取消喜欢" : "喜欢"}
                  aria-label={isLiked ? "取消喜欢" : "喜欢"}
                  className={`transition-colors focus-visible:opacity-100 focus-visible:outline-none ${
                    isLiked
                      ? "text-signal"
                      : "text-ink-muted opacity-0 group-hover:opacity-100 focus-visible:text-ink-primary hover:text-ink-primary"
                  }`}
                >
                  <Heart
                    className={`w-3.5 h-3.5 ${isLiked ? "fill-current" : ""}`}
                  />
                </button>
                <span className="font-mono-num text-label text-ink-secondary w-[40px] text-right">
                  {formatDurationMs(track.durationMs)}
                </span>
              </div>
            </div>
          );
        })}

        {bottomPadPx > 0 && (
          <div style={{ height: bottomPadPx }} aria-hidden="true" />
        )}
      </div>
    </div>
  );
}
