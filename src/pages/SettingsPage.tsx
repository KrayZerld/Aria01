import { useEffect } from "react";
import { LogIn, LogOut, Trash2 } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { useAuthStore } from "@/stores/useAuthStore";
import { useSettingsStore } from "@/stores/useSettingsStore";
import type { EqPreset, QualityLevel } from "@/types/music";
import { formatBytes, qualityDisplayName } from "@/utils/format";

const QUALITIES: QualityLevel[] = ["hires", "lossless", "exhigh", "standard"];

const EQ_PRESETS: { value: EqPreset; label: string }[] = [
  { value: "flat", label: "原声 Flat" },
  { value: "vocal", label: "人声清晰 Vocal" },
  { value: "bass", label: "低频增强 Bass" },
  { value: "lateNight", label: "深夜柔声 Late Night" },
];

const AUDIO_CACHE_LIMITS = [
  { value: 512, label: "512 MB" },
  { value: 1024, label: "1 GB" },
  { value: 2048, label: "2 GB" },
  { value: 4096, label: "4 GB" },
];

const COVER_CACHE_LIMITS = [
  { value: 100, label: "100 MB" },
  { value: 200, label: "200 MB" },
  { value: 500, label: "500 MB" },
];

export function SettingsPage() {
  const { profile, openLoginModal, logout } = useAuthStore(
    useShallow((s) => ({
      profile: s.profile,
      openLoginModal: s.openLoginModal,
      logout: s.logout,
    }))
  );
  const {
    settings,
    cacheStats,
    loading,
    updateSettings,
    refreshCacheStats,
    clearCache,
  } = useSettingsStore(
    useShallow((s) => ({
      settings: s.settings,
      cacheStats: s.cacheStats,
      loading: s.loading,
      updateSettings: s.updateSettings,
      refreshCacheStats: s.refreshCacheStats,
      clearCache: s.clearCache,
    }))
  );

  useEffect(() => {
    void refreshCacheStats();
  }, [refreshCacheStats]);

  return (
    <div className="w-full space-y-8">
      <div className="pb-6 border-b border-hairline">
        <div className="font-mono-num text-[10.5px] tracking-[0.14em] uppercase text-ink-muted">
          PREFERENCES
        </div>
        <h1 className="mt-1.5 text-[40px] font-semibold tracking-[-0.035em] leading-none text-ink-primary">
          设置
        </h1>
      </div>

      {/* Account Block */}
      <section className="rounded-cover bg-surface border border-hairline p-5">
        <div className="font-mono-num text-[10.5px] font-medium tracking-[0.12em] uppercase text-ink-muted mb-4">
          ACCOUNT · 账号与认证
        </div>
        {profile ? (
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
                    <span className="px-1.5 py-0.5 rounded-cover border border-strong text-ink-primary font-mono-num text-[10px] leading-none">
                      VIP
                    </span>
                  )}
                </div>
                <div className="font-mono-num text-[11px] text-ink-secondary mt-0.5">
                  UID {profile.userId}
                </div>
              </div>
            </div>
            <button
              type="button"
              onClick={() => void logout()}
              className="h-8 px-3.5 rounded-control border border-hairline hover:border-signal hover:text-signal text-[12px] text-ink-secondary inline-flex items-center gap-1.5 transition-colors shrink-0"
            >
              <LogOut className="w-3.5 h-3.5" />
              <span>退出登录</span>
            </button>
          </div>
        ) : (
          <div className="flex items-center justify-between gap-4">
            <div>
              <div className="text-[13.5px] text-ink-primary">当前为游客模式</div>
              <div className="text-[12px] text-ink-secondary mt-0.5">
                登录后可同步歌单、红心喜欢与无损音质权限
              </div>
            </div>
            <button
              type="button"
              onClick={openLoginModal}
              className="h-8 px-4 rounded-control bg-ink-primary hover:opacity-90 text-ink-inverse text-[12px] font-semibold inline-flex items-center gap-1.5 transition-opacity shrink-0"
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
            <div className="text-[13.5px] font-medium text-ink-primary">
              默认播放音质
            </div>
            <div className="text-[12px] text-ink-secondary mt-0.5">
              无对应权限时将自动向下兼容至可用音质
            </div>
          </div>
          <select
            value={settings.preferredQuality}
            onChange={(e) =>
              void updateSettings({
                preferredQuality: e.target.value as QualityLevel,
              })
            }
            className="h-8 px-3 rounded-control bg-elevated border border-hairline text-[12px] text-ink-primary focus:outline-none focus:border-strong shrink-0"
          >
            {QUALITIES.map((q) => (
              <option key={q} value={q}>
                {qualityDisplayName(q)}
              </option>
            ))}
          </select>
        </div>

        <div className="p-5 flex items-center justify-between gap-6">
          <div className="min-w-0">
            <div className="text-[13.5px] font-medium text-ink-primary">
              均衡器预设（EQ）
            </div>
            <div className="text-[12px] text-ink-secondary mt-0.5">
              基于 Web Audio 滤波器链平滑调音，默认原声零染色输出
            </div>
          </div>
          <select
            value={settings.eqPreset}
            onChange={(e) =>
              void updateSettings({
                eqPreset: e.target.value as EqPreset,
              })
            }
            className="h-8 px-3 rounded-control bg-elevated border border-hairline text-[12px] text-ink-primary focus:outline-none focus:border-strong shrink-0"
          >
            {EQ_PRESETS.map((preset) => (
              <option key={preset.value} value={preset.value}>
                {preset.label}
              </option>
            ))}
          </select>
        </div>

        <div className="p-5 flex items-center justify-between gap-6">
          <div className="min-w-0">
            <div className="text-[13.5px] font-medium text-ink-primary">
              关闭窗口时最小化到托盘
            </div>
            <div className="text-[12px] text-ink-secondary mt-0.5">
              开启后点击关闭按钮将隐藏至系统托盘继续后台播放，可在托盘右键彻底退出
            </div>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={settings.minimizeToTray}
            onClick={() =>
              void updateSettings({
                minimizeToTray: !settings.minimizeToTray,
              })
            }
            className={`w-10 h-5 rounded-full p-0.5 transition-colors shrink-0 ${
              settings.minimizeToTray ? "bg-ink-primary" : "bg-white/[0.14]"
            }`}
          >
            <div
              className={`w-4 h-4 rounded-full bg-ink-inverse transition-transform ${
                settings.minimizeToTray ? "translate-x-5" : "translate-x-0"
              }`}
            />
          </button>
        </div>

        <div className="p-5 flex items-center justify-between gap-6">
          <div className="min-w-0">
            <div className="text-[13.5px] font-medium text-ink-primary">
              自动跳过 VIP 试听片段
            </div>
            <div className="text-[12px] text-ink-secondary mt-0.5">
              开启后，连播遇到仅返回 30 秒试听的 VIP 曲目时自动切往下一首
            </div>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={settings.skipTrialTracks}
            onClick={() =>
              void updateSettings({
                skipTrialTracks: !settings.skipTrialTracks,
              })
            }
            className={`w-10 h-5 rounded-full p-0.5 transition-colors shrink-0 ${
              settings.skipTrialTracks ? "bg-ink-primary" : "bg-white/[0.14]"
            }`}
          >
            <div
              className={`w-4 h-4 rounded-full bg-ink-inverse transition-transform ${
                settings.skipTrialTracks ? "translate-x-5" : "translate-x-0"
              }`}
            />
          </button>
        </div>

        <div className="p-5 flex items-center justify-between gap-6">
          <div className="min-w-0">
            <div className="text-[13.5px] font-medium text-ink-primary">
              跟随系统代理
            </div>
            <div className="text-[12px] text-ink-secondary mt-0.5">
              默认强制直连网易云接口以规避海外代理导致的版权灰歌；仅在特殊网络环境下开启
            </div>
          </div>
          <button
            type="button"
            role="switch"
            aria-checked={settings.followSystemProxy}
            onClick={() =>
              void updateSettings({
                followSystemProxy: !settings.followSystemProxy,
              })
            }
            className={`w-10 h-5 rounded-full p-0.5 transition-colors shrink-0 ${
              settings.followSystemProxy ? "bg-ink-primary" : "bg-white/[0.14]"
            }`}
          >
            <div
              className={`w-4 h-4 rounded-full bg-ink-inverse transition-transform ${
                settings.followSystemProxy ? "translate-x-5" : "translate-x-0"
              }`}
            />
          </button>
        </div>
      </section>

      {/* Local LRU Cache Block */}
      <section className="rounded-cover bg-surface border border-hairline p-5 space-y-4">
        <div className="flex items-center justify-between gap-4">
          <div>
            <div className="text-[13.5px] font-medium text-ink-primary">
              本地 LRU 缓存
            </div>
            <div className="text-[12px] text-ink-secondary mt-0.5">
              音频与高清封面均由 Rust 本地磁盘缓存加速加载
            </div>
          </div>
          <button
            type="button"
            disabled={loading}
            onClick={() => void clearCache("all")}
            className="h-8 px-3.5 rounded-control border border-hairline hover:border-signal hover:text-signal text-[12px] text-ink-primary inline-flex items-center gap-1.5 disabled:opacity-35 transition-colors shrink-0"
          >
            <Trash2 className="w-3.5 h-3.5" />
            <span>清理全部缓存</span>
          </button>
        </div>

        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3.5">
          <div className="p-4 rounded-cover bg-elevated border border-hairline flex flex-col justify-between gap-3">
            <div className="flex items-start justify-between gap-3">
              <div>
                <div className="text-[11.5px] text-ink-secondary">音频流缓存</div>
                <div className="font-mono-num text-[16px] text-ink-primary mt-0.5">
                  {cacheStats ? formatBytes(cacheStats.audioBytes) : "—"}
                </div>
                <div className="font-mono-num text-[11px] text-ink-muted mt-0.5">
                  {cacheStats
                    ? `${cacheStats.audioCount} 首 / 上限 ${cacheStats.audioLimitMb} MB`
                    : ""}
                </div>
              </div>
              <button
                type="button"
                disabled={loading}
                onClick={() => void clearCache("audio")}
                className="px-2.5 py-1 rounded-control text-[11.5px] text-ink-secondary hover:text-ink-primary hover:bg-white/[0.05] transition-colors shrink-0"
              >
                清理
              </button>
            </div>
            <div className="pt-2.5 border-t border-faint flex items-center justify-between gap-3">
              <span className="text-[11.5px] text-ink-secondary">容量上限</span>
              <select
                value={settings.audioCacheLimitMb}
                onChange={(e) =>
                  void updateSettings({
                    audioCacheLimitMb: Number(e.target.value),
                  })
                }
                className="h-7 px-2.5 rounded-control bg-surface border border-hairline font-mono-num text-[11.5px] text-ink-primary focus:outline-none focus:border-strong"
              >
                {AUDIO_CACHE_LIMITS.map((opt) => (
                  <option key={opt.value} value={opt.value}>
                    {opt.label}
                  </option>
                ))}
              </select>
            </div>
          </div>

          <div className="p-4 rounded-cover bg-elevated border border-hairline flex flex-col justify-between gap-3">
            <div className="flex items-start justify-between gap-3">
              <div>
                <div className="text-[11.5px] text-ink-secondary">高清封面缓存</div>
                <div className="font-mono-num text-[16px] text-ink-primary mt-0.5">
                  {cacheStats ? formatBytes(cacheStats.coverBytes) : "—"}
                </div>
                <div className="font-mono-num text-[11px] text-ink-muted mt-0.5">
                  {cacheStats
                    ? `${cacheStats.coverCount} 张 / 上限 ${cacheStats.coverLimitMb} MB`
                    : ""}
                </div>
              </div>
              <button
                type="button"
                disabled={loading}
                onClick={() => void clearCache("covers")}
                className="px-2.5 py-1 rounded-control text-[11.5px] text-ink-secondary hover:text-ink-primary hover:bg-white/[0.05] transition-colors shrink-0"
              >
                清理
              </button>
            </div>
            <div className="pt-2.5 border-t border-faint flex items-center justify-between gap-3">
              <span className="text-[11.5px] text-ink-secondary">容量上限</span>
              <select
                value={settings.coverCacheLimitMb}
                onChange={(e) =>
                  void updateSettings({
                    coverCacheLimitMb: Number(e.target.value),
                  })
                }
                className="h-7 px-2.5 rounded-control bg-surface border border-hairline font-mono-num text-[11.5px] text-ink-primary focus:outline-none focus:border-strong"
              >
                {COVER_CACHE_LIMITS.map((opt) => (
                  <option key={opt.value} value={opt.value}>
                    {opt.label}
                  </option>
                ))}
              </select>
            </div>
          </div>
        </div>
      </section>
    </div>
  );
}
