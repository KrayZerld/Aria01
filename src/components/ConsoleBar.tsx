import { useEffect, useRef, useState, type CSSProperties, type PointerEvent } from "react";
import {
  Check,
  ChevronDown,
  ChevronUp,
  Heart,
  ListMusic,
  Loader2,
  Moon,
  Pause,
  Play,
  Repeat,
  Repeat1,
  Shuffle,
  SkipBack,
  SkipForward,
  SlidersHorizontal,
  Volume2,
  VolumeX,
} from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { useAuthStore } from "@/stores/useAuthStore";
import { useNavStore } from "@/stores/useNavStore";
import { useOverlayStore } from "@/stores/useOverlayStore";
import { usePlaybackProgressStore } from "@/stores/usePlaybackProgressStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useSettingsStore } from "@/stores/useSettingsStore";
import { useSleepTimerStore } from "@/stores/useSleepTimerStore";
import type { EqPreset } from "@/types/music";
import { formatSeconds } from "@/utils/format";

const EQ_PRESETS: { value: EqPreset; shortLabel: string; label: string }[] = [
  { value: "flat", shortLabel: "原声", label: "原声 Flat" },
  { value: "vocal", shortLabel: "人声", label: "人声清晰 Vocal" },
  { value: "bass", shortLabel: "低频", label: "低频增强 Bass" },
  { value: "lateNight", shortLabel: "深夜", label: "深夜柔声 Late Night" },
];

const SLEEP_TIMER_PRESETS = [15, 30, 45, 60, 90] as const;

function formatTimerClock(sec: number): string {
  const clamped = Math.max(0, Math.floor(sec));
  const hrs = Math.floor(clamped / 3600);
  const mins = Math.floor((clamped % 3600) / 60);
  const secs = clamped % 60;
  if (hrs > 0) {
    return `${hrs}:${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}`;
  }
  return `${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}`;
}

