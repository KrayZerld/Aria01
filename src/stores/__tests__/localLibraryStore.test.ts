import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AlbumSummary, LocalLibrarySnapshot, LocalPlaylist, Track } from "@/types/music";

const hoisted = vi.hoisted(() => ({
  mockTauriApi: {
    localLibraryGet: vi.fn(),
    localPlaylistCreate: vi.fn(),
    localPlaylistUpdate: vi.fn(),
    localPlaylistDelete: vi.fn(),
    localPlaylistAddTracks: vi.fn(),
    localPlaylistRemoveTracks: vi.fn(),
    localAlbumToggle: vi.fn(),
    localLibrarySyncPreview: vi.fn(),
    localLibrarySyncPush: vi.fn(),
    localLibraryImportFromCloud: vi.fn(),
  },
}));

vi.mock("@/services/tauriApi", () => ({
  tauriApi: hoisted.mockTauriApi,
  getErrorMessage: (err: unknown) => (err instanceof Error ? err.message : String(err)),
}));

import { useAuthStore } from "@/stores/useAuthStore";
import { useLocalLibraryStore } from "@/stores/useLocalLibraryStore";
import { useToastStore } from "@/stores/useToastStore";

function makeTrack(id: number): Track {
  return {
    id,
    name: `Track ${id}`,
    artists: [{ id: 1, name: "Artist" }],
    album: { id: 100, name: "Album", coverUrl: "https://example.com/a.jpg" },
    durationMs: 210_000,
    coverUrl: "https://example.com/a.jpg",
    playable: true,
    isVip: false,
    maxQuality: "lossless",
  };
}

function makePlaylist(id: string, tracks: Track[] = []): LocalPlaylist {
  return {
    id,
    name: "深夜暗房",
    description: "",
    coverUrl: tracks[0]?.coverUrl ?? "",
    tracks,
    createdAt: 1000,
    updatedAt: 1000,
    cloudPlaylistId: null,
    lastSyncedAt: null,
    dirty: true,
  };
}

const sampleAlbum: AlbumSummary = {
  id: 500,
  name: "Submarine",
  coverUrl: "https://example.com/sub.jpg",
  artistName: "The Marías",
  publishTime: 1717113600000,
  size: 14,
};

describe("useLocalLibraryStore", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useToastStore.setState({ toastMessage: null });
    useAuthStore.setState({
      initialized: true,
      profile: { userId: 42, nickname: "Captain", avatarUrl: "", vipType: 11 },
    });
    useLocalLibraryStore.setState({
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
      syncTargetPlaylistId: null,
    });
  });

  it("loads local library snapshot and supports playlist CRUD + album toggle", async () => {
    const initial: LocalLibrarySnapshot = {
      playlists: [makePlaylist("lp_1")],
      albums: [],
      lastSyncAt: null,
    };
    hoisted.mockTauriApi.localLibraryGet.mockResolvedValueOnce(initial);
    await useLocalLibraryStore.getState().loadLibrary();
    expect(useLocalLibraryStore.getState().loaded).toBe(true);
    expect(useLocalLibraryStore.getState().playlists).toHaveLength(1);

    const updatedPl = makePlaylist("lp_1", [makeTrack(7)]);
    hoisted.mockTauriApi.localPlaylistAddTracks.mockResolvedValueOnce(updatedPl);
    await useLocalLibraryStore.getState().addTracksToPlaylist("lp_1", [makeTrack(7)]);
    expect(useLocalLibraryStore.getState().playlists[0].tracks).toHaveLength(1);

    hoisted.mockTauriApi.localAlbumToggle.mockResolvedValueOnce({
      saved: true,
      snapshot: {
        playlists: [updatedPl],
        albums: [{ album: sampleAlbum, addedAt: 2000, syncedToCloud: false }],
        lastSyncAt: null,
      },
    });
    const saved = await useLocalLibraryStore.getState().toggleLocalAlbum(sampleAlbum);
    expect(saved).toBe(true);
    expect(useLocalLibraryStore.getState().localAlbumIds.has(500)).toBe(true);

    hoisted.mockTauriApi.localPlaylistDelete.mockResolvedValueOnce({
      playlists: [],
      albums: [{ album: sampleAlbum, addedAt: 2000, syncedToCloud: false }],
      lastSyncAt: null,
    });
    const deleted = await useLocalLibraryStore.getState().deletePlaylist("lp_1");
    expect(deleted).toBe(true);
    expect(useLocalLibraryStore.getState().playlists).toHaveLength(0);
  });

  it("blocks local mutations while cloud sync is in progress", async () => {
    useLocalLibraryStore.setState({ syncing: true });
    const created = await useLocalLibraryStore.getState().createPlaylist("Blocked");
    expect(created).toBeNull();
    expect(hoisted.mockTauriApi.localPlaylistCreate).not.toHaveBeenCalled();
    expect(useToastStore.getState().toastMessage).toContain("正在与云端同步");
  });

  it("ignores stale loadLibrary snapshot when a mutation commits in between", async () => {
    let resolveLoad!: (snap: LocalLibrarySnapshot) => void;
    hoisted.mockTauriApi.localLibraryGet.mockImplementationOnce(
      () =>
        new Promise<LocalLibrarySnapshot>((resolve) => {
          resolveLoad = resolve;
        })
    );

    const loadPromise = useLocalLibraryStore.getState().loadLibrary();

    const createdPl = makePlaylist("lp_new");
    hoisted.mockTauriApi.localPlaylistCreate.mockResolvedValueOnce(createdPl);
    await useLocalLibraryStore.getState().createPlaylist("深夜暗房");
    expect(useLocalLibraryStore.getState().playlists.map((p) => p.id)).toEqual(["lp_new"]);

    // Late snapshot without lp_new arrives and must NOT overwrite newer mutation state
    resolveLoad({ playlists: [makePlaylist("lp_old")], albums: [], lastSyncAt: null });
    await loadPromise;

    expect(useLocalLibraryStore.getState().loading).toBe(false);
    expect(useLocalLibraryStore.getState().playlists.map((p) => p.id)).toEqual(["lp_new"]);
  });
});
