import { invoke } from "@tauri-apps/api/core";
import type {
  AlbumDetail,
  AlbumSummary,
  AppSettings,
  ArtistDetail,
  AuthImportResult,
  BackendErrorCode,
  BackendErrorPayload,
  CacheStats,
  CloudImportReport,
  HibernateSnapshot,
  LivePlaybackState,
  LocalAlbumToggleResult,
  LocalLibrarySnapshot,
  LocalPlaylist,
  LyricLine,
  McpBridgeStatus,
  McpCommandAck,
  PlaybackSnapshot,
  PlaylistDetail,
  PlaylistSummary,
  QualityLevel,
  ResolvedAudio,
  SearchResult,
  SyncOptions,
  SyncPreview,
  SyncReport,
  Track,
  UserProfile,
  WakeupPayload,
  WebLoginCheckResult,
} from "@/types/music";

export class TauriCommandError extends Error {
  readonly code: BackendErrorCode;

  constructor(code: BackendErrorCode, message: string) {
    super(message);
    this.name = "TauriCommandError";
    this.code = code;
  }
}

export function isTauriCommandError(err: unknown): err is TauriCommandError {
  return err instanceof TauriCommandError;
}

function isBackendErrorPayload(val: unknown): val is BackendErrorPayload {
  return (
    typeof val === "object" &&
    val !== null &&
    "code" in val &&
    "message" in val &&
    typeof (val as { code: unknown }).code === "string" &&
    typeof (val as { message: unknown }).message === "string"
  );
}

export function getErrorMessage(err: unknown, fallback = "操作失败"): string {
  if (err instanceof Error && err.message) return err.message;
  if (isBackendErrorPayload(err)) return err.message;
  if (typeof err === "string" && err.trim()) return err;
  return fallback;
}

async function invokeTyped<T>(
  cmd: string,
  args?: Record<string, unknown>
): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (err) {
    if (isBackendErrorPayload(err)) {
      throw new TauriCommandError(err.code, err.message);
    }
    if (err instanceof Error) {
      throw new TauriCommandError("INTERNAL", err.message);
    }
    throw new TauriCommandError(
      "INTERNAL",
      typeof err === "string" && err.trim() ? err : "调用底层服务失败"
    );
  }
}

export function detectIsWindows(): boolean {
  return navigator.userAgent.toLowerCase().includes("windows");
}

export function detectIsMacOS(): boolean {
  return navigator.userAgent.toLowerCase().includes("macintosh");
}

function getAriaOrigin(): string {
  // Tauri V2 maps custom URI scheme protocols to http://<scheme>.localhost on Windows WebView2
  return detectIsWindows() ? "http://aria.localhost" : "aria://localhost";
}

const COVER_SIZE_BUCKETS = [96, 160, 240, 360, 480, 640, 900, 1200] as const;

export function resolveCoverRequestSize(
  logicalSize?: number,
  dpr?: number
): number | undefined {
  if (!logicalSize || !Number.isFinite(logicalSize) || logicalSize <= 0) {
    return undefined;
  }
  const rawDpr =
    dpr ?? (typeof window !== "undefined" ? window.devicePixelRatio : 1);
  const clampedDpr = Math.min(
    2.5,
    Math.max(1, Number.isFinite(rawDpr) ? rawDpr : 1)
  );
  const targetPx = Math.ceil(logicalSize * clampedDpr);
  for (const bucket of COVER_SIZE_BUCKETS) {
    if (bucket >= targetPx) return bucket;
  }
  return COVER_SIZE_BUCKETS[COVER_SIZE_BUCKETS.length - 1];
}

export function getCoverProxyUrl(rawUrl: string, size?: number): string {
  if (!rawUrl) return "";
  let target = rawUrl;
  const resolvedSize = resolveCoverRequestSize(size);
  if (resolvedSize && !target.includes("param=")) {
    const sep = target.includes("?") ? "&" : "?";
    target = `${target}${sep}param=${resolvedSize}y${resolvedSize}`;
  }
  return `${getAriaOrigin()}/cover?url=${encodeURIComponent(target)}`;
}

export function getAudioProxyUrl(
  trackId: number,
  qualityKey: string,
  cacheBust?: number
): string {
  const base = `${getAriaOrigin()}/audio/${trackId}/${encodeURIComponent(qualityKey)}`;
  return cacheBust !== undefined ? `${base}?r=${cacheBust}` : base;
}