/** Compact upward-opening backend sleep timer popover docked in the console bar */
function SleepTimerPicker() {
  const hasTrack = usePlayerStore((s) => s.currentTrack !== null);
  const { snapshot, busy, setCountdown, setAfterCurrentTrack, cancel } =
    useSleepTimerStore(
      useShallow((s) => ({
        snapshot: s.snapshot,
        busy: s.busy,
        setCountdown: s.setCountdown,
        setAfterCurrentTrack: s.setAfterCurrentTrack,
        cancel: s.cancel,
      }))
    );

  const [open, setOpen] = useState(false);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const containerRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (snapshot.mode !== "countdown" || snapshot.deadlineUnixMs === null) {
      return;
    }
    setNowMs(Date.now());
    const id = window.setInterval(() => {
      setNowMs(Date.now());
    }, 1000);
    return () => window.clearInterval(id);
  }, [snapshot.mode, snapshot.deadlineUnixMs]);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (e: MouseEvent) => {
      if (
        containerRef.current &&
        !containerRef.current.contains(e.target as Node)
      ) {
        setOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setOpen(false);
        triggerRef.current?.focus();
      }
    };
    document.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [open]);

  const remainingSec =
    snapshot.mode === "countdown"
      ? snapshot.deadlineUnixMs !== null
        ? Math.max(0, Math.ceil((snapshot.deadlineUnixMs - nowMs) / 1000))
        : (snapshot.remainingSec ?? 0)
      : null;

  const isActive = snapshot.mode !== "off";
  const badgeText =
    snapshot.fading
      ? "FADE"
      : snapshot.mode === "afterCurrentTrack"
        ? "END"
        : remainingSec !== null
          ? formatTimerClock(remainingSec)
          : null;

  const tooltip = snapshot.fading
    ? "睡眠定时 · 正在平滑淡出暂停"
    : snapshot.mode === "afterCurrentTrack"
      ? "睡眠定时 · 播完当前曲目后暂停"
      : remainingSec !== null
        ? `睡眠定时 · 剩余 ${formatTimerClock(remainingSec)}`
        : "睡眠定时";

  return (
    <div ref={containerRef} className="relative">
      <button
        ref={triggerRef}
        type="button"
        onClick={() => setOpen((prev) => !prev)}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={tooltip}
        data-tooltip={tooltip}
        className={`h-7 px-2 rounded-control border inline-flex items-center gap-1.5 font-mono-num text-2xs tracking-[0.06em] transition-colors ${
          open
            ? "border-strong bg-elevated text-ink-primary"
            : isActive
              ? "border-strong text-ink-primary hover:bg-white/[0.04]"
              : "border-hairline text-ink-secondary hover:text-ink-primary hover:border-strong hover:bg-white/[0.04]"
        }`}
      >
        <Moon className="w-3 h-3 shrink-0" />
        {badgeText && <span>{badgeText}</span>}
        {isActive && (
          <span className="w-1.5 h-1.5 rounded-full bg-signal shrink-0" />
        )}
      </button>

      {open && (
        <div
          role="listbox"
          aria-label="睡眠定时"
          className="popover-up-enter origin-bottom-right absolute bottom-full right-0 mb-2 w-[204px] rounded-modal bg-elevated border border-strong swiss-float overflow-hidden z-50"
        >
          <div className="px-3 py-1.5 border-b border-hairline font-mono-num text-2xs tracking-[0.1em] uppercase text-ink-muted">
            SLEEP TIMER · 睡眠定时
          </div>
          <div className="py-1">
            {SLEEP_TIMER_PRESETS.map((minutes) => (
              <button
                key={minutes}
                type="button"
                role="option"
                disabled={busy}
                aria-selected={false}
                onClick={() => {
                  setOpen(false);
                  void setCountdown(minutes);
                }}
                className="w-full px-3 py-1.5 flex items-center justify-between gap-2 text-left text-body-sm text-ink-secondary hover:bg-white/[0.04] hover:text-ink-primary disabled:opacity-40 transition-colors"
              >
                <span>{minutes} 分钟后暂停</span>
                <span className="font-mono-num text-2xs text-ink-muted">
                  {minutes}m
                </span>
              </button>
            ))}

            <div className="my-1 border-t border-hairline" />

            <button
              type="button"
              role="option"
              disabled={busy || !hasTrack}
              aria-selected={snapshot.mode === "afterCurrentTrack"}
              onClick={() => {
                setOpen(false);
                void setAfterCurrentTrack();
              }}
              className={`w-full px-3 py-1.5 flex items-center justify-between gap-2 text-left text-body-sm disabled:opacity-35 transition-colors ${
                snapshot.mode === "afterCurrentTrack"
                  ? "bg-white/[0.06] text-ink-primary font-medium"
                  : "text-ink-secondary hover:bg-white/[0.04] hover:text-ink-primary"
              }`}
            >
              <span>播完当前曲目后暂停</span>
              {snapshot.mode === "afterCurrentTrack" && (
                <Check className="w-3.5 h-3.5 text-signal shrink-0" />
              )}
            </button>

            {isActive && (
              <>
                <div className="my-1 border-t border-hairline" />
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => {
                    setOpen(false);
                    void cancel();
                  }}
                  className="w-full px-3 py-1.5 flex items-center justify-between gap-2 text-left text-body-sm text-signal hover:bg-white/[0.04] disabled:opacity-40 transition-colors"
                >
                  <span>取消定时</span>
                </button>
              </>
            )}
          </div>
        </div>
      )}
    </div>
  );
}

