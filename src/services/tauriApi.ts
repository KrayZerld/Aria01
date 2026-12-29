import { invoke } from "@tauri-apps/api/core";
import type {
  AlbumDetail,
  AlbumSummary,
  AppPathsInfo,
  AppSettings,
  AppUpdateInfo,
  ArtistDetail,
  AudioCommandResult,
  AudioSnapshot,
  AudioSourceRef,
  AuthImportResult,
  BackendErrorCode,
  BackendErrorPayload,
  CacheStats,
  EqPreset,
  HibernateSnapshot,
  LyricLine,
  OutputDeviceInfo,
  PlaybackSnapshot,
  PlaylistDetail,
  PlaylistSummary,
  PrepareNextRequest,
  QualityLevel,
  ResolvedAudio,
  SearchResult,
  SleepTimerSetRequest,
  SleepTimerSnapshot,
  Track,
  TrackMediaMeta,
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

export const tauriApi = {
  // Auth
  authGetAccount: () => invokeTyped<UserProfile | null>("auth_get_account"),
  authWebLoginOpen: () => invokeTyped<void>("auth_web_login_open"),
  authWebLoginCheck: () =>
    invokeTyped<WebLoginCheckResult>("auth_web_login_check"),
  authWebLoginClose: () => invokeTyped<void>("auth_web_login_close"),
  authCancelFlow: () => invokeTyped<void>("auth_cancel_flow"),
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
  neteaseUserAlbums: () => invokeTyped<AlbumSummary[]>("netease_user_albums"),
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
  audioLoad: (
    requestId: number,
    source: AudioSourceRef,
    autoPlay: boolean,
    startMs: number,
    trackName?: string | null,
    trackMeta?: TrackMediaMeta | null
  ) =>
    invokeTyped<AudioCommandResult>("audio_load", {
      requestId,
      source,
      trackName: trackName ?? trackMeta?.title ?? null,
      trackMeta: trackMeta ?? null,
      autoPlay,
      startMs,
    }),
  audioPlay: (expectedGeneration: number) =>
    invokeTyped<AudioCommandResult>("audio_play", { expectedGeneration }),
  audioPause: (expectedGeneration: number) =>
    invokeTyped<AudioCommandResult>("audio_pause", { expectedGeneration }),
  audioStop: (expectedGeneration: number) =>
    invokeTyped<AudioCommandResult>("audio_stop", { expectedGeneration }),
  audioFadeOutAndStop: (expectedGeneration: number, durationMs: number) =>
    invokeTyped<AudioCommandResult>("audio_fade_out_and_stop", {
      expectedGeneration,
      durationMs,
    }),
  audioSeek: (expectedGeneration: number, positionMs: number) =>
    invokeTyped<AudioCommandResult>("audio_seek", {
      expectedGeneration,
      positionMs,
    }),
  audioSetVolume: (volume: number) =>
    invokeTyped<AudioCommandResult>("audio_set_volume", { volume }),
  audioSetMuted: (muted: boolean) =>
    invokeTyped<AudioCommandResult>("audio_set_muted", { muted }),
  audioSetTrackFade: (enabled: boolean) =>
    invokeTyped<AudioCommandResult>("audio_set_track_fade", { enabled }),
  audioSetGaplessEnabled: (enabled: boolean) =>
    invokeTyped<AudioCommandResult>("audio_set_gapless_enabled", { enabled }),
  audioPrepareNext: (request: PrepareNextRequest) =>
    invokeTyped<AudioCommandResult>("audio_prepare_next", { request }),
  audioClearNext: () => invokeTyped<AudioCommandResult>("audio_clear_next"),
  audioSetEqPreset: (preset: EqPreset) =>
    invokeTyped<AudioCommandResult>("audio_set_eq_preset", { preset }),
  audioSetLoudnessNormalization: (enabled: boolean) =>
    invokeTyped<AudioCommandResult>("audio_set_loudness_normalization", {
      enabled,
    }),
  audioSetWaveformEnabled: (enabled: boolean) =>
    invokeTyped<AudioCommandResult>("audio_set_waveform_enabled", { enabled }),
  audioPreload: (source: AudioSourceRef) =>
    invokeTyped<AudioCommandResult>("audio_preload", { source }),
  audioClearPreload: () =>
    invokeTyped<AudioCommandResult>("audio_clear_preload"),
  audioGetSnapshot: () =>
    invokeTyped<AudioCommandResult>("audio_get_snapshot"),
  audioListOutputDevices: () =>
    invokeTyped<OutputDeviceInfo[]>("audio_list_output_devices"),
  audioSetOutputDevice: (deviceId: string | null) =>
    invokeTyped<AudioSnapshot>("audio_set_output_device", {
      deviceId: deviceId ?? null,
    }),
  sleepTimerGet: () =>
    invokeTyped<SleepTimerSnapshot>("sleep_timer_get"),
  sleepTimerSet: (request: SleepTimerSetRequest) =>
    invokeTyped<SleepTimerSnapshot>("sleep_timer_set", { request }),
  sleepTimerCancel: () =>
    invokeTyped<SleepTimerSnapshot>("sleep_timer_cancel"),
  cacheGetStats: () => invokeTyped<CacheStats>("cache_get_stats"),
  cacheClear: (target: "all" | "covers" | "audio") =>
    invokeTyped<CacheStats>("cache_clear", { target }),
  settingsGet: () => invokeTyped<AppSettings>("settings_get"),
  settingsSave: (settings: AppSettings) =>
    invokeTyped<AppSettings>("settings_save", { settings }),
  appGetPaths: () => invokeTyped<AppPathsInfo>("app_get_paths"),
  sessionLoad: () => invokeTyped<PlaybackSnapshot>("session_load"),
  sessionSave: (snapshot: PlaybackSnapshot) =>
    invokeTyped<void>("session_save", { snapshot }),
  sessionSaveHibernate: (snapshot: HibernateSnapshot) =>
    invokeTyped<void>("session_save_hibernate", { snapshot }),
  sessionConsumeWakeup: () =>
    invokeTyped<WakeupPayload>("session_consume_wakeup"),
  appMainReady: () => invokeTyped<void>("app_main_ready"),

  // Local Listening History
  localHistoryGet: () => invokeTyped<Track[]>("local_history_get"),
  localHistoryRecord: (track: Track) => invokeTyped<Track[]>("local_history_record", { track }),

  // Manual GitHub Releases Update Check
  checkAppUpdate: () => invokeTyped<AppUpdateInfo>("check_app_update"),
  openReleaseUrl: (url: string) => invokeTyped<void>("open_release_url", { url }),
};
