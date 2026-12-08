export type QualityLevel = "standard" | "exhigh" | "lossless" | "hires";

export type PlayMode = "sequence" | "loopOne" | "shuffle";

export type EqPreset = "flat" | "vocal" | "bass" | "lateNight";

export type BackendErrorCode =
  | "AUTH_REQUIRED"
  | "TRACK_UNAVAILABLE"
  | "NETWORK"
  | "UPSTREAM_API"
  | "INVALID_INPUT"
  | "STORAGE"
  | "INTERNAL";

export interface BackendErrorPayload {
  code: BackendErrorCode;
  message: string;
}

export interface ArtistRef {
  id: number;
  name: string;
}

export interface AlbumRef {
  id: number;
  name: string;
  coverUrl: string;
}

export interface Track {
  id: number;
  name: string;
  artists: ArtistRef[];
  album: AlbumRef;
  durationMs: number;
  coverUrl: string;
  playable: boolean;
  isVip: boolean;
  maxQuality: QualityLevel;
}

export interface UserProfile {
  userId: number;
  nickname: string;
  avatarUrl: string;
  vipType: number;
}

export interface PlaylistSummary {
  id: number;
  name: string;
  coverUrl: string;
  trackCount: number;
  creatorId: number;
  creatorName: string;
  subscribed: boolean;
  isLikedPlaylist: boolean;
}

export interface PlaylistDetail {
  id: number;
  name: string;
  description: string;
  coverUrl: string;
  creatorId: number;
  creatorName: string;
  trackCount: number;
  subscribed: boolean;
  tracks: Track[];
  partial?: boolean;
}

export interface AlbumSummary {
  id: number;
  name: string;
  coverUrl: string;
  artistName: string;
  publishTime: number;
  size: number;
}

export interface AlbumDetail {
  id: number;
  name: string;
  description: string;
  coverUrl: string;
  artists: ArtistRef[];
  publishTime: number;
  tracks: Track[];
}

export interface ArtistDetail {
  id: number;
  name: string;
  avatarUrl: string;
  briefDesc: string;
  hotTracks: Track[];
  albums: AlbumSummary[];
}

export interface ArtistSummary {
  id: number;
  name: string;
  avatarUrl: string;
  albumSize: number;
  musicSize: number;
}

export interface SearchResult {
  tracks: Track[];
  playlists: PlaylistSummary[];
  albums: AlbumSummary[];
  artists: ArtistSummary[];
  hasMore: boolean;
  total: number;
}

export interface AuthImportResult {
  profile: UserProfile;
  persistWarning: string | null;
}

export interface WebLoginCheckResult {
  status: "pending" | "closed" | "authenticated";
  result: AuthImportResult | null;
}

export interface LyricLine {
  timeMs: number;
  text: string;
}

export interface ResolvedAudio {
  trackId: number;
  qualityKey: string;
  bitrateKbps: number;
  format: string;
  qualityLevel: QualityLevel;
  qualityLabel: string;
  isTrial: boolean;
  trialStartMs: number | null;
  trialEndMs: number | null;
  sourceName: string;
}

export interface CacheStats {
  coverBytes: number;
  coverCount: number;
  audioBytes: number;
  audioCount: number;
  coverLimitMb: number;
  audioLimitMb: number;
}

export type UiScale = 1 | 1.1 | 1.2;

export interface AppSettings {
  preferredQuality: QualityLevel;
  skipTrialTracks: boolean;
  followSystemProxy: boolean;
  minimizeToTray: boolean;
  eqPreset: EqPreset;
  audioCacheLimitMb: number;
  coverCacheLimitMb: number;
  mcpBridgeEnabled: boolean;
  uiScale: UiScale;
}

export interface DjPickMeta {
  reason: string;
  pickedAt: number;
  source?: string;
}

export interface McpBridgeStatus {
  enabled: boolean;
  running: boolean;
  port: number | null;
  runtimeFile: string;
}

export interface LivePlaybackState {
  isPlaying: boolean;
  isFmMode: boolean;
  playMode: PlayMode;
  volume: number;
  muted: boolean;
  eqPreset: EqPreset;
  currentIndex: number;
  currentTimeSec: number;
  durationSec: number;
  currentTrack: Track | null;
  queueLength: number;
  upcomingTracks: Track[];
  nextIsDjPick: boolean;
  djPicks: Record<string, DjPickMeta>;
  updatedAtMs: number;
}

export interface McpCommandEnvelope {
  requestId: string;
  command: string;
  payload: Record<string, unknown>;
}

export interface McpCommandAck {
  requestId: string;
  ok: boolean;
  data?: unknown;
  error?: string;
}

export interface PlaybackSnapshot {
  queue: Track[];
  currentIndex: number;
  volume: number;
  muted: boolean;
  playMode: PlayMode;
  showLyrics: boolean;
  djPicks?: Record<string, DjPickMeta>;
}

export interface HibernateSnapshot {
  currentTimeSec: number;
  isFmMode: boolean;
  heroOpen: boolean;
  queueOpen: boolean;
  navHistory: NavRoute[];
  navIndex: number;
}

export interface WakeupPayload {
  hibernateSnapshot: HibernateSnapshot | null;
  pendingMediaAction: string | null;
  cachedProfile: UserProfile | null;
}

export type NavRoute =
  | { page: "daily" }
  | { page: "fm" }
  | { page: "library" }
  | { page: "liked" }
  | { page: "recent" }
  | { page: "playlist"; id: number }
  | { page: "album"; id: number }
  | { page: "artist"; id: number }
  | { page: "search"; query: string }
  | { page: "settings" }
  | { page: "about" };
