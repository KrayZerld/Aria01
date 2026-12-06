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
  LyricLine,
  PlaybackSnapshot,
  PlaylistDetail,
  PlaylistSummary,
  QualityLevel,
  ResolvedAudio,
  SearchResult,
  Track,
  UserProfile,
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

export function getCoverProxyUrl(rawUrl: string, size?: number): string {
  if (!rawUrl) return "";
  let target = rawUrl;
  if (size && !target.includes("param=")) {
    const sep = target.includes("?") ? "&" : "?";
    target = `${target}${sep}param=${size}y${size}`;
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
  neteaseScrobble: (trackId: number, sourceId: number, playedSecs: number) =>
    invokeTyped<void>("netease_scrobble", { trackId, sourceId, playedSecs }),
  neteaseSubscribePlaylist: (playlistId: number, subscribe: boolean) =>
    invokeTyped<void>("netease_subscribe_playlist", { playlistId, subscribe }),
  neteaseUserAlbums: () => invokeTyped<AlbumSummary[]>("netease_user_albums"),
  neteaseSubscribeAlbum: (albumId: number, subscribe: boolean) =>
    invokeTyped<void>("netease_subscribe_album", { albumId, subscribe }),
  neteaseRecentSongs: () => invokeTyped<Track[]>("netease_recent_songs"),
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

  // Audio, Cache, Settings, Session & System Media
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
  mediaSyncMetadata: (input: {
    title: string;
    artist: string;
    album: string;
    coverUrl?: string;
    durationMs?: number;
  }) => invokeTyped<void>("media_sync_metadata", { input }),
  mediaSyncPlayback: (input: { playing: boolean; positionMs: number }) =>
    invokeTyped<void>("media_sync_playback", { input }),
};
