import { useEffect, useRef, useState } from "react";
import { ChevronDown } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { DjSparkleIcon } from "@/components/DjSparkleIcon";
import { SwissOscilloscope } from "@/components/SwissOscilloscope";
import { useAnimatedPresence } from "@/hooks/useAnimatedPresence";
import { useCoverColor } from "@/hooks/useCoverColor";
import { useNavStore } from "@/stores/useNavStore";
import { useOverlayStore } from "@/stores/useOverlayStore";
import { usePlaybackProgressStore } from "@/stores/usePlaybackProgressStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { formatDurationMs, qualityShortBadge } from "@/utils/format";

const HERO_COVER_SIZE = 720;

/** Isolated lyric stream subscriber mounted only when HeroPlayerOverlay is visible */
function LyricStream({
  trackId,
  showLyrics,
}: {
  trackId: number;
  showLyrics: boolean;
}) {
  const lyrics = usePlayerStore((s) => s.lyrics);
  const activeLyricIndex = usePlaybackProgressStore((s) => s.activeLyricIndex);

  const scrollerRef = useRef<HTMLDivElement | null>(null);
  const lineRefs = useRef<(HTMLDivElement | null)[]>([]);
  const userScrollingRef = useRef(false);
  const scrollResumeTimerRef = useRef<number | null>(null);
  const [isHovering, setIsHovering] = useState(false);
  const [isManualScrolling, setIsManualScrolling] = useState(false);

  // Truncate stale element refs when track lyrics shorten
  useEffect(() => {
    lineRefs.current.length = lyrics.length;
  }, [lyrics.length]);

  useEffect(() => {
    userScrollingRef.current = false;
    setIsManualScrolling(false);
    if (scrollResumeTimerRef.current !== null) {
      window.clearTimeout(scrollResumeTimerRef.current);
      scrollResumeTimerRef.current = null;
    }
    if (scrollerRef.current) {
      scrollerRef.current.scrollTo({ top: 0 });
    }
  }, [trackId]);

  useEffect(() => {
    if (!showLyrics || userScrollingRef.current || activeLyricIndex < 0) return;

    const scroller = scrollerRef.current;
    const activeEl = lineRefs.current[activeLyricIndex];
    if (!scroller || !activeEl) return;

    const targetTop = activeEl.offsetTop - scroller.clientHeight * 0.36;
    scroller.scrollTo({
      top: Math.max(0, targetTop),
      behavior: "smooth",
    });
  }, [activeLyricIndex, showLyrics, lyrics.length]);

  useEffect(() => {
    return () => {
      if (scrollResumeTimerRef.current !== null) {
        window.clearTimeout(scrollResumeTimerRef.current);
      }
    };
  }, []);

  const handleManualWheel = () => {
    userScrollingRef.current = true;
    setIsManualScrolling(true);
    if (scrollResumeTimerRef.current !== null) {
      window.clearTimeout(scrollResumeTimerRef.current);
    }
    scrollResumeTimerRef.current = window.setTimeout(() => {
      userScrollingRef.current = false;
      setIsManualScrolling(false);
      scrollResumeTimerRef.current = null;
    }, 3000);
  };

  if (lyrics.length === 0) {
    return (
      <div className="h-full flex flex-col items-start justify-center space-y-1.5">
        <span className="font-mono-num text-micro tracking-[0.14em] uppercase text-ink-muted">
          INSTRUMENTAL / NO LYRICS
        </span>
        <p className="text-[18px] text-ink-secondary">纯音乐或暂无歌词</p>
      </div>
    );
  }

  const applyOpticalBlur =
    activeLyricIndex >= 0 && !isHovering && !isManualScrolling;

  return (
    <div
      ref={scrollerRef}
      onWheel={handleManualWheel}
      onMouseEnter={() => setIsHovering(true)}
      onMouseLeave={() => setIsHovering(false)}
      className="lyric-scroll-mask h-full overflow-y-auto py-28 pr-4 space-y-5 2xl:space-y-6"
    >
      {lyrics.map((line, idx) => {
        const isActive = idx === activeLyricIndex;
        const dist =
          activeLyricIndex >= 0 ? Math.abs(idx - activeLyricIndex) : idx;
        const textStyle = isActive
          ? "text-[22px] lg:text-[25px] 2xl:text-[29px] font-semibold text-ink-primary tracking-[-0.02em]"
          : dist === 1
            ? "text-[16.5px] 2xl:text-[18.5px] text-ink-secondary hover:text-ink-primary"
            : "text-[15px] 2xl:text-[16.5px] text-ink-muted hover:text-ink-secondary";
        const depthStyle =
          !applyOpticalBlur || dist <= 1
            ? "blur-0 opacity-100"
            : dist === 2
              ? "blur-[0.7px] opacity-70"
              : "blur-[1.15px] opacity-45";

        return (
          <div
            key={`${line.timeMs}-${idx}`}
            ref={(el) => {
              lineRefs.current[idx] = el;
            }}
            className={`group block w-full text-left leading-relaxed transition-[filter,opacity,color] duration-300 ease-out cursor-default ${textStyle} ${depthStyle}`}
          >
            <span className="inline-flex items-baseline gap-3.5">
              <span
                className={`font-mono-num text-2xs w-9 shrink-0 transition-colors select-none ${
                  isActive
                    ? "text-signal"
                    : "text-transparent group-hover:text-ink-muted"
                }`}
              >
                {formatDurationMs(line.timeMs)}
              </span>
              <span className="select-text">{line.text}</span>
            </span>
          </div>
        );
      })}
    </div>
  );
}

