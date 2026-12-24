import { useEffect, useMemo } from "react";
import { listen } from "@tauri-apps/api/event";
import { LogIn, LogOut, RefreshCw, Trash2 } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { CustomSelect, type SelectOption } from "@/components/CustomSelect";
import { AccountCardSkeleton } from "@/components/PageSkeletons";
import { SwissSwitch, calcUsagePct } from "@/shell";
import { useAuthStore } from "@/stores/useAuthStore";
import { useSettingsStore } from "@/stores/useSettingsStore";
import type { QualityLevel, SignalPath, UiScale } from "@/types/music";
import { formatBytes, qualityDisplayName } from "@/utils/format";

const SYSTEM_DEFAULT_DEVICE_VALUE = "__system_default__";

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

const QUALITY_OPTIONS: SelectOption<QualityLevel>[] = (
  ["hires", "lossless", "exhigh", "standard"] as const
).map((q) => ({ value: q, label: qualityDisplayName(q) }));

const UI_SCALE_OPTIONS: SelectOption<UiScale>[] = [
  { value: 1, label: "100% 标准" },
  { value: 1.1, label: "110% 舒适" },
  { value: 1.2, label: "120% 宽松" },
];

const AUDIO_CACHE_LIMITS: SelectOption<number>[] = [
  { value: 512, label: "512 MB" },
  { value: 1024, label: "1 GB" },
  { value: 2048, label: "2 GB" },
  { value: 4096, label: "4 GB" },
];

