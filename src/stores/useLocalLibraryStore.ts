import { create } from "zustand";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";
import { useToastStore } from "@/stores/useToastStore";
import type {
  AlbumSummary,
  CloudImportReport,
  LocalAlbum,
  LocalLibrarySnapshot,
  LocalPlaylist,
  SyncOptions,
  SyncPreview,
  SyncReport,
  Track,
} from "@/types/music";

let libraryRevision = 0;

export interface PlaylistFormModalState {
  open: boolean;
  mode: "create" | "edit";
  editingId?: string;
  initialName?: string;
  initialDescription?: string;
}

interface LocalLibraryState {
  loaded: boolean;
  loading: boolean;
  syncing: boolean;
  playlists: LocalPlaylist[];
  albums: LocalAlbum[];
  localAlbumIds: Set<number>;
  lastSyncAt: number | null;

  // Global modal states so any page/table can invoke local-library workflows cleanly
  addToPlaylistTrack: Track | null;
  playlistForm: PlaylistFormModalState;
  syncModalOpen: boolean;
  syncModalTab: "push" | "import";
  syncTargetPlaylistId: string | null;

  openAddToPlaylist: (track: Track) => void;
  closeAddToPlaylist: () => void;
  openCreatePlaylistModal: () => void;
  openEditPlaylistModal: (playlist: LocalPlaylist) => void;
  closePlaylistForm: () => void;
  openSyncModal: (playlistId?: string | null, tab?: "push" | "import") => void;
  closeSyncModal: () => void;

  loadLibrary: () => Promise<void>;
  createPlaylist: (name: string, description?: string) => Promise<LocalPlaylist | null>;
  updatePlaylist: (
    id: string,
    name: string,
    description?: string
  ) => Promise<LocalPlaylist | null>;
  deletePlaylist: (id: string) => Promise<boolean>;
  addTracksToPlaylist: (id: string, tracks: Track[]) => Promise<LocalPlaylist | null>;
  removeTracksFromPlaylist: (
    id: string,
    trackIds: number[]
  ) => Promise<LocalPlaylist | null>;
  toggleLocalAlbum: (album: AlbumSummary) => Promise<boolean | null>;
  previewCloudSync: (options: SyncOptions) => Promise<SyncPreview>;
  pushCloudSync: (options: SyncOptions) => Promise<SyncReport>;
  importFromCloud: () => Promise<CloudImportReport>;
}

const notify = (msg: string) => {
  useToastStore.getState().showToast(msg);
};

function applySnapshot(snapshot: LocalLibrarySnapshot) {
  return {
    loaded: true,
    playlists: snapshot.playlists,
    albums: snapshot.albums,
    localAlbumIds: new Set(snapshot.albums.map((a) => a.album.id)),
    lastSyncAt: snapshot.lastSyncAt,
  };
}

function upsertPlaylist(list: LocalPlaylist[], updated: LocalPlaylist): LocalPlaylist[] {
  const idx = list.findIndex((p) => p.id === updated.id);
  if (idx < 0) return [updated, ...list];
  const next = [...list];
  next[idx] = updated;
  return next;
}

