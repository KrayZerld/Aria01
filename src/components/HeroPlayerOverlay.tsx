import { useEffect, useRef, useState } from "react";
import { FastAverageColor } from "fast-average-color";
import { ChevronDown } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { getCoverProxyUrl } from "@/services/tauriApi";
import { useNavStore } from "@/stores/useNavStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { formatDurationMs, qualityShortBadge } from "@/utils/format";

const DEFAULT_GLOW_RGB: [number, number, number] = [245, 245, 247];
const HERO_COVER_SIZE = 640;

/** Isolated lyric stream subscriber mounted only when HeroPlayerOverlay is visible */
function LyricStream({
  trackId,
  showLyrics,
}: {
  trackId: number;
  showLyrics: boolean;
}) {
  const { lyrics, activeLyricIndex, seek } = usePlayerStore(
    useShallow((s) => ({
      lyrics: s.lyrics,
      activeLyricIndex: s.activeLyricIndex,
      seek: s.seek,
    }))
  );

  const scrollerRef = useRef<HTMLDivElement | null>(null);
  const lineRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const userScrollingRef = useRef(false);
  const scrollResumeTimerRef = useRef<number | null>(null);

  // Truncate stale element refs when track lyrics shorten
  useEffect(() => {
    lineRefs.current.length = lyrics.length;
  }, [lyrics.length]);

  useEffect(() => {
    userScrollingRef.current = false;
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
    if (scrollResumeTimerRef.current !== null) {
      window.clearTimeout(scrollResumeTimerRef.current);
    }
    scrollResumeTimerRef.current = window.setTimeout(() => {
      userScrollingRef.current = false;
      scrollResumeTimerRef.current = null;
    }, 3000);
  };

  const handleLyricClick = (timeMs: number) => {
    userScrollingRef.current = false;
    seek(timeMs / 1000);
  };

  if (lyrics.length === 0) {
    return (
      <div className="h-full flex flex-col items-start justify-center space-y-1.5">
        <span className="font-mono-num text-[10.5px] tracking-[0.14em] uppercase text-ink-muted">
          INSTRUMENTAL / NO LYRICS
        </span>
        <p className="text-[18px] text-ink-secondary">纯音乐或暂无歌词</p>
      </div>
    );
  }

  return (
    <div
      ref={scrollerRef}
      onWheel={handleManualWheel}
      className="lyric-scroll-mask h-full overflow-y-auto py-28 pr-4 space-y-5"
    >
      {lyrics.map((line, idx) => {
        const isActive = idx === activeLyricIndex;
        const dist =
          activeLyricIndex >= 0 ? Math.abs(idx - activeLyricIndex) : idx;
        const textStyle = isActive
          ? "text-[22px] lg:text-[25px] font-semibold text-ink-primary tracking-[-0.02em]"
          : dist === 1
            ? "text-[16.5px] text-ink-secondary hover:text-ink-primary"
            : "text-[15px] text-ink-muted hover:text-ink-secondary";

        return (
          <button
            key={`${line.timeMs}-${idx}`}
            ref={(el) => {
              lineRefs.current[idx] = el;
            }}
            type="button"
            onClick={() => handleLyricClick(line.timeMs)}
            className={`group block w-full text-left leading-relaxed transition-all duration-300 cursor-pointer ${textStyle}`}
          >
            <span className="inline-flex items-baseline gap-3.5">
              <span
                className={`font-mono-num text-[10px] w-9 shrink-0 transition-colors select-none ${
                  isActive
                    ? "text-signal"
                    : "text-transparent group-hover:text-ink-muted"
                }`}
              >
                {formatDurationMs(line.timeMs)}
              </span>
              <span className="select-text">{line.text}</span>
            </span>
          </button>
        );
      })}
    </div>
  );
}

export function HeroPlayerOverlay() {
  const {
    heroOpen,
    currentTrack,
    resolvedAudio,
    showLyrics,
    closeHero,
    toggleShowLyrics,
  } = usePlayerStore(
    useShallow((s) => ({
      heroOpen: s.heroOpen,
      currentTrack: s.currentTrack,
      resolvedAudio: s.resolvedAudio,
      showLyrics: s.showLyrics,
      closeHero: s.closeHero,
      toggleShowLyrics: s.toggleShowLyrics,
    }))
  );
  const navigate = useNavStore((s) => s.navigate);

  const [glowRgb, setGlowRgb] =
    useState<[number, number, number]>(DEFAULT_GLOW_RGB);

  // Extract dominant color only while the overlay is open, reusing the same cover resolution
  useEffect(() => {
    if (!heroOpen || !currentTrack?.coverUrl) {
      if (!currentTrack?.coverUrl) setGlowRgb(DEFAULT_GLOW_RGB);
      return;
    }

    let cancelled = false;
    const fac = new FastAverageColor();
    const imgUrl = getCoverProxyUrl(currentTrack.coverUrl, HERO_COVER_SIZE);

    fac
      .getColorAsync(imgUrl, {
        algorithm: "dominant",
        crossOrigin: "anonymous",
      })
      .then((color) => {
        if (cancelled) return;
        const [r, g, b] = color.value;
        setGlowRgb([r, g, b]);
      })
      .catch(() => {
        if (!cancelled) setGlowRgb(DEFAULT_GLOW_RGB);
      });

    return () => {
      cancelled = true;
      fac.destroy();
    };
  }, [currentTrack?.coverUrl, heroOpen]);

  // Unmount overlay completely when closed so hidden lyrics never incur render or DOM overhead
  if (!heroOpen || !currentTrack) return null;

  const [r, g, b] = glowRgb;
  const badge = resolvedAudio
    ? qualityShortBadge(resolvedAudio.qualityLevel)
    : qualityShortBadge(currentTrack.maxQuality);

  return (
    <section className="fixed top-[48px] left-0 right-0 bottom-[68px] z-30 bg-[#070709] overflow-hidden">
      {/* Ultra-restrained Darkroom Ambient Light (<= 10% opacity) */}
      <div
        className="absolute inset-0 pointer-events-none transition-all duration-700 ease-out"
        style={{
          background: showLyrics
            ? `radial-gradient(circle at 30% 48%, rgba(${r}, ${g}, ${b}, 0.10) 0%, rgba(7, 7, 9, 0) 66%)`
            : `radial-gradient(circle at 50% 46%, rgba(${r}, ${g}, ${b}, 0.11) 0%, rgba(7, 7, 9, 0) 64%)`,
        }}
      />

      {/* Top Player Bar */}
      <div className="absolute top-5 left-6 right-6 z-20 flex items-center justify-between select-none">
        <button
          type="button"
          onClick={closeHero}
          aria-label="返回（Esc）"
          className="h-7 px-2.5 rounded-control border border-hairline hover:border-strong bg-surface/80 text-[11.5px] text-ink-secondary hover:text-ink-primary inline-flex items-center gap-1.5 transition-colors"
        >
          <ChevronDown className="w-3.5 h-3.5" />
          <span>返回</span>
          <span className="font-mono-num text-[10px] text-ink-muted ml-1">
            ESC
          </span>
        </button>

        <div className="flex items-center gap-3">
          <span className="hidden sm:inline font-mono-num text-[10px] tracking-[0.14em] uppercase text-ink-muted">
            NOW PLAYING
          </span>
          <button
            type="button"
            onClick={toggleShowLyrics}
            aria-label={showLyrics ? "切换至沉浸视图" : "切换至歌词视图"}
            className="h-7 px-3 rounded-control border border-hairline hover:border-strong bg-surface/80 text-[11.5px] text-ink-primary inline-flex items-center gap-1.5 transition-colors"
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
      <div className="relative z-10 h-full w-full max-w-[1360px] mx-auto px-8 sm:px-14 pt-14 pb-6 flex items-center gap-10 lg:gap-16">
        {/* Left / Centered Giant Framed Sleeve */}
        <div
          className={`flex flex-col items-center justify-center transition-all duration-500 ease-out ${
            showLyrics ? "w-[50%]" : "w-full"
          }`}
        >
          <div
            key={currentTrack.id}
            className="hero-cover-enter relative shrink-0 rounded-cover overflow-hidden shadow-[0_32px_90px_rgba(0,0,0,0.82)] transition-all duration-500 ease-out"
            style={{
              width: showLyrics
                ? "min(56vh, 42vw, 500px)"
                : "min(62vh, 64vw, 560px)",
              height: showLyrics
                ? "min(56vh, 42vw, 500px)"
                : "min(62vh, 64vw, 560px)",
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

          {/* Placard beneath Cover */}
          <div
            className="mt-5 w-full flex items-center justify-between gap-4 border-t border-hairline pt-3 text-[11px] text-ink-muted transition-all duration-500"
            style={{
              maxWidth: showLyrics
                ? "min(56vh, 42vw, 500px)"
                : "min(62vh, 64vw, 560px)",
            }}
          >
            <span className="truncate text-ink-secondary">
              {currentTrack.album.name || "SINGLE RELEASE"}
            </span>
            <span className="shrink-0 font-mono-num text-[10.5px] text-ink-secondary">
              {resolvedAudio?.isTrial
                ? "VIP 30S TRIAL"
                : resolvedAudio
                  ? resolvedAudio.qualityLabel
                  : badge ?? "STANDARD"}
            </span>
          </div>

          {/* Pure Gallery Mode Minimal Caption */}
          {!showLyrics && (
            <div className="mt-4 text-center space-y-1 max-w-[560px]">
              <div className="text-[20px] font-semibold tracking-[-0.025em] text-ink-primary truncate">
                {currentTrack.name}
              </div>
              <div className="text-[13px] text-ink-secondary truncate">
                {currentTrack.artists.map((a) => a.name).join(" / ")}
              </div>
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
            <div className="flex items-center gap-2.5 text-[12px] text-ink-secondary">
              {resolvedAudio?.isTrial ? (
                <span className="px-1.5 py-0.5 rounded-cover border border-signal/50 bg-signal-soft text-signal font-mono-num text-[10px]">
                  试听
                </span>
              ) : badge ? (
                <span className="px-1.5 py-0.5 rounded-cover border border-strong text-ink-primary font-mono-num text-[10px] tracking-[0.06em]">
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
                  className="hover:text-ink-primary truncate max-w-[360px] transition-colors"
                >
                  {currentTrack.album.name}
                </button>
              )}
            </div>

            <h1 className="text-[28px] lg:text-[34px] font-semibold tracking-[-0.03em] text-ink-primary leading-tight line-clamp-2">
              {currentTrack.name}
            </h1>

            <div className="text-[13.5px] text-ink-secondary truncate">
              {currentTrack.artists.map((artist, idx) => (
                <span key={`${artist.id}-${idx}`}>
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
          </div>

          {/* Full Scrollable & Click-to-Seek Lyrics Stream */}
          <div className="relative flex-1 min-h-0 mt-2">
            <LyricStream trackId={currentTrack.id} showLyrics={showLyrics} />
          </div>
        </div>
      </div>
    </section>
  );
}