const COVER_CACHE_LIMITS: SelectOption<number>[] = [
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
    updateSettings,
    refreshCacheStats,
    refreshOutputDevices,
    refreshSignalPath,
    clearCache,
  } = useSettingsStore(
    useShallow((s) => ({
      settings: s.settings,
      cacheStats: s.cacheStats,
      outputDevices: s.outputDevices,
      outputDevicesLoading: s.outputDevicesLoading,
      signalPath: s.signalPath,
      loading: s.loading,
      updateSettings: s.updateSettings,
      refreshCacheStats: s.refreshCacheStats,
      refreshOutputDevices: s.refreshOutputDevices,
      refreshSignalPath: s.refreshSignalPath,
      clearCache: s.clearCache,
    }))
  );

  useEffect(() => {
    void refreshCacheStats();
    void refreshOutputDevices();
    void refreshSignalPath();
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

  const outputDeviceOptions = useMemo<SelectOption<string>[]>(() => {
    const opts: SelectOption<string>[] = [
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

  return (
    <div className="w-full max-w-[1120px] mx-auto space-y-8">
      <div className="pb-6 border-b border-hairline">
        <div className="font-mono-num text-micro tracking-[0.14em] uppercase text-ink-muted">
          PREFERENCES
        </div>
        <h1 className="mt-1.5 text-[40px] font-semibold tracking-[-0.035em] leading-none text-ink-primary">
          设置
        </h1>
      </div>

      {/* Account Block */}
      <section className="rounded-cover bg-surface border border-hairline p-5">
        <div className="font-mono-num text-micro font-medium tracking-[0.12em] uppercase text-ink-muted mb-4">
          ACCOUNT · 账号与认证
        </div>
        {!initialized ? (
          <AccountCardSkeleton />
        ) : profile ? (
          <div className="flex items-center justify-between gap-4">
            <div className="flex items-center gap-3.5 min-w-0">
              <div className="w-11 h-11 rounded-cover overflow-hidden cover-frame shrink-0">
                <CoverImage
                  src={profile.avatarUrl}
                  alt={profile.nickname}
                  size={128}
                  className="w-full h-full"
                />
              </div>
              <div className="min-w-0">
                <div className="flex items-center gap-2">
                  <span className="text-[14px] font-medium text-ink-primary truncate">
                    {profile.nickname}
                  </span>
                  {profile.vipType > 0 && (
                    <span className="px-1.5 py-0.5 rounded-control border border-strong text-ink-primary font-mono-num text-2xs leading-none">
                      VIP
                    </span>
                  )}
                </div>
                <div className="font-mono-num text-caption text-ink-secondary mt-0.5">
                  UID {profile.userId}
                </div>
              </div>
            </div>
            <button
              type="button"
              onClick={() => void logout()}
              className="h-8 px-3.5 rounded-control border border-hairline hover:border-signal hover:text-signal text-body-sm text-ink-secondary inline-flex items-center gap-1.5 transition-colors shrink-0"
            >
              <LogOut className="w-3.5 h-3.5" />
              <span>退出登录</span>
            </button>
          </div>
        ) : (
          <div className="flex items-center justify-between gap-4">
            <div>
              <div className="text-title-sm text-ink-primary">当前为游客模式</div>
              <div className="text-body-sm text-ink-secondary mt-0.5">
                登录后可同步歌单、红心喜欢与无损音质权限
              </div>
            </div>
            <button
              type="button"
              onClick={openLoginModal}
              className="h-8 px-4 rounded-control bg-ink-primary hover:opacity-90 text-ink-inverse text-body-sm font-semibold inline-flex items-center gap-1.5 transition-opacity shrink-0"
            >
              <LogIn className="w-3.5 h-3.5" />
              <span>登录账号</span>
            </button>
          </div>
        )}
      </section>

      {/* Audio, Playback & Network Block */}
      <section className="rounded-cover bg-surface border border-hairline divide-y divide-hairline">
        <div className="p-5 flex items-center justify-between gap-6">
          <div className="min-w-0">
            <div className="text-title-sm font-medium text-ink-primary">
              默认播放音质
            </div>
            <div className="text-body-sm text-ink-secondary mt-0.5">
              无对应权限时将自动向下兼容至可用音质
            </div>
          </div>
          <CustomSelect
            value={settings.preferredQuality}
            options={QUALITY_OPTIONS}
            ariaLabel="默认播放音质"
            onChange={(preferredQuality) =>
              void updateSettings({ preferredQuality })
            }
          />
        </div>

        <div className="p-5 flex items-center justify-between gap-6">
          <div className="min-w-0">
            <div className="text-title-sm font-medium text-ink-primary">
              音频输出设备
            </div>
            <div className="text-body-sm text-ink-secondary mt-0.5">
              选择原生音频引擎输出目标，播放中支持无损热切换；指定设备断开时自动回退系统默认
            </div>
            {signalPathSummary && (
              <div className="mt-2 flex items-center flex-wrap gap-2">
                <span className="font-mono-num text-micro tracking-[0.06em] text-ink-muted">
                  SIGNAL · {signalPathSummary}
                </span>
                {signalPath?.usingFallback && (
                  <span className="px-1.5 py-0.5 rounded-control border border-signal/40 text-signal font-mono-num text-2xs leading-none">
                    已回退至系统默认
                  </span>
                )}
              </div>
            )}
          </div>
          <div className="flex items-center gap-2 shrink-0">
            <button
              type="button"
              disabled={outputDevicesLoading}
              aria-label="刷新音频输出设备"
              title="刷新设备列表"
              onClick={() => {
                void refreshOutputDevices();
                void refreshSignalPath();
              }}
              className="w-8 h-8 rounded-control border border-hairline hover:border-strong text-ink-secondary hover:text-ink-primary inline-flex items-center justify-center disabled:opacity-40 transition-colors shrink-0"
            >
              <RefreshCw
                className={`w-3.5 h-3.5 ${outputDevicesLoading ? "animate-spin" : ""}`}
              />
            </button>
            <CustomSelect
              value={settings.outputDeviceId ?? SYSTEM_DEFAULT_DEVICE_VALUE}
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

        <div className="p-5 flex items-center justify-between gap-6">
          <div className="min-w-0">
            <div className="text-title-sm font-medium text-ink-primary">
              无缝衔接播放（Gapless）
            </div>
            <div className="text-body-sm text-ink-secondary mt-0.5">
              自然连播时在纯 Rust 音频管线内预解码并 0ms 无缝接力下一曲，适合现场专辑与概念专辑
            </div>
          </div>
          <SwissSwitch
            tone="ink"
            checked={settings.gaplessEnabled}
            onToggle={() =>
              void updateSettings({
                gaplessEnabled: !settings.gaplessEnabled,
              })
            }
          />
        </div>

        <div className="p-5 flex items-center justify-between gap-6">
          <div className="min-w-0">
            <div className="text-title-sm font-medium text-ink-primary">
              切歌平滑淡入淡出
            </div>
            <div className="text-body-sm text-ink-secondary mt-0.5">
              手动切歌或暂停时自动执行微淡出与柔和淡入，消除生硬截断感（自然连播由 Gapless 接管）
            </div>
          </div>
          <SwissSwitch
            tone="ink"
            checked={settings.trackFadeEnabled}
            onToggle={() =>
              void updateSettings({
                trackFadeEnabled: !settings.trackFadeEnabled,
              })
            }
          />
        </div>

        <div className="p-5 flex items-center justify-between gap-6">
          <div className="min-w-0">
            <div className="text-title-sm font-medium text-ink-primary">
              响度归一化
            </div>
            <div className="text-body-sm text-ink-secondary mt-0.5">
              通过实时动态响度均衡平滑不同年代专辑的音量落差，默认关闭以保留原声动态
            </div>
          </div>
          <SwissSwitch
            tone="ink"
            checked={settings.loudnessNormalization}
            onToggle={() =>
              void updateSettings({
                loudnessNormalization: !settings.loudnessNormalization,
              })
            }
          />
        </div>

        <div className="p-5 flex items-center justify-between gap-6">
          <div className="min-w-0">
            <div className="text-title-sm font-medium text-ink-primary">
              界面视觉缩放
            </div>
            <div className="text-body-sm text-ink-secondary mt-0.5">
              采用 WebView 原生无损缩放，适配 4K 及高分屏阅读舒适度，不影响拖拽与列表定位
            </div>
          </div>
          <CustomSelect
            value={settings.uiScale}
            options={UI_SCALE_OPTIONS}
            ariaLabel="界面视觉缩放"
            onChange={(uiScale) => void updateSettings({ uiScale })}
          />
        </div>

        <div className="p-5 flex items-center justify-between gap-6">
          <div className="min-w-0">
            <div className="text-title-sm font-medium text-ink-primary">
              关闭窗口时最小化到托盘
            </div>
            <div className="text-body-sm text-ink-secondary mt-0.5">
              开启后点击关闭按钮将隐藏至系统托盘继续后台播放，可在托盘右键彻底退出
            </div>
          </div>
          <SwissSwitch
            tone="ink"
            checked={settings.minimizeToTray}
            onToggle={() =>
              void updateSettings({
                minimizeToTray: !settings.minimizeToTray,
              })
            }
          />
        </div>

        <div className="p-5 flex items-center justify-between gap-6">
          <div className="min-w-0">
            <div className="text-title-sm font-medium text-ink-primary">
              自动跳过 VIP 试听片段
            </div>
            <div className="text-body-sm text-ink-secondary mt-0.5">
              开启后，连播遇到仅返回 30 秒试听的 VIP 曲目时自动切往下一首
            </div>
          </div>
          <SwissSwitch
            tone="ink"
            checked={settings.skipTrialTracks}
            onToggle={() =>
              void updateSettings({
                skipTrialTracks: !settings.skipTrialTracks,
              })
            }
          />
        </div>

        <div className="p-5 flex items-center justify-between gap-6">
          <div className="min-w-0">
            <div className="text-title-sm font-medium text-ink-primary">
              跟随系统代理
            </div>
            <div className="text-body-sm text-ink-secondary mt-0.5">
              默认强制直连网易云接口以规避海外代理导致的版权灰歌；仅在特殊网络环境下开启
            </div>
          </div>
          <SwissSwitch
            tone="ink"
            checked={settings.followSystemProxy}
            onToggle={() =>
              void updateSettings({
                followSystemProxy: !settings.followSystemProxy,
              })
            }
          />
        </div>
      </section>

      {/* Local LRU Cache Block */}
      <section className="rounded-cover bg-surface border border-hairline p-5 space-y-4">
        <div className="flex items-center justify-between gap-4">
          <div>
            <div className="text-title-sm font-medium text-ink-primary">
              本地 LRU 缓存
            </div>
            <div className="text-body-sm text-ink-secondary mt-0.5">
              音频与高清封面均由 Rust 本地磁盘缓存加速加载
            </div>
          </div>
          <button
            type="button"
            disabled={loading}
            onClick={() => void clearCache("all")}
            className="h-8 px-3.5 rounded-control border border-hairline hover:border-signal hover:text-signal text-body-sm text-ink-primary inline-flex items-center gap-1.5 disabled:opacity-35 transition-colors shrink-0"
          >
            <Trash2 className="w-3.5 h-3.5" />
            <span>清理全部缓存</span>
          </button>
        </div>

        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
          {(() => {
            const audioPct = cacheStats
              ? calcUsagePct(cacheStats.audioBytes, cacheStats.audioLimitMb * 1024 * 1024)
              : 0;
            const coverPct = cacheStats
              ? calcUsagePct(cacheStats.coverBytes, cacheStats.coverLimitMb * 1024 * 1024)
              : 0;
            return (
              <>
                <div className="p-4 rounded-cover bg-elevated border border-hairline flex flex-col justify-between gap-3">
                  <div className="space-y-3">
                    <div className="flex items-start justify-between gap-3">
                      <div>
                        <div className="text-label text-ink-secondary">音频流缓存</div>
                        <div className="font-mono-num text-[16px] text-ink-primary mt-0.5">
                          {cacheStats ? formatBytes(cacheStats.audioBytes) : "—"}
                        </div>
                        <div className="font-mono-num text-caption text-ink-muted mt-0.5">
                          {cacheStats
                            ? `${cacheStats.audioCount} 首 / 上限 ${cacheStats.audioLimitMb} MB`
                            : ""}
                        </div>
                      </div>
                      <button
                        type="button"
                        disabled={loading}
                        onClick={() => void clearCache("audio")}
                        className="px-2.5 py-1 rounded-control text-label text-ink-secondary hover:text-ink-primary hover:bg-white/[0.05] transition-colors shrink-0"
                      >
                        清理
                      </button>
                    </div>
                    <div className="h-[2px] w-full bg-white/[0.08] overflow-hidden">
                      <div
                        className={`h-full transition-[width] duration-300 ${
                          audioPct >= 85 ? "bg-signal" : "bg-ink-primary/80"
                        }`}
                        style={{ width: `${audioPct}%` }}
                      />
                    </div>
                  </div>
                  <div className="pt-2.5 border-t border-faint flex items-center justify-between gap-3">
                    <span className="text-label text-ink-secondary">容量上限</span>
                    <CustomSelect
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

                <div className="p-4 rounded-cover bg-elevated border border-hairline flex flex-col justify-between gap-3">
                  <div className="space-y-3">
                    <div className="flex items-start justify-between gap-3">
                      <div>
                        <div className="text-label text-ink-secondary">高清封面缓存</div>
                        <div className="font-mono-num text-[16px] text-ink-primary mt-0.5">
                          {cacheStats ? formatBytes(cacheStats.coverBytes) : "—"}
                        </div>
                        <div className="font-mono-num text-caption text-ink-muted mt-0.5">
                          {cacheStats
                            ? `${cacheStats.coverCount} 张 / 上限 ${cacheStats.coverLimitMb} MB`
                            : ""}
                        </div>
                      </div>
                      <button
                        type="button"
                        disabled={loading}
                        onClick={() => void clearCache("covers")}
                        className="px-2.5 py-1 rounded-control text-label text-ink-secondary hover:text-ink-primary hover:bg-white/[0.05] transition-colors shrink-0"
                      >
                        清理
                      </button>
                    </div>
                    <div className="h-[2px] w-full bg-white/[0.08] overflow-hidden">
                      <div
                        className={`h-full transition-[width] duration-300 ${
                          coverPct >= 85 ? "bg-signal" : "bg-ink-primary/80"
                        }`}
                        style={{ width: `${coverPct}%` }}
                      />
                    </div>
                  </div>
                  <div className="pt-2.5 border-t border-faint flex items-center justify-between gap-3">
                    <span className="text-label text-ink-secondary">容量上限</span>
                    <CustomSelect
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
              </>
            );
          })()}
        </div>
      </section>
    </div>
  );
}
