import { useCallback, useEffect, useRef, useState } from "react";
import { Loader2, LogIn, Play, RefreshCw } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { TrackTable } from "@/components/TrackTable";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";
import { useNavStore } from "@/stores/useNavStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import type { Track } from "@/types/music";

function formatTodayIssueDate(): string {
  const now = new Date();
  const y = now.getFullYear();
  const m = String(now.getMonth() + 1).padStart(2, "0");
  const d = String(now.getDate()).padStart(2, "0");
  return `${y}.${m}.${d}`;
}

export function DailyIssuePage() {
  const { profile, openLoginModal } = useAuthStore(
    useShallow((s) => ({
      profile: s.profile,
      openLoginModal: s.openLoginModal,
    }))
  );
  const { hasCurrentTrack, playTrackFromList, toggleHeroOpen } = usePlayerStore(
    useShallow((s) => ({
      hasCurrentTrack: s.currentTrack !== null,
      playTrackFromList: s.playTrackFromList,
      toggleHeroOpen: s.toggleHeroOpen,
    }))
  );
  const navigate = useNavStore((s) => s.navigate);

  const [tracks, setTracks] = useState<Track[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const reqIdRef = useRef(0);

  const loadData = useCallback(async () => {
    const myReqId = ++reqIdRef.current;
    if (!profile) {
      setTracks([]);
      setLoading(false);
      setError(null);
      return;
    }

    setLoading(true);
    setError(null);
    try {
      const list = await tauriApi.neteaseDailySongs();
      if (reqIdRef.current !== myReqId) return;
      setTracks(list);
    } catch (err) {
      if (reqIdRef.current !== myReqId) return;
      setError(getErrorMessage(err));
    } finally {
      if (reqIdRef.current === myReqId) {
        setLoading(false);
      }
    }
  }, [profile]);

  useEffect(() => {
    void loadData();
    return () => {
      reqIdRef.current += 1;
    };
  }, [loadData]);

  if (!profile) {
    return (
      <div className="min-h-[calc(100vh-196px)] flex items-center justify-center">
        <div className="w-full max-w-[440px] p-8 rounded-cover bg-surface border border-hairline space-y-4">
          <div className="flex items-center gap-2 font-mono-num text-[10.5px] tracking-[0.14em] uppercase text-ink-muted">
            <span className="w-1.5 h-1.5 rounded-full bg-signal" />
            <span>DAILY · {formatTodayIssueDate()}</span>
          </div>
          <h2 className="text-[26px] font-semibold tracking-[-0.03em] text-ink-primary leading-tight">
            登录以查看「每日推荐」
          </h2>
          <p className="text-[13px] text-ink-secondary leading-relaxed">
            扫码或导入 Cookie 即可同步你的个性化推荐、红心曲库与歌单。未登录状态下，也可点击顶部搜索图标（或按 /）直接搜歌试听。
          </p>
          <div className="pt-2 flex items-center gap-3">
            <button
              type="button"
              onClick={openLoginModal}
              className="h-9 px-5 rounded-control bg-ink-primary hover:opacity-90 text-ink-inverse text-[12.5px] font-semibold inline-flex items-center gap-2 transition-opacity"
            >
              <LogIn className="w-3.5 h-3.5" />
              <span>立即登录</span>
            </button>
            <button
              type="button"
              onClick={() => navigate({ page: "search", query: "坂本龙一" })}
              className="h-9 px-4 rounded-control border border-hairline hover:border-strong text-[12.5px] text-ink-secondary hover:text-ink-primary transition-colors"
            >
              先去搜歌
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
        <span>正在策展今日曲目...</span>
      </div>
    );
  }

  if (error) {
    return (
      <div className="py-20 text-center space-y-3">
        <p className="text-[13px] text-ink-secondary">加载失败：{error}</p>
        <button
          type="button"
          onClick={() => void loadData()}
          className="h-8 px-4 rounded-control border border-hairline hover:border-strong text-[12px] text-ink-primary inline-flex items-center gap-1.5 transition-colors"
        >
          <RefreshCw className="w-3.5 h-3.5" />
          <span>重试</span>
        </button>
      </div>
    );
  }

  const featured = tracks.slice(0, 3);

  const handlePlayAll = () => {
    const firstPlayable = tracks.findIndex((t) => t.playable);
    if (firstPlayable >= 0) {
      void playTrackFromList(tracks, firstPlayable);
    }
  };

  return (
    <div className="space-y-10">
      {/* Magazine Issue Masthead */}
      <section className="grid grid-cols-1 lg:grid-cols-12 gap-8 pb-9 border-b border-hairline items-end">
        <div className="lg:col-span-6 space-y-4">
          <div className="flex items-center gap-2.5 font-mono-num text-[11px] tracking-[0.14em] uppercase text-ink-secondary">
            <span className="w-1.5 h-1.5 rounded-full bg-signal" />
            <span>DAILY · {formatTodayIssueDate()}</span>
            <span className="text-ink-muted">/</span>
            <span>{tracks.length} TRACKS</span>
          </div>
          <h1 className="text-[44px] sm:text-[52px] font-semibold tracking-[-0.035em] leading-[1.04] text-ink-primary">
            每日推荐
          </h1>
          <p className="text-[13.5px] text-ink-secondary max-w-[440px] leading-relaxed">
            根据你的收听品味每日 06:00 更新，点击右侧封面可直接开始播放。
          </p>
          <div className="pt-2 flex items-center gap-3">
            <button
              type="button"
              onClick={handlePlayAll}
              disabled={tracks.length === 0}
              className="h-9 px-5 rounded-control bg-ink-primary hover:opacity-90 disabled:opacity-35 text-ink-inverse text-[12.5px] font-semibold inline-flex items-center gap-2 transition-opacity"
            >
              <Play className="w-3.5 h-3.5 fill-current" />
              <span>播放全部</span>
            </button>
            {hasCurrentTrack && (
              <button
                type="button"
                onClick={toggleHeroOpen}
                className="h-9 px-4 rounded-control border border-hairline hover:border-strong text-[12.5px] text-ink-primary transition-colors"
              >
                展开播放页
              </button>
            )}
          </div>
        </div>

        {/* Curated 3-Sleeve Gallery Strip */}
        {featured.length > 0 && (
          <div className="lg:col-span-6 grid grid-cols-3 gap-4">
            {featured.map((track, idx) => (
              <button
                key={`${track.id}-${idx}`}
                type="button"
                onClick={() => void playTrackFromList(tracks, idx)}
                className="group text-left space-y-2.5 min-w-0"
              >
                <div className="relative aspect-square w-full rounded-cover overflow-hidden cover-frame">
                  <CoverImage
                    src={track.coverUrl}
                    alt={track.name}
                    size={360}
                    className="w-full h-full group-hover:scale-[1.04] transition-transform duration-500"
                  />
                  <span className="absolute top-2 left-2 px-1.5 py-0.5 bg-canvas/80 font-mono-num text-[9.5px] text-ink-primary border border-hairline">
                    0{idx + 1}
                  </span>
                </div>
                <div className="min-w-0">
                  <div className="text-[12.5px] font-medium text-ink-primary truncate group-hover:underline">
                    {track.name}
                  </div>
                  <div className="text-[11px] text-ink-secondary truncate mt-0.5">
                    {track.artists.map((a) => a.name).join(" / ")}
                  </div>
                </div>
              </button>
            ))}
          </div>
        )}
      </section>

      {/* Curated Swiss Tracklist */}
      <section className="space-y-4">
        <div className="flex items-center justify-between font-mono-num text-[10.5px] tracking-[0.14em] uppercase text-ink-muted">
          <span>CURATED TRACKLIST</span>
          <span>DAILY EDITION</span>
        </div>
        <TrackTable tracks={tracks} emptyText="今日暂无推荐曲目" />
      </section>
    </div>
  );
}
