import { useEffect, useRef, useState, type FormEvent } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  ChevronLeft,
  ChevronRight,
  Copy,
  Minus,
  Search,
  Square,
  User,
  X,
} from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { detectIsMacOS } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";
import { useNavStore } from "@/stores/useNavStore";
import { useOverlayStore } from "@/stores/useOverlayStore";
import type { NavRoute } from "@/types/music";

const PRIMARY_CHANNELS: {
  index: string;
  label: string;
  route: Extract<NavRoute, { page: "daily" | "fm" | "library" | "recent" }>;
}[] = [
  { index: "01", label: "DAILY", route: { page: "daily" } },
  { index: "02", label: "FM", route: { page: "fm" } },
  { index: "03", label: "LIBRARY", route: { page: "library" } },
  { index: "04", label: "RECENT", route: { page: "recent" } },
];

export function Masthead() {
  const isMac = detectIsMacOS();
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
  const [maximized, setMaximized] = useState(false);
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

  // StrictMode-safe async Tauri resize listener cleanup (debounced to avoid IPC storms during drag-resize)
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | null = null;
    let resizeTimer: number | null = null;
    try {
      const win = getCurrentWindow();
      void win
        .isMaximized()
        .then((val) => {
          if (!disposed) setMaximized(val);
        })
        .catch(() => {});
      void win
        .onResized(() => {
          if (resizeTimer !== null) {
            window.clearTimeout(resizeTimer);
          }
          resizeTimer = window.setTimeout(() => {
            resizeTimer = null;
            void win
              .isMaximized()
              .then((val) => {
                if (!disposed) setMaximized(val);
              })
              .catch(() => {});
          }, 120);
        })
        .then((fn) => {
          if (disposed) {
            fn();
          } else {
            unlisten = fn;
          }
        })
        .catch(() => {});
    } catch {
      // Ignore outside Tauri runtime
    }
    return () => {
      disposed = true;
      if (resizeTimer !== null) {
        window.clearTimeout(resizeTimer);
        resizeTimer = null;
      }
      if (unlisten) {
        unlisten();
        unlisten = null;
      }
    };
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

  const handleMinimize = () => {
    try {
      void getCurrentWindow()
        .minimize()
        .catch((err) => console.warn("Window minimize failed:", err));
    } catch {
      // Ignore outside Tauri runtime
    }
  };

  const handleToggleMaximize = async () => {
    try {
      const win = getCurrentWindow();
      await win.toggleMaximize();
      setMaximized(await win.isMaximized());
    } catch (err) {
      console.warn("Window toggleMaximize failed:", err);
    }
  };

  const handleClose = () => {
    try {
      void getCurrentWindow()
        .close()
        .catch((err) => console.warn("Window close failed:", err));
    } catch {
      // Ignore outside Tauri runtime
    }
  };

  const isChannelActive = (page: "daily" | "fm" | "library" | "recent") => {
    if (page === "library") {
      return (
        current.page === "library" ||
        current.page === "liked" ||
        current.page === "playlist" ||
        current.page === "album" ||
        current.page === "artist"
      );
    }
    return current.page === page;
  };

  return (
    <header
      className={`relative z-40 h-[var(--masthead-h)] shrink-0 flex items-center justify-between pl-5 2xl:pl-7 ${
        isMac ? "pr-5 2xl:pr-7" : "pr-0"
      } border-b select-none transition-colors duration-300 ${
        heroOpen
          ? "bg-darkroom border-white/[0.06]"
          : "bg-surface border-hairline"
      }`}
    >
      {/* Left: Brand Index + History + 4 Editorial Channels (no drag-region wrapping interactive buttons) */}
      <div
        className="flex items-center gap-5 min-w-0 h-full shrink-0"
        style={{ paddingLeft: isMac ? "70px" : "0px" }}
      >
        {/* Brand Index -> Direct to About Page */}
        <button
          type="button"
          onClick={() => go({ page: "about" })}
          aria-label="关于 Aria01"
          data-tooltip="关于 Aria01"
          data-tooltip-side="bottom"
          className="relative h-full flex items-center gap-1.5 shrink-0 group"
        >
          <span className="font-mono-num text-body-sm font-semibold tracking-[0.18em] text-ink-primary group-hover:opacity-85 transition-opacity">
            ARIA
          </span>
          <span className="font-mono-num text-caption text-ink-muted">/</span>
          <span className="font-mono-num text-body-sm font-semibold tracking-[0.08em] text-signal">
            01
          </span>
          {current.page === "about" && (
            <span className="absolute bottom-0 left-0 right-0 h-[2px] bg-ink-primary" />
          )}
        </button>

        {/* Minimal History Navigation */}
        <div className="flex items-center gap-0.5 border-l border-hairline pl-3.5">
          <button
            type="button"
            onClick={handleNavBack}
            disabled={!canGoBack}
            aria-label="后退"
            data-tooltip={canGoBack ? "后退" : undefined}
            data-tooltip-side="bottom"
            className="w-6 h-6 flex items-center justify-center rounded-control text-ink-muted hover:text-ink-primary hover:bg-white/[0.05] disabled:opacity-25 disabled:hover:bg-transparent transition-colors"
          >
            <ChevronLeft className="w-3.5 h-3.5 stroke-[1.8]" />
          </button>
          <button
            type="button"
            onClick={handleNavForward}
            disabled={!canGoForward}
            aria-label="前进"
            data-tooltip={canGoForward ? "前进" : undefined}
            data-tooltip-side="bottom"
            className="w-6 h-6 flex items-center justify-center rounded-control text-ink-muted hover:text-ink-primary hover:bg-white/[0.05] disabled:opacity-25 disabled:hover:bg-transparent transition-colors"
          >
            <ChevronRight className="w-3.5 h-3.5 stroke-[1.8]" />
          </button>
        </div>

        {/* Editorial Channels */}
        <nav className="flex items-center gap-2 h-full">
          {PRIMARY_CHANNELS.map((ch) => {
            const active = isChannelActive(ch.route.page);
            return (
              <button
                key={ch.route.page}
                type="button"
                onClick={() => go(ch.route)}
                className={`relative h-full px-2.5 flex items-center gap-1.5 font-mono-num text-caption tracking-[0.12em] uppercase whitespace-nowrap transition-colors ${
                  active
                    ? "text-ink-primary font-semibold"
                    : "text-ink-secondary hover:text-ink-primary"
                }`}
              >
                <span
                  className={`text-2xs tracking-[0.06em] ${
                    active ? "text-ink-secondary" : "text-ink-muted"
                  }`}
                >
                  {ch.index}
                </span>
                <span>{ch.label}</span>
                {active && (
                  <span className="absolute bottom-0 left-2.5 right-2.5 h-[2px] bg-ink-primary" />
                )}
              </button>
            );
          })}
        </nav>
      </div>

      {/* Dedicated Empty Drag Region Spacer */}
      <div data-tauri-drag-region className="flex-1 h-full min-w-[24px]" />

      {/* Right: Inline Search + Account/Settings + Window Controls */}
      <div className="flex items-center gap-2.5 h-full shrink-0">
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
          data-tooltip-side="bottom"
          className={`w-[28px] h-[28px] rounded-cover border flex items-center justify-center overflow-hidden transition-colors ${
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

        {/* Windows / Linux Frameless Controls (macOS uses native Overlay traffic lights via tauri.macos.conf.json) */}
        {!isMac && (
          <div className="flex items-center h-full border-l border-hairline ml-1">
            <button
              type="button"
              onClick={handleMinimize}
              aria-label="最小化"
              data-tooltip="最小化"
              data-tooltip-side="bottom"
              className="w-[42px] h-full flex items-center justify-center text-ink-muted hover:text-ink-primary hover:bg-white/[0.06] transition-colors"
            >
              <Minus className="w-3.5 h-3.5 stroke-[1.75]" />
            </button>
            <button
              type="button"
              onClick={() => void handleToggleMaximize()}
              aria-label={maximized ? "还原" : "最大化"}
              data-tooltip={maximized ? "还原窗口" : "最大化"}
              data-tooltip-side="bottom"
              className="w-[42px] h-full flex items-center justify-center text-ink-muted hover:text-ink-primary hover:bg-white/[0.06] transition-colors"
            >
              {maximized ? (
                <Copy className="w-3 h-3 stroke-[1.75]" />
              ) : (
                <Square className="w-3 h-3 stroke-[1.75]" />
              )}
            </button>
            <button
              type="button"
              onClick={handleClose}
              aria-label="关闭"
              data-tooltip="关闭"
              data-tooltip-side="bottom"
              className="w-[42px] h-full flex items-center justify-center text-ink-muted hover:text-white hover:bg-[#ff3b1f] transition-colors"
            >
              <X className="w-3.5 h-3.5 stroke-[1.75]" />
            </button>
          </div>
        )}
      </div>
    </header>
  );
}
