import { create } from "zustand";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useToastStore } from "@/stores/useToastStore";
import type { AlbumSummary, PlaylistSummary, UserProfile } from "@/types/music";

interface AuthState {
  initialized: boolean;
  profile: UserProfile | null;
  playlists: PlaylistSummary[];
  subscribedAlbums: AlbumSummary[];
  subscribedAlbumIds: Set<number>;
  albumsLoaded: boolean;
  albumsAttempted: boolean;
  albumsLoading: boolean;
  albumsError: string | null;
  likedIds: Set<number>;
  likedPlaylistId: number | null;
  loginModalOpen: boolean;
  openLoginModal: () => void;
  closeLoginModal: () => void;
  hydrateCachedProfile: (profile: UserProfile) => void;
  bootstrap: (forceRefresh?: boolean) => Promise<void>;
  refreshLibrary: (uid?: number) => Promise<void>;
  refreshSubscribedAlbums: () => Promise<void>;
  setAuthenticated: (
    profile: UserProfile,
    persistWarning?: string | null
  ) => Promise<void>;
  logout: () => Promise<void>;
  syncLikedTrackState: (trackId: number, liked: boolean) => void;
  toggleLikeTrack: (trackId: number) => Promise<void>;
  toggleSubscribePlaylist: (
    playlistId: number,
    currentlySubscribed: boolean
  ) => Promise<boolean>;
  toggleSubscribeAlbum: (
    albumId: number,
    currentlySubscribed: boolean
  ) => Promise<boolean>;
}

const notify = (msg: string) => {
  useToastStore.getState().showToast(msg);
};

let bootstrapPromise: Promise<void> | null = null;
let authSessionSeq = 0;
const inFlightLikeIds = new Set<number>();
const inFlightSubscribePlaylistIds = new Set<number>();
const inFlightSubscribeAlbumIds = new Set<number>();

export function resetAuthInternalsForTest(): void {
  bootstrapPromise = null;
  authSessionSeq = 0;
  inFlightLikeIds.clear();
  inFlightSubscribePlaylistIds.clear();
  inFlightSubscribeAlbumIds.clear();
}

