import { useRef, useState, type PointerEvent } from "react";
import {
  ChevronDown,
  ChevronUp,
  Heart,
  ListMusic,
  Loader2,
  Pause,
  Play,
  Repeat,
  Repeat1,
  Shuffle,
  SkipBack,
  SkipForward,
  Volume2,
  VolumeX,
} from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { DjSparkleIcon } from "@/components/DjSparkleIcon";
import { useAuthStore } from "@/stores/useAuthStore";
import { useNavStore } from "@/stores/useNavStore";
import { useOverlayStore } from "@/stores/useOverlayStore";
import { usePlaybackProgressStore } from "@/stores/usePlaybackProgressStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { formatSeconds, qualityShortBadge } from "@/utils/format";

/** Isolated high-frequency progress rail subscriber (avoids re-rendering full ConsoleBar on timeupdate) */
function ProgressRail() {
  const hasTrack = usePlayerStore((s) => s.currentTrack !== null);
  const seek = usePlayerStore((s) => s.seek);
  const { currentTimeSec, durationSec } = usePlaybackProgressStore(
    useShallow((s) => ({
      currentTimeSec: s.currentTimeSec,
      durationSec: s.durationSec,
    }))
  );

  const barRef = useRef<HTMLDivElement | null>(null);
  const [hoverPercent, setHoverPercent] = useState<number | null>(null);
  const [dragPercent, setDragPercent] = useState<number | null>(null);

  const isDragging = dragPercent !== null;
  const livePercent =
    dragPercent !== null
      ? dragPercent
      : durationSec > 0
        ? Math.max(0, Math.min(1, currentTimeSec / durationSec))
        : 0;
  const progressPct = livePercent * 100;
  const previewPercent = dragPercent ?? hoverPercent;

  const calcPercentFromClientX = (clientX: number): number => {
    const rect = barRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0) return 0;
    return Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
  };

  const handlePointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || !hasTrack || durationSec <= 0) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    const pct = calcPercentFromClientX(e.clientX);
    setDragPercent(pct);
    setHoverPercent(pct);
  };

  const handlePointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (!hasTrack || durationSec <= 0) return;
    const pct = calcPercentFromClientX(e.clientX);
    if (dragPercent !== null) {
      setDragPercent(pct);
    }
    setHoverPercent(pct);
  };

  const isPointerInsideBar = (clientX: number, clientY: number): boolean => {
    const rect = barRef.current?.getBoundingClientRect();
    if (!rect) return false;
    return (
      clientX >= rect.left &&
      clientX <= rect.right &&
      clientY >= rect.top &&
      clientY <= rect.bottom
    );
  };

  const handlePointerUp = (e: PointerEvent<HTMLDivElement>) => {
    if (dragPercent === null) return;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    const finalPct = calcPercentFromClientX(e.clientX);
    setDragPercent(null);
    if (!isPointerInsideBar(e.clientX, e.clientY)) {
      setHoverPercent(null);
    }
    if (hasTrack && durationSec > 0) {
      seek(finalPct * durationSec);
    }
  };

  const handlePointerCancel = (e: PointerEvent<HTMLDivElement>) => {
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    setDragPercent(null);
    setHoverPercent(null);
  };

  return (
    <div
      ref={barRef}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={handlePointerUp}
      onPointerCancel={handlePointerCancel}
      onMouseLeave={() => {
        if (!isDragging) setHoverPercent(null);
      }}
      className="group/bar absolute -top-[4px] left-0 right-0 h-[11px] flex items-center cursor-pointer touch-none z-20"
    >
      <div
        className={`relative w-full bg-white/[0.08] transition-all duration-150 ${
          isDragging ? "h-[4px]" : "h-[2px] group-hover/bar:h-[4px]"
        }`}
      >
        <div
          className="h-full bg-ink-primary relative"
          style={{ width: `${progressPct}%` }}
        >
          {hasTrack && (
            <span
              className={`absolute right-0 top-1/2 -translate-y-1/2 translate-x-1/2 w-[7px] h-[7px] rounded-full bg-signal transition-all ${
                isDragging
                  ? "opacity-100 scale-125 shadow-[0_0_8px_rgba(255,59,31,0.6)]"
                  : "opacity-90 group-hover/bar:scale-125 group-hover/bar:shadow-[0_0_8px_rgba(255,59,31,0.45)]"
              }`}
            />
          )}
        </div>
      </div>

      {previewPercent !== null && durationSec > 0 && (
        <div
          className="absolute -top-7 -translate-x-1/2 px-2 py-0.5 rounded-cover bg-elevated/95 backdrop-blur-md border border-strong font-mono-num text-2xs text-ink-primary pointer-events-none whitespace-nowrap shadow-lg"
          style={{
            left: `clamp(44px, ${previewPercent * 100}%, calc(100% - 44px))`,
          }}
        >
          {formatSeconds(previewPercent * durationSec)} /{" "}
          {formatSeconds(durationSec)}
        </div>
      )}
    </div>
  );
}

