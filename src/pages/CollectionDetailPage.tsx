import { useCallback, useEffect, useRef, useState } from "react";
import {
  ArrowLeft,
  Bookmark,
  BookmarkCheck,
  CloudUpload,
  LogIn,
  Pencil,
  Play,
  RefreshCw,
  Trash2,
} from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { CollectionDetailSkeleton } from "@/components/PageSkeletons";
import { TrackTable } from "@/components/TrackTable";
import { SyncStatusBadge } from "@/features/local-library/SyncStatusBadge";
import { useCoverColor } from "@/hooks/useCoverColor";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";
import { useLocalHistoryStore } from "@/stores/useLocalHistoryStore";
import { useLocalLibraryStore } from "@/stores/useLocalLibraryStore";
import { useNavStore } from "@/stores/useNavStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import type { AlbumSummary, NavRoute, Track } from "@/types/music";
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
  albumSummary?: AlbumSummary;
  partial?: boolean;
  totalTrackCount?: number;
  showCoverHeader: boolean;
}

interface CollectionDetailPageProps {
  route: Extract<
    NavRoute,
    { page: "liked" | "recent" | "playlist" | "localPlaylist" | "album" }
  >;
}

export function CollectionDetailPage({ route }: CollectionDetailPageProps) {
  const { initialized, profile, likedPlaylistId, openLoginModal } = useAuthStore(
    useShallow((s) => ({
      initialized: s.initialized,
      profile: s.profile,
      likedPlaylistId: s.likedPlaylistId,
      openLoginModal: s.openLoginModal,
    }))
  );
  const {
    playlists: localPlaylists,
    localAlbumIds,
    syncing,
    openEditPlaylistModal,
    openSyncModal,
    deletePlaylist,
    removeTracksFromPlaylist,
    toggleLocalAlbum,
  } = useLocalLibraryStore(
    useShallow((s) => ({
      playlists: s.playlists,
      localAlbumIds: s.localAlbumIds,
      syncing: s.syncing,
      openEditPlaylistModal: s.openEditPlaylistModal,
      openSyncModal: s.openSyncModal,
      deletePlaylist: s.deletePlaylist,
      removeTracksFromPlaylist: s.removeTracksFromPlaylist,
      toggleLocalAlbum: s.toggleLocalAlbum,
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
  const [subscribing, setSubscribing] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const reqIdRef = useRef(0);
  const isRecent = route.page === "recent";
  const needsAuth = route.page === "liked";
  const activeLocalPlaylist =
    route.page === "localPlaylist"
      ? localPlaylists.find((p) => p.id === route.id) ?? null
      : null;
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
    setSubscribing(false);
    setConfirmDelete(false);
    if (route.page === "localPlaylist") {
      setLoading(false);
      setError(null);
      return;
    }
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
          kicker: `CLOUD PLAYLIST · ${detail.tracks.length} TRACKS`,
          title: detail.name,
          subtitle: detail.creatorName || "网易云歌单",
          description: detail.description,
          coverUrl: detail.coverUrl || detail.tracks[0]?.coverUrl,
          tracks: detail.tracks,
          canSubscribe: false,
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
          albumSummary: {
            id: detail.id,
            name: detail.name,
            coverUrl: detail.coverUrl,
            artistName: artistLine,
            publishTime: detail.publishTime,
            size: detail.tracks.length,
          },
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
  }, [initialized, likedPlaylistId, loadHistory, needsAuth, profile, route]);

  useEffect(() => {
    void loadData();
    return () => {
      reqIdRef.current += 1;
    };
  }, [loadData]);

  useEffect(() => {
    if (route.page !== "localPlaylist") return;
    if (!activeLocalPlaylist) {
      setMeta(null);
      setError("未找到该本地歌单（可能已被删除）");
      return;
    }
    setError(null);
    setMeta({
      kicker: `LOCAL PLAYLIST · ${activeLocalPlaylist.tracks.length} TRACKS`,
      title: activeLocalPlaylist.name,
      subtitle: activeLocalPlaylist.cloudPlaylistId
        ? `已关联云端歌单 #${activeLocalPlaylist.cloudPlaylistId}`
        : "仅保存在本地曲库",
      description: activeLocalPlaylist.description || undefined,
      coverUrl:
        activeLocalPlaylist.coverUrl || activeLocalPlaylist.tracks[0]?.coverUrl,
      tracks: activeLocalPlaylist.tracks,
      showCoverHeader: true,
    });
  }, [activeLocalPlaylist, route.page]);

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
        <div className="w-full max-w-[440px] p-8 rounded-cover bg-surface border border-hairline space-y-4">
          <div className="flex items-center gap-2 font-mono-num text-micro tracking-[0.14em] uppercase text-ink-muted">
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
          onClick={() => void (isRecent ? loadHistory() : loadData())}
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

  const isSubscribed = meta.albumId ? localAlbumIds.has(meta.albumId) : false;

  const handleSubscribe = async () => {
    if (subscribing || !meta.albumSummary) return;
    const reqAtStart = reqIdRef.current;
    setSubscribing(true);
    try {
      await toggleLocalAlbum(meta.albumSummary);
    } finally {
      if (reqIdRef.current === reqAtStart) {
        setSubscribing(false);
      }
    }
  };

  const handleDeleteLocalPlaylist = async () => {
    if (!activeLocalPlaylist || syncing) return;
    if (!confirmDelete) {
      setConfirmDelete(true);
      return;
    }
    const ok = await deletePlaylist(activeLocalPlaylist.id);
    if (ok) {
      navigate({ page: "library" });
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
              {activeLocalPlaylist && (
                <SyncStatusBadge playlist={activeLocalPlaylist} />
              )}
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

              {meta.canSubscribe && meta.albumSummary && (
                <button
                  type="button"
                  onClick={() => void handleSubscribe()}
                  disabled={subscribing || syncing}
                  className={`h-9 px-4 rounded-control border text-body inline-flex items-center gap-1.5 transition-colors ${
                    isSubscribed
                      ? "border-strong bg-elevated text-ink-primary"
                      : "border-hairline hover:border-strong text-ink-secondary hover:text-ink-primary"
                  }`}
                >
                  {isSubscribed ? (
                    <>
                      <BookmarkCheck className="w-3.5 h-3.5" />
                      <span>已收藏到本地</span>
                    </>
                  ) : (
                    <>
                      <Bookmark className="w-3.5 h-3.5" />
                      <span>收藏到本地专辑</span>
                    </>
                  )}
                </button>
              )}

              {activeLocalPlaylist && (
                <>
                  <button
                    type="button"
                    disabled={syncing}
                    onClick={() => openEditPlaylistModal(activeLocalPlaylist)}
                    className="h-9 px-3.5 rounded-control border border-hairline hover:border-strong disabled:opacity-35 text-body-sm text-ink-secondary hover:text-ink-primary inline-flex items-center gap-1.5 transition-colors"
                  >
                    <Pencil className="w-3.5 h-3.5" />
                    <span>编辑</span>
                  </button>
                  <button
                    type="button"
                    disabled={syncing}
                    onClick={() => openSyncModal(activeLocalPlaylist.id)}
                    className="h-9 px-3.5 rounded-control border border-hairline hover:border-strong disabled:opacity-35 text-body-sm text-ink-secondary hover:text-ink-primary inline-flex items-center gap-1.5 transition-colors"
                  >
                    <CloudUpload className="w-3.5 h-3.5" />
                    <span>同步至云端</span>
                  </button>
                  <button
                    type="button"
                    disabled={syncing}
                    onClick={() => void handleDeleteLocalPlaylist()}
                    className={`h-9 px-3.5 rounded-control border text-body-sm inline-flex items-center gap-1.5 transition-colors ${
                      confirmDelete
                        ? "border-signal bg-signal/15 text-signal font-medium"
                        : "border-hairline hover:border-signal/60 text-ink-secondary hover:text-signal"
                    }`}
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                    <span>{confirmDelete ? "再次点击确认删除" : "删除本地歌单"}</span>
                  </button>
                </>
              )}

              {(route.page === "playlist" ||
                route.page === "localPlaylist" ||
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
          route.page === "playlist" ||
          route.page === "localPlaylist" ||
          route.page === "album"
            ? `${route.page}-${route.id}`
            : route.page
        }
        tracks={meta.tracks}
        onRemoveTrack={
          activeLocalPlaylist
            ? (track) => {
                void removeTracksFromPlaylist(activeLocalPlaylist.id, [track.id]);
              }
            : undefined
        }
      />
    </div>
  );
}
