import { useCallback, useEffect, useRef, useState } from "react";
import { ArrowLeft, LogIn, Play, RefreshCw } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { CollectionDetailSkeleton } from "@/components/PageSkeletons";
import { TrackTable } from "@/components/TrackTable";
import { useCoverColor } from "@/hooks/useCoverColor";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";
import { useLocalHistoryStore } from "@/stores/useLocalHistoryStore";
import { useNavStore } from "@/stores/useNavStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import type { NavRoute, Track } from "@/types/music";
import { formatYear } from "@/utils/format";

interface CollectionMeta {
  kicker: string;
  title: string;
  subtitle: string;
  description?: string;
  coverUrl?: string;
  tracks: Track[];
  partial?: boolean;
  totalTrackCount?: number;
  showCoverHeader: boolean;
}

interface CollectionDetailPageProps {
  route: Extract<NavRoute, { page: "liked" | "recent" | "playlist" | "album" }>;
}

export function CollectionDetailPage({ route }: CollectionDetailPageProps) {
  const {
    initialized,
    profile,
    likedPlaylistId,
    playlistsLoaded,
    playlistsLoading,
    playlistsError,
    openLoginModal,
    refreshLibrary,
  } = useAuthStore(
    useShallow((s) => ({
      initialized: s.initialized,
      profile: s.profile,
      likedPlaylistId: s.likedPlaylistId,
      playlistsLoaded: s.playlistsLoaded,
      playlistsLoading: s.playlistsLoading,
      playlistsError: s.playlistsError,
      openLoginModal: s.openLoginModal,
      refreshLibrary: s.refreshLibrary,
    }))
  );
  const {
    tracks: localHistoryTracks,
    loading: localHistoryLoading,
    loaded: localHistoryLoaded,
    error: localHistoryError,
    loadHistory,
  } = useLocalHistoryStore(
    useShallow((s) => ({
      tracks: s.tracks,
      loading: s.loading,
      loaded: s.loaded,
      error: s.error,
      loadHistory: s.loadHistory,
    }))
  );
  const playTrackFromList = usePlayerStore((s) => s.playTrackFromList);
  const navigate = useNavStore((s) => s.navigate);

  const [loadedMeta, setMeta] = useState<CollectionMeta | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const reqIdRef = useRef(0);
  const isRecent = route.page === "recent";
  const needsAuth = route.page === "liked";
  const meta: CollectionMeta | null = isRecent
    ? {
        kicker: `LISTENING LOG · ${localHistoryTracks.length} RECORDS`,
        title: "最近播放",
        subtitle: "按时间倒序记录本地近期收听足迹",
        tracks: localHistoryTracks,
        showCoverHeader: false,
      }
    : loadedMeta;
  const [ambientR, ambientG, ambientB] = useCoverColor(
    meta?.coverUrl,
    420,
    Boolean(meta?.showCoverHeader && meta?.coverUrl)
  );

  const loadData = useCallback(async () => {
    const myReqId = ++reqIdRef.current;
    if (route.page === "recent") {
      setLoading(false);
      setError(null);
      if (!useLocalHistoryStore.getState().loaded) {
        void loadHistory();
      }
      return;
    }
    if (needsAuth && !initialized) {
      setLoading(true);
      setError(null);
      return;
    }
    if (needsAuth && !profile) {
      setMeta(null);
      setLoading(false);
      setError(null);
      return;
    }

    setLoading(true);
    setError(null);

    try {
      if (route.page === "liked") {
        if (!playlistsLoaded && playlistsLoading) {
          return;
        }
        if (!playlistsLoaded && playlistsError) {
          setMeta(null);
          setError(playlistsError);
          setLoading(false);
          return;
        }
        if (!likedPlaylistId) {
          setMeta({
            kicker: "LIKED ARCHIVE · 0 TRACKS",
            title: "我喜欢的音乐",
            subtitle: "暂无红心曲目",
            tracks: [],
            showCoverHeader: true,
          });
        } else {
          const detail = await tauriApi.neteasePlaylistDetail(likedPlaylistId);
          if (reqIdRef.current !== myReqId) return;
          setMeta({
            kicker: `LIKED ARCHIVE · ${detail.tracks.length} TRACKS`,
            title: detail.name || "我喜欢的音乐",
            subtitle: detail.creatorName,
            coverUrl: detail.coverUrl || detail.tracks[0]?.coverUrl,
            tracks: detail.tracks,
            partial: detail.partial,
            totalTrackCount: detail.trackCount,
            showCoverHeader: true,
          });
        }
      } else if (route.page === "playlist") {
        const detail = await tauriApi.neteasePlaylistDetail(route.id);
        if (reqIdRef.current !== myReqId) return;
        setMeta({
          kicker: `PLAYLIST · ${detail.tracks.length} TRACKS`,
          title: detail.name,
          subtitle: detail.creatorName || "网易云歌单",
          description: detail.description,
          coverUrl: detail.coverUrl || detail.tracks[0]?.coverUrl,
          tracks: detail.tracks,
          partial: detail.partial,
          totalTrackCount: detail.trackCount,
          showCoverHeader: true,
        });
      } else if (route.page === "album") {
        const detail = await tauriApi.neteaseAlbumDetail(route.id);
        if (reqIdRef.current !== myReqId) return;
        const year = formatYear(detail.publishTime);
        const artistLine = detail.artists.map((a) => a.name).join(" / ");
        setMeta({
          kicker: year
            ? `ALBUM · ${year} · ${detail.tracks.length} TRACKS`
            : `ALBUM · ${detail.tracks.length} TRACKS`,
          title: detail.name,
          subtitle: artistLine,
          description: detail.description,
          coverUrl: detail.coverUrl,
          tracks: detail.tracks,
          showCoverHeader: true,
        });
      }
    } catch (err) {
      if (reqIdRef.current !== myReqId) return;
      setError(getErrorMessage(err));
    } finally {
      if (
        reqIdRef.current === myReqId &&
        !(route.page === "liked" && !playlistsLoaded && playlistsLoading)
      ) {
        setLoading(false);
      }
    }
  }, [
    initialized,
    likedPlaylistId,
    loadHistory,
    needsAuth,
    playlistsError,
    playlistsLoaded,
    playlistsLoading,
    profile,
    route,
  ]);

  useEffect(() => {
    void loadData();
    return () => {
      reqIdRef.current += 1;
    };
  }, [loadData]);

  const effectiveLoading = isRecent
    ? localHistoryLoading && !localHistoryLoaded
    : loading;
  const effectiveError = isRecent
    ? !localHistoryLoaded
      ? localHistoryError
      : null
    : error;

  if (needsAuth && !initialized) {
    return <CollectionDetailSkeleton showCover />;
  }

  if (needsAuth && !profile) {
    return (
      <div className="min-h-[var(--page-min-h)] flex items-center justify-center">
        <div className="w-full max-w-[460px] py-8 border-t border-b border-hairline space-y-4">
          <div className="flex items-center gap-2 font-mono-num text-[10.5px] tracking-[0.18em] uppercase text-ink-muted">
            <span className="w-1.5 h-1.5 rounded-full bg-signal" />
            <span>NETEASE CLOUD MUSIC</span>
          </div>
          <h2 className="text-[26px] font-semibold tracking-[-0.03em] text-ink-primary leading-tight">
            登录以查看「我喜欢的音乐」
          </h2>
          <p className="text-body-md text-ink-secondary leading-relaxed">
            扫码或导入 Cookie 即可同步你的红心馆藏与云端歌单。
          </p>
          <div className="pt-2">
            <button
              type="button"
              onClick={openLoginModal}
              className="h-9 px-5 rounded-control bg-ink-primary hover:opacity-90 text-ink-inverse text-body font-semibold inline-flex items-center gap-2 transition-opacity cursor-pointer"
            >
              <LogIn className="w-3.5 h-3.5" />
              <span>立即登录</span>
            </button>
          </div>
        </div>
      </div>
    );
  }

  if (effectiveLoading) {
    return <CollectionDetailSkeleton showCover={!isRecent} />;
  }

  if (effectiveError || !meta) {
    return (
      <div className="py-20 text-center space-y-3">
        <p className="text-body-md text-ink-secondary">
          加载失败：{effectiveError ?? "未知错误"}
        </p>
        <button
          type="button"
          onClick={() =>
            void (isRecent
              ? loadHistory()
              : route.page === "liked" && !playlistsLoaded
                ? refreshLibrary()
                : loadData())
          }
          className="h-8 px-4 rounded-control border border-hairline hover:border-strong text-body-sm text-ink-primary inline-flex items-center gap-1.5 transition-colors"
        >
          <RefreshCw className="w-3.5 h-3.5" />
          <span>重试</span>
        </button>
      </div>
    );
  }

  const firstPlayableIndex = meta.tracks.findIndex((t) => t.playable);

  const handlePlayAll = () => {
    if (firstPlayableIndex >= 0) {
      void playTrackFromList(meta.tracks, firstPlayableIndex);
    }
  };

  return (
    <div className="relative space-y-8">
      {/* Ultra-restrained Detail Header Ambient Wash (<= 7.5% opacity, melts into canvas) */}
      {meta.showCoverHeader && meta.coverUrl && (
        <div
          aria-hidden="true"
          className="pointer-events-none absolute -top-10 -left-14 -right-14 h-[340px] z-0 transition-opacity duration-500"
          style={{
            background: `radial-gradient(ellipse 68% 90% at 18% 22%, rgba(${ambientR}, ${ambientG}, ${ambientB}, 0.075) 0%, rgba(${ambientR}, ${ambientG}, ${ambientB}, 0.025) 45%, rgba(9, 9, 11, 0) 78%)`,
          }}
        />
      )}

      {/* Architectural Editorial Header */}
      {meta.showCoverHeader ? (
        <div className="relative z-10 flex flex-col sm:flex-row items-start sm:items-end gap-7 pb-8 border-b border-hairline">
          <div className="w-[172px] h-[172px] shrink-0 rounded-cover overflow-hidden cover-frame shadow-2xl">
            <CoverImage
              src={meta.coverUrl}
              alt={meta.title}
              size={420}
              className="w-full h-full"
            />
          </div>

          <div className="min-w-0 flex-1 space-y-2.5">
            <div className="flex items-center gap-2 font-mono-num text-micro tracking-[0.14em] uppercase text-ink-secondary">
              <span>{meta.kicker}</span>
            </div>
            <h1 className="text-[34px] sm:text-[42px] font-semibold tracking-[-0.03em] leading-[1.08] text-ink-primary truncate">
              {meta.title}
            </h1>
            <p className="text-title-sm text-ink-secondary truncate">
              {meta.subtitle}
            </p>
            {meta.description && (
              <p className="text-body-sm text-ink-muted line-clamp-2 max-w-[680px] leading-relaxed">
                {meta.description}
              </p>
            )}

            <div className="pt-2 flex flex-wrap items-center gap-3">
              <button
                type="button"
                onClick={handlePlayAll}
                disabled={firstPlayableIndex < 0}
                className="h-9 px-5 rounded-control bg-ink-primary hover:opacity-90 disabled:opacity-35 text-ink-inverse text-body font-semibold inline-flex items-center gap-2 transition-opacity"
              >
                <Play className="w-3.5 h-3.5 fill-current" />
                <span>播放全部</span>
              </button>

              {(route.page === "playlist" ||
                route.page === "liked" ||
                route.page === "album") && (
                <button
                  type="button"
                  onClick={() => navigate({ page: "library" })}
                  className="h-9 px-3.5 rounded-control border border-hairline hover:border-strong text-body-sm text-ink-secondary hover:text-ink-primary inline-flex items-center gap-1.5 transition-colors"
                >
                  <ArrowLeft className="w-3.5 h-3.5" />
                  <span>返回曲库</span>
                </button>
              )}
            </div>
          </div>
        </div>
      ) : (
        /* Recent Listening Log Header */
        <div className="pb-6 border-b border-hairline flex flex-wrap items-end justify-between gap-4">
          <div className="space-y-1.5">
            <div className="font-mono-num text-micro tracking-[0.14em] uppercase text-ink-muted">
              {meta.kicker}
            </div>
            <h1 className="text-[42px] font-semibold tracking-[-0.035em] leading-none text-ink-primary">
              {meta.title}
            </h1>
          </div>

          <button
            type="button"
            onClick={handlePlayAll}
            disabled={firstPlayableIndex < 0}
            className="h-9 px-5 rounded-control bg-ink-primary hover:opacity-90 disabled:opacity-35 text-ink-inverse text-body font-semibold inline-flex items-center gap-2 transition-opacity"
          >
            <Play className="w-3.5 h-3.5 fill-current" />
            <span>播放全部</span>
          </button>
        </div>
      )}

      {/* Partial Tracklist Notice (e.g., partial upstream load or >2000 track cap) */}
      {meta.partial && (
        <div className="px-4 py-2.5 rounded-cover bg-surface border border-hairline flex flex-wrap items-center justify-between gap-3 text-body-sm text-ink-secondary">
          <span>
            当前仅加载了 {meta.tracks.length}
            {meta.totalTrackCount && meta.totalTrackCount > meta.tracks.length
              ? ` / ${meta.totalTrackCount}`
              : ""}{" "}
            首曲目（上游接口受限或超过单次加载上限）
          </span>
          <button
            type="button"
            onClick={() => void loadData()}
            className="h-7 px-3 rounded-control border border-hairline hover:border-strong text-label text-ink-primary inline-flex items-center gap-1.5 transition-colors"
          >
            <RefreshCw className="w-3 h-3" />
            <span>重新加载</span>
          </button>
        </div>
      )}

      {/* Swiss Grid Tracklist */}
      <TrackTable
        key={
          route.page === "playlist" || route.page === "album"
            ? `${route.page}-${route.id}`
            : route.page
        }
        tracks={meta.tracks}
      />
    </div>
  );
}
