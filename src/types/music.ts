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

export type AudioErrorCode =
  | "SourceExpired"
  | "SourceUnavailable"
  | "NetworkTimeout"
  | "InvalidRange"
  | "CacheCorrupted"
  | "UnsupportedFormat"
  | "DecodeFailed"
  | "DeviceUnavailable"
  | "DeviceLost"
  | "SeekUnsupported"
  | "Cancelled"
  | "Superseded";

export type AudioPlaybackState =
  | "Idle"
  | "Loading"
  | "Buffering"
  | "Playing"
  | "Paused"
  | "Seeking"
  | "Draining"
  | "Ended"
  | "Stopping"
  | "Error";

export interface AudioSourceRef {
  trackId: number;
  qualityKey: string;
  isTrial: boolean;
  trialStartMs: number | null;
  trialEndMs: number | null;
}

export interface TrackMediaMeta {
  title: string;
  artist: string | null;
  album: string | null;
  coverUrl: string | null;
  durationMs: number | null;
}

export interface AudioProgressEvent {
  requestId: number;
  generation: number;
  epoch: number;
  eventSeq: number;
  currentSec: number;
  durationSec: number | null;
}

export interface AudioStateEvent {
  requestId: number;
  generation: number;
  epoch: number;
  eventSeq: number;
  state: AudioPlaybackState;
  errorCode: AudioErrorCode | null;
  message: string | null;
}

export interface AudioSnapshot {
  requestId: number;
  generation: number;
  epoch: number;
  eventSeq: number;
  trackId: number | null;
  state: AudioPlaybackState;
  desiredPlaying: boolean;
  currentSec: number;
  durationSec: number | null;
  seekable: boolean;
  volume: number;
  muted: boolean;
  waveformEnabled: boolean;
  trackFadeEnabled: boolean;
  eqPreset: EqPreset;
  loudnessNormalization: boolean;
}

export interface AudioWaveformEvent {
  active: boolean;
  peak: number;
  rms: number;
  samples: number[];
}

export interface AudioCommandResult {
  snapshot: AudioSnapshot | null;
  errorCode: AudioErrorCode | null;
  message: string | null;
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
  trackFadeEnabled: boolean;
  loudnessNormalization: boolean;
  audioCacheLimitMb: number;
  coverCacheLimitMb: number;
  uiScale: UiScale;
}

export interface ShuffleSnapshot {
  orderKeys: string[];
  cursor: number;
}

export interface PlaybackSnapshot {
  queue: Track[];
  queueKeys?: string[];
  shuffleState?: ShuffleSnapshot | null;
  currentIndex: number;
  volume: number;
  muted: boolean;
  playMode: PlayMode;
  showLyrics: boolean;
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
  pendingMediaActions?: string[];
  cachedProfile: UserProfile | null;
  activeResolvedAudio?: ResolvedAudio | null;
  audioSnapshot?: AudioSnapshot | null;
  playbackSnapshot?: PlaybackSnapshot | null;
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