/** Isolated high-frequency time readout subscriber */
function TimeReadout() {
  const { currentTimeSec, durationSec } = usePlaybackProgressStore(
    useShallow((s) => ({
      currentTimeSec: s.currentTimeSec,
      durationSec: s.durationSec,
    }))
  );

  return (
    <div className="flex items-center gap-1.5 font-mono-num text-caption pl-4 border-l border-hairline">
      <span className="text-ink-primary">{formatSeconds(currentTimeSec)}</span>
      <span className="text-ink-muted">/</span>
      <span className="text-ink-secondary">{formatSeconds(durationSec)}</span>
    </div>
  );
}

export function ConsoleBar() {
  const {
    queueLength,
    currentTrack,
    resolvedAudio,
    isPlaying,
    isLoadingTrack,
    volume,
    muted,
    playMode,
    djPicks,
    togglePlay,
    playNext,
    playPrev,
    setVolume,
    toggleMute,
    cyclePlayMode,
  } = usePlayerStore(
    useShallow((s) => ({
      queueLength: s.queue.length,
      currentTrack: s.currentTrack,
      resolvedAudio: s.resolvedAudio,
      isPlaying: s.isPlaying,
      isLoadingTrack: s.isLoadingTrack,
      volume: s.volume,
      muted: s.muted,
      playMode: s.playMode,
      djPicks: s.djPicks,
      togglePlay: s.togglePlay,
      playNext: s.playNext,
      playPrev: s.playPrev,
      setVolume: s.setVolume,
      toggleMute: s.toggleMute,
      cyclePlayMode: s.cyclePlayMode,
    }))
  );
  const { heroOpen, queueOpen, toggleHeroOpen, closeHero, toggleQueueOpen } =
    useOverlayStore(
      useShallow((s) => ({
        heroOpen: s.heroOpen,
        queueOpen: s.queueOpen,
        toggleHeroOpen: s.toggleHeroOpen,
        closeHero: s.closeHero,
        toggleQueueOpen: s.toggleQueueOpen,
      }))
    );

  const isLiked = useAuthStore((s) =>
    currentTrack ? s.likedIds.has(currentTrack.id) : false
  );
  const toggleLikeTrack = useAuthStore((s) => s.toggleLikeTrack);
  const navigate = useNavStore((s) => s.navigate);

  const activeQualityBadge = resolvedAudio
    ? qualityShortBadge(resolvedAudio.qualityLevel)
    : currentTrack
      ? qualityShortBadge(currentTrack.maxQuality)
      : null;

  const playModeTitle =
    playMode === "sequence"
      ? "列表循环"
      : playMode === "loopOne"
        ? "单曲循环"
        : "随机播放";

  const currentDjPick = currentTrack ? djPicks[String(currentTrack.id)] : undefined;

  return (
    <footer
      className={`relative z-40 h-[var(--console-h)] shrink-0 border-t select-none transition-colors duration-300 ${
        heroOpen
          ? "bg-darkroom border-white/[0.06]"
          : "bg-surface border-hairline"
      }`}
    >
      {/* Precision Top-Edge Progress Rail */}
      <ProgressRail />

      {/* Three-Column Architectural Grid */}
      <div className="h-full px-5 2xl:px-7 grid grid-cols-[1.15fr_1.5fr_1.15fr] items-center gap-4">
        {/* Left: Artwork (Toggle Player View) + Meta */}
        <div className="flex items-center gap-3.5 min-w-0">
          <button
            type="button"
            onClick={() => toggleHeroOpen(Boolean(currentTrack))}
            disabled={!currentTrack}
            aria-label={heroOpen ? "返回" : "展开播放页"}
            data-tooltip={currentTrack ? (heroOpen ? "收起播放页" : "展开播放页") : undefined}
            className="group/cov relative w-[44px] h-[44px] shrink-0 rounded-cover overflow-hidden cover-frame disabled:cursor-default"
          >
            <CoverImage
              src={currentTrack?.coverUrl}
              alt={currentTrack?.name ?? "Aria01"}
              size={120}
              className="w-full h-full"
            />
            {currentTrack && (
              <div className="absolute inset-0 bg-black/60 opacity-0 group-hover/cov:opacity-100 flex items-center justify-center transition-opacity text-ink-primary">
                {heroOpen ? (
                  <ChevronDown className="w-4 h-4" />
                ) : (
                  <ChevronUp className="w-4 h-4" />
                )}
              </div>
            )}
          </button>

          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-1.5 min-w-0">
              <div className="text-title-sm font-medium text-ink-primary truncate leading-snug select-text">
                {currentTrack ? currentTrack.name : "ARIA / 01"}
              </div>
              {currentDjPick && (
                <span
                  data-tooltip={currentDjPick.reason || "星霓喵选曲"}
                  aria-label={currentDjPick.reason || "星霓喵选曲"}
                  className="shrink-0 inline-flex items-center justify-center text-signal select-none"
                >
                  <DjSparkleIcon className="w-[17px] h-[17px]" />
                </span>
              )}
            </div>
            <div className="text-body-sm text-ink-secondary truncate leading-snug select-text">
              {currentTrack ? (
                currentTrack.artists.map((artist, idx) => (
                  <span key={artist.id > 0 ? artist.id : `${artist.name}-${idx}`}>
                    {idx > 0 && " / "}
                    <button
                      type="button"
                      onClick={() => {
                        if (artist.id > 0) {
                          closeHero();
                          navigate({ page: "artist", id: artist.id });
                        }
                      }}
                      className="hover:text-ink-primary transition-colors"
                    >
                      {artist.name}
                    </button>
                  </span>
                ))
              ) : (
                <span className="font-mono-num text-caption text-ink-muted tracking-[0.06em]">
                  READY
                </span>
              )}
            </div>
          </div>
        </div>

        {/* Center: Symmetric 5-Key Transport Cluster + Isolated Time Readout */}
        <div className="flex items-center justify-center gap-5">
          <div className="flex items-center gap-2.5">
            <button
              type="button"
              onClick={cyclePlayMode}
              aria-label={playModeTitle}
              data-tooltip={playModeTitle}
              className={`w-7 h-7 flex items-center justify-center rounded-control hover:bg-white/[0.05] transition-colors ${
                playMode === "sequence"
                  ? "text-ink-secondary hover:text-ink-primary"
                  : "text-ink-primary"
              }`}
            >
              {playMode === "sequence" && <Repeat className="w-3.5 h-3.5" />}
              {playMode === "loopOne" && <Repeat1 className="w-3.5 h-3.5" />}
              {playMode === "shuffle" && <Shuffle className="w-3.5 h-3.5" />}
            </button>

            <button
              type="button"
              onClick={() => void playPrev()}
              disabled={!currentTrack}
              aria-label="上一曲"
              data-tooltip={currentTrack ? "上一曲" : undefined}
              data-tooltip-kbd={currentTrack ? "Ctrl+←" : undefined}
              className="w-7 h-7 flex items-center justify-center rounded-control text-ink-primary/80 hover:text-ink-primary hover:bg-white/[0.05] disabled:opacity-25 transition-colors"
            >
              <SkipBack className="w-4 h-4 fill-current" />
            </button>

            <button
              type="button"
              onClick={() => void togglePlay()}
              disabled={!currentTrack || isLoadingTrack}
              aria-label={isPlaying ? "暂停（Space）" : "播放（Space）"}
              data-tooltip={currentTrack ? (isPlaying ? "暂停" : "播放") : undefined}
              data-tooltip-kbd={currentTrack ? "Space" : undefined}
              className="w-9 h-9 rounded-full flex items-center justify-center bg-ink-primary text-ink-inverse hover:opacity-90 active:scale-95 disabled:opacity-35 transition-all"
            >
              {isLoadingTrack ? (
                <Loader2 className="w-4 h-4 animate-spin" />
              ) : isPlaying ? (
                <Pause className="w-4 h-4 fill-current" />
              ) : (
                <Play className="w-4 h-4 fill-current translate-x-[1px]" />
              )}
            </button>

            <button
              type="button"
              onClick={() => void playNext(false)}
              disabled={!currentTrack}
              aria-label="下一曲"
              data-tooltip={currentTrack ? "下一曲" : undefined}
              data-tooltip-kbd={currentTrack ? "Ctrl+→" : undefined}
              className="w-7 h-7 flex items-center justify-center rounded-control text-ink-primary/80 hover:text-ink-primary hover:bg-white/[0.05] disabled:opacity-25 transition-colors"
            >
              <SkipForward className="w-4 h-4 fill-current" />
            </button>

            <button
              type="button"
              onClick={() => {
                if (currentTrack) void toggleLikeTrack(currentTrack.id);
              }}
              disabled={!currentTrack}
              aria-label={isLiked ? "取消喜欢" : "喜欢"}
              data-tooltip={currentTrack ? (isLiked ? "取消喜欢" : "喜欢") : undefined}
              className={`w-7 h-7 flex items-center justify-center rounded-control hover:bg-white/[0.05] disabled:opacity-25 transition-colors ${
                isLiked
                  ? "text-signal"
                  : "text-ink-secondary hover:text-ink-primary"
              }`}
            >
              <Heart
                className={`w-[15px] h-[15px] ${isLiked ? "fill-current" : ""}`}
              />
            </button>
          </div>

          <TimeReadout />
        </div>

        {/* Right: Audio Spec Placard + Volume + Queue Drawer */}
        <div className="flex items-center justify-end gap-3">
          {resolvedAudio?.isTrial ? (
            <span
              aria-label="VIP 30秒试听片段"
              data-tooltip="VIP 30秒试听片段"
              className="px-1.5 py-0.5 rounded-cover border border-signal/50 bg-signal-soft text-signal text-2xs leading-none"
            >
              试听
            </span>
          ) : resolvedAudio ? (
            <span
              aria-label={resolvedAudio.qualityLabel}
              data-tooltip={resolvedAudio.qualityLabel}
              className="px-1.5 py-0.5 rounded-cover border border-strong text-ink-secondary font-mono-num text-2xs tracking-[0.06em] leading-none"
            >
              {activeQualityBadge ?? `${resolvedAudio.bitrateKbps}K`}
            </span>
          ) : activeQualityBadge ? (
            <span className="px-1.5 py-0.5 rounded-cover border border-hairline font-mono-num text-2xs tracking-[0.06em] text-ink-muted leading-none">
              {activeQualityBadge}
            </span>
          ) : null}

          <div className="flex items-center gap-1.5">
            <button
              type="button"
              onClick={toggleMute}
              aria-label={muted ? "取消静音" : "静音"}
              data-tooltip={muted ? "取消静音" : `静音（当前 ${Math.round(volume * 100)}%）`}
              className="p-1 text-ink-secondary hover:text-ink-primary transition-colors"
            >
              {muted || volume === 0 ? (
                <VolumeX className="w-3.5 h-3.5" />
              ) : (
                <Volume2 className="w-3.5 h-3.5" />
              )}
            </button>
            <input
              type="range"
              min={0}
              max={1}
              step={0.01}
              value={muted ? 0 : volume}
              onChange={(e) => setVolume(Number(e.target.value))}
              aria-label="音量"
              className="aria-slider w-[72px]"
            />
          </div>

          <button
            type="button"
            onClick={toggleQueueOpen}
            aria-label="播放队列"
            data-tooltip={queueOpen ? "关闭播放队列" : "打开播放队列"}
            className={`h-7 px-2 rounded-control border inline-flex items-center gap-1.5 transition-colors ${
              queueOpen
                ? "border-strong text-ink-primary bg-elevated"
                : "border-transparent text-ink-secondary hover:text-ink-primary hover:border-hairline hover:bg-white/[0.04]"
            }`}
          >
            <ListMusic className="w-3.5 h-3.5" />
            <span className="font-mono-num text-micro">
              {String(queueLength).padStart(2, "0")}
            </span>
          </button>
        </div>
      </div>
    </footer>
  );
}
