import { useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  ArrowUpRight,
  Check,
  Copy,
  LogIn,
  LogOut,
  RefreshCw,
  Trash2,
} from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { AccountCardSkeleton } from "@/components/PageSkeletons";
import { tauriApi } from "@/services/tauriApi";
import {
  PageHeader,
  SwissSelect,
  SwissSwitch,
  calcUsagePct,
  copyToClipboard,
  isTauriRuntime,
  type SwissSelectOption,
} from "@/shell";
import { useAuthStore } from "@/stores/useAuthStore";
import { useSettingsStore } from "@/stores/useSettingsStore";
import { useToastStore } from "@/stores/useToastStore";
import type { AppPathsInfo, QualityLevel, SignalPath } from "@/types/music";
import { formatBytes, qualityDisplayName } from "@/utils/format";

const SYSTEM_DEFAULT_DEVICE_VALUE = "__system_default__";

const PATH_ROWS = [
  { id: "stateConfigPath", label: "STATE CONFIG", example: "state.json" },
  { id: "audioCacheDir", label: "AUDIO CACHE", example: "cache/audio" },
  { id: "coverCacheDir", label: "COVER CACHE", example: "cache/covers" },
] as const;

type PathRow = (typeof PATH_ROWS)[number];
type PathState =
  | { status: "loading" | "error" | "preview"; paths: null }
  | { status: "ready"; paths: AppPathsInfo };

export function initialPathState(): PathState {
  return { status: isTauriRuntime() ? "loading" : "preview", paths: null };
}

export async function loadPaths(): Promise<PathState> {
  try {
    const paths = await tauriApi.appGetPaths();
    if (PATH_ROWS.every(({ id }) => paths[id]?.trim())) {
      return { status: "ready", paths };
    }
  } catch {
    return { status: "error", paths: null };
  }
  return { status: "error", paths: null };
}

export async function copyPath(paths: AppPathsInfo | null, id: keyof AppPathsInfo) {
  if (!paths) return;
  const ok = await copyToClipboard(paths[id]);
  return { copiedId: ok ? id : null, failedCopyId: ok ? null : id };
}

function formatSampleRateKhz(rate: number | null): string | null {
  if (!rate || !Number.isFinite(rate) || rate <= 0) return null;
  const khz = rate / 1000;
  return `${Number.isInteger(khz) ? khz : khz.toFixed(1)}kHz`;
}

function formatSignalPathSummary(path: SignalPath | null): string | null {
  if (!path) return null;
  const srcParts = [
    path.sourceFormat?.toUpperCase() ?? null,
    formatSampleRateKhz(path.sourceSampleRate),
  ].filter(Boolean);
  const outRate = formatSampleRateKhz(path.outputSampleRate);
  const segments: string[] = [];
  if (srcParts.length > 0 && outRate) {
    segments.push(`${srcParts.join(" ")} → ${outRate}`);
  } else if (srcParts.length > 0) {
    segments.push(srcParts.join(" "));
  } else if (outRate) {
    segments.push(outRate);
  }
  if (path.actualDeviceName) {
    segments.push(path.actualDeviceName);
  }
  return segments.length > 0 ? segments.join(" · ") : null;
}

const QUALITY_OPTIONS: SwissSelectOption<QualityLevel>[] = (
  ["hires", "lossless", "exhigh", "standard"] as const
).map((q) => ({ value: q, label: qualityDisplayName(q) }));

const AUDIO_CACHE_LIMITS: SwissSelectOption<number>[] = [
  { value: 512, label: "512 MB" },
  { value: 1024, label: "1 GB" },
  { value: 2048, label: "2 GB" },
  { value: 4096, label: "4 GB" },
];

const COVER_CACHE_LIMITS: SwissSelectOption<number>[] = [
  { value: 100, label: "100 MB" },
  { value: 200, label: "200 MB" },
  { value: 500, label: "500 MB" },
];

