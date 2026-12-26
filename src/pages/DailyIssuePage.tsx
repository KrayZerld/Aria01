import { useCallback, useEffect, useRef, useState } from "react";
import { LogIn, Play, RefreshCw } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { DailyIssueSkeleton } from "@/components/PageSkeletons";
import { TrackTable } from "@/components/TrackTable";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";
import { useNavStore } from "@/stores/useNavStore";
import { useOverlayStore } from "@/stores/useOverlayStore";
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
  const { initialized, profile, openLoginModal } = useAuthStore(
    useShallow((s) => ({
      initialized: s.initialized,
      profile: s.profile,
      openLoginModal: s.openLoginModal,
    }))
  );
  const { hasCurrentTrack, playTrackFromList } = usePlayerStore(
    useShallow((s) => ({
      hasCurrentTrack: s.currentTrack !== null,
      playTrackFromList: s.playTrackFromList,
    }))
  );
  const toggleHeroOpen = useOverlayStore((s) => s.toggleHeroOpen);
  const navigate = useNavStore((s) => s.navigate);

  const [tracks, setTracks] = useState<Track[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const reqIdRef = useRef(0);

  const loadData = useCallback(async () => {
    const myReqId = ++reqIdRef.current;
    if (!initialized) {
      setLoading(true);
      setError(null);
      return;
    }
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
  }, [initialized, profile]);

  useEffect(() => {
    void loadData();
    return () => {
      reqIdRef.current += 1;
    };
  }, [loadData]);

  if (!initialized) {
    return <DailyIssueSkeleton />;
  }

  if (!profile) {
    return (
      <div className="min-h-[var(--page-min-h)] flex items-center justify-center">
        <div className="w-full max-w-[460px] py-8 border-t border-b border-hairline space-y-4">
          <div className="flex items-center gap-2 font-mono-num text-[10.5px] tracking-[0.18em] uppercase text-ink-muted">
            <span className="w-1.5 h-1.5 rounded-full bg-signal" />
            <span>DAILY · {formatTodayIssueDate()}</span>
          </div>
          <h2 className="text-[26px] font-semibold tracking-[-0.03em] text-ink-primary leading-tight">
            登录以查看「每日推荐」
          </h2>
          <p className="text-body-md text-ink-secondary leading-relaxed">
            登录网易云音乐即可同步你的个性化推荐、红心曲库与歌单。未登录状态下，也可点击顶部搜索图标（或按 Ctrl+K）直接搜歌试听。
          </p>
          <div className="pt-2 flex items-center gap-3">
            <button
              type="button"
              onClick={openLoginModal}
              className="h-9 px-5 rounded-control bg-ink-primary hover:opacity-90 text-ink-inverse text-body font-semibold inline-flex items-center gap-2 transition-opacity cursor-pointer"
            >
              <LogIn className="w-3.5 h-3.5" />
              <span>立即登录</span>
            </button>
            <button
              type="button"
              onClick={() => navigate({ page: "search", query: "坂本龙一" })}
              className="h-9 px-4 rounded-control border border-hairline hover:border-strong text-body text-ink-secondary hover:text-ink-primary transition-colors cursor-pointer"
            >
              先去搜歌
            </button>
          </div>
        </div>
      </div>
    );
  }

  if (loading) {
    return <DailyIssueSkeleton />;
  }

  if (error) {
    return (
      <div className="py-20 text-center space-y-3">
        <p className="text-body-md text-ink-secondary">加载失败：{error}</p>
        <button
          type="button"
          onClick={() => void loadData()}
          className="h-8 px-4 rounded-control border border-hairline hover:border-strong text-body-sm text-ink-primary inline-flex items-center gap-1.5 transition-colors"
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
      <section className="grid grid-cols-1 lg:grid-cols-12 gap-8 2xl:gap-12 pb-9 border-b border-hairline items-end">
        <div className="lg:col-span-6 space-y-4">
          <div className="flex items-center gap-2.5 font-mono-num text-caption tracking-[0.14em] uppercase text-ink-secondary">
            <span className="w-1.5 h-1.5 rounded-full bg-signal" />
            <span>DAILY · {formatTodayIssueDate()}</span>
            <span className="text-ink-muted">/</span>
            <span>{tracks.length} TRACKS</span>
          </div>
          <h1 className="text-[44px] sm:text-[52px] 2xl:text-[58px] font-semibold tracking-[-0.035em] leading-[1.04] text-ink-primary">
            每日推荐
          </h1>
          <p className="text-title-sm text-ink-secondary max-w-[480px] leading-relaxed">
            根据你的收听品味每日 06:00 更新
          </p>
          <div className="pt-2 flex items-center gap-3">
            <button
              type="button"
              onClick={handlePlayAll}
              disabled={tracks.length === 0}
              className="h-9 px-5 rounded-control bg-ink-primary hover:opacity-90 disabled:opacity-35 text-ink-inverse text-body font-semibold inline-flex items-center gap-2 transition-opacity"
            >
              <Play className="w-3.5 h-3.5 fill-current" />
              <span>播放全部</span>
            </button>
            {hasCurrentTrack && (
              <button
                type="button"
                onClick={() => toggleHeroOpen(true)}
                className="h-9 px-4 rounded-control border border-hairline hover:border-strong text-body text-ink-primary transition-colors"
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
                  <div className="text-body font-medium text-ink-primary truncate group-hover:underline">
                    {track.name}
                  </div>
                  <div className="text-caption text-ink-secondary truncate mt-0.5">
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
        <div className="flex items-center justify-between font-mono-num text-micro tracking-[0.14em] uppercase text-ink-muted">
          <span>CURATED TRACKLIST</span>
          <span>DAILY EDITION</span>
        </div>
        <TrackTable tracks={tracks} emptyText="今日暂无推荐曲目" />
      </section>
    </div>
  );
}