/** Compact upward-opening EQ preset selector docked in the console bar spec slot */
function EqPresetPicker() {
  const eqPreset = useSettingsStore((s) => s.settings.eqPreset);
  const updateSettings = useSettingsStore((s) => s.updateSettings);
  const [open, setOpen] = useState(false);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (e: MouseEvent) => {
      if (
        containerRef.current &&
        !containerRef.current.contains(e.target as Node)
      ) {
        setOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setOpen(false);
        triggerRef.current?.focus();
      }
    };
    document.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [open]);

  const active =
    EQ_PRESETS.find((item) => item.value === eqPreset) ?? EQ_PRESETS[0];
  const isCustomActive = active.value !== "flat";

  return (
    <div ref={containerRef} className="relative">
      <button
        ref={triggerRef}
        type="button"
        onClick={() => setOpen((prev) => !prev)}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={`均衡器预设：${active.label}`}
        data-tooltip={`均衡器 · ${active.label}`}
        className={`h-7 px-2 rounded-control border inline-flex items-center gap-1.5 font-mono-num text-2xs tracking-[0.06em] transition-colors ${
          open
            ? "border-strong bg-elevated text-ink-primary"
            : isCustomActive
              ? "border-strong text-ink-primary hover:bg-white/[0.04]"
              : "border-hairline text-ink-secondary hover:text-ink-primary hover:border-strong hover:bg-white/[0.04]"
        }`}
      >
        <SlidersHorizontal className="w-3 h-3 shrink-0" />
        <span>{active.shortLabel}</span>
        {isCustomActive && (
          <span className="w-1.5 h-1.5 rounded-full bg-signal shrink-0" />
        )}
      </button>

      {open && (
        <div
          role="listbox"
          aria-label="均衡器预设"
          className="popover-up-enter origin-bottom-right absolute bottom-full right-0 mb-2 w-[188px] rounded-modal bg-elevated border border-strong swiss-float overflow-hidden z-50"
        >
          <div className="px-3 py-1.5 border-b border-hairline font-mono-num text-2xs tracking-[0.1em] uppercase text-ink-muted">
            EQ · 均衡器预设
          </div>
          <div className="py-1">
            {EQ_PRESETS.map((preset) => {
              const selected = preset.value === active.value;
              return (
                <button
                  key={preset.value}
                  type="button"
                  role="option"
                  aria-selected={selected}
                  onClick={() => {
                    setOpen(false);
                    if (preset.value !== eqPreset) {
                      void updateSettings({ eqPreset: preset.value });
                    }
                  }}
                  className={`w-full px-3 py-1.5 flex items-center justify-between gap-2 text-left text-body-sm transition-colors ${
                    selected
                      ? "bg-white/[0.06] text-ink-primary font-medium"
                      : "text-ink-secondary hover:bg-white/[0.04] hover:text-ink-primary"
                  }`}
                >
                  <span className="truncate">{preset.label}</span>
                  {selected && (
                    <Check className="w-3.5 h-3.5 text-signal shrink-0" />
                  )}
                </button>
              );
            })}
          </div>
        </div>
      )}
    </div>
  );
}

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
          className="absolute -top-7 -translate-x-1/2 px-2 py-0.5 rounded-control bg-elevated/95 backdrop-blur-md border border-strong font-mono-num text-2xs text-ink-primary pointer-events-none whitespace-nowrap shadow-lg"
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

  const playModeTitle =
    playMode === "sequence"
      ? "列表循环"
      : playMode === "loopOne"
        ? "单曲循环"
        : "随机播放";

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

        {/* Right: Trial Badge + EQ Preset Picker + Volume + Queue Drawer */}
        <div className="flex items-center justify-end gap-3">
          {resolvedAudio?.isTrial && (
            <span
              aria-label="VIP 30秒试听片段"
              data-tooltip="VIP 30秒试听片段"
              className="px-1.5 py-0.5 rounded-control border border-signal/50 bg-signal-soft text-signal text-2xs leading-none"
            >
              试听
            </span>
          )}

          <SleepTimerPicker />

          <EqPresetPicker />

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
              style={
                {
                  "--slider-pct": `${Math.round((muted ? 0 : volume) * 100)}%`,
                } as CSSProperties
              }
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
