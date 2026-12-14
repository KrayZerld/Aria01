import { useEffect, useRef, useState } from "react";
import { CloudUpload, Heart, ListMusic, LogIn, Play, Plus } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { ArchiveLibrarySkeleton } from "@/components/PageSkeletons";
import { SyncStatusBadge } from "@/features/local-library/SyncStatusBadge";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";
import { useLocalLibraryStore } from "@/stores/useLocalLibraryStore";
import { useNavStore } from "@/stores/useNavStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useToastStore } from "@/stores/useToastStore";
import { formatYear } from "@/utils/format";

type LibraryTab = "playlists" | "albums";

export function ArchiveLibraryPage() {
  const {
    initialized,
    profile,
    playlists: cloudPlaylists,
    likedIds,
    likedPlaylistId,
    openLoginModal,
  } = useAuthStore(
    useShallow((s) => ({
      initialized: s.initialized,
      profile: s.profile,
      playlists: s.playlists,
      likedIds: s.likedIds,
      likedPlaylistId: s.likedPlaylistId,
      openLoginModal: s.openLoginModal,
    }))
  );
  const {
    loaded: localLoaded,
    playlists: localPlaylists,
    albums: localAlbums,
    syncing,
    openCreatePlaylistModal,
    openSyncModal,
  } = useLocalLibraryStore(
    useShallow((s) => ({
      loaded: s.loaded,
      playlists: s.playlists,
      albums: s.albums,
      syncing: s.syncing,
      openCreatePlaylistModal: s.openCreatePlaylistModal,
      openSyncModal: s.openSyncModal,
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

  if (!localLoaded && !initialized) {
    return <ArchiveLibrarySkeleton />;
  }

  const likedPlaylist = cloudPlaylists.find((p) => p.isLikedPlaylist) ?? null;
  const dirtyCount = localPlaylists.filter(
    (p) => p.dirty || p.cloudPlaylistId == null
  ).length;

  const handleQuickPlayPlaylist = async (playlistId: number) => {
    const key = `pl-${playlistId}`;
    if (playingKey !== null) return;
    setPlayingKey(key);
    try {
      const detail = await tauriApi.neteasePlaylistDetail(playlistId);
      if (!mountedRef.current) return;
      const idx = detail.tracks.findIndex((t) => t.playable);
      if (idx >= 0) {
        await playTrackFromList(detail.tracks, idx);
      } else {
        showToast("该歌单暂无可播放曲目");
      }
    } catch (err) {
      if (!mountedRef.current) return;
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
    setPlayingKey(key);
    try {
      const detail = await tauriApi.neteaseAlbumDetail(albumId);
      if (!mountedRef.current) return;
      const idx = detail.tracks.findIndex((t) => t.playable);
      if (idx >= 0) {
        await playTrackFromList(detail.tracks, idx);
      } else {
        showToast("该专辑暂无可播放曲目");
      }
    } catch (err) {
      if (!mountedRef.current) return;
      showToast(`加载专辑失败：${getErrorMessage(err)}`);
    } finally {
      if (mountedRef.current) {
        setPlayingKey(null);
      }
    }
  };

  return (
    <div className="space-y-9">
      {/* Header + Local-First Actions (Top-right keeps only 新建歌单 & 云端同步) */}
      <div className="flex flex-wrap items-end justify-between gap-4 pb-6 border-b border-hairline">
        <div>
          <div className="font-mono-num text-micro tracking-[0.14em] uppercase text-ink-muted">
            ARCHIVE · LIBRARY
          </div>
          <h1 className="mt-1.5 text-[42px] font-semibold tracking-[-0.035em] leading-none text-ink-primary">
            曲库
          </h1>
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            disabled={syncing}
            onClick={openCreatePlaylistModal}
            className="h-8 px-3.5 rounded-control bg-ink-primary hover:opacity-90 disabled:opacity-35 text-ink-inverse text-body-sm font-semibold inline-flex items-center gap-1.5 transition-opacity"
          >
            <Plus className="w-3.5 h-3.5" />
            <span>新建歌单</span>
          </button>
          <button
            type="button"
            disabled={syncing}
            onClick={() => openSyncModal(null)}
            className="h-8 px-3.5 rounded-control border border-hairline hover:border-strong disabled:opacity-35 text-body-sm text-ink-primary inline-flex items-center gap-1.5 transition-colors"
          >
            <CloudUpload className="w-3.5 h-3.5" />
            <span>云端同步</span>
            {dirtyCount > 0 && (
              <span className="px-1.5 py-[1px] rounded-cover bg-signal/15 text-signal font-mono-num text-[10px]">
                {dirtyCount}
              </span>
            )}
          </button>
        </div>
      </div>

      {/* Featured Liked Archive Banner (Stays Direct-to-Cloud) */}
      <section className="grid grid-cols-1 sm:grid-cols-12 border border-hairline bg-surface rounded-cover overflow-hidden">
        <div className="sm:col-span-8 p-6 sm:p-7 flex flex-col justify-between gap-5">
          <div>
            <div className="flex items-center gap-2 font-mono-num text-micro tracking-[0.14em] uppercase text-ink-secondary">
              <span className="w-1.5 h-1.5 rounded-full bg-signal" />
              <span>
                LIKED ARCHIVE · CLOUD DIRECT
                {profile ? ` · ${likedPlaylist?.trackCount ?? likedIds.size} TRACKS` : ""}
              </span>
            </div>
            <h2 className="mt-2 text-[26px] font-semibold tracking-[-0.025em] text-ink-primary">
              {likedPlaylist?.name || "我喜欢的音乐"}
            </h2>
            <p className="mt-1 text-body text-ink-secondary">
              {profile
                ? "红心私人馆藏直连网易云实时同步，随时一键连播或翻阅完整列表。"
                : "登录网易云账号即可同步「我喜欢的音乐」，下方本地歌单与专辑可随时离线管理。"}
            </p>
          </div>
          <div className="flex items-center gap-3">
            {profile ? (
              <>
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
              </>
            ) : (
              <button
                type="button"
                onClick={openLoginModal}
                className="h-8 px-4 rounded-control bg-ink-primary hover:opacity-90 text-ink-inverse text-body-sm font-semibold inline-flex items-center gap-1.5 transition-opacity"
              >
                <LogIn className="w-3.5 h-3.5" />
                <span>登录同步红心与云端</span>
              </button>
            )}
          </div>
        </div>

        <div className="sm:col-span-4 border-t sm:border-t-0 sm:border-l border-hairline p-6 flex items-center justify-center bg-canvas/60">
          <button
            type="button"
            onClick={() => (profile ? navigate({ page: "liked" }) : openLoginModal())}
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

      {/* Tab Content: Local Playlists or Local Albums (Tabs placed at section header) */}
      <section className="space-y-4">
        <div className="flex items-center justify-between gap-4 border-b border-hairline">
          <div className="flex items-center gap-6 text-body-md">
            <button
              type="button"
              onClick={() => setTab("playlists")}
              className={`pb-2 border-b-2 inline-flex items-baseline gap-1.5 transition-colors ${
                tab === "playlists"
                  ? "border-ink-primary text-ink-primary font-medium"
                  : "border-transparent text-ink-secondary hover:text-ink-primary"
              }`}
            >
              <span>本地歌单</span>
              <span className="font-mono-num text-caption text-ink-muted">
                {localPlaylists.length}
              </span>
            </button>

            <button
              type="button"
              onClick={() => setTab("albums")}
              className={`pb-2 border-b-2 inline-flex items-baseline gap-1.5 transition-colors ${
                tab === "albums"
                  ? "border-ink-primary text-ink-primary font-medium"
                  : "border-transparent text-ink-secondary hover:text-ink-primary"
              }`}
            >
              <span>本地专辑</span>
              <span className="font-mono-num text-caption text-ink-muted">
                {localAlbums.length}
              </span>
            </button>
          </div>

          <span className="pb-2 font-mono-num text-micro tracking-[0.12em] uppercase text-ink-muted">
            SAVED COLLECTION
          </span>
        </div>

        {tab === "playlists" ? (
          localPlaylists.length === 0 ? (
            <div className="py-14 text-center space-y-3 border border-hairline rounded-cover">
              <p className="text-body-md text-ink-muted">
                暂无本地歌单，可新建歌单或从网易云导入
              </p>
              <div className="flex items-center justify-center gap-2.5">
                <button
                  type="button"
                  onClick={openCreatePlaylistModal}
                  className="h-8 px-4 rounded-control bg-ink-primary text-ink-inverse text-body-sm font-semibold inline-flex items-center gap-1.5"
                >
                  <Plus className="w-3.5 h-3.5" />
                  <span>新建本地歌单</span>
                </button>
                <button
                  type="button"
                  onClick={() => openSyncModal(null, "import")}
                  className="h-8 px-4 rounded-control border border-hairline hover:border-strong text-body-sm text-ink-primary inline-flex items-center gap-1.5"
                >
                  <CloudUpload className="w-3.5 h-3.5" />
                  <span>从云端导入</span>
                </button>
              </div>
            </div>
          ) : (
            <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6 2xl:grid-cols-7 gap-x-5 2xl:gap-x-6 gap-y-8">
              {localPlaylists.map((pl) => (
                <div key={pl.id} className="group space-y-2.5 min-w-0">
                  <div className="relative aspect-square w-full rounded-cover overflow-hidden cover-frame bg-elevated">
                    <button
                      type="button"
                      onClick={() => navigate({ page: "localPlaylist", id: pl.id })}
                      className="w-full h-full flex items-center justify-center"
                    >
                      {pl.coverUrl ? (
                        <CoverImage
                          src={pl.coverUrl}
                          alt={pl.name}
                          size={360}
                          className="w-full h-full group-hover:scale-[1.04] transition-transform duration-500"
                        />
                      ) : (
                        <ListMusic className="w-10 h-10 text-ink-muted" />
                      )}
                    </button>
                    {pl.tracks.length > 0 && (
                      <button
                        type="button"
                        aria-label="播放此本地歌单"
                        data-tooltip="播放此本地歌单"
                        onClick={(e) => {
                          e.stopPropagation();
                          const firstPlayable = pl.tracks.findIndex((t) => t.playable);
                          if (firstPlayable >= 0) {
                            void playTrackFromList(pl.tracks, firstPlayable);
                          } else {
                            showToast("该歌单暂无可播放曲目");
                          }
                        }}
                        className="opacity-0 group-hover:opacity-100 absolute bottom-2.5 right-2.5 w-8 h-8 rounded-full bg-ink-primary text-ink-inverse flex items-center justify-center shadow-lg hover:scale-105 transition-all"
                      >
                        <Play className="w-3.5 h-3.5 fill-current translate-x-[1px]" />
                      </button>
                    )}
                  </div>

                  <button
                    type="button"
                    onClick={() => navigate({ page: "localPlaylist", id: pl.id })}
                    className="w-full text-left space-y-1 block min-w-0"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-body-md font-medium text-ink-primary truncate group-hover:underline">
                        {pl.name}
                      </span>
                      <SyncStatusBadge playlist={pl} />
                    </div>
                    <div className="text-label text-ink-secondary truncate font-mono-num">
                      {pl.tracks.length} 首曲目
                    </div>
                  </button>
                </div>
              ))}
            </div>
          )
        ) : localAlbums.length === 0 ? (
          <div className="py-14 text-center space-y-3 border border-hairline rounded-cover">
            <p className="text-body-md text-ink-muted">
              暂无本地收藏专辑，可在任意专辑页收藏或从云端导入
            </p>
            <button
              type="button"
              onClick={() => openSyncModal(null, "import")}
              className="h-8 px-4 rounded-control border border-hairline hover:border-strong text-body-sm text-ink-primary inline-flex items-center gap-1.5"
            >
              <CloudUpload className="w-3.5 h-3.5" />
              <span>从云端导入专辑</span>
            </button>
          </div>
        ) : (
          <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6 2xl:grid-cols-7 gap-x-5 2xl:gap-x-6 gap-y-8">
            {localAlbums.map((entry) => {
              const alb = entry.album;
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
                      onClick={(e) => {
                        e.stopPropagation();
                        void handleQuickPlayAlbum(alb.id);
                      }}
                      className="opacity-0 group-hover:opacity-100 absolute bottom-2.5 right-2.5 w-8 h-8 rounded-full bg-ink-primary text-ink-inverse flex items-center justify-center shadow-lg hover:scale-105 transition-all"
                    >
                      <Play className="w-3.5 h-3.5 fill-current translate-x-[1px]" />
                    </button>
                  </div>

                  <button
                    type="button"
                    onClick={() => navigate({ page: "album", id: alb.id })}
                    className="w-full text-left space-y-1 block min-w-0"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-body-md font-medium text-ink-primary truncate group-hover:underline">
                        {alb.name}
                      </span>
                      <SyncStatusBadge syncedToCloud={entry.syncedToCloud} />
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
    </div>
  );
}
