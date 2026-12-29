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

export interface OutputDeviceInfo {
  id: string;
  name: string;
  isDefault: boolean;
  sampleRate: number | null;
}

export interface SignalPath {
  sourceFormat: string | null;
  sourceSampleRate: number | null;
  sourceChannels: number | null;
  outputSampleRate: number | null;
  outputChannels: number | null;
  actualDeviceId: string | null;
  actualDeviceName: string | null;
  usingFallback: boolean;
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
  gaplessEnabled: boolean;
  eqPreset: EqPreset;
  loudnessNormalization: boolean;
  outputDeviceId: string | null;
  signalPath: SignalPath | null;
}

export interface PrepareNextRequest {
  expectedGeneration: number;
  expectedEpoch: number;
  prepareId: number;
  source: AudioSourceRef;
  targetIndex: number | null;
  trackMeta: TrackMediaMeta | null;
  track: Track | null;
}

export interface AudioTransitionEvent {
  transitionSeq: number;
  prepareId: number;
  fromGeneration: number;
  toGeneration: number;
  trackId: number;
  targetIndex: number | null;
  snapshot: AudioSnapshot;
  playbackSnapshot: PlaybackSnapshot | null;
  resolvedAudio: ResolvedAudio | null;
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

export interface AppPathsInfo {
  stateConfigPath: string;
  audioCacheDir: string;
  coverCacheDir: string;
}

export interface AppUpdateInfo {
  currentVersion: string;
  latestVersion: string;
  hasUpdate: boolean;
  releaseUrl: string;
  publishedAt: string | null;
}

export interface AppSettings {
  preferredQuality: QualityLevel;
  skipTrialTracks: boolean;
  followSystemProxy: boolean;
  minimizeToTray: boolean;
  eqPreset: EqPreset;
  trackFadeEnabled: boolean;
  gaplessEnabled: boolean;
  loudnessNormalization: boolean;
  outputDeviceId: string | null;
  audioCacheLimitMb: number;
  coverCacheLimitMb: number;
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

export type SleepTimerMode = "off" | "countdown" | "afterCurrentTrack";

export interface SleepTimerSnapshot {
  revision: number;
  mode: SleepTimerMode;
  deadlineUnixMs: number | null;
  remainingSec: number | null;
  boundGeneration: number | null;
  fading: boolean;
}

export interface SleepTimerSetRequest {
  mode: SleepTimerMode;
  minutes?: number;
}

export interface WakeupPayload {
  hibernateSnapshot: HibernateSnapshot | null;
  pendingMediaAction: string | null;
  pendingMediaActions?: string[];
  cachedProfile: UserProfile | null;
  activeResolvedAudio?: ResolvedAudio | null;
  audioSnapshot?: AudioSnapshot | null;
  playbackSnapshot?: PlaybackSnapshot | null;
  sleepTimer?: SleepTimerSnapshot | null;
  transitionSeq?: number;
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
