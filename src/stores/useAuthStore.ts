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
  albumsLoading: boolean;
  likedIds: Set<number>;
  likedPlaylistId: number | null;
  loginModalOpen: boolean;
  openLoginModal: () => void;
  closeLoginModal: () => void;
  bootstrap: () => Promise<void>;
  refreshLibrary: (uid?: number) => Promise<void>;
  refreshSubscribedAlbums: () => Promise<void>;
  setAuthenticated: (
    profile: UserProfile,
    persistWarning?: string | null
  ) => Promise<void>;
  logout: () => Promise<void>;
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

export function resetAuthInternalsForTest(): void {
  bootstrapPromise = null;
  authSessionSeq = 0;
  inFlightLikeIds.clear();
}

export const useAuthStore = create<AuthState>((set, get) => ({
  initialized: false,
  profile: null,
  playlists: [],
  subscribedAlbums: [],
  subscribedAlbumIds: new Set<number>(),
  albumsLoaded: false,
  albumsLoading: false,
  likedIds: new Set<number>(),
  likedPlaylistId: null,
  loginModalOpen: false,

  openLoginModal: () => set({ loginModalOpen: true }),
  closeLoginModal: () => set({ loginModalOpen: false }),

  bootstrap: async () => {
    if (get().initialized) return;
    if (bootstrapPromise) return bootstrapPromise;

    bootstrapPromise = (async () => {
      try {
        const profile = await tauriApi.authGetAccount();
        set({ profile, initialized: true });
        if (profile) {
          await get().refreshLibrary(profile.userId);
        }
      } catch (err) {
        console.warn("Auth bootstrap failed:", err);
        set({ profile: null, initialized: true });
      } finally {
        bootstrapPromise = null;
      }
    })();

    return bootstrapPromise;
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
      // Drop stale library response if user logged out or switched accounts mid-flight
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
    set({ albumsLoading: true });
    try {
      const albums = await tauriApi.neteaseUserAlbums();
      if (authSessionSeq !== mySeq || get().profile?.userId !== targetUid) {
        return;
      }
      set({
        subscribedAlbums: albums,
        subscribedAlbumIds: new Set(albums.map((a) => a.id)),
        albumsLoaded: true,
        albumsLoading: false,
      });
    } catch (err) {
      if (authSessionSeq !== mySeq || get().profile?.userId !== targetUid) {
        return;
      }
      set({ albumsLoading: false });
      notify(`加载已收藏专辑失败：${getErrorMessage(err)}`);
    }
  },

  setAuthenticated: async (profile, persistWarning) => {
    authSessionSeq += 1;
    inFlightLikeIds.clear();
    set({ profile, loginModalOpen: false });
    if (persistWarning) {
      notify(persistWarning);
    }
    await get().refreshLibrary(profile.userId);
  },

  logout: async () => {
    authSessionSeq += 1;
    inFlightLikeIds.clear();
    try {
      await tauriApi.authLogout();
    } catch (err) {
      notify(`清除本地凭证失败：${getErrorMessage(err)}`);
    } finally {
      set({
        profile: null,
        playlists: [],
        subscribedAlbums: [],
        subscribedAlbumIds: new Set<number>(),
        albumsLoaded: false,
        albumsLoading: false,
        likedIds: new Set<number>(),
        likedPlaylistId: null,
      });
    }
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
      // Revert only this trackId on top of the latest Set so concurrent likes aren't clobbered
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

    const nextSubscribed = !currentlySubscribed;
    try {
      await tauriApi.neteaseSubscribePlaylist(playlistId, nextSubscribed);
      await get().refreshLibrary(profile.userId);
      return nextSubscribed;
    } catch (err) {
      notify(`${nextSubscribed ? "收藏歌单" : "取消收藏歌单"}失败：${getErrorMessage(err)}`);
      return currentlySubscribed;
    }
  },

  toggleSubscribeAlbum: async (albumId, currentlySubscribed) => {
    const { profile } = get();
    if (!profile) {
      set({ loginModalOpen: true });
      return currentlySubscribed;
    }

    const nextSubscribed = !currentlySubscribed;
    try {
      await tauriApi.neteaseSubscribeAlbum(albumId, nextSubscribed);
      await get().refreshSubscribedAlbums();
      return nextSubscribed;
    } catch (err) {
      notify(`${nextSubscribed ? "收藏专辑" : "取消收藏专辑"}失败：${getErrorMessage(err)}`);
      return currentlySubscribed;
    }
  },
}));
