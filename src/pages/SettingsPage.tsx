import { useEffect } from "react";
import { LogIn, LogOut, RefreshCw, Trash2 } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { CustomSelect, type SelectOption } from "@/components/CustomSelect";
import { AccountCardSkeleton } from "@/components/PageSkeletons";
import { useAuthStore } from "@/stores/useAuthStore";
import { useSettingsStore } from "@/stores/useSettingsStore";
import type { QualityLevel, UiScale } from "@/types/music";
import { formatBytes, qualityDisplayName } from "@/utils/format";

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

function SwissSwitch({
  checked,
  onToggle,
}: {
  checked: boolean;
  onToggle: () => void;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      onClick={onToggle}
      className={`w-10 h-5 rounded-full p-0.5 transition-[background-color,filter] shrink-0 cursor-pointer hover:brightness-110 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--swiss-focus-ring)] focus-visible:ring-offset-1 focus-visible:ring-offset-surface ${
        checked ? "bg-ink-primary" : "bg-white/[0.14]"
      }`}
    >
      <div
        className={`w-4 h-4 rounded-full bg-ink-inverse transition-transform ${
          checked ? "translate-x-5" : "translate-x-0"
        }`}
      />
    </button>
  );
}

function calcUsagePct(usedBytes: number, limitMb: number): number {
  if (limitMb <= 0 || usedBytes <= 0) return 0;
  return Math.min(100, Math.round((usedBytes / (limitMb * 1024 * 1024)) * 100));
}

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
    mcpStatus,
    loading,
    updateSettings,
    refreshCacheStats,
    refreshMcpStatus,
    rotateMcpToken,
    clearCache,
  } = useSettingsStore(
    useShallow((s) => ({
      settings: s.settings,
      cacheStats: s.cacheStats,
      mcpStatus: s.mcpStatus,
      loading: s.loading,
      updateSettings: s.updateSettings,
      refreshCacheStats: s.refreshCacheStats,
      refreshMcpStatus: s.refreshMcpStatus,
      rotateMcpToken: s.rotateMcpToken,
      clearCache: s.clearCache,
    }))
  );

  useEffect(() => {
    void refreshCacheStats();
    void refreshMcpStatus();
  }, [refreshCacheStats, refreshMcpStatus]);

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
              切歌平滑淡入淡出
            </div>
            <div className="text-body-sm text-ink-secondary mt-0.5">
              切换曲目时自动执行微淡出与柔和淡入，消除曲目衔接时的生硬截断感
            </div>
          </div>
          <SwissSwitch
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
            checked={settings.followSystemProxy}
            onToggle={() =>
              void updateSettings({
                followSystemProxy: !settings.followSystemProxy,
              })
            }
          />
        </div>
      </section>

      {/* Local MCP Bridge Block */}
      <section className="rounded-cover bg-surface border border-hairline divide-y divide-hairline">
        <div className="p-5 flex items-center justify-between gap-6">
          <div className="min-w-0">
            <div className="font-mono-num text-micro font-medium tracking-[0.12em] uppercase text-ink-muted mb-1">
              MCP · 本地 AI 桥接
            </div>
            <div className="text-title-sm font-medium text-ink-primary">
              启用本地 MCP 桥接
            </div>
            <div className="text-body-sm text-ink-secondary mt-0.5">
              仅监听 127.0.0.1 回环端口并签发随机临时令牌
            </div>
          </div>
          <SwissSwitch
            checked={settings.mcpBridgeEnabled}
            onToggle={() =>
              void updateSettings({
                mcpBridgeEnabled: !settings.mcpBridgeEnabled,
              })
            }
          />
        </div>

        {settings.mcpBridgeEnabled && (
          <div className="px-5 py-3.5 bg-elevated/60 flex items-center justify-between gap-4">
            <div className="flex items-center gap-2.5 min-w-0 text-body-sm">
              <span
                className={`w-2 h-2 rounded-full shrink-0 ${
                  mcpStatus?.running ? "bg-[var(--swiss-success)]" : "bg-ink-muted"
                }`}
              />
              <span className="font-mono-num text-caption text-ink-secondary truncate">
                {mcpStatus?.running && mcpStatus.port
                  ? `LISTENING · 127.0.0.1:${mcpStatus.port}`
                  : "STARTING · 正在启动本地桥接..."}
              </span>
            </div>
            <button
              type="button"
              onClick={() => void rotateMcpToken()}
              data-tooltip="立即吊销旧令牌并签发新随机令牌"
              className="h-7 px-2.5 rounded-control border border-hairline hover:border-strong text-caption text-ink-secondary hover:text-ink-primary inline-flex items-center gap-1.5 transition-colors shrink-0"
            >
              <RefreshCw className="w-3 h-3" />
              <span>重置令牌</span>
            </button>
          </div>
        )}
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
              ? calcUsagePct(cacheStats.audioBytes, cacheStats.audioLimitMb)
              : 0;
            const coverPct = cacheStats
              ? calcUsagePct(cacheStats.coverBytes, cacheStats.coverLimitMb)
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
