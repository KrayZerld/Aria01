import { useCallback, useEffect, useRef, useState } from "react";
import {
  Heart,
  LogIn,
  Pause,
  Play,
  RefreshCw,
  SkipForward,
  ThumbsDown,
} from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { PersonalFmSkeleton } from "@/components/PageSkeletons";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";
import { useNavStore } from "@/stores/useNavStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useToastStore } from "@/stores/useToastStore";
import type { Track } from "@/types/music";
import { qualityDisplayName } from "@/utils/format";

export function PersonalFmPage() {
  const { initialized, profile, likedIds, openLoginModal, toggleLikeTrack } =
    useAuthStore(
      useShallow((s) => ({
        initialized: s.initialized,
        profile: s.profile,
        likedIds: s.likedIds,
        openLoginModal: s.openLoginModal,
        toggleLikeTrack: s.toggleLikeTrack,
      }))
    );
  const {
    currentTrackId,
    isPlaying,
    isFmMode,
    queue,
    currentIndex,
    startFmPlayback,
    playIndex,
    playNext,
    trashCurrentFmTrack,
    togglePlay,
  } = usePlayerStore(
    useShallow((s) => ({
      currentTrackId: s.currentTrack?.id ?? null,
      isPlaying: s.isPlaying,
      isFmMode: s.isFmMode,
      queue: s.queue,
      currentIndex: s.currentIndex,
      startFmPlayback: s.startFmPlayback,
      playIndex: s.playIndex,
      playNext: s.playNext,
      trashCurrentFmTrack: s.trashCurrentFmTrack,
      togglePlay: s.togglePlay,
    }))
  );
  const navigate = useNavStore((s) => s.navigate);
  const showToast = useToastStore((s) => s.showToast);
  const usingLiveFmQueue =
    isFmMode &&
    queue.length > 0 &&
    currentIndex >= 0 &&
    currentIndex < queue.length;

  const [batch, setBatch] = useState<Track[]>([]);
  const [pointer, setPointer] = useState(0);
  const [loading, setLoading] = useState(!usingLiveFmQueue);
  const [error, setError] = useState<string | null>(null);
  const reqIdRef = useRef(0);

  const loadBatch = useCallback(
    async (autoPlayFirst = false) => {
      const myReqId = ++reqIdRef.current;
      if (!initialized) {
        setLoading(true);
        setError(null);
        return;
      }
      if (!profile) {
        setBatch([]);
        setLoading(false);
        setError(null);
        return;
      }
      setLoading(true);
      setError(null);
      try {
        const firstBatch = await tauriApi.neteasePersonalFm();
        if (reqIdRef.current !== myReqId) return;
        let list = firstBatch;
        // Fetch a second FM batch when initial batch has < 5 tracks so 1 active + 4 upcoming stay filled
        if (list.length > 0 && list.length < 5) {
          const extra = await tauriApi.neteasePersonalFm().catch(() => []);
          if (reqIdRef.current !== myReqId) return;
          const seen = new Set(list.map((t) => t.id));
          list = [...list, ...extra.filter((t) => !seen.has(t.id))];
        }
        setBatch(list);
        setPointer(0);
        if (autoPlayFirst && list.length > 0) {
          const firstPlayable = list.findIndex((t) => t.playable);
          if (firstPlayable >= 0) {
            setPointer(firstPlayable);
            void startFmPlayback(list, firstPlayable);
          }
        }
      } catch (err) {
        if (reqIdRef.current !== myReqId) return;
        setError(getErrorMessage(err));
      } finally {
        if (reqIdRef.current === myReqId) {
          setLoading(false);
        }
      }
    },
    [initialized, startFmPlayback, profile]
  );

  useEffect(() => {
    // Reuse live FM queue directly when returning to this page while already in FM mode
    if (usingLiveFmQueue) {
      setLoading(false);
      setError(null);
      return;
    }
    void loadBatch(false);
    return () => {
      reqIdRef.current += 1;
    };
  }, [loadBatch, usingLiveFmQueue]);

  // Sync pointer if current playback advances to another track in this FM batch
  useEffect(() => {
    if (currentTrackId === null || batch.length === 0) return;
    const matchIdx = batch.findIndex((t) => t.id === currentTrackId);
    if (matchIdx >= 0) {
      setPointer(matchIdx);
    }
  }, [batch, currentTrackId]);

  if (!initialized && !usingLiveFmQueue) {
    return <PersonalFmSkeleton />;
  }

  if (!profile) {
    return (
      <div className="min-h-[var(--page-min-h)] flex items-center justify-center">
        <div className="w-full max-w-[440px] p-8 rounded-cover bg-surface border border-hairline space-y-4">
          <div className="flex items-center gap-2 font-mono-num text-micro tracking-[0.14em] uppercase text-ink-muted">
            <span className="w-1.5 h-1.5 rounded-full bg-signal" />
            <span>PERSONAL FM · CHANNEL 02</span>
          </div>
          <h2 className="text-[26px] font-semibold tracking-[-0.03em] text-ink-primary leading-tight">
            登录以开启「私人 FM」
          </h2>
          <p className="text-body-md text-ink-secondary leading-relaxed">
            连接你的网易云音乐账号后，系统将根据你的听歌口味为你持续推送专属漫游频率。
          </p>
          <div className="pt-2">
            <button
              type="button"
              onClick={openLoginModal}
              className="h-9 px-5 rounded-control bg-ink-primary hover:opacity-90 text-ink-inverse text-body font-semibold inline-flex items-center gap-2 transition-opacity"
            >
              <LogIn className="w-3.5 h-3.5" />
              <span>立即登录</span>
            </button>
          </div>
        </div>
      </div>
    );
  }

  if (!usingLiveFmQueue && loading) {
    return <PersonalFmSkeleton />;
  }

  if (!usingLiveFmQueue && (error || batch.length === 0)) {
    return (
      <div className="py-20 text-center space-y-3">
        <p className="text-body-md text-ink-secondary">
          {error ? `加载失败：${error}` : "暂无可漫游曲目"}
        </p>
        <button
          type="button"
          onClick={() => void loadBatch(false)}
          className="h-8 px-4 rounded-control border border-hairline hover:border-strong text-body-sm text-ink-primary inline-flex items-center gap-1.5 transition-colors"
        >
          <RefreshCw className="w-3.5 h-3.5" />
          <span>重试</span>
        </button>
      </div>
    );
  }

  // When global playback is already in continuous FM mode, reflect the live FM queue directly
  const activeTrack = usingLiveFmQueue
    ? (queue[currentIndex] ?? batch[0])
    : (batch[pointer] ?? batch[0]);
  if (!activeTrack) return null;
  const upcomingTracks = usingLiveFmQueue
    ? queue.slice(currentIndex + 1, currentIndex + 5)
    : batch.slice(pointer + 1, pointer + 5);
  const isCurrentFm = currentTrackId === activeTrack.id;
  const isLiked = likedIds.has(activeTrack.id);

  const handlePlayToggle = () => {
    if (isCurrentFm) {
      void togglePlay();
    } else if (usingLiveFmQueue) {
      void playIndex(currentIndex, true);
    } else {
      void startFmPlayback(batch, pointer);
    }
  };

  const handleNext = () => {
    if (usingLiveFmQueue) {
      void playNext(false);
    } else if (pointer + 1 < batch.length) {
      const nextIdx = pointer + 1;
      setPointer(nextIdx);
      void startFmPlayback(batch, nextIdx);
    } else {
      void loadBatch(true);
    }
  };

  const handleTrash = () => {
    if (usingLiveFmQueue) {
      void trashCurrentFmTrack();
      return;
    }
    const trashedId = activeTrack.id;
    const trashedName = activeTrack.name;
    void tauriApi.neteaseFmTrash(trashedId).catch((err) => {
      showToast(`FM 移出反馈失败：${getErrorMessage(err)}`);
    });
    showToast(`已移出不喜欢：${trashedName}`);
    const remaining = batch.filter((t) => t.id !== trashedId);
    if (remaining.length === 0) {
      setBatch([]);
      setPointer(0);
      void loadBatch(false);
    } else {
      setBatch(remaining);
      setPointer((prev) => Math.min(prev, remaining.length - 1));
    }
  };

  return (
    <div className="min-h-[var(--page-min-h)] flex flex-col justify-between gap-10">
      {/* Top Frequency Strip */}
      <div className="flex items-center justify-between border-b border-hairline pb-4">
        <div className="flex items-center gap-2.5 font-mono-num text-caption tracking-[0.14em] uppercase text-ink-secondary">
          <span
            className={`w-1.5 h-1.5 rounded-full bg-signal ${
              isCurrentFm && isPlaying ? "signal-pulse" : ""
            }`}
          />
          <span>PERSONAL FM · CHANNEL 02</span>
        </div>
      </div>

      {/* Asymmetric Golden Stage — centered max-width container with viewport-scaled strict 1:1 cover */}
      <div className="w-full max-w-[1340px] mx-auto flex flex-col md:flex-row items-center justify-center gap-10 lg:gap-16 2xl:gap-20 py-2">
        <div
          className="flex flex-col items-start shrink-0"
          style={{ width: "clamp(240px, min(32vw, 50vh), 540px)" }}
        >
          <div
            key={activeTrack.id}
            className="hero-cover-enter relative w-full aspect-square rounded-cover overflow-hidden cover-frame bg-elevated shadow-[0_28px_72px_rgba(0,0,0,0.75)]"
          >
            <CoverImage
              src={activeTrack.coverUrl}
              alt={activeTrack.name}
              size={640}
              className="absolute inset-0 w-full h-full object-cover"
            />
          </div>
          <div className="mt-3 h-4 w-full flex items-center justify-between font-mono-num text-micro leading-4 text-ink-muted">
            <span>
              {usingLiveFmQueue
                ? `LIVE STREAM · ${String(currentIndex + 1).padStart(2, "0")}`
                : `TRACK ${String(pointer + 1).padStart(2, "0")} / ${String(batch.length).padStart(2, "0")}`}
            </span>
            <span>{qualityDisplayName(activeTrack.maxQuality)}</span>
          </div>
        </div>

        <div className="flex-1 w-full max-w-[580px] min-w-0">
          {/* Fixed-height typography slot keeps control buttons anchored at exact coordinates across tracks */}
          <div className="h-[168px] lg:h-[188px] 2xl:h-[208px] flex flex-col justify-end overflow-hidden">
            <div className="h-5 leading-5 mb-2 min-w-0">
              {activeTrack.album.name ? (
                <button
                  type="button"
                  onClick={() => {
                    if (activeTrack.album.id > 0) {
                      navigate({ page: "album", id: activeTrack.album.id });
                    }
                  }}
                  className="text-body leading-5 text-ink-secondary hover:text-ink-primary transition-colors block truncate max-w-full"
                >
                  {activeTrack.album.name}
                </button>
              ) : null}
            </div>
            <h1 className="text-[34px] lg:text-[42px] 2xl:text-[48px] font-semibold tracking-[-0.03em] leading-[1.15] text-ink-primary line-clamp-2">
              {activeTrack.name}
            </h1>
            <div className="mt-2.5 h-6 leading-6 text-[15px] text-ink-secondary truncate">
              {activeTrack.artists.map((artist, idx) => (
                <span key={artist.id > 0 ? artist.id : `${artist.name}-${idx}`}>
                  {idx > 0 && " / "}
                  <button
                    type="button"
                    onClick={() => {
                      if (artist.id > 0) {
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

          {/* Dedicated Minimal Physical Controls — fixed button widths prevent horizontal shift */}
          <div className="mt-6 flex flex-wrap items-center gap-3">
            <button
              type="button"
              onClick={handlePlayToggle}
              className="h-10 w-[124px] shrink-0 rounded-control bg-ink-primary hover:opacity-90 text-ink-inverse text-body-md font-semibold inline-flex items-center justify-center gap-2 transition-opacity"
            >
              {isCurrentFm && isPlaying ? (
                <>
                  <Pause className="w-4 h-4 fill-current shrink-0" />
                  <span>暂停漫游</span>
                </>
              ) : (
                <>
                  <Play className="w-4 h-4 fill-current shrink-0" />
                  <span>立即播放</span>
                </>
              )}
            </button>

            <button
              type="button"
              onClick={() => void toggleLikeTrack(activeTrack.id)}
              className={`h-10 w-[96px] shrink-0 rounded-control border text-body inline-flex items-center justify-center gap-2 transition-colors ${
                isLiked
                  ? "border-signal/60 text-signal bg-signal-soft"
                  : "border-hairline hover:border-strong text-ink-primary"
              }`}
            >
              <Heart className={`w-4 h-4 shrink-0 ${isLiked ? "fill-current" : ""}`} />
              <span>{isLiked ? "已红心" : "红心"}</span>
            </button>

            <button
              type="button"
              onClick={handleTrash}
              data-tooltip="不喜欢并移出私人 FM"
              className="h-10 w-[96px] shrink-0 rounded-control border border-hairline hover:border-signal/60 hover:text-signal text-body text-ink-secondary inline-flex items-center justify-center gap-2 transition-colors"
            >
              <ThumbsDown className="w-3.5 h-3.5 shrink-0" />
              <span>不喜欢</span>
            </button>

            <button
              type="button"
              onClick={handleNext}
              className="h-10 w-[96px] shrink-0 rounded-control border border-hairline hover:border-strong text-body text-ink-primary inline-flex items-center justify-center gap-2 transition-colors"
            >
              <span>下一首</span>
              <SkipForward className="w-3.5 h-3.5 fill-current shrink-0" />
            </button>
          </div>
        </div>
      </div>

      {/* Upcoming FM Strip — strictly single row of 4 upcoming tracks (excluding current) */}
      <div className="w-full max-w-[1340px] mx-auto border-t border-hairline pt-5">
        <div className="font-mono-num text-2xs tracking-[0.14em] uppercase text-ink-muted mb-3">
          UPCOMING IN THIS FREQUENCY
        </div>
        <div className="grid grid-cols-4 gap-3 min-h-[54px]">
          {upcomingTracks.map((t, pos) => (
            <button
              key={`${t.id}-${pos}`}
              type="button"
              onClick={() => {
                if (usingLiveFmQueue) {
                  void playIndex(currentIndex + 1 + pos, true);
                } else {
                  const target = pointer + 1 + pos;
                  setPointer(target);
                  void startFmPlayback(batch, target);
                }
              }}
              className="h-[54px] flex items-center gap-3 p-2 rounded-cover border border-hairline hover:border-strong hover:bg-white/[0.025] text-left transition-colors min-w-0"
            >
              <div className="w-9 h-9 shrink-0 rounded-cover overflow-hidden cover-frame">
                <CoverImage
                  src={t.coverUrl}
                  alt={t.name}
                  size={96}
                  className="w-full h-full"
                />
              </div>
              <div className="min-w-0 flex-1">
                <div className="text-body-sm font-medium text-ink-primary truncate">
                  {t.name}
                </div>
                <div className="text-micro text-ink-secondary truncate">
                  {t.artists.map((a) => a.name).join(" / ")}
                </div>
              </div>
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}
