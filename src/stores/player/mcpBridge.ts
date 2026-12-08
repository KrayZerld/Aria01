import { listen } from "@tauri-apps/api/event";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";
import { usePlaybackProgressStore } from "@/stores/usePlaybackProgressStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useSettingsStore } from "@/stores/useSettingsStore";
import type {
  DjPickMeta,
  EqPreset,
  LivePlaybackState,
  McpCommandEnvelope,
  PlayMode,
  Track,
} from "@/types/music";

export interface McpBridgeBinding {
  ready: Promise<void>;
  dispose: () => void;
}

export function buildLivePlaybackState(): LivePlaybackState {
  const player = usePlayerStore.getState();
  const progress = usePlaybackProgressStore.getState();
  const settings = useSettingsStore.getState().settings;

  const upcomingStart =
    player.currentIndex >= 0 ? player.currentIndex + 1 : 0;
  const upcomingTracks = player.queue.slice(upcomingStart, upcomingStart + 8);
  const nextTrack = upcomingTracks[0] ?? null;
  const nextIsDjPick = nextTrack
    ? Boolean(player.djPicks[String(nextTrack.id)])
    : false;

  return {
    isPlaying: player.isPlaying,
    isFmMode: player.isFmMode,
    playMode: player.playMode,
    volume: player.volume,
    muted: player.muted,
    eqPreset: settings.eqPreset,
    currentIndex: player.currentIndex,
    currentTimeSec: progress.currentTimeSec,
    durationSec: progress.durationSec,
    currentTrack: player.currentTrack,
    queueLength: player.queue.length,
    upcomingTracks,
    nextIsDjPick,
    djPicks: player.djPicks,
    updatedAtMs: Date.now(),
  };
}

function syncLiveStateSafe(): void {
  if (!useSettingsStore.getState().settings.mcpBridgeEnabled) return;
  if (typeof tauriApi.mcpSyncLiveState !== "function") return;
  void tauriApi.mcpSyncLiveState(buildLivePlaybackState()).catch(() => {
    // Expected outside Tauri runtime (e.g., unit tests / browser preview)
  });
}

async function executeMcpCommand(
  envelope: McpCommandEnvelope
): Promise<unknown> {
  const player = usePlayerStore.getState();
  const payload = envelope.payload ?? {};

  switch (envelope.command) {
    case "queue_insert_next": {
      const track = payload.track as Track | undefined;
      const djMeta = payload.djMeta as DjPickMeta | undefined;
      if (!track || !djMeta) {
        throw new Error("缺少曲目或 DJ 元信息");
      }
      const res = await player.insertNextFromDj(track, djMeta, {
        wakeAndPlay: payload.wakeAndPlay !== false,
        breakLoopOne: payload.breakLoopOne !== false,
        isAutoDj: Boolean(payload.isAutoDj),
      });
      syncLiveStateSafe();
      return {
        ...res,
        track: {
          id: track.id,
          name: track.name,
          artists: track.artists.map((a) => a.name),
        },
        playback: buildLivePlaybackState(),
      };
    }

    case "queue_append": {
      const tracks = (payload.tracks as Track[] | undefined) ?? [];
      const djMeta = (payload.djMeta as DjPickMeta | null | undefined) ?? null;
      if (tracks.length === 0) {
        throw new Error("待追加曲目列表为空");
      }
      for (const track of tracks) {
        if (djMeta) {
          usePlayerStore.getState().setDjPickMeta(track.id, djMeta);
        }
        usePlayerStore.getState().appendToQueue(track);
      }
      syncLiveStateSafe();
      return {
        appendedCount: tracks.length,
        playback: buildLivePlaybackState(),
      };
    }

    case "play_tracks": {
      const tracks = (payload.tracks as Track[] | undefined) ?? [];
      const startIndex = Number(payload.startIndex ?? 0);
      const djMeta = (payload.djMeta as DjPickMeta | null | undefined) ?? null;
      if (tracks.length === 0) {
        throw new Error("待播放曲目列表为空");
      }
      await player.playTrackFromList(tracks, startIndex, djMeta ?? undefined);
      syncLiveStateSafe();
      return {
        startedTrack: tracks[Math.max(0, Math.min(startIndex, tracks.length - 1))],
        playback: buildLivePlaybackState(),
      };
    }

    case "playback_control": {
      const action = String(payload.action ?? "");
      switch (action) {
        case "play":
          if (!player.isPlaying) {
            await player.togglePlay();
          }
          break;
        case "pause":
          if (player.isPlaying) {
            await player.togglePlay();
          }
          break;
        case "toggle":
          await player.togglePlay();
          break;
        case "next":
          await player.playNext(false);
          break;
        case "previous":
          await player.playPrev();
          break;
        case "seek": {
          const seconds = Number(payload.value);
          if (!Number.isFinite(seconds) || seconds < 0) {
            throw new Error("seek 秒数无效");
          }
          player.seek(seconds);
          break;
        }
        case "set_volume": {
          const vol = Number(payload.value);
          if (!Number.isFinite(vol) || vol < 0 || vol > 1) {
            throw new Error("volume 需在 0 到 1 之间");
          }
          player.setVolume(vol);
          break;
        }
        case "set_muted": {
          const muted = Boolean(payload.value);
          if (player.muted !== muted) {
            player.toggleMute();
          }
          break;
        }
        case "set_play_mode": {
          const mode = String(payload.value ?? "");
          if (mode !== "sequence" && mode !== "loopOne" && mode !== "shuffle") {
            throw new Error(`无效播放模式: ${mode}`);
          }
          player.setPlayMode(mode as PlayMode);
          break;
        }
        case "set_eq_preset": {
          const preset = String(payload.value ?? "");
          if (
            preset !== "flat" &&
            preset !== "vocal" &&
            preset !== "bass" &&
            preset !== "lateNight"
          ) {
            throw new Error(`无效 EQ 预设: ${preset}`);
          }
          await useSettingsStore
            .getState()
            .updateSettings({ eqPreset: preset as EqPreset });
          break;
        }
        default:
          throw new Error(`不支持的播放控制动作: ${action}`);
      }
      syncLiveStateSafe();
      return {
        action,
        playback: buildLivePlaybackState(),
      };
    }

    case "fm_control": {
      const action = String(payload.action ?? "");
      if (action === "start") {
        const tracks = (payload.tracks as Track[] | undefined) ?? [];
        await player.startFmPlayback(tracks, 0);
        syncLiveStateSafe();
        return {
          action: "start",
          playback: buildLivePlaybackState(),
        };
      }
      if (action === "trash") {
        await player.trashCurrentFmTrack();
        syncLiveStateSafe();
        return {
          action: "trash",
          playback: buildLivePlaybackState(),
        };
      }
      throw new Error(`不支持的 FM 动作: ${action}`);
    }

    default:
      throw new Error(`未知 MCP 指令: ${envelope.command}`);
  }
}

