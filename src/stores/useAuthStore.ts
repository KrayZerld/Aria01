import { create } from "zustand";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useToastStore } from "@/stores/useToastStore";
import type { AlbumSummary, PlaylistSummary, UserProfile } from "@/types/music";

interface AuthState {
  initialized: boolean;
  profile: UserProfile | null;
  playlists: PlaylistSummary[];
  playlistsLoaded: boolean;
  playlistsLoading: boolean;
  playlistsError: string | null;
  subscribedAlbums: AlbumSummary[];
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
  toggleLikeTrack: (trackId: number) => Promise<void>;
}

const notify = (msg: string) => {
  useToastStore.getState().showToast(msg);
};

function createEmptyAccountLibraryState() {
  return {
    playlists: [] as PlaylistSummary[],
    playlistsLoaded: false,
    playlistsLoading: false,
    playlistsError: null as string | null,
    subscribedAlbums: [] as AlbumSummary[],
    albumsLoaded: false,
    albumsAttempted: false,
    albumsLoading: false,
    albumsError: null as string | null,
    likedIds: new Set<number>(),
    likedPlaylistId: null as number | null,
  };
}

let bootstrapPromise: Promise<void> | null = null;
let authSessionSeq = 0;
let likedMutationSeq = 0;
const inFlightLikeIds = new Set<number>();

export function resetAuthInternalsForTest(): void {
  bootstrapPromise = null;
  authSessionSeq = 0;
  likedMutationSeq = 0;
  inFlightLikeIds.clear();
}

export const useAuthStore = create<AuthState>((set, get) => ({
  initialized: false,
  profile: null,
  ...createEmptyAccountLibraryState(),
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
          const prevUid = get().profile?.userId;
          if (prevUid !== undefined && prevUid !== profile.userId) {
            authSessionSeq += 1;
            inFlightLikeIds.clear();
            set({
              profile,
              initialized: true,
              ...createEmptyAccountLibraryState(),
            });
          } else {
            set({ profile, initialized: true });
          }
          await get().refreshLibrary(profile.userId);
        } else {
          authSessionSeq += 1;
          inFlightLikeIds.clear();
          set({
            profile: null,
            initialized: true,
            ...createEmptyAccountLibraryState(),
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
    const likedSeqAtStart = likedMutationSeq;
    set({ playlistsLoading: true, playlistsError: null });

    const [playlistsRes, likedRes] = await Promise.allSettled([
      tauriApi.neteaseUserPlaylists(targetUid),
      tauriApi.neteaseLikedIds(targetUid),
    ]);

    if (authSessionSeq !== mySeq || get().profile?.userId !== targetUid) {
      return;
    }

    const errors: string[] = [];
    let nextPlaylistsError: string | null = null;

    set((state) => {
      let playlists = state.playlists;
      let playlistsLoaded = state.playlistsLoaded;
      let likedPlaylistId = state.likedPlaylistId;

      if (playlistsRes.status === "fulfilled") {
        playlists = playlistsRes.value;
        playlistsLoaded = true;
        const likedPlaylist = playlists.find((p) => p.isLikedPlaylist) ?? null;
        likedPlaylistId = likedPlaylist ? likedPlaylist.id : null;
      } else {
        const msg = getErrorMessage(playlistsRes.reason);
        nextPlaylistsError = msg;
        errors.push(`歌单加载失败：${msg}`);
      }

      let likedIds = state.likedIds;
      if (likedRes.status === "fulfilled") {
        if (likedSeqAtStart === likedMutationSeq && inFlightLikeIds.size === 0) {
          likedIds = new Set(likedRes.value);
        }
      } else {
        const msg = getErrorMessage(likedRes.reason);
        errors.push(`红心列表加载失败：${msg}`);
      }

      return {
        playlists,
        playlistsLoaded,
        playlistsLoading: false,
        playlistsError: nextPlaylistsError,
        likedIds,
        likedPlaylistId,
      };
    });

    if (errors.length > 0) {
      notify(`同步私人曲库部分失败：${errors.join("；")}`);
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
    const prevUid = get().profile?.userId;
    const accountChanged = prevUid !== undefined && prevUid !== profile.userId;
    authSessionSeq += 1;
    bootstrapPromise = null;
    inFlightLikeIds.clear();
    set({
      initialized: true,
      profile,
      loginModalOpen: false,
      ...(accountChanged
        ? createEmptyAccountLibraryState()
        : {
            playlistsError: null,
            albumsLoaded: false,
            albumsAttempted: false,
            albumsError: null,
          }),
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
    try {
      await tauriApi.authLogout();
    } catch (err) {
      notify(`清除本地凭证失败：${getErrorMessage(err)}`);
    } finally {
      set({
        initialized: true,
        profile: null,
        ...createEmptyAccountLibraryState(),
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
    likedMutationSeq += 1;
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
      if (authSessionSeq === mySeq) {
        likedMutationSeq += 1;
        inFlightLikeIds.delete(trackId);
      }
    }
  },
}));
