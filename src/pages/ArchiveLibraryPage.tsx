import { useEffect, useRef, useState } from "react";
import { Heart, LogIn, Play, RefreshCw } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import {
  ArchiveLibrarySkeleton,
  CardGridSkeleton,
} from "@/components/PageSkeletons";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";
import { useNavStore } from "@/stores/useNavStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useToastStore } from "@/stores/useToastStore";
import { formatYear } from "@/utils/format";

type LibraryTab = "playlists" | "albums";

export function ArchiveLibraryPage() {
  const {
    initialized,
    profile,
    playlists,
    playlistsLoaded,
    playlistsLoading,
    playlistsError,
    subscribedAlbums,
    albumsLoaded,
    albumsAttempted,
    albumsLoading,
    albumsError,
    likedIds,
    likedPlaylistId,
    openLoginModal,
    refreshLibrary,
    refreshSubscribedAlbums,
  } = useAuthStore(
    useShallow((s) => ({
      initialized: s.initialized,
      profile: s.profile,
      playlists: s.playlists,
      playlistsLoaded: s.playlistsLoaded,
      playlistsLoading: s.playlistsLoading,
      playlistsError: s.playlistsError,
      subscribedAlbums: s.subscribedAlbums,
      albumsLoaded: s.albumsLoaded,
      albumsAttempted: s.albumsAttempted,
      albumsLoading: s.albumsLoading,
      albumsError: s.albumsError,
      likedIds: s.likedIds,
      likedPlaylistId: s.likedPlaylistId,
      openLoginModal: s.openLoginModal,
      refreshLibrary: s.refreshLibrary,
      refreshSubscribedAlbums: s.refreshSubscribedAlbums,
    }))
  );
  const playTrackFromList = usePlayerStore((s) => s.playTrackFromList);
  const navigate = useNavStore((s) => s.navigate);
  const showToast = useToastStore((s) => s.showToast);

  const [tab, setTab] = useState<LibraryTab>("playlists");
  const [playingKey, setPlayingKey] = useState<string | null>(null);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    if (
      profile &&
      tab === "albums" &&
      !albumsLoaded &&
      !albumsAttempted &&
      !albumsLoading
    ) {
      void refreshSubscribedAlbums();
    }
  }, [
    albumsAttempted,
    albumsLoaded,
    albumsLoading,
    profile,
    refreshSubscribedAlbums,
    tab,
  ]);

  if (!initialized) {
    return <ArchiveLibrarySkeleton />;
  }

  if (!profile) {
    return (
      <div className="min-h-[var(--page-min-h)] flex items-center justify-center">
        <div className="w-full max-w-[440px] p-8 rounded-cover bg-surface border border-hairline space-y-4">
          <div className="flex items-center gap-2 font-mono-num text-micro tracking-[0.14em] uppercase text-ink-muted">
            <span className="w-1.5 h-1.5 rounded-full bg-signal" />
            <span>ARCHIVE · LIBRARY</span>
          </div>
          <h2 className="text-[26px] font-semibold tracking-[-0.03em] text-ink-primary leading-tight">
            登录以同步「私人曲库」
          </h2>
          <p className="text-body-md text-ink-secondary leading-relaxed">
            登录后你的红心音乐、歌单与已收藏专辑将在此集中呈现。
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

  const likedPlaylist = playlists.find((p) => p.isLikedPlaylist) ?? null;
  const shelfPlaylists = playlists.filter((p) => !p.isLikedPlaylist);

  const handleQuickPlayPlaylist = async (playlistId: number) => {
    const key = `pl-${playlistId}`;
    if (playingKey !== null) return;
    const startUid = useAuthStore.getState().profile?.userId;
    setPlayingKey(key);
    try {
      const detail = await tauriApi.neteasePlaylistDetail(playlistId);
      if (
        !mountedRef.current ||
        useAuthStore.getState().profile?.userId !== startUid
      ) {
        return;
      }
      const idx = detail.tracks.findIndex((t) => t.playable);
      if (idx >= 0) {
        await playTrackFromList(detail.tracks, idx);
      } else {
        showToast("该歌单暂无可播放曲目");
      }
    } catch (err) {
      if (
        !mountedRef.current ||
        useAuthStore.getState().profile?.userId !== startUid
      ) {
        return;
      }
      showToast(`加载歌单失败：${getErrorMessage(err)}`);
    } finally {
      if (mountedRef.current) {
        setPlayingKey(null);
      }
    }
  };

  const handleQuickPlayAlbum = async (albumId: number) => {
    const key = `alb-${albumId}`;
    if (playingKey !== null) return;
    const startUid = useAuthStore.getState().profile?.userId;
    setPlayingKey(key);
    try {
      const detail = await tauriApi.neteaseAlbumDetail(albumId);
      if (
        !mountedRef.current ||
        useAuthStore.getState().profile?.userId !== startUid
      ) {
        return;
      }
      const idx = detail.tracks.findIndex((t) => t.playable);
      if (idx >= 0) {
        await playTrackFromList(detail.tracks, idx);
      } else {
        showToast("该专辑暂无可播放曲目");
      }
    } catch (err) {
      if (
        !mountedRef.current ||
        useAuthStore.getState().profile?.userId !== startUid
      ) {
        return;
      }
      showToast(`加载专辑失败：${getErrorMessage(err)}`);
    } finally {
      if (mountedRef.current) {
        setPlayingKey(null);
      }
    }
  };

  return (
    <div className="space-y-9">
      {/* Header + Clean 2-Tab Switcher (歌单 / 专辑) */}
      <div className="flex flex-wrap items-end justify-between gap-4 pb-6 border-b border-hairline">
        <div>
          <div className="font-mono-num text-micro tracking-[0.14em] uppercase text-ink-muted">
            ARCHIVE · LIBRARY
          </div>
          <h1 className="mt-1.5 text-[42px] font-semibold tracking-[-0.035em] leading-none text-ink-primary">
            曲库
          </h1>
        </div>

        <div className="flex items-center gap-7 text-body-md">
          <button
            type="button"
            onClick={() => setTab("playlists")}
            className={`pb-1.5 border-b-2 inline-flex items-baseline gap-1.5 transition-colors ${
              tab === "playlists"
                ? "border-ink-primary text-ink-primary font-medium"
                : "border-transparent text-ink-secondary hover:text-ink-primary"
            }`}
          >
            <span>歌单</span>
            <span className="font-mono-num text-caption text-ink-muted">
              {shelfPlaylists.length}
            </span>
          </button>

          <button
            type="button"
            onClick={() => setTab("albums")}
            className={`pb-1.5 border-b-2 inline-flex items-baseline gap-1.5 transition-colors ${
              tab === "albums"
                ? "border-ink-primary text-ink-primary font-medium"
                : "border-transparent text-ink-secondary hover:text-ink-primary"
            }`}
          >
            <span>专辑</span>
            <span className="font-mono-num text-caption text-ink-muted">
              {subscribedAlbums.length}
            </span>
          </button>
        </div>
      </div>

      {/* Featured Liked Archive Banner */}
      <section className="grid grid-cols-1 sm:grid-cols-12 border border-hairline bg-surface rounded-cover overflow-hidden">
        <div className="sm:col-span-8 p-6 sm:p-7 flex flex-col justify-between gap-5">
          <div>
            <div className="flex items-center gap-2 font-mono-num text-micro tracking-[0.14em] uppercase text-ink-secondary">
              <span className="w-1.5 h-1.5 rounded-full bg-signal" />
              <span>
                LIKED ARCHIVE · {likedPlaylist?.trackCount ?? likedIds.size}{" "}
                TRACKS
              </span>
            </div>
            <h2 className="mt-2 text-[26px] font-semibold tracking-[-0.025em] text-ink-primary">
              {likedPlaylist?.name || "我喜欢的音乐"}
            </h2>
            <p className="mt-1 text-body text-ink-secondary">
              你的红心私人馆藏，随时一键连播或翻阅完整列表。
            </p>
          </div>
          <div className="flex items-center gap-3">
            <button
              type="button"
              disabled={!likedPlaylistId || playingKey !== null}
              onClick={() => {
                if (likedPlaylistId) {
                  void handleQuickPlayPlaylist(likedPlaylistId);
                }
              }}
              className="h-8 px-4 rounded-control bg-ink-primary hover:opacity-90 disabled:opacity-35 text-ink-inverse text-body-sm font-semibold inline-flex items-center gap-1.5 transition-opacity"
            >
              <Play className="w-3 h-3 fill-current" />
              <span>播放红心</span>
            </button>
            <button
              type="button"
              onClick={() => navigate({ page: "liked" })}
              className="h-8 px-4 rounded-control border border-hairline hover:border-strong text-body-sm text-ink-primary transition-colors"
            >
              查看完整列表
            </button>
          </div>
        </div>

        <div className="sm:col-span-4 border-t sm:border-t-0 sm:border-l border-hairline p-6 flex items-center justify-center bg-canvas/60">
          <button
            type="button"
            onClick={() => navigate({ page: "liked" })}
            aria-label="打开我喜欢的音乐"
            className="group relative w-[124px] h-[124px] rounded-cover overflow-hidden cover-frame"
          >
            {likedPlaylist?.coverUrl ? (
              <CoverImage
                src={likedPlaylist.coverUrl}
                alt="我喜欢的音乐"
                size={320}
                className="w-full h-full group-hover:scale-[1.04] transition-transform duration-500"
              />
            ) : (
              <div className="w-full h-full bg-elevated flex items-center justify-center text-signal">
                <Heart className="w-8 h-8 fill-current" />
              </div>
            )}
          </button>
        </div>
      </section>

      {/* Tab Content: Cloud Playlists or Subscribed Cloud Albums */}
      {tab === "playlists" ? (
        <section className="space-y-4">
          <div className="flex items-baseline justify-between pb-2.5 border-b border-hairline">
            <h3 className="font-mono-num text-micro font-medium tracking-[0.14em] uppercase text-ink-muted">
              PLAYLISTS · 歌单
            </h3>
            <span className="font-mono-num text-micro text-ink-muted">
              {shelfPlaylists.length} COLLECTIONS
            </span>
          </div>

          {playlistsLoading && !playlistsLoaded ? (
            <CardGridSkeleton count={10} />
          ) : playlistsError && !playlistsLoaded ? (
            <div className="py-16 text-center space-y-3">
              <p className="text-body-md text-ink-secondary">
                加载歌单失败：{playlistsError}
              </p>
              <button
                type="button"
                onClick={() => void refreshLibrary()}
                className="h-8 px-4 rounded-control border border-hairline hover:border-strong text-body-sm text-ink-primary inline-flex items-center gap-1.5 transition-colors"
              >
                <RefreshCw className="w-3.5 h-3.5" />
                <span>重试</span>
              </button>
            </div>
          ) : shelfPlaylists.length === 0 ? (
            <div className="py-16 text-center text-body-md text-ink-muted">
              暂无歌单
            </div>
          ) : (
            <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6 2xl:grid-cols-7 gap-x-5 2xl:gap-x-6 gap-y-8">
              {shelfPlaylists.map((pl) => (
                <div key={pl.id} className="group space-y-2.5 min-w-0">
                  <div className="relative aspect-square w-full rounded-cover overflow-hidden cover-frame">
                    <button
                      type="button"
                      onClick={() => navigate({ page: "playlist", id: pl.id })}
                      className="w-full h-full block"
                    >
                      <CoverImage
                        src={pl.coverUrl}
                        alt={pl.name}
                        size={360}
                        className="w-full h-full group-hover:scale-[1.04] transition-transform duration-500"
                      />
                    </button>
                    <button
                      type="button"
                      aria-label="播放此歌单"
                      data-tooltip="播放此歌单"
                      disabled={playingKey !== null}
                      onClick={(e) => {
                        e.stopPropagation();
                        void handleQuickPlayPlaylist(pl.id);
                      }}
                      className="opacity-0 group-hover:opacity-100 disabled:opacity-35 absolute bottom-2.5 right-2.5 w-8 h-8 rounded-full bg-ink-primary text-ink-inverse flex items-center justify-center shadow-lg hover:scale-105 transition-all"
                    >
                      <Play className="w-3.5 h-3.5 fill-current translate-x-[1px]" />
                    </button>
                  </div>

                  <button
                    type="button"
                    onClick={() => navigate({ page: "playlist", id: pl.id })}
                    className="w-full text-left space-y-0.5 block min-w-0"
                  >
                    <div className="text-body-md font-medium text-ink-primary truncate group-hover:underline">
                      {pl.name}
                    </div>
                    <div className="text-label text-ink-secondary truncate font-mono-num">
                      {pl.trackCount} 首曲目
                    </div>
                  </button>
                </div>
              ))}
            </div>
          )}
        </section>
      ) : (
        <section className="space-y-4">
          <div className="flex items-baseline justify-between pb-2.5 border-b border-hairline">
            <h3 className="font-mono-num text-micro font-medium tracking-[0.14em] uppercase text-ink-muted">
              SUBSCRIBED ALBUMS · 已收藏专辑
            </h3>
            <span className="font-mono-num text-micro text-ink-muted">
              {subscribedAlbums.length} ALBUMS
            </span>
          </div>

          {albumsLoading && !albumsLoaded ? (
            <CardGridSkeleton count={10} />
          ) : albumsError && !albumsLoaded ? (
            <div className="py-16 text-center space-y-3">
              <p className="text-body-md text-ink-secondary">
                加载已收藏专辑失败：{albumsError}
              </p>
              <button
                type="button"
                onClick={() => void refreshSubscribedAlbums()}
                className="h-8 px-4 rounded-control border border-hairline hover:border-strong text-body-sm text-ink-primary inline-flex items-center gap-1.5 transition-colors"
              >
                <RefreshCw className="w-3.5 h-3.5" />
                <span>重试</span>
              </button>
            </div>
          ) : subscribedAlbums.length === 0 ? (
            <div className="py-16 text-center text-body-md text-ink-muted">
              暂无已收藏专辑
            </div>
          ) : (
            <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6 2xl:grid-cols-7 gap-x-5 2xl:gap-x-6 gap-y-8">
              {subscribedAlbums.map((alb) => {
                const year = formatYear(alb.publishTime);
                return (
                  <div key={alb.id} className="group space-y-2.5 min-w-0">
                    <div className="relative aspect-square w-full rounded-cover overflow-hidden cover-frame">
                      <button
                        type="button"
                        onClick={() => navigate({ page: "album", id: alb.id })}
                        className="w-full h-full block"
                      >
                        <CoverImage
                          src={alb.coverUrl}
                          alt={alb.name}
                          size={360}
                          className="w-full h-full group-hover:scale-[1.04] transition-transform duration-500"
                        />
                      </button>
                      <button
                        type="button"
                        aria-label="播放此专辑"
                        data-tooltip="播放此专辑"
                        disabled={playingKey !== null}
                        onClick={(e) => {
                          e.stopPropagation();
                          void handleQuickPlayAlbum(alb.id);
                        }}
                        className="opacity-0 group-hover:opacity-100 disabled:opacity-35 absolute bottom-2.5 right-2.5 w-8 h-8 rounded-full bg-ink-primary text-ink-inverse flex items-center justify-center shadow-lg hover:scale-105 transition-all"
                      >
                        <Play className="w-3.5 h-3.5 fill-current translate-x-[1px]" />
                      </button>
                    </div>

                    <button
                      type="button"
                      onClick={() => navigate({ page: "album", id: alb.id })}
                      className="w-full text-left space-y-0.5 block min-w-0"
                    >
                      <div className="text-body-md font-medium text-ink-primary truncate group-hover:underline">
                        {alb.name}
                      </div>
                      <div className="text-label text-ink-secondary truncate">
                        {alb.artistName}
                        {year ? (
                          <span className="font-mono-num"> · {year}</span>
                        ) : alb.size > 0 ? (
                          <span className="font-mono-num"> · {alb.size} 首</span>
                        ) : null}
                      </div>
                    </button>
                  </div>
                );
              })}
            </div>
          )}
        </section>
      )}
    </div>
  );
}