/**
 * React StrictMode-safe Tauri MCP command listener + live state synchronizer.
 */
export function bindTauriMcpBridgeListener(): McpBridgeBinding {
  let disposed = false;
  let unlistenCommand: (() => void) | null = null;
  let unlistenLiked: (() => void) | null = null;
  let syncTimer: number | null = null;

  const scheduleSync = () => {
    if (disposed || !useSettingsStore.getState().settings.mcpBridgeEnabled) {
      return;
    }
    if (syncTimer !== null) return;
    syncTimer = window.setTimeout(() => {
      syncTimer = null;
      if (!disposed) {
        syncLiveStateSafe();
      }
    }, 150);
  };

  const unsubPlayer = usePlayerStore.subscribe(scheduleSync);
  const unsubSettings = useSettingsStore.subscribe(scheduleSync);
  const progressInterval = window.setInterval(() => {
    if (
      !disposed &&
      useSettingsStore.getState().settings.mcpBridgeEnabled &&
      usePlayerStore.getState().isPlaying
    ) {
      syncLiveStateSafe();
    }
  }, 5000);

  const commandReady = listen<McpCommandEnvelope>(
    "aria://mcp-command",
    (event) => {
      const envelope = event.payload;
      void (async () => {
        try {
          const data = await executeMcpCommand(envelope);
          await tauriApi.mcpCommandAck({
            requestId: envelope.requestId,
            ok: true,
            data,
          });
        } catch (err) {
          await tauriApi
            .mcpCommandAck({
              requestId: envelope.requestId,
              ok: false,
              error: getErrorMessage(err, "执行 MCP 指令失败"),
            })
            .catch(() => {});
        }
      })();
    }
  )
    .then((fn) => {
      if (disposed) {
        fn();
      } else {
        unlistenCommand = fn;
        syncLiveStateSafe();
      }
    })
    .catch(() => {
      // Expected outside Tauri runtime (e.g. unit tests / browser preview)
    });

  const likedReady = listen<{ trackId: number; like: boolean }>(
    "aria://liked-changed",
    (event) => {
      const { trackId, like } = event.payload ?? {};
      if (typeof trackId === "number" && typeof like === "boolean") {
        useAuthStore.getState().syncLikedTrackState(trackId, like);
      }
    }
  )
    .then((fn) => {
      if (disposed) {
        fn();
      } else {
        unlistenLiked = fn;
      }
    })
    .catch(() => {
      // Expected outside Tauri runtime (e.g. unit tests / browser preview)
    });

  const ready = Promise.all([commandReady, likedReady]).then(() => undefined);

  return {
    ready,
    dispose: () => {
      disposed = true;
      unsubPlayer();
      unsubSettings();
      window.clearInterval(progressInterval);
      if (syncTimer !== null) {
        window.clearTimeout(syncTimer);
        syncTimer = null;
      }
      if (unlistenCommand) {
        unlistenCommand();
        unlistenCommand = null;
      }
      if (unlistenLiked) {
        unlistenLiked();
        unlistenLiked = null;
      }
    },
  };
}