export const useAuthStore = create<AuthState>((set, get) => ({
  initialized: false,
  profile: null,
  playlists: [],
  subscribedAlbums: [],
  subscribedAlbumIds: new Set<number>(),
  albumsLoaded: false,
  albumsAttempted: false,
  albumsLoading: false,
  albumsError: null,
  likedIds: new Set<number>(),
  likedPlaylistId: null,
  loginModalOpen: false,

  openLoginModal: () => set({ loginModalOpen: true }),
  closeLoginModal: () => set({ loginModalOpen: false }),

  hydrateCachedProfile: (profile) => {
    const state = get();
    if (!state.initialized && !state.profile) {
      set({ profile, initialized: true });
    }
  },

  bootstrap: async (forceRefresh = false) => {
    if (!forceRefresh && get().initialized) return;
    if (bootstrapPromise) return bootstrapPromise;

    const mySeq = authSessionSeq;
    let currentPromise: Promise<void> | null = null;
    currentPromise = (async () => {
      try {
        const profile = await tauriApi.authGetAccount();
        if (authSessionSeq !== mySeq) return;
        if (profile) {
          set({ profile, initialized: true });
          await get().refreshLibrary(profile.userId);
        } else {
          set({
            profile: null,
            initialized: true,
            playlists: [],
            subscribedAlbums: [],
            subscribedAlbumIds: new Set<number>(),
            albumsLoaded: false,
            albumsAttempted: false,
            albumsLoading: false,
            albumsError: null,
            likedIds: new Set<number>(),
            likedPlaylistId: null,
          });
        }
      } catch (err) {
        console.warn("Auth bootstrap failed:", err);
        if (authSessionSeq !== mySeq) return;
        set((state) => ({
          profile: state.profile,
          initialized: true,
        }));
      } finally {
        if (bootstrapPromise === currentPromise) {
          bootstrapPromise = null;
        }
      }
    })();

    bootstrapPromise = currentPromise;
    return currentPromise;
  },

  refreshLibrary: async (uid) => {
    const targetUid = uid ?? get().profile?.userId;
    if (!targetUid) return;
    const mySeq = authSessionSeq;
    set({ albumsLoading: true });
    try {
      const [playlists, likedList, albums] = await Promise.all([
        tauriApi.neteaseUserPlaylists(targetUid),
        tauriApi.neteaseLikedIds(targetUid),
        tauriApi.neteaseUserAlbums().catch((err) => {
          console.warn("Subscribed albums refresh failed:", err);
          return null;
        }),
      ]);
      if (authSessionSeq !== mySeq || get().profile?.userId !== targetUid) {
        return;
      }
      const likedPlaylist =
        playlists.find((p) => p.isLikedPlaylist) ?? playlists[0];
      set((state) => ({
        playlists,
        likedIds: new Set(likedList),
        likedPlaylistId: likedPlaylist ? likedPlaylist.id : null,
        subscribedAlbums: albums ?? state.subscribedAlbums,
        subscribedAlbumIds: albums
          ? new Set(albums.map((a) => a.id))
          : state.subscribedAlbumIds,
        albumsLoaded: albums !== null ? true : state.albumsLoaded,
        albumsAttempted: albums !== null ? true : state.albumsAttempted,
        albumsError: albums !== null ? null : state.albumsError,
        albumsLoading: false,
      }));
    } catch (err) {
      if (authSessionSeq !== mySeq || get().profile?.userId !== targetUid) {
        return;
      }
      set({ albumsLoading: false });
      notify(`同步私人曲库失败：${getErrorMessage(err)}`);
    }
  },

  refreshSubscribedAlbums: async () => {
    const targetUid = get().profile?.userId;
    if (!targetUid) return;
    const mySeq = authSessionSeq;
    set({ albumsLoading: true, albumsAttempted: true, albumsError: null });
    try {
      const albums = await tauriApi.neteaseUserAlbums();
      if (authSessionSeq !== mySeq || get().profile?.userId !== targetUid) {
        return;
      }
      set({
        subscribedAlbums: albums,
        subscribedAlbumIds: new Set(albums.map((a) => a.id)),
        albumsLoaded: true,
        albumsAttempted: true,
        albumsLoading: false,
        albumsError: null,
      });
    } catch (err) {
      if (authSessionSeq !== mySeq || get().profile?.userId !== targetUid) {
        return;
      }
      const msg = getErrorMessage(err);
      set({
        albumsLoading: false,
        albumsAttempted: true,
        albumsError: msg,
      });
      notify(`加载已收藏专辑失败：${msg}`);
    }
  },

  setAuthenticated: async (profile, persistWarning) => {
    authSessionSeq += 1;
    bootstrapPromise = null;
    inFlightLikeIds.clear();
    inFlightSubscribePlaylistIds.clear();
    inFlightSubscribeAlbumIds.clear();
    set({
      initialized: true,
      profile,
      loginModalOpen: false,
      albumsLoaded: false,
      albumsAttempted: false,
      albumsError: null,
    });
    if (persistWarning) {
      notify(persistWarning);
    }
    await get().refreshLibrary(profile.userId);
  },

  logout: async () => {
    authSessionSeq += 1;
    bootstrapPromise = null;
    inFlightLikeIds.clear();
    inFlightSubscribePlaylistIds.clear();
    inFlightSubscribeAlbumIds.clear();
    try {
      await tauriApi.authLogout();
    } catch (err) {
      notify(`清除本地凭证失败：${getErrorMessage(err)}`);
    } finally {
      set({
        initialized: true,
        profile: null,
        playlists: [],
        subscribedAlbums: [],
        subscribedAlbumIds: new Set<number>(),
        albumsLoaded: false,
        albumsAttempted: false,
        albumsLoading: false,
        albumsError: null,
        likedIds: new Set<number>(),
        likedPlaylistId: null,
      });
    }
  },

  syncLikedTrackState: (trackId, liked) => {
    set((state) => {
      const has = state.likedIds.has(trackId);
      if (has === liked) return state;
      const next = new Set(state.likedIds);
      if (liked) next.add(trackId);
      else next.delete(trackId);
      return { likedIds: next };
    });
  },

  toggleLikeTrack: async (trackId) => {
    const { profile, likedIds, likedPlaylistId } = get();
    if (!profile) {
      set({ loginModalOpen: true });
      return;
    }
    if (inFlightLikeIds.has(trackId)) {
      return;
    }

    const mySeq = authSessionSeq;
    const currentlyLiked = likedIds.has(trackId);
    const nextLiked = !currentlyLiked;
    inFlightLikeIds.add(trackId);
    set((state) => {
      const optimistic = new Set(state.likedIds);
      if (nextLiked) optimistic.add(trackId);
      else optimistic.delete(trackId);
      return { likedIds: optimistic };
    });

    try {
      await tauriApi.neteaseLikeTrack(trackId, nextLiked, likedPlaylistId);
    } catch (err) {
      if (authSessionSeq !== mySeq) return;
      set((state) => {
        const reverted = new Set(state.likedIds);
        if (currentlyLiked) reverted.add(trackId);
        else reverted.delete(trackId);
        return { likedIds: reverted };
      });
      notify(`${nextLiked ? "红心收藏" : "取消红心"}失败：${getErrorMessage(err)}`);
    } finally {
      inFlightLikeIds.delete(trackId);
    }
  },

  toggleSubscribePlaylist: async (playlistId, currentlySubscribed) => {
    const { profile } = get();
    if (!profile) {
      set({ loginModalOpen: true });
      return currentlySubscribed;
    }
    if (inFlightSubscribePlaylistIds.has(playlistId)) {
      return currentlySubscribed;
    }

    const mySeq = authSessionSeq;
    const nextSubscribed = !currentlySubscribed;
    inFlightSubscribePlaylistIds.add(playlistId);
    try {
      await tauriApi.neteaseSubscribePlaylist(playlistId, nextSubscribed);
      if (authSessionSeq !== mySeq) return currentlySubscribed;
      await get().refreshLibrary(profile.userId);
      return authSessionSeq === mySeq ? nextSubscribed : currentlySubscribed;
    } catch (err) {
      if (authSessionSeq === mySeq) {
        notify(
          `${nextSubscribed ? "收藏歌单" : "取消收藏歌单"}失败：${getErrorMessage(err)}`
        );
      }
      return currentlySubscribed;
    } finally {
      inFlightSubscribePlaylistIds.delete(playlistId);
    }
  },

  toggleSubscribeAlbum: async (albumId, currentlySubscribed) => {
    const { profile } = get();
    if (!profile) {
      set({ loginModalOpen: true });
      return currentlySubscribed;
    }
    if (inFlightSubscribeAlbumIds.has(albumId)) {
      return currentlySubscribed;
    }

    const mySeq = authSessionSeq;
    const nextSubscribed = !currentlySubscribed;
    inFlightSubscribeAlbumIds.add(albumId);
    try {
      await tauriApi.neteaseSubscribeAlbum(albumId, nextSubscribed);
      if (authSessionSeq !== mySeq) return currentlySubscribed;
      await get().refreshSubscribedAlbums();
      return authSessionSeq === mySeq ? nextSubscribed : currentlySubscribed;
    } catch (err) {
      if (authSessionSeq === mySeq) {
        notify(
          `${nextSubscribed ? "收藏专辑" : "取消收藏专辑"}失败：${getErrorMessage(err)}`
        );
      }
      return currentlySubscribed;
    } finally {
      inFlightSubscribeAlbumIds.delete(albumId);
    }
  },
}));