export const tauriApi = {
  // Auth
  authGetAccount: () => invokeTyped<UserProfile | null>("auth_get_account"),
  authWebLoginOpen: () => invokeTyped<void>("auth_web_login_open"),
  authWebLoginCheck: () =>
    invokeTyped<WebLoginCheckResult>("auth_web_login_check"),
  authWebLoginClose: () => invokeTyped<void>("auth_web_login_close"),
  authImportCookie: (cookie: string) =>
    invokeTyped<AuthImportResult>("auth_import_cookie", { cookie }),
  authLogout: () => invokeTyped<void>("auth_logout"),

  // Netease data
  neteaseDailySongs: () => invokeTyped<Track[]>("netease_daily_songs"),
  neteasePersonalFm: () => invokeTyped<Track[]>("netease_personal_fm"),
  neteaseUserPlaylists: (uid: number) =>
    invokeTyped<PlaylistSummary[]>("netease_user_playlists", { uid }),
  neteasePlaylistDetail: (id: number) =>
    invokeTyped<PlaylistDetail>("netease_playlist_detail", { id }),
  neteaseLikedIds: (uid: number) =>
    invokeTyped<number[]>("netease_liked_ids", { uid }),
  neteaseLikeTrack: (
    trackId: number,
    like: boolean,
    likedPlaylistId?: number | null
  ) =>
    invokeTyped<void>("netease_like_track", {
      trackId,
      like,
      likedPlaylistId: likedPlaylistId ?? undefined,
    }),
  neteaseFmTrash: (trackId: number) =>
    invokeTyped<void>("netease_fm_trash", { trackId }),
  neteaseSubscribePlaylist: (playlistId: number, subscribe: boolean) =>
    invokeTyped<void>("netease_subscribe_playlist", { playlistId, subscribe }),
  neteaseUserAlbums: () => invokeTyped<AlbumSummary[]>("netease_user_albums"),
  neteaseSubscribeAlbum: (albumId: number, subscribe: boolean) =>
    invokeTyped<void>("netease_subscribe_album", { albumId, subscribe }),
  neteaseSearch: (
    keywords: string,
    searchType: number,
    limit = 50,
    offset = 0
  ) =>
    invokeTyped<SearchResult>("netease_search", {
      keywords,
      searchType,
      limit,
      offset,
    }),
  neteaseAlbumDetail: (id: number) =>
    invokeTyped<AlbumDetail>("netease_album_detail", { id }),
  neteaseArtistDetail: (id: number) =>
    invokeTyped<ArtistDetail>("netease_artist_detail", { id }),
  neteaseLyric: (trackId: number) =>
    invokeTyped<LyricLine[]>("netease_lyric", { trackId }),

  // Audio, Cache, Settings, Session & Hibernate Lifecycle
  audioResolve: (track: Track, quality?: QualityLevel) =>
    invokeTyped<ResolvedAudio>("audio_resolve", { track, quality }),
  cacheGetStats: () => invokeTyped<CacheStats>("cache_get_stats"),
  cacheClear: (target: "all" | "covers" | "audio") =>
    invokeTyped<CacheStats>("cache_clear", { target }),
  settingsGet: () => invokeTyped<AppSettings>("settings_get"),
  settingsSave: (settings: AppSettings) =>
    invokeTyped<AppSettings>("settings_save", { settings }),
  sessionLoad: () => invokeTyped<PlaybackSnapshot>("session_load"),
  sessionSave: (snapshot: PlaybackSnapshot) =>
    invokeTyped<void>("session_save", { snapshot }),
  playbackReportState: (playing: boolean) =>
    invokeTyped<void>("playback_report_state", { playing }),
  sessionSaveHibernate: (snapshot: HibernateSnapshot) =>
    invokeTyped<void>("session_save_hibernate", { snapshot }),
  sessionConsumeWakeup: () =>
    invokeTyped<WakeupPayload>("session_consume_wakeup"),
  appMainReady: () => invokeTyped<void>("app_main_ready"),

  // Local MCP Bridge
  mcpGetStatus: () => invokeTyped<McpBridgeStatus>("mcp_get_status"),
  mcpRotateToken: () => invokeTyped<McpBridgeStatus>("mcp_rotate_token"),
  mcpSyncLiveState: (liveState: LivePlaybackState) =>
    invokeTyped<void>("mcp_sync_live_state", { liveState }),
  mcpCommandAck: (ack: McpCommandAck) =>
    invokeTyped<void>("mcp_command_ack", { ack }),

  // Local-First Library & Explicit Cloud Sync
  localHistoryGet: () => invokeTyped<Track[]>("local_history_get"),
  localHistoryRecord: (track: Track) => invokeTyped<Track[]>("local_history_record", { track }),
  localLibraryGet: () => invokeTyped<LocalLibrarySnapshot>("local_library_get"),
  localPlaylistCreate: (name: string, description?: string) =>
    invokeTyped<LocalPlaylist>("local_playlist_create", {
      name,
      description: description ?? undefined,
    }),
  localPlaylistUpdate: (id: string, name: string, description?: string) =>
    invokeTyped<LocalPlaylist>("local_playlist_update", {
      id,
      name,
      description: description !== undefined ? description : undefined,
    }),
  localPlaylistDelete: (id: string) =>
    invokeTyped<LocalLibrarySnapshot>("local_playlist_delete", { id }),
  localPlaylistAddTracks: (id: string, tracks: Track[]) =>
    invokeTyped<LocalPlaylist>("local_playlist_add_tracks", { id, tracks }),
  localPlaylistRemoveTracks: (id: string, trackIds: number[]) =>
    invokeTyped<LocalPlaylist>("local_playlist_remove_tracks", { id, trackIds }),
  localAlbumToggle: (album: AlbumSummary) =>
    invokeTyped<LocalAlbumToggleResult>("local_album_toggle", { album }),
  localLibrarySyncPreview: (uid: number, options: SyncOptions) =>
    invokeTyped<SyncPreview>("local_library_sync_preview", { uid, options }),
  localLibrarySyncPush: (uid: number, options: SyncOptions) =>
    invokeTyped<SyncReport>("local_library_sync_push", { uid, options }),
  localLibraryImportFromCloud: (uid: number) =>
    invokeTyped<CloudImportReport>("local_library_import_from_cloud", { uid }),
};
