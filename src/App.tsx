import { useEffect, useRef } from "react";
import { X } from "lucide-react";
import { ConsoleBar } from "@/components/ConsoleBar";
import { HeroPlayerOverlay } from "@/components/HeroPlayerOverlay";
import { LoginModal } from "@/components/LoginModal";
import { Masthead } from "@/components/Masthead";
import { QueueDrawer } from "@/components/QueueDrawer";
import { TooltipLayer } from "@/components/TooltipLayer";
import { AboutPage } from "@/pages/AboutPage";
import { ArchiveLibraryPage } from "@/pages/ArchiveLibraryPage";
import { ArtistPage } from "@/pages/ArtistPage";
import { CollectionDetailPage } from "@/pages/CollectionDetailPage";
import { DailyIssuePage } from "@/pages/DailyIssuePage";
import { PersonalFmPage } from "@/pages/PersonalFmPage";
import { SearchPage } from "@/pages/SearchPage";
import { SettingsPage } from "@/pages/SettingsPage";
import { audioEngine } from "@/services/audioEngine";
import { tauriApi } from "@/services/tauriApi";
import { useAuthStore } from "@/stores/useAuthStore";
import { useNavStore } from "@/stores/useNavStore";
import { useOverlayStore } from "@/stores/useOverlayStore";
import { usePlaybackProgressStore } from "@/stores/usePlaybackProgressStore";
import {
  flushSessionPersist,
  persistHibernateSnapshot,
  usePlayerStore,
} from "@/stores/usePlayerStore";
import { bindTauriMcpBridgeListener } from "@/stores/player/mcpBridge";
import { useSettingsStore } from "@/stores/useSettingsStore";
import { useToastStore } from "@/stores/useToastStore";

