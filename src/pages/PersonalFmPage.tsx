import { useCallback, useEffect, useRef, useState } from "react";
import {
  Heart,
  Loader2,
  LogIn,
  Pause,
  Play,
  RefreshCw,
  SkipForward,
} from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";
import { useNavStore } from "@/stores/useNavStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import type { Track } from "@/types/music";
import { qualityDisplayName } from "@/utils/format";

export function PersonalFmPage() {
  const { profile, likedIds, openLoginModal, toggleLikeTrack } = useAuthStore(
    useShallow((s) => ({
      profile: s.profile,
      likedIds: s.likedIds,
      openLoginModal: s.openLoginModal,
      toggleLikeTrack: s.toggleLikeTrack,
    }))
  );
  const { currentTrackId, isPlaying, playTrackFromList, togglePlay } =
    usePlayerStore(
      useShallow((s) => ({
        currentTrackId: s.currentTrack?.id ?? null,
        isPlaying: s.isPlaying,
        playTrackFromList: s.playTrackFromList,
        togglePlay: s.togglePlay,
      }))
    );
  const navigate = useNavStore((s) => s.navigate);

  const [batch, setBatch] = useState<Track[]>([]);
  const [pointer, setPointer] = useState(0);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const reqIdRef = useRef(0);

  const loadBatch = useCallback(
    async (autoPlayFirst = false) => {
      const myReqId = ++reqIdRef.current;
      if (!profile) {
        setBatch([]);
        setLoading(false);
        setError(null);
        return;
      }
      setLoading(true);
      setError(null);
      try {
        const list = await tauriApi.neteasePersonalFm();
        if (reqIdRef.current !== myReqId) return;
        setBatch(list);
        setPointer(0);
        if (autoPlayFirst && list.length > 0) {
          const firstPlayable = list.findIndex((t) => t.playable);
          if (firstPlayable >= 0) {
            setPointer(firstPlayable);
            void playTrackFromList(list, firstPlayable);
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
    [playTrackFromList, profile]
  );

  useEffect(() => {
    void loadBatch(false);
    return () => {
      reqIdRef.current += 1;
    };
  }, [loadBatch]);

  // Sync pointer if current playback advances to another track in this FM batch
  useEffect(() => {
    if (currentTrackId === null || batch.length === 0) return;
    const matchIdx = batch.findIndex((t) => t.id === currentTrackId);
    if (matchIdx >= 0) {
      setPointer(matchIdx);
    }
  }, [batch, currentTrackId]);

  if (!profile) {
    return (
      <div className="min-h-[calc(100vh-196px)] flex items-center justify-center">
        <div className="w-full max-w-[440px] p-8 rounded-cover bg-surface border border-hairline space-y-4">
          <div className="flex items-center gap-2 font-mono-num text-[10.5px] tracking-[0.14em] uppercase text-ink-muted">
            <span className="w-1.5 h-1.5 rounded-full bg-signal" />
            <span>PERSONAL FM · CHANNEL 02</span>
          </div>
          <h2 className="text-[26px] font-semibold tracking-[-0.03em] text-ink-primary leading-tight">
            登录以开启「私人 FM」
          </h2>
          <p className="text-[13px] text-ink-secondary leading-relaxed">
            连接你的网易云音乐账号后，系统将根据你的听歌口味为你持续推送专属漫游频率。
          </p>
          <div className="pt-2">
            <button
              type="button"
              onClick={openLoginModal}
              className="h-9 px-5 rounded-control bg-ink-primary hover:opacity-90 text-ink-inverse text-[12.5px] font-semibold inline-flex items-center gap-2 transition-opacity"
            >
              <LogIn className="w-3.5 h-3.5" />
              <span>立即登录</span>
            </button>
          </div>
        </div>
      </div>
    );
  }

  if (loading) {
    return (
      <div className="h-64 flex items-center justify-center text-ink-secondary gap-2 text-[13px]">
        <Loader2 className="w-4 h-4 animate-spin text-ink-primary" />
        <span>正在调谐私人 FM 频率...</span>
      </div>
    );
  }

  if (error || batch.length === 0) {
    return (
      <div className="py-20 text-center space-y-3">
        <p className="text-[13px] text-ink-secondary">
          {error ? `加载失败：${error}` : "暂无可漫游曲目"}
        </p>
        <button
          type="button"
          onClick={() => void loadBatch(false)}
          className="h-8 px-4 rounded-control border border-hairline hover:border-strong text-[12px] text-ink-primary inline-flex items-center gap-1.5 transition-colors"
        >
          <RefreshCw className="w-3.5 h-3.5" />
          <span>重试</span>
        </button>
      </div>
    );
  }

  const activeTrack = batch[pointer] ?? batch[0];
  const isCurrentFm = currentTrackId === activeTrack.id;
  const isLiked = likedIds.has(activeTrack.id);

  const handlePlayToggle = () => {
    if (isCurrentFm) {
      void togglePlay();
    } else {
      void playTrackFromList(batch, pointer);
    }
  };

  const handleNext = () => {
    if (pointer + 1 < batch.length) {
      const nextIdx = pointer + 1;
      setPointer(nextIdx);
      void playTrackFromList(batch, nextIdx);
    } else {
      void loadBatch(true);
    }
  };

  return (
    <div className="min-h-[calc(100vh-196px)] flex flex-col justify-between gap-10">
      {/* Top Frequency Strip */}
      <div className="flex items-center justify-between border-b border-hairline pb-4">
        <div className="flex items-center gap-2.5 font-mono-num text-[11px] tracking-[0.14em] uppercase text-ink-secondary">
          <span
            className={`w-1.5 h-1.5 rounded-full bg-signal ${
              isCurrentFm && isPlaying ? "signal-pulse" : ""
            }`}
          />
          <span>PERSONAL FM · CHANNEL 02</span>
        </div>
        <button
          type="button"
          onClick={() => void loadBatch(false)}
          className="h-7 px-3 rounded-control border border-hairline hover:border-strong font-mono-num text-[11px] text-ink-secondary hover:text-ink-primary inline-flex items-center gap-1.5 transition-colors"
        >
          <RefreshCw className="w-3 h-3" />
          <span>刷新一批</span>
        </button>
      </div>

      {/* Asymmetric Golden Stage */}
      <div className="grid grid-cols-1 md:grid-cols-12 gap-10 lg:gap-14 items-center py-2">
        <div className="md:col-span-5 flex flex-col items-start">
          <div
            key={activeTrack.id}
            className="hero-cover-enter w-full max-w-[390px] aspect-square rounded-cover overflow-hidden cover-frame shadow-[0_28px_72px_rgba(0,0,0,0.75)]"
          >
            <CoverImage
              src={activeTrack.coverUrl}
              alt={activeTrack.name}
              size={640}
              className="w-full h-full"
            />
          </div>
          <div className="mt-3 w-full max-w-[390px] flex items-center justify-between font-mono-num text-[10.5px] text-ink-muted">
            <span>
              TRACK {String(pointer + 1).padStart(2, "0")} /{" "}
              {String(batch.length).padStart(2, "0")}
            </span>
            <span>{qualityDisplayName(activeTrack.maxQuality)}</span>
          </div>
        </div>

        <div className="md:col-span-7 space-y-6 min-w-0">
          <div className="space-y-2.5">
            {activeTrack.album.name && (
              <button
                type="button"
                onClick={() => {
                  if (activeTrack.album.id > 0) {
                    navigate({ page: "album", id: activeTrack.album.id });
                  }
                }}
                className="text-[12.5px] text-ink-secondary hover:text-ink-primary transition-colors block truncate max-w-full"
              >
                {activeTrack.album.name}
              </button>
            )}
            <h1 className="text-[36px] lg:text-[44px] font-semibold tracking-[-0.03em] leading-[1.08] text-ink-primary line-clamp-2">
              {activeTrack.name}
            </h1>
            <div className="text-[15px] text-ink-secondary truncate">
              {activeTrack.artists.map((artist, idx) => (
                <span key={`${artist.id}-${idx}`}>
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

          {/* Dedicated Minimal Physical Controls */}
          <div className="pt-2 flex flex-wrap items-center gap-3">
            <button
              type="button"
              onClick={handlePlayToggle}
              className="h-10 px-6 rounded-control bg-ink-primary hover:opacity-90 text-ink-inverse text-[13px] font-semibold inline-flex items-center gap-2 transition-opacity"
            >
              {isCurrentFm && isPlaying ? (
                <>
                  <Pause className="w-4 h-4 fill-current" />
                  <span>暂停漫游</span>
                </>
              ) : (
                <>
                  <Play className="w-4 h-4 fill-current" />
                  <span>立即播放</span>
                </>
              )}
            </button>

            <button
              type="button"
              onClick={() => void toggleLikeTrack(activeTrack.id)}
              className={`h-10 px-4 rounded-control border text-[12.5px] inline-flex items-center gap-2 transition-colors ${
                isLiked
                  ? "border-signal/60 text-signal bg-signal-soft"
                  : "border-hairline hover:border-strong text-ink-primary"
              }`}
            >
              <Heart className={`w-4 h-4 ${isLiked ? "fill-current" : ""}`} />
              <span>{isLiked ? "已红心" : "红心"}</span>
            </button>

            <button
              type="button"
              onClick={handleNext}
              className="h-10 px-4 rounded-control border border-hairline hover:border-strong text-[12.5px] text-ink-primary inline-flex items-center gap-2 transition-colors"
            >
              <span>下一首</span>
              <SkipForward className="w-3.5 h-3.5 fill-current" />
            </button>
          </div>
        </div>
      </div>

      {/* Upcoming FM Strip */}
      <div className="border-t border-hairline pt-5">
        <div className="font-mono-num text-[10px] tracking-[0.14em] uppercase text-ink-muted mb-3">
          UPCOMING IN THIS FREQUENCY
        </div>
        <div className="grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 gap-3">
          {batch.map((t, pos) => {
            const active = pos === pointer;
            return (
              <button
                key={`${t.id}-${pos}`}
                type="button"
                onClick={() => {
                  setPointer(pos);
                  void playTrackFromList(batch, pos);
                }}
                className={`flex items-center gap-3 p-2 rounded-cover border text-left transition-colors min-w-0 ${
                  active
                    ? "border-strong bg-white/[0.04]"
                    : "border-hairline hover:border-strong/70"
                }`}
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
                  <div className="text-[12px] font-medium text-ink-primary truncate">
                    {t.name}
                  </div>
                  <div className="text-[10.5px] text-ink-secondary truncate">
                    {t.artists.map((a) => a.name).join(" / ")}
                  </div>
                </div>
              </button>
            );
          })}
        </div>
      </div>
    </div>
  );
}