export const useLocalLibraryStore = create<LocalLibraryState>((set, get) => ({
  loaded: false,
  loading: false,
  syncing: false,
  playlists: [],
  albums: [],
  localAlbumIds: new Set<number>(),
  lastSyncAt: null,

  addToPlaylistTrack: null,
  playlistForm: { open: false, mode: "create" },
  syncModalOpen: false,
  syncModalTab: "push",
  syncTargetPlaylistId: null,

  openAddToPlaylist: (track) => set({ addToPlaylistTrack: track }),
  closeAddToPlaylist: () => set({ addToPlaylistTrack: null }),
  openCreatePlaylistModal: () =>
    set({
      playlistForm: {
        open: true,
        mode: "create",
        initialName: "",
        initialDescription: "",
      },
    }),
  openEditPlaylistModal: (playlist) =>
    set({
      playlistForm: {
        open: true,
        mode: "edit",
        editingId: playlist.id,
        initialName: playlist.name,
        initialDescription: playlist.description,
      },
    }),
  closePlaylistForm: () =>
    set((s) => ({ playlistForm: { ...s.playlistForm, open: false } })),
  openSyncModal: (playlistId = null, tab = "push") =>
    set({
      syncModalOpen: true,
      syncModalTab: playlistId ? "push" : tab,
      syncTargetPlaylistId: playlistId,
    }),
  closeSyncModal: () =>
    set({ syncModalOpen: false, syncModalTab: "push", syncTargetPlaylistId: null }),

  loadLibrary: async () => {
    if (get().loading) return;
    const startRevision = libraryRevision;
    set({ loading: true });
    try {
      const snapshot = await tauriApi.localLibraryGet();
      if (libraryRevision === startRevision) {
        set(applySnapshot(snapshot));
      }
    } catch (err) {
      console.warn("Failed loading local library:", err);
    } finally {
      set({ loading: false });
    }
  },

  createPlaylist: async (name, description) => {
    if (get().syncing) {
      notify("正在与云端同步，请稍后再编辑本地歌单");
      return null;
    }
    try {
      const created = await tauriApi.localPlaylistCreate(name, description);
      libraryRevision += 1;
      set((s) => ({ playlists: [created, ...s.playlists] }));
      notify(`已创建本地歌单「${created.name}」`);
      return created;
    } catch (err) {
      notify(`创建歌单失败：${getErrorMessage(err)}`);
      return null;
    }
  },

  updatePlaylist: async (id, name, description) => {
    if (get().syncing) {
      notify("正在与云端同步，请稍后再编辑本地歌单");
      return null;
    }
    try {
      const updated = await tauriApi.localPlaylistUpdate(id, name, description);
      libraryRevision += 1;
      set((s) => ({ playlists: upsertPlaylist(s.playlists, updated) }));
      notify(`已更新歌单「${updated.name}」`);
      return updated;
    } catch (err) {
      notify(`更新歌单失败：${getErrorMessage(err)}`);
      return null;
    }
  },

  deletePlaylist: async (id) => {
    if (get().syncing) {
      notify("正在与云端同步，请稍后再删除本地歌单");
      return false;
    }
    try {
      const snapshot = await tauriApi.localPlaylistDelete(id);
      libraryRevision += 1;
      set(applySnapshot(snapshot));
      notify("已删除本地歌单（云端歌单不受影响）");
      return true;
    } catch (err) {
      notify(`删除歌单失败：${getErrorMessage(err)}`);
      return false;
    }
  },

  addTracksToPlaylist: async (id, tracks) => {
    if (get().syncing) {
      notify("正在与云端同步，请稍后再修改本地歌单");
      return null;
    }
    try {
      const prevCount = get().playlists.find((p) => p.id === id)?.tracks.length ?? 0;
      const updated = await tauriApi.localPlaylistAddTracks(id, tracks);
      libraryRevision += 1;
      set((s) => ({ playlists: upsertPlaylist(s.playlists, updated) }));
      const added = Math.max(0, updated.tracks.length - prevCount);
      notify(
        added > 0
          ? `已加入「${updated.name}」（+${added} 首）`
          : `曲目已在「${updated.name}」中`
      );
      return updated;
    } catch (err) {
      notify(`加入歌单失败：${getErrorMessage(err)}`);
      return null;
    }
  },

  removeTracksFromPlaylist: async (id, trackIds) => {
    if (get().syncing) {
      notify("正在与云端同步，请稍后再修改本地歌单");
      return null;
    }
    try {
      const updated = await tauriApi.localPlaylistRemoveTracks(id, trackIds);
      libraryRevision += 1;
      set((s) => ({ playlists: upsertPlaylist(s.playlists, updated) }));
      notify(`已从「${updated.name}」移出`);
      return updated;
    } catch (err) {
      notify(`移出曲目失败：${getErrorMessage(err)}`);
      return null;
    }
  },

  toggleLocalAlbum: async (album) => {
    if (get().syncing) {
      notify("正在与云端同步，请稍后再修改本地专辑");
      return null;
    }
    try {
      const res = await tauriApi.localAlbumToggle(album);
      libraryRevision += 1;
      set(applySnapshot(res.snapshot));
      notify(
        res.saved
          ? `已收藏专辑「${album.name}」到本地曲库`
          : `已从本地曲库移出专辑「${album.name}」`
      );
      return res.saved;
    } catch (err) {
      notify(`操作本地专辑失败：${getErrorMessage(err)}`);
      return null;
    }
  },

  previewCloudSync: async (options) => {
    const uid = useAuthStore.getState().profile?.userId;
    if (!uid) {
      useAuthStore.getState().openLoginModal();
      throw new Error("请先登录网易云账号再预览同步");
    }
    return tauriApi.localLibrarySyncPreview(uid, options);
  },

  pushCloudSync: async (options) => {
    const uid = useAuthStore.getState().profile?.userId;
    if (!uid) {
      useAuthStore.getState().openLoginModal();
      throw new Error("请先登录网易云账号再同步到云端");
    }
    if (get().syncing) {
      throw new Error("已有同步任务正在进行中");
    }
    set({ syncing: true });
    try {
      const report = await tauriApi.localLibrarySyncPush(uid, options);
      libraryRevision += 1;
      set(applySnapshot(report.snapshot));
      void useAuthStore.getState().refreshLibrary(uid);
      return report;
    } finally {
      set({ syncing: false });
    }
  },

  importFromCloud: async () => {
    const uid = useAuthStore.getState().profile?.userId;
    if (!uid) {
      useAuthStore.getState().openLoginModal();
      throw new Error("请先登录网易云账号再从云端导入");
    }
    if (get().syncing) {
      throw new Error("已有同步任务正在进行中");
    }
    set({ syncing: true });
    try {
      const report = await tauriApi.localLibraryImportFromCloud(uid);
      libraryRevision += 1;
      set(applySnapshot(report.snapshot));
      return report;
    } finally {
      set({ syncing: false });
    }
  },
}));
