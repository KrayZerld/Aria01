import { useEffect, useRef, useState, type FormEvent } from "react";
import { Search, User, X } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { ChannelMasthead, detectIsMacOS, type ChannelItem } from "@/shell";
import { useAuthStore } from "@/stores/useAuthStore";
import { useNavStore } from "@/stores/useNavStore";
import { useOverlayStore } from "@/stores/useOverlayStore";
import { useSettingsStore } from "@/stores/useSettingsStore";
import type { NavRoute } from "@/types/music";

export type AriaPrimaryChannelId = "daily" | "fm" | "library" | "recent";

export const PRIMARY_CHANNELS: readonly (ChannelItem<AriaPrimaryChannelId> & {
  route: Extract<NavRoute, { page: AriaPrimaryChannelId }>;
})[] = [
  { index: "01", label: "DAILY", id: "daily", route: { page: "daily" }, tooltip: "每日推荐" },
  { index: "02", label: "FM", id: "fm", route: { page: "fm" }, tooltip: "私人漫游 FM" },
  { index: "03", label: "LIBRARY", id: "library", route: { page: "library" }, tooltip: "音乐库与歌单" },
  { index: "04", label: "RECENT", id: "recent", route: { page: "recent" }, tooltip: "最近播放" },
];

export function Masthead() {
  const isMac = detectIsMacOS();
  const minimizeToTray = useSettingsStore((s) => s.settings.minimizeToTray);
  const { current, canGoBack, canGoForward, goBack, goForward, navigate } =
    useNavStore(
      useShallow((s) => ({
        current: s.current,
        canGoBack: s.canGoBack,
        canGoForward: s.canGoForward,
        goBack: s.goBack,
        goForward: s.goForward,
        navigate: s.navigate,
      }))
    );
  const { profile, openLoginModal } = useAuthStore(
    useShallow((s) => ({
      profile: s.profile,
      openLoginModal: s.openLoginModal,
    }))
  );
  const { heroOpen, closeHero } = useOverlayStore(
    useShallow((s) => ({
      heroOpen: s.heroOpen,
      closeHero: s.closeHero,
    }))
  );

  const [query, setQuery] = useState(
    current.page === "search" ? current.query : ""
  );
  const [searchExpanded, setSearchExpanded] = useState(
    current.page === "search" && current.query.trim().length > 0
  );
  const inputRef = useRef<HTMLInputElement | null>(null);

  // Sync search bar state only on route change (never collapse while typing/backspacing)
  useEffect(() => {
    if (current.page === "search") {
      setQuery(current.query);
      if (current.query.trim().length > 0) {
        setSearchExpanded(true);
      }
    } else if (
      document.activeElement !== inputRef.current &&
      !inputRef.current?.value.trim()
    ) {
      setSearchExpanded(false);
    }
  }, [current]);

  // Focus Masthead inline search on Ctrl/Cmd+K event dispatched by App
  useEffect(() => {
    const onFocusSearch = () => {
      setSearchExpanded(true);
      window.requestAnimationFrame(() => {
        inputRef.current?.focus();
        inputRef.current?.select();
      });
    };
    window.addEventListener("aria:focus-search", onFocusSearch);
    return () => window.removeEventListener("aria:focus-search", onFocusSearch);
  }, []);

  const go = (route: NavRoute) => {
    closeHero();
    navigate(route);
  };

  const handleExpandSearch = () => {
    setSearchExpanded(true);
    window.requestAnimationFrame(() => {
      inputRef.current?.focus();
    });
  };

  const handleSearchBlur = () => {
    if (!query.trim()) {
      setSearchExpanded(false);
    }
  };

  const handleClearSearch = () => {
    setQuery("");
    setSearchExpanded(false);
    inputRef.current?.blur();
  };

  const handleSearch = (e: FormEvent) => {
    e.preventDefault();
    const trimmed = query.trim();
    if (!trimmed) {
      setSearchExpanded(false);
      return;
    }
    go({ page: "search", query: trimmed });
  };

  const handleNavBack = () => {
    closeHero();
    goBack();
  };

  const handleNavForward = () => {
    closeHero();
    goForward();
  };

  const handleAccountClick = () => {
    closeHero();
    if (profile) {
      navigate({ page: "settings" });
    } else {
      openLoginModal();
    }
  };

  const activeChannel: AriaPrimaryChannelId | null =
    current.page === "daily" || current.page === "fm" || current.page === "recent"
      ? current.page
      : current.page === "library" ||
          current.page === "liked" ||
          current.page === "playlist" ||
          current.page === "album" ||
          current.page === "artist"
        ? "library"
        : null;

  return (
    <ChannelMasthead
      channels={PRIMARY_CHANNELS}
      activeChannel={activeChannel}
      onSelectChannel={(id) => go({ page: id })}
      onBrandClick={() => go({ page: "about" })}
      brandActive={current.page === "about"}
      history={{
        canGoBack,
        canGoForward,
        onBack: handleNavBack,
        onForward: handleNavForward,
      }}
      closeTooltip={minimizeToTray ? "关闭窗口（转入系统托盘常驻）" : "关闭"}
      accentIndicator
      className={`transition-colors duration-300 ${
        heroOpen
          ? "!bg-darkroom !border-faint"
          : "!bg-canvas !border-hairline"
      }`}
      rightSlot={
        <>
          {/* Inline Expandable Search */}
          <form onSubmit={handleSearch} className="flex items-center">
            <div
              className={`relative flex items-center h-[28px] rounded-control transition-all duration-200 ease-out overflow-hidden ${
                searchExpanded
                  ? "w-[180px] lg:w-[232px] bg-elevated border border-strong"
                  : "w-[30px] bg-transparent border border-transparent hover:bg-white/[0.05]"
              }`}
            >
              <button
                type="button"
                onClick={handleExpandSearch}
                aria-label="搜索单曲、歌单或专辑"
                data-tooltip="搜索"
                data-tooltip-kbd={isMac ? "⌘K" : "Ctrl+K"}
                data-tooltip-side="bottom"
                className="w-[30px] h-[28px] shrink-0 flex items-center justify-center text-ink-secondary hover:text-ink-primary transition-colors"
              >
                <Search className="w-3.5 h-3.5 stroke-[1.8]" />
              </button>

              <input
                ref={inputRef}
                type="text"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                onBlur={handleSearchBlur}
                placeholder="搜索单曲、歌单或专辑..."
                tabIndex={searchExpanded ? 0 : -1}
                className={`h-full bg-transparent text-body-sm text-ink-primary placeholder:text-ink-muted focus:outline-none transition-opacity duration-150 ${
                  searchExpanded
                    ? "flex-1 pr-6 opacity-100"
                    : "w-0 opacity-0 pointer-events-none"
                }`}
              />

              {searchExpanded && query.length > 0 && (
                <button
                  type="button"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={handleClearSearch}
                  aria-label="清空搜索"
                  data-tooltip="清空搜索"
                  data-tooltip-side="bottom"
                  className="absolute right-1.5 w-4 h-4 flex items-center justify-center rounded-control text-ink-muted hover:text-ink-primary transition-colors"
                >
                  <X className="w-3 h-3" />
                </button>
              )}
            </div>
          </form>

          {/* Avatar-only Account / Settings Trigger */}
          <button
            type="button"
            onClick={handleAccountClick}
            aria-label={profile ? `${profile.nickname}（设置）` : "登录网易云音乐"}
            data-tooltip={profile ? `${profile.nickname} · 设置` : "登录网易云音乐"}
            data-tooltip-kbd={profile ? (isMac ? "⌘," : "Ctrl+,") : undefined}
            data-tooltip-side="bottom"
            className={`w-[28px] h-[28px] rounded-cover border flex items-center justify-center overflow-hidden transition-colors cursor-pointer ${
              current.page === "settings"
                ? "border-ink-primary"
                : "border-hairline hover:border-strong"
            }`}
          >
            {profile ? (
              <CoverImage
                src={profile.avatarUrl}
                alt={profile.nickname}
                size={64}
                className="w-full h-full"
              />
            ) : (
              <User className="w-3.5 h-3.5 stroke-[1.8] text-ink-secondary hover:text-ink-primary transition-colors" />
            )}
          </button>
        </>
      }
    />
  );
}
