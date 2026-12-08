import { useCallback, useEffect, useRef, useState } from "react";
import {
  ArrowLeft,
  Bookmark,
  BookmarkCheck,
  LogIn,
  Play,
  RefreshCw,
} from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { CollectionDetailSkeleton } from "@/components/PageSkeletons";
import { TrackTable } from "@/components/TrackTable";
import { useCoverColor } from "@/hooks/useCoverColor";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";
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
  canSubscribe?: boolean;
  subscribed?: boolean;
  playlistId?: number;
  albumId?: number;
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
    subscribedAlbumIds,
    openLoginModal,
    toggleSubscribePlaylist,
    toggleSubscribeAlbum,
  } = useAuthStore(
    useShallow((s) => ({
      initialized: s.initialized,
      profile: s.profile,
      likedPlaylistId: s.likedPlaylistId,
      subscribedAlbumIds: s.subscribedAlbumIds,
      openLoginModal: s.openLoginModal,
      toggleSubscribePlaylist: s.toggleSubscribePlaylist,
      toggleSubscribeAlbum: s.toggleSubscribeAlbum,
    }))
  );
  const playTrackFromList = usePlayerStore((s) => s.playTrackFromList);
  const navigate = useNavStore((s) => s.navigate);

  const [meta, setMeta] = useState<CollectionMeta | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [subscribing, setSubscribing] = useState(false);
  const reqIdRef = useRef(0);
  const [ambientR, ambientG, ambientB] = useCoverColor(
    meta?.coverUrl,
    420,
    Boolean(meta?.showCoverHeader && meta?.coverUrl)
  );

  const needsAuth = route.page === "liked" || route.page === "recent";

  const loadData = useCallback(async () => {
    const myReqId = ++reqIdRef.current;
    setSubscribing(false);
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
      } else if (route.page === "recent") {
        const tracks = await tauriApi.neteaseRecentSongs();
        if (reqIdRef.current !== myReqId) return;
        setMeta({
          kicker: `LISTENING LOG · ${tracks.length} RECORDS`,
          title: "最近播放",
          subtitle: "按时间倒序记录近期收听足迹",
          tracks,
          showCoverHeader: false,
        });
      } else if (route.page === "playlist") {
        const detail = await tauriApi.neteasePlaylistDetail(route.id);
        if (reqIdRef.current !== myReqId) return;
        const isOwner = profile ? detail.creatorId === profile.userId : false;
        setMeta({
          kicker: `PLAYLIST · ${detail.tracks.length} TRACKS`,
          title: detail.name,
          subtitle: detail.creatorName || "网易云歌单",
          description: detail.description,
          coverUrl: detail.coverUrl || detail.tracks[0]?.coverUrl,
          tracks: detail.tracks,
          canSubscribe: !isOwner,
          subscribed: detail.subscribed,
          playlistId: detail.id,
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
          canSubscribe: true,
          albumId: detail.id,
          showCoverHeader: true,
        });
      }
    } catch (err) {
      if (reqIdRef.current !== myReqId) return;
      setError(getErrorMessage(err));
    } finally {
      if (reqIdRef.current === myReqId) {
        setLoading(false);
      }
    }
  }, [initialized, likedPlaylistId, needsAuth, profile, route]);

  useEffect(() => {
    void loadData();
    return () => {
      reqIdRef.current += 1;
    };
  }, [loadData]);

  if (needsAuth && !initialized) {
    return <CollectionDetailSkeleton showCover={route.page !== "recent"} />;
  }

  if (needsAuth && !profile) {
    const label = route.page === "liked" ? "我喜欢的音乐" : "最近播放";
    return (
      <div className="min-h-[var(--page-min-h)] flex items-center justify-center">
        <div className="w-full max-w-[440px] p-8 rounded-cover bg-surface border border-hairline space-y-4">
          <div className="flex items-center gap-2 font-mono-num text-micro tracking-[0.14em] uppercase text-ink-muted">
            <span className="w-1.5 h-1.5 rounded-full bg-signal" />
            <span>NETEASE CLOUD MUSIC</span>
          </div>
          <h2 className="text-[26px] font-semibold tracking-[-0.03em] text-ink-primary leading-tight">
            登录以查看「{label}」
          </h2>
          <p className="text-body-md text-ink-secondary leading-relaxed">
            扫码或导入 Cookie 即可同步你的红心馆藏、自建歌单与近期收听记录。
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

  if (loading) {
    return <CollectionDetailSkeleton showCover={route.page !== "recent"} />;
  }

  if (error || !meta) {
    return (
      <div className="py-20 text-center space-y-3">
        <p className="text-body-md text-ink-secondary">
          加载失败：{error ?? "未知错误"}
        </p>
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

  const handlePlayAll = () => {
    const firstPlayable = meta.tracks.findIndex((t) => t.playable);
    if (firstPlayable >= 0) {
      void playTrackFromList(meta.tracks, firstPlayable);
    }
  };

  const isSubscribed = meta.albumId
    ? subscribedAlbumIds.has(meta.albumId)
    : Boolean(meta.subscribed);

  const handleSubscribe = async () => {
    if (subscribing) return;
    const reqAtStart = reqIdRef.current;
    if (meta.playlistId) {
      const targetId = meta.playlistId;
      setSubscribing(true);
      try {
        const next = await toggleSubscribePlaylist(targetId, isSubscribed);
        if (reqIdRef.current !== reqAtStart) return;
        setMeta((prev) =>
          prev && prev.playlistId === targetId ? { ...prev, subscribed: next } : prev
        );
      } finally {
        if (reqIdRef.current === reqAtStart) {
          setSubscribing(false);
        }
      }
    } else if (meta.albumId) {
      setSubscribing(true);
      try {
        await toggleSubscribeAlbum(meta.albumId, isSubscribed);
      } finally {
        if (reqIdRef.current === reqAtStart) {
          setSubscribing(false);
        }
      }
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
            <div className="font-mono-num text-micro tracking-[0.14em] uppercase text-ink-secondary">
              {meta.kicker}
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
                disabled={meta.tracks.length === 0}
                className="h-9 px-5 rounded-control bg-ink-primary hover:opacity-90 disabled:opacity-35 text-ink-inverse text-body font-semibold inline-flex items-center gap-2 transition-opacity"
              >
                <Play className="w-3.5 h-3.5 fill-current" />
                <span>播放全部</span>
              </button>

              {meta.canSubscribe && (meta.playlistId || meta.albumId) && (
                <button
                  type="button"
                  onClick={() => void handleSubscribe()}
                  disabled={subscribing}
                  className={`h-9 px-4 rounded-control border text-body inline-flex items-center gap-1.5 transition-colors ${
                    isSubscribed
                      ? "border-strong bg-elevated text-ink-primary"
                      : "border-hairline hover:border-strong text-ink-secondary hover:text-ink-primary"
                  }`}
                >
                  {isSubscribed ? (
                    <>
                      <BookmarkCheck className="w-3.5 h-3.5" />
                      <span>{meta.albumId ? "已收藏专辑" : "已收藏歌单"}</span>
                    </>
                  ) : (
                    <>
                      <Bookmark className="w-3.5 h-3.5" />
                      <span>{meta.albumId ? "收藏专辑" : "收藏歌单"}</span>
                    </>
                  )}
                </button>
              )}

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
            disabled={meta.tracks.length === 0}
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