export default function App() {
  const current = useNavStore((s) => s.current);
  const bootstrapAuth = useAuthStore((s) => s.bootstrap);
  const loadSettings = useSettingsStore((s) => s.loadSettings);
  const initPlayer = usePlayerStore((s) => s.initPlayer);
  const bindMediaControlListener = usePlayerStore(
    (s) => s.bindMediaControlListener
  );
  const toastMessage = useToastStore((s) => s.toastMessage);
  const dismissToast = useToastStore((s) => s.dismissToast);
  const mainScrollRef = useRef<HTMLElement | null>(null);

  // Ordered startup lifecycle (React StrictMode safe):
  // Await media-control & MCP bridge listener registration BEFORE calling `appMainReady` so flushed
  // tray media actions or wakeup MCP commands are never emitted before listeners are attached.
  useEffect(() => {
    let cancelled = false;
    const binding = bindMediaControlListener();
    const mcpBinding = bindTauriMcpBridgeListener();

    void (async () => {
      await Promise.all([binding.ready, mcpBinding.ready, loadSettings()]);
      if (cancelled) return;
      await initPlayer();
      if (cancelled) return;
      void tauriApi.appMainReady().catch((err) => {
        console.warn("Failed notifying backend main window ready:", err);
      });
      void bootstrapAuth(true);
    })();

    return () => {
      cancelled = true;
      binding.dispose();
      mcpBinding.dispose();
    };
  }, [bindMediaControlListener, bootstrapAuth, initPlayer, loadSettings]);

  // Reset main scroll position whenever navigating to a new route
  useEffect(() => {
    if (mainScrollRef.current) {
      mainScrollRef.current.scrollTop = 0;
    }
  }, [current]);

  // Flush persisted session & in-memory hibernate snapshot before unload, hide, or window blur
  useEffect(() => {
    const onFlush = () => {
      flushSessionPersist();
      persistHibernateSnapshot();
    };
    const onVisibilityChange = () => {
      if (document.visibilityState === "hidden") {
        flushSessionPersist();
        persistHibernateSnapshot();
        if (!usePlayerStore.getState().isPlaying) {
          audioEngine.clearPreload();
        }
      }
    };
    window.addEventListener("beforeunload", onFlush);
    window.addEventListener("blur", onFlush);
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      window.removeEventListener("beforeunload", onFlush);
      window.removeEventListener("blur", onFlush);
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, []);

  // Curated minimal keyboard shortcuts:
  // Space (Play/Pause), Escape (Close Overlays), Ctrl/Cmd+K (Focus Search),
  // Left/Right (±5s Seek), Up/Down (±5% Volume), Ctrl/Cmd+Left/Right (Prev/Next Track)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.defaultPrevented) return;
      const mod = e.ctrlKey || e.metaKey;

      if (mod && !e.altKey && e.key.toLowerCase() === "k") {
        e.preventDefault();
        window.dispatchEvent(new CustomEvent("aria:focus-search"));
        return;
      }

      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable)
      ) {
        if (e.key === "Escape") {
          target.blur();
        }
        return;
      }

      const auth = useAuthStore.getState();
      const player = usePlayerStore.getState();
      const progress = usePlaybackProgressStore.getState();
      const overlay = useOverlayStore.getState();
      const isInteractiveFormWidget = Boolean(
        target?.closest(
          '[role="switch"], [role="listbox"], [role="option"], [aria-haspopup="listbox"]'
        )
      );

      if (e.code === "Space" && !mod && !e.altKey) {
        if (auth.loginModalOpen || isInteractiveFormWidget) return;
        e.preventDefault();
        void player.togglePlay();
      } else if (e.key === "Escape") {
        if (isInteractiveFormWidget) return;
        if (auth.loginModalOpen) {
          auth.closeLoginModal();
        } else if (overlay.queueOpen) {
          overlay.closeQueue();
        } else if (overlay.heroOpen) {
          overlay.closeHero();
        }
      } else if (mod && !e.altKey && e.key === "ArrowLeft") {
        if (auth.loginModalOpen || !player.currentTrack) return;
        e.preventDefault();
        void player.playPrev();
      } else if (mod && !e.altKey && e.key === "ArrowRight") {
        if (auth.loginModalOpen || !player.currentTrack) return;
        e.preventDefault();
        void player.playNext(false);
      } else if (!mod && !e.altKey && !e.shiftKey && e.key === "ArrowLeft") {
        if (auth.loginModalOpen || !player.currentTrack) return;
        e.preventDefault();
        player.seek(Math.max(0, progress.currentTimeSec - 5));
      } else if (!mod && !e.altKey && !e.shiftKey && e.key === "ArrowRight") {
        if (
          auth.loginModalOpen ||
          !player.currentTrack ||
          progress.durationSec <= 0
        ) {
          return;
        }
        e.preventDefault();
        player.seek(Math.min(progress.durationSec, progress.currentTimeSec + 5));
      } else if (!mod && !e.altKey && !e.shiftKey && e.key === "ArrowUp") {
        if (auth.loginModalOpen || isInteractiveFormWidget) return;
        e.preventDefault();
        player.setVolume(
          Math.min(1, Math.round((player.volume + 0.05) * 100) / 100)
        );
      } else if (!mod && !e.altKey && !e.shiftKey && e.key === "ArrowDown") {
        if (auth.loginModalOpen || isInteractiveFormWidget) return;
        e.preventDefault();
        player.setVolume(
          Math.max(0, Math.round((player.volume - 0.05) * 100) / 100)
        );
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const renderMainView = () => {
    switch (current.page) {
      case "daily":
        return <DailyIssuePage />;
      case "fm":
        return <PersonalFmPage />;
      case "library":
        return <ArchiveLibraryPage />;
      case "liked":
      case "recent":
      case "playlist":
      case "album":
        return <CollectionDetailPage route={current} />;
      case "artist":
        return <ArtistPage artistId={current.id} />;
      case "search":
        return <SearchPage query={current.query} />;
      case "settings":
        return <SettingsPage />;
      case "about":
        return <AboutPage />;
    }
  };

  const routeKey =
    "id" in current
      ? `${current.page}-${current.id}`
      : current.page === "search"
        ? `search-${current.query}`
        : current.page;

  return (
    <div className="h-screen w-screen flex flex-col bg-canvas text-ink-primary overflow-hidden ring-1 ring-inset ring-white/[0.08]">
      {/* Layer 1: 48px Editorial Masthead (Zero Left Sidebar) */}
      <Masthead />

      {/* Layer 2: Unobstructed Canvas with 4K Swiss Gallery Reading Measure */}
      <main
        ref={mainScrollRef}
        className="flex-1 min-h-0 overflow-y-auto overflow-x-hidden bg-canvas"
      >
        <div
          key={routeKey}
          className="page-enter w-full max-w-[1680px] mx-auto px-6 sm:px-10 2xl:px-14 py-8 sm:py-10"
        >
          {renderMainView()}
        </div>
      </main>

      {/* Overlay A: Darkroom Exhibition Mode (Full Scrollable Lyrics + Pure Gallery) */}
      <HeroPlayerOverlay />

      {/* Overlay B: Architectural 1px Edge Queue Sheet */}
      <QueueDrawer />

      {/* Layer 3: 68px Architectural Full-Width Console Bar */}
      <ConsoleBar />

      {/* Minimal Selectable Toast Notification (bottom-right above 68px ConsoleBar) */}
      {toastMessage && (
        <div
          role="status"
          aria-live="polite"
          className="toast-enter fixed bottom-[80px] right-4 z-50 max-w-[min(440px,90vw)] pl-3 pr-2 py-2 rounded-cover bg-elevated/95 backdrop-blur-md border border-strong text-body-sm text-ink-primary shadow-[0_10px_24px_-8px_rgba(0,0,0,0.52)] flex items-center gap-2.5"
        >
          <span className="w-1.5 h-1.5 rounded-full bg-signal shrink-0" />
          <span className="select-text break-words">{toastMessage}</span>
          <button
            type="button"
            onClick={dismissToast}
            aria-label="关闭提示"
            className="w-5 h-5 shrink-0 flex items-center justify-center rounded-control text-ink-muted hover:text-ink-primary hover:bg-white/[0.06] transition-colors"
          >
            <X className="w-3 h-3" />
          </button>
        </div>
      )}

      {/* Login Modal */}
      <LoginModal />

      {/* Global Zero-Wrapper Darkroom Tooltip Layer */}
      <TooltipLayer />
    </div>
  );
}