export function HeroPlayerOverlay() {
  const {
    currentTrack,
    resolvedAudio,
    isPlaying,
    muted,
    showLyrics,
    djPicks,
    toggleShowLyrics,
  } = usePlayerStore(
    useShallow((s) => ({
      currentTrack: s.currentTrack,
      resolvedAudio: s.resolvedAudio,
      isPlaying: s.isPlaying,
      muted: s.muted,
      showLyrics: s.showLyrics,
      djPicks: s.djPicks,
      toggleShowLyrics: s.toggleShowLyrics,
    }))
  );
  const { heroOpen, closeHero } = useOverlayStore(
    useShallow((s) => ({
      heroOpen: s.heroOpen,
      closeHero: s.closeHero,
    }))
  );
  const navigate = useNavStore((s) => s.navigate);

  const activeOpen = heroOpen && Boolean(currentTrack);
  const { shouldRender, visible } = useAnimatedPresence(activeOpen, 240);
  const [r, g, b] = useCoverColor(
    currentTrack?.coverUrl,
    HERO_COVER_SIZE,
    shouldRender
  );

  // Unmount overlay completely once exit transition finishes so hidden lyrics incur zero overhead
  if (!shouldRender || !currentTrack) return null;

  const currentDjPick = djPicks[String(currentTrack.id)];
  const badge = resolvedAudio
    ? qualityShortBadge(resolvedAudio.qualityLevel)
    : qualityShortBadge(currentTrack.maxQuality);

  return (
    <section
      className={`fixed top-[var(--masthead-h)] left-0 right-0 bottom-[var(--console-h)] z-30 bg-darkroom overflow-hidden transition-[opacity,transform] duration-[240ms] ease-[cubic-bezier(0.22,1,0.36,1)] ${
        visible
          ? "opacity-100 translate-y-0"
          : "opacity-0 translate-y-4 pointer-events-none"
      }`}
    >
      {/* Ultra-restrained Multi-Stop Darkroom Ambient Light (<= 11% opacity, smooth falloff for 4K) */}
      <div
        className="absolute inset-0 pointer-events-none transition-all duration-700 ease-out"
        style={{
          background: showLyrics
            ? `radial-gradient(ellipse 60% 72% at 28% 48%, rgba(${r}, ${g}, ${b}, 0.105) 0%, rgba(${r}, ${g}, ${b}, 0.055) 26%, rgba(${r}, ${g}, ${b}, 0.018) 52%, rgba(7, 7, 9, 0) 74%), radial-gradient(ellipse 46% 58% at 74% 52%, rgba(${r}, ${g}, ${b}, 0.032) 0%, rgba(7, 7, 9, 0) 68%)`
            : `radial-gradient(ellipse 58% 68% at 50% 45%, rgba(${r}, ${g}, ${b}, 0.115) 0%, rgba(${r}, ${g}, ${b}, 0.06) 28%, rgba(${r}, ${g}, ${b}, 0.02) 54%, rgba(7, 7, 9, 0) 76%)`,
        }}
      />

      {/* Micro film-grain dither layer to eliminate 8-bit dark banding on 4K/OLED panels */}
      <div
        aria-hidden="true"
        className="darkroom-grain absolute inset-0 pointer-events-none"
      />

      {/* Top Player Bar */}
      <div className="absolute top-5 left-6 right-6 2xl:top-6 2xl:left-10 2xl:right-10 z-20 flex items-center justify-between select-none">
        <button
          type="button"
          onClick={closeHero}
          aria-label="返回（Esc）"
          data-tooltip="收起播放页"
          data-tooltip-kbd="Esc"
          data-tooltip-side="bottom"
          className="h-7 px-2.5 rounded-control border border-hairline hover:border-strong bg-surface/80 text-label text-ink-secondary hover:text-ink-primary inline-flex items-center gap-1.5 transition-colors"
        >
          <ChevronDown className="w-3.5 h-3.5" />
          <span>返回</span>
          <span className="font-mono-num text-2xs text-ink-muted ml-1">
            ESC
          </span>
        </button>

        <div className="flex items-center gap-3">
          <span className="hidden sm:inline font-mono-num text-2xs tracking-[0.14em] uppercase text-ink-muted">
            NOW PLAYING
          </span>
          <button
            type="button"
            onClick={toggleShowLyrics}
            aria-label={showLyrics ? "切换至沉浸视图" : "切换至歌词视图"}
            data-tooltip={showLyrics ? "切换至纯净沉浸视图" : "切换至歌词视图"}
            data-tooltip-side="bottom"
            className="h-7 px-3 rounded-control border border-hairline hover:border-strong bg-surface/80 text-label text-ink-primary inline-flex items-center gap-1.5 transition-colors"
          >
            <span
              className={`w-1.5 h-1.5 rounded-full ${
                showLyrics ? "bg-signal" : "bg-ink-primary"
              }`}
            />
            <span>{showLyrics ? "歌词视图" : "沉浸视图"}</span>
          </button>
        </div>
      </div>

      {/* Main Exhibition Stage */}
      <div className="relative z-10 h-full w-full max-w-[1680px] mx-auto px-8 sm:px-14 2xl:px-20 pt-14 pb-6 flex items-center gap-10 lg:gap-16 2xl:gap-20">
        {/* Left / Centered Giant Framed Sleeve */}
        <div
          className={`flex flex-col items-center justify-center transition-all duration-500 ease-out ${
            showLyrics ? "w-[50%]" : "w-full"
          }`}
        >
          <div
            key={currentTrack.id}
            className="hero-cover-enter relative shrink-0 rounded-cover overflow-hidden shadow-[0_36px_104px_rgba(0,0,0,0.84)] transition-all duration-500 ease-out"
            style={{
              width: showLyrics
                ? "min(60vh, 42vw, 640px)"
                : "min(64vh, 64vw, 720px)",
              height: showLyrics
                ? "min(60vh, 42vw, 640px)"
                : "min(64vh, 64vw, 720px)",
            }}
          >
            <CoverImage
              src={currentTrack.coverUrl}
              alt={currentTrack.name}
              size={HERO_COVER_SIZE}
              crossOrigin="anonymous"
              className="w-full h-full"
            />
            <div className="pointer-events-none absolute inset-0 cover-frame rounded-cover" />
          </div>

          {/* Cover-Width Swiss Dual-Trace Oscilloscope Ribbon (0-axis hairline serves as sole divider) */}
          <div
            className="mt-3 w-full transition-all duration-500"
            style={{
              maxWidth: showLyrics
                ? "min(60vh, 42vw, 640px)"
                : "min(64vh, 64vw, 720px)",
            }}
          >
            <SwissOscilloscope active={visible && isPlaying && !muted} />
          </div>

          {/* Pure Architectural Placard tucked snugly beneath Oscilloscope */}
          <div
            className="mt-1 w-full flex items-center justify-between gap-4 text-caption text-ink-muted transition-all duration-500"
            style={{
              maxWidth: showLyrics
                ? "min(60vh, 42vw, 640px)"
                : "min(64vh, 64vw, 720px)",
            }}
          >
            <span className="min-w-0 flex-1 truncate text-ink-secondary">
              {currentTrack.album.name || "SINGLE RELEASE"}
            </span>
            <span className="shrink-0 font-mono-num text-micro text-ink-secondary">
              {resolvedAudio?.isTrial
                ? "VIP 30S TRIAL"
                : resolvedAudio
                  ? resolvedAudio.qualityLabel
                  : badge ?? "STANDARD"}
            </span>
          </div>

          {/* Pure Gallery Mode Minimal Caption */}
          {!showLyrics && (
            <div className="mt-3 2xl:mt-4 text-center space-y-1 max-w-[720px]">
              <div className="text-[20px] 2xl:text-[24px] font-semibold tracking-[-0.025em] text-ink-primary truncate">
                {currentTrack.name}
              </div>
              <div className="text-body-md text-ink-secondary truncate">
                {currentTrack.artists.map((a) => a.name).join(" / ")}
              </div>
              {currentDjPick?.reason && (
                <div className="pt-1.5 inline-flex items-center gap-2 max-w-full text-caption text-ink-muted">
                  <span
                    aria-label="星霓喵选曲"
                    data-tooltip="星霓喵选曲"
                    className="shrink-0 inline-flex items-center justify-center text-signal select-none"
                  >
                    <DjSparkleIcon className="w-[18px] h-[18px]" />
                  </span>
                  <span className="truncate">{currentDjPick.reason}</span>
                </div>
              )}
            </div>
          )}
        </div>

        {/* Right 50% Column: Editorial Header + Full Interactive Scrollable Lyrics */}
        <div
          className={`h-full flex flex-col justify-center min-w-0 transition-all duration-500 ease-out ${
            showLyrics
              ? "w-[50%] opacity-100 translate-x-0"
              : "w-0 opacity-0 translate-x-6 pointer-events-none overflow-hidden"
          }`}
        >
          {/* Fixed Track Header */}
          <div className="pb-5 border-b border-hairline shrink-0 space-y-2">
            <div className="flex items-center gap-2.5 text-body-sm text-ink-secondary">
              {resolvedAudio?.isTrial ? (
                <span className="px-1.5 py-0.5 rounded-control border border-signal/50 bg-signal-soft text-signal font-mono-num text-2xs">
                  试听
                </span>
              ) : badge ? (
                <span className="px-1.5 py-0.5 rounded-control border border-strong text-ink-primary font-mono-num text-2xs tracking-[0.06em]">
                  {badge}
                </span>
              ) : null}
              {currentTrack.album.name && (
                <button
                  type="button"
                  onClick={() => {
                    if (currentTrack.album.id > 0) {
                      closeHero();
                      navigate({ page: "album", id: currentTrack.album.id });
                    }
                  }}
                  className="hover:text-ink-primary truncate max-w-[460px] transition-colors"
                >
                  {currentTrack.album.name}
                </button>
              )}
            </div>

            <h1 className="text-[28px] lg:text-[34px] 2xl:text-[40px] font-semibold tracking-[-0.03em] text-ink-primary leading-tight line-clamp-2">
              {currentTrack.name}
            </h1>

            <div className="text-title-sm text-ink-secondary truncate">
              {currentTrack.artists.map((artist, idx) => (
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
              ))}
            </div>

            {currentDjPick?.reason && (
              <div className="pt-1.5 flex items-center gap-2 text-caption text-ink-muted min-w-0">
                <span
                  aria-label="星霓喵选曲"
                  data-tooltip="星霓喵选曲"
                  className="shrink-0 inline-flex items-center justify-center text-signal select-none"
                >
                  <DjSparkleIcon className="w-[18px] h-[18px]" />
                </span>
                <span className="truncate">{currentDjPick.reason}</span>
              </div>
            )}
          </div>

          {/* Full Scrollable Lyrics Stream */}
          <div className="relative flex-1 min-h-0 mt-2">
            <LyricStream trackId={currentTrack.id} showLyrics={showLyrics} />
          </div>
        </div>
      </div>
    </section>
  );
}