export function SettingsPage() {
  const { initialized, profile, openLoginModal, logout } = useAuthStore(
    useShallow((s) => ({
      initialized: s.initialized,
      profile: s.profile,
      openLoginModal: s.openLoginModal,
      logout: s.logout,
    }))
  );
  const {
    settings,
    cacheStats,
    outputDevices,
    outputDevicesLoading,
    signalPath,
    loading,
    updateInfo,
    checkingUpdate,
    updateSettings,
    refreshCacheStats,
    refreshOutputDevices,
    refreshSignalPath,
    clearCache,
    checkAppUpdate,
    openReleaseUrl,
  } = useSettingsStore(
    useShallow((s) => ({
      settings: s.settings,
      cacheStats: s.cacheStats,
      outputDevices: s.outputDevices,
      outputDevicesLoading: s.outputDevicesLoading,
      signalPath: s.signalPath,
      loading: s.loading,
      updateInfo: s.updateInfo,
      checkingUpdate: s.checkingUpdate,
      updateSettings: s.updateSettings,
      refreshCacheStats: s.refreshCacheStats,
      refreshOutputDevices: s.refreshOutputDevices,
      refreshSignalPath: s.refreshSignalPath,
      clearCache: s.clearCache,
      checkAppUpdate: s.checkAppUpdate,
      openReleaseUrl: s.openReleaseUrl,
    }))
  );
  const showToast = useToastStore((s) => s.showToast);

  const [{ status, paths }, setPathState] = useState(initialPathState);
  const [copiedId, setCopiedId] = useState<keyof AppPathsInfo | null>(null);
  const [failedCopyId, setFailedCopyId] = useState<keyof AppPathsInfo | null>(null);
  const copyRequest = useRef(0);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    if (status !== "loading") return;
    let active = true;
    void loadPaths().then((result) => {
      if (active) setPathState(result);
    });
    return () => {
      active = false;
    };
  }, [status]);

  useEffect(() => {
    void refreshCacheStats();
    void refreshOutputDevices();
    void refreshSignalPath();
    return () => {
      copyRequest.current++;
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
        copyTimerRef.current = null;
      }
    };
  }, [refreshCacheStats, refreshOutputDevices, refreshSignalPath]);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | null = null;
    void listen("aria://audio-state", () => {
      if (active) {
        void refreshSignalPath();
      }
    })
      .then((fn) => {
        if (active) {
          unlisten = fn;
        } else {
          fn();
        }
      })
      .catch(() => {});
    return () => {
      active = false;
      unlisten?.();
    };
  }, [refreshSignalPath]);

  const outputDeviceOptions = useMemo<SwissSelectOption<string>[]>(() => {
    const opts: SwissSelectOption<string>[] = [
      { value: SYSTEM_DEFAULT_DEVICE_VALUE, label: "跟随系统默认" },
    ];
    for (const dev of outputDevices) {
      const rate = formatSampleRateKhz(dev.sampleRate);
      const suffix = [dev.isDefault ? "默认" : null, rate]
        .filter(Boolean)
        .join(" · ");
      opts.push({
        value: dev.id,
        label: suffix ? `${dev.name} (${suffix})` : dev.name,
      });
    }
    if (
      settings.outputDeviceId &&
      !outputDevices.some((d) => d.id === settings.outputDeviceId)
    ) {
      opts.push({
        value: settings.outputDeviceId,
        label: "已断开的偏好设备（保留）",
      });
    }
    return opts;
  }, [outputDevices, settings.outputDeviceId]);

  const signalPathSummary = useMemo(
    () => formatSignalPathSummary(signalPath),
    [signalPath]
  );

  const deviceValue = settings.outputDeviceId ?? SYSTEM_DEFAULT_DEVICE_VALUE;
  const deviceLabel = outputDeviceOptions.find((opt) => opt.value === deviceValue)?.label;
  const pathHint = {
    loading: "正在加载路径",
    error: "路径加载失败，请点击 RETRY 重试",
    preview: "预览模式，示例路径不可复制",
    ready: "点击复制完整路径",
  }[status];

  const handleCopyPath = async (row: PathRow) => {
    if (!paths) return;
    const request = ++copyRequest.current;
    const result = await copyPath(paths, row.id);
    if (!result || request !== copyRequest.current) return;
    setCopiedId(result.copiedId);
    setFailedCopyId(result.failedCopyId);
    if (result.failedCopyId) {
      showToast("复制失败，请在下方输入框按 Ctrl+C 手动复制");
      return;
    }
    showToast(`已复制 ${row.label}`);
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
    }
    copyTimerRef.current = window.setTimeout(() => {
      setCopiedId(null);
      copyTimerRef.current = null;
    }, 1800);
  };

  const audioPct = cacheStats
    ? calcUsagePct(cacheStats.audioBytes, cacheStats.audioLimitMb * 1024 * 1024)
    : 0;
  const coverPct = cacheStats
    ? calcUsagePct(cacheStats.coverBytes, cacheStats.coverLimitMb * 1024 * 1024)
    : 0;

  const rowCls = "h-[52px] flex items-center justify-between gap-6";
  const labelCls = "text-[14.5px] font-medium text-ink-primary shrink-0";

  return (
    <div className="w-full max-w-[1440px] mx-auto">
      <PageHeader eyebrow="PREFERENCES · SYSTEM" title="设置" />

      {/* Upper Editorial Spread: Audio & Playback | Account & System */}
      <section className="grid grid-cols-1 lg:grid-cols-12 border-b border-hairline">
        {/* Left Column: Audio & Playback */}
        <div className="lg:col-span-6 lg:pr-10 py-5 lg:border-r lg:border-hairline space-y-3.5 min-w-0">
          <div className="flex items-center justify-between gap-3 font-mono-num text-[10px] tracking-[0.22em] uppercase text-ink-muted">
            <span>01 · AUDIO &amp; PLAYBACK</span>
            <span className="tracking-[0.14em]">RUST PIPELINE</span>
          </div>

          <div className="divide-y divide-hairline border-t border-hairline">
            <div className={rowCls}>
              <span className={labelCls}>默认播放音质</span>
              <SwissSelect
                value={settings.preferredQuality}
                options={QUALITY_OPTIONS}
                ariaLabel="默认播放音质"
                onChange={(preferredQuality) =>
                  void updateSettings({ preferredQuality })
                }
              />
            </div>

            <div className="min-h-[52px] flex items-center justify-between gap-3">
              <div className="min-w-0 flex flex-wrap items-center gap-x-2.5 gap-y-0.5">
                <span className={labelCls}>音频输出设备</span>
                {signalPathSummary && (
                  <span
                    tabIndex={0}
                    aria-label={`音频信号路径：${signalPathSummary}`}
                    data-tooltip={signalPathSummary}
                    className="min-w-0 flex-1 basis-24 truncate font-mono-num text-[10.5px] tracking-[0.04em] text-ink-muted"
                  >
                    SIGNAL · {signalPathSummary}
                  </span>
                )}
                {signalPath?.usingFallback && (
                  <span className="shrink-0 font-mono-num text-[10px] text-signal">
                    / 已回退
                  </span>
                )}
              </div>
              <div className="flex items-center gap-2 shrink-0">
                <button
                  type="button"
                  disabled={outputDevicesLoading}
                  aria-label="刷新音频输出设备"
                  data-tooltip="刷新设备列表"
                  onClick={() => {
                    void refreshOutputDevices();
                    void refreshSignalPath();
                  }}
                  className="w-8 h-8 rounded-control border border-hairline hover:border-strong text-ink-secondary hover:text-ink-primary inline-flex items-center justify-center disabled:opacity-40 transition-colors shrink-0 cursor-pointer"
                >
                  <RefreshCw
                    className={`w-3.5 h-3.5 ${outputDevicesLoading ? "animate-spin" : ""}`}
                  />
                </button>
                <div data-tooltip={deviceLabel}>
                  <SwissSelect
                    value={deviceValue}
                    className="w-[168px] xl:w-[196px] 2xl:w-[220px]"
                    options={outputDeviceOptions}
                    ariaLabel="音频输出设备"
                    onChange={(val) =>
                      void updateSettings({
                        outputDeviceId:
                          val === SYSTEM_DEFAULT_DEVICE_VALUE ? null : val,
                      })
                    }
                  />
                </div>
              </div>
            </div>

            <div className={rowCls}>
              <span className={labelCls}>无缝衔接播放（Gapless）</span>
              <SwissSwitch
                tone="ink"
                ariaLabel="无缝衔接播放（Gapless）"
                checked={settings.gaplessEnabled}
                onToggle={() =>
                  void updateSettings({
                    gaplessEnabled: !settings.gaplessEnabled,
                  })
                }
              />
            </div>

            <div className={rowCls}>
              <span className={labelCls}>切歌平滑淡入淡出</span>
              <SwissSwitch
                tone="ink"
                ariaLabel="切歌平滑淡入淡出"
                checked={settings.trackFadeEnabled}
                onToggle={() =>
                  void updateSettings({
                    trackFadeEnabled: !settings.trackFadeEnabled,
                  })
                }
              />
            </div>

            <div className={rowCls}>
              <span className={labelCls}>响度归一化</span>
              <SwissSwitch
                tone="ink"
                ariaLabel="响度归一化"
                checked={settings.loudnessNormalization}
                onToggle={() =>
                  void updateSettings({
                    loudnessNormalization: !settings.loudnessNormalization,
                  })
                }
              />
            </div>
          </div>
        </div>

        {/* Right Column: Account & System */}
        <div className="lg:col-span-6 lg:pl-10 py-5 space-y-3.5 min-w-0">
          <div className="flex items-center justify-between gap-3 font-mono-num text-[10px] tracking-[0.22em] uppercase text-ink-muted">
            <span>02 · ACCOUNT &amp; SYSTEM</span>
            <span className="tracking-[0.14em]">DESKTOP SHELL</span>
          </div>

          <div className="divide-y divide-hairline border-t border-hairline">
            {/* Account Row */}
            <div className={rowCls}>
              {!initialized ? (
                <div className="w-full">
                  <AccountCardSkeleton />
                </div>
              ) : profile ? (
                <>
                  <div className="flex items-center gap-3 min-w-0">
                    <div className="w-8 h-8 rounded-cover overflow-hidden cover-frame shrink-0">
                      <CoverImage
                        src={profile.avatarUrl}
                        alt={profile.nickname}
                        size={96}
                        className="w-full h-full"
                      />
                    </div>
                    <div className="min-w-0 flex items-baseline gap-2">
                      <span className="text-[14.5px] font-medium text-ink-primary truncate">
                        {profile.nickname}
                      </span>
                      {profile.vipType > 0 && (
                        <span className="font-mono-num text-[10.5px] tracking-[0.12em] text-signal shrink-0">
                          / VIP
                        </span>
                      )}
                      <span className="font-mono-num text-caption text-ink-muted shrink-0">
                        UID {profile.userId}
                      </span>
                    </div>
                  </div>
                  <button
                    type="button"
                    onClick={() => void logout()}
                    className="inline-flex items-center gap-1.5 font-mono-num text-[10.5px] tracking-[0.14em] uppercase text-ink-secondary hover:text-signal underline underline-offset-4 decoration-strong transition-colors shrink-0 cursor-pointer"
                  >
                    <LogOut className="w-3 h-3" />
                    <span>退出登录</span>
                  </button>
                </>
              ) : (
                <>
                  <span className={labelCls}>当前为游客模式</span>
                  <button
                    type="button"
                    onClick={openLoginModal}
                    className="h-8 px-4 rounded-control bg-ink-primary hover:opacity-90 text-ink-inverse text-body-sm font-semibold inline-flex items-center gap-1.5 transition-opacity shrink-0 cursor-pointer"
                  >
                    <LogIn className="w-3.5 h-3.5" />
                    <span>登录账号</span>
                  </button>
                </>
              )}
            </div>

            <div className={rowCls}>
              <span className={labelCls}>关闭窗口时最小化到托盘</span>
              <SwissSwitch
                tone="ink"
                ariaLabel="关闭窗口时最小化到托盘"
                checked={settings.minimizeToTray}
                onToggle={() =>
                  void updateSettings({
                    minimizeToTray: !settings.minimizeToTray,
                  })
                }
              />
            </div>

            <div className={rowCls}>
              <span className={labelCls}>自动跳过 VIP 试听片段</span>
              <SwissSwitch
                tone="ink"
                ariaLabel="自动跳过 VIP 试听片段"
                checked={settings.skipTrialTracks}
                onToggle={() =>
                  void updateSettings({
                    skipTrialTracks: !settings.skipTrialTracks,
                  })
                }
              />
            </div>

            <div className={rowCls}>
              <span className={labelCls}>跟随系统代理</span>
              <SwissSwitch
                tone="ink"
                ariaLabel="跟随系统代理"
                checked={settings.followSystemProxy}
                onToggle={() =>
                  void updateSettings({
                    followSystemProxy: !settings.followSystemProxy,
                  })
                }
              />
            </div>

            {/* Manual GitHub Releases Update Check */}
            <div className={rowCls}>
              <span className={labelCls}>检查更新</span>
              {updateInfo?.hasUpdate ? (
                <button
                  type="button"
                  onClick={() => void openReleaseUrl(updateInfo.releaseUrl)}
                  className="shrink-0 inline-flex items-center gap-1 font-mono-num text-[10.5px] tracking-[0.14em] uppercase text-signal hover:text-ink-primary underline underline-offset-4 decoration-signal transition-colors cursor-pointer"
                >
                  <span>DOWNLOAD</span>
                  <ArrowUpRight className="w-3 h-3" />
                </button>
              ) : (
                <button
                  type="button"
                  disabled={checkingUpdate}
                  aria-busy={checkingUpdate || undefined}
                  onClick={() => void checkAppUpdate()}
                  className="shrink-0 inline-flex items-center gap-1.5 font-mono-num text-[10.5px] tracking-[0.14em] uppercase text-ink-secondary hover:text-ink-primary underline underline-offset-4 decoration-strong transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed"
                >
                  <RefreshCw
                    className={`w-3 h-3 ${checkingUpdate ? "animate-spin" : ""}`}
                  />
                  <span>{checkingUpdate ? "CHECKING" : "CHECK"}</span>
                </button>
              )}
            </div>
          </div>
        </div>
      </section>

      {/* Middle Full-Width Spread: Local LRU Cache */}
      <section className="py-5 border-b border-hairline space-y-3.5">
        <div className="flex items-center justify-between gap-4">
          <div className="flex items-center gap-3 font-mono-num text-[10px] tracking-[0.22em] uppercase text-ink-muted">
            <span>03 · LOCAL LRU CACHE</span>
            <span className="hidden sm:inline tracking-[0.12em] text-ink-muted/70">
              / RUST DISK ACCELERATION
            </span>
          </div>
          <button
            type="button"
            disabled={loading}
            onClick={() => void clearCache("all")}
            className="inline-flex items-center gap-1.5 font-mono-num text-[10.5px] tracking-[0.14em] uppercase text-ink-secondary hover:text-signal underline underline-offset-4 decoration-strong disabled:opacity-35 transition-colors shrink-0 cursor-pointer"
          >
            <Trash2 className="w-3 h-3" />
            <span>清理全部缓存</span>
          </button>
        </div>

        <div className="grid grid-cols-1 lg:grid-cols-12 border-t border-hairline">
          {/* Audio Stream Cache */}
          <div className="lg:col-span-6 lg:pr-10 py-5 lg:border-r lg:border-hairline flex flex-col justify-between gap-5">
            <div className="space-y-3.5">
              <div className="flex items-start justify-between gap-4">
                <div>
                  <div className="text-[14px] font-medium text-ink-primary">
                    音频流缓存
                  </div>
                  <div className="mt-1.5 flex items-baseline gap-2.5 flex-wrap">
                    <span className="font-mono-num text-[22px] font-semibold tracking-[-0.02em] text-ink-primary leading-none">
                      {cacheStats ? formatBytes(cacheStats.audioBytes) : "—"}
                    </span>
                    <span className="font-mono-num text-caption text-ink-muted">
                      {cacheStats
                        ? `${cacheStats.audioCount} 首 / 上限 ${cacheStats.audioLimitMb} MB`
                        : ""}
                    </span>
                  </div>
                </div>
                <button
                  type="button"
                  disabled={loading}
                  onClick={() => void clearCache("audio")}
                  className="font-mono-num text-[10.5px] tracking-[0.14em] uppercase text-ink-secondary hover:text-ink-primary underline underline-offset-4 decoration-strong disabled:opacity-35 transition-colors shrink-0 cursor-pointer"
                >
                  CLEAR
                </button>
              </div>
              <div className="h-[2px] w-full bg-faint overflow-hidden">
                <div
                  className={`h-full transition-[width] duration-300 ${
                    audioPct >= 85 ? "bg-signal" : "bg-ink-primary/80"
                  }`}
                  style={{ width: `${audioPct}%` }}
                />
              </div>
            </div>

            <div className="pt-3 border-t border-faint flex items-center justify-between gap-3">
              <span className="text-label text-ink-secondary">容量上限</span>
              <SwissSelect
                value={settings.audioCacheLimitMb}
                options={AUDIO_CACHE_LIMITS}
                ariaLabel="音频缓存容量上限"
                size="sm"
                mono
                onChange={(audioCacheLimitMb) =>
                  void updateSettings({ audioCacheLimitMb })
                }
              />
            </div>
          </div>

          {/* High-Res Cover Cache */}
          <div className="lg:col-span-6 lg:pl-10 py-5 border-t lg:border-t-0 border-hairline flex flex-col justify-between gap-5">
            <div className="space-y-3.5">
              <div className="flex items-start justify-between gap-4">
                <div>
                  <div className="text-[14px] font-medium text-ink-primary">
                    高清封面缓存
                  </div>
                  <div className="mt-1.5 flex items-baseline gap-2.5 flex-wrap">
                    <span className="font-mono-num text-[22px] font-semibold tracking-[-0.02em] text-ink-primary leading-none">
                      {cacheStats ? formatBytes(cacheStats.coverBytes) : "—"}
                    </span>
                    <span className="font-mono-num text-caption text-ink-muted">
                      {cacheStats
                        ? `${cacheStats.coverCount} 张 / 上限 ${cacheStats.coverLimitMb} MB`
                        : ""}
                    </span>
                  </div>
                </div>
                <button
                  type="button"
                  disabled={loading}
                  onClick={() => void clearCache("covers")}
                  className="font-mono-num text-[10.5px] tracking-[0.14em] uppercase text-ink-secondary hover:text-ink-primary underline underline-offset-4 decoration-strong disabled:opacity-35 transition-colors shrink-0 cursor-pointer"
                >
                  CLEAR
                </button>
              </div>
              <div className="h-[2px] w-full bg-faint overflow-hidden">
                <div
                  className={`h-full transition-[width] duration-300 ${
                    coverPct >= 85 ? "bg-signal" : "bg-ink-primary/80"
                  }`}
                  style={{ width: `${coverPct}%` }}
                />
              </div>
            </div>

            <div className="pt-3 border-t border-faint flex items-center justify-between gap-3">
              <span className="text-label text-ink-secondary">容量上限</span>
              <SwissSelect
                value={settings.coverCacheLimitMb}
                options={COVER_CACHE_LIMITS}
                ariaLabel="封面缓存容量上限"
                size="sm"
                mono
                onChange={(coverCacheLimitMb) =>
                  void updateSettings({ coverCacheLimitMb })
                }
              />
            </div>
          </div>
        </div>
      </section>

      {/* Bottom Full-Width Spread: Storage & Paths */}
      <section className="py-5 space-y-3">
        <div className="flex items-center justify-between gap-4 font-mono-num text-[10px] tracking-[0.22em] uppercase text-ink-muted">
          <span>04 · STORAGE &amp; PATHS</span>
          {status === "error" ? (
            <button
              type="button"
              onClick={() => setPathState({ status: "loading", paths: null })}
              className="tracking-[0.14em] text-ink-secondary hover:text-ink-primary underline underline-offset-4 decoration-strong cursor-pointer"
            >
              RETRY
            </button>
          ) : (
            <span className="tracking-[0.12em]">
              {status === "ready" ? "CLICK ROW TO COPY" : pathHint}
            </span>
          )}
        </div>

        <div className="divide-y divide-hairline border-t border-b border-hairline">
          {PATH_ROWS.map((row) => {
            const copied = copiedId === row.id;
            return (
              <div key={row.id}>
                <button
                  disabled={!paths}
                  type="button"
                  onClick={() => void handleCopyPath(row)}
                  data-tooltip={copied ? "已复制到剪贴板" : pathHint}
                  className="group w-[calc(100%+1rem)] -mx-2 px-2 py-2.5 rounded-[3px] flex items-baseline justify-between gap-6 text-left enabled:hover:bg-[var(--swiss-surface)]/55 transition-colors enabled:cursor-pointer disabled:cursor-not-allowed disabled:opacity-60"
                >
                  <span className="font-mono-num text-[10px] tracking-[0.16em] uppercase text-ink-muted w-36 shrink-0">
                    {row.label}
                  </span>
                  <span className="flex-1 min-w-0 font-mono-num text-[12px] font-normal text-ink-primary break-all">
                    {paths ? paths[row.id] : status === "preview" ? row.example : pathHint}
                  </span>
                  <span className="shrink-0 text-ink-muted group-hover:text-ink-primary transition-colors">
                    {copied ? (
                      <Check className="w-3.5 h-3.5 text-[var(--swiss-success)]" />
                    ) : (
                      <Copy className="w-3.5 h-3.5" />
                    )}
                  </span>
                </button>
                {failedCopyId === row.id && paths && (
                  <input
                    readOnly
                    autoFocus
                    aria-label={`手动复制 ${row.label} 路径`}
                    value={paths[row.id]}
                    onFocus={(e) => e.currentTarget.select()}
                    onBlur={() => setFailedCopyId(null)}
                    onKeyDown={(e) => {
                      if (e.key === "Escape") e.currentTarget.blur();
                    }}
                    className="mb-2.5 w-full select-text rounded-control border border-strong bg-[var(--swiss-surface)] px-2 py-1.5 font-mono-num text-[12px] text-ink-primary"
                  />
                )}
              </div>
            );
          })}
        </div>
      </section>
    </div>
  );
}
