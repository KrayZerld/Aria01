import { useEffect, useRef } from "react";
import { ConsoleBar } from "@/components/ConsoleBar";
import { HeroPlayerOverlay } from "@/components/HeroPlayerOverlay";
import { LoginModal } from "@/components/LoginModal";
import { Masthead, PRIMARY_CHANNELS } from "@/components/Masthead";
import { QueueDrawer } from "@/components/QueueDrawer";
import {
  ToastViewport,
  TooltipLayer,
  getOverlayCount,
  isTauriRuntime,
  useGlobalShortcuts,
} from "@/shell";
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
import { useLocalHistoryStore } from "@/stores/useLocalHistoryStore";
import { useNavStore } from "@/stores/useNavStore";
import { useOverlayStore } from "@/stores/useOverlayStore";
import { usePlaybackProgressStore } from "@/stores/usePlaybackProgressStore";
import {
  flushSessionPersist,
  persistHibernateSnapshot,
  usePlayerStore,
} from "@/stores/usePlayerStore";
import { useSettingsStore } from "@/stores/useSettingsStore";
import { useSleepTimerStore } from "@/stores/useSleepTimerStore";

export default function App() {
  const current = useNavStore((s) => s.current);
  const bootstrapAuth = useAuthStore((s) => s.bootstrap);
  const loadLocalHistory = useLocalHistoryStore((s) => s.loadHistory);
  const loadSettings = useSettingsStore((s) => s.loadSettings);
  const loadSleepTimer = useSleepTimerStore((s) => s.loadSleepTimer);
  const bindSleepTimerListener = useSleepTimerStore((s) => s.bindListener);
  const initPlayer = usePlayerStore((s) => s.initPlayer);
  const bindMediaControlListener = usePlayerStore(
    (s) => s.bindMediaControlListener
  );
  const mainScrollRef = useRef<HTMLElement | null>(null);

  // Ordered startup lifecycle (React StrictMode safe):
  // Await media-control listener registration BEFORE calling `appMainReady` so flushed
  // tray media actions are never emitted before listeners are attached.
  useEffect(() => {
    let cancelled = false;
    let binding = bindMediaControlListener();
    const sleepTimerBinding = bindSleepTimerListener();

    void (async () => {
      const [initialReady] = await Promise.all([
        binding.ready,
        loadSettings(),
        loadLocalHistory(),
        loadSleepTimer(),
      ]);
      if (cancelled) return;

      let mediaReady = initialReady;
      if (!mediaReady && isTauriRuntime()) {
        for (let attempt = 0; attempt < 2 && !mediaReady && !cancelled; attempt += 1) {
          await new Promise<void>((resolve) => window.setTimeout(resolve, 150));
          if (cancelled) return;
          binding.dispose();
          binding = bindMediaControlListener();
          mediaReady = await binding.ready;
        }
        if (!mediaReady && !cancelled) {
          console.warn("Failed binding media-control listener after retries");
        }
      }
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
      sleepTimerBinding.dispose();
    };
  }, [
    bindMediaControlListener,
    bindSleepTimerListener,
    bootstrapAuth,
    initPlayer,
    loadLocalHistory,
    loadSettings,
    loadSleepTimer,
  ]);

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

  // Unified multi-channel & history shortcuts: Ctrl/Cmd+1..4, Ctrl/Cmd+,, Alt+Left/Right
  useGlobalShortcuts({
    onChannelIndex: (idx) => {
      const target = PRIMARY_CHANNELS[idx];
      if (!target) return;
      useOverlayStore.getState().closeHero();
      useNavStore.getState().navigate(target.route);
    },
    channelCount: PRIMARY_CHANNELS.length,
    onSettings: () => {
      useOverlayStore.getState().closeHero();
      useNavStore.getState().navigate({ page: "settings" });
    },
    onBack: () => {
      useOverlayStore.getState().closeHero();
      useNavStore.getState().goBack();
    },
    onForward: () => {
      useOverlayStore.getState().closeHero();
      useNavStore.getState().goForward();
    },
  });

  // Curated minimal keyboard shortcuts:
  // Space (Play/Pause), Escape (Close Overlays), Ctrl/Cmd+K (Focus Search),
  // Left/Right (±5s Seek), Up/Down (±5% Volume), Ctrl/Cmd+Left/Right (Prev/Next Track)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (
        e.defaultPrevented ||
        e.isComposing ||
        e.keyCode === 229 ||
        e.repeat ||
        getOverlayCount() > 0
      ) {
        return;
      }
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

      if (
        isInteractiveFormWidget &&
        (e.code === "Space" || e.key === "Escape" || e.key.startsWith("Arrow"))
      ) {
        return;
      }

      if (
        e.code === "Space" &&
        target?.closest('button, [role="button"], a[href]')
      ) {
        return;
      }

      if (e.code === "Space" && !mod && !e.altKey) {
        if (auth.loginModalOpen) return;
        e.preventDefault();
        void player.togglePlay();
      } else if (e.key === "Escape") {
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
        if (auth.loginModalOpen) return;
        e.preventDefault();
        player.setVolume(
          Math.min(1, Math.round((player.volume + 0.05) * 100) / 100)
        );
      } else if (!mod && !e.altKey && !e.shiftKey && e.key === "ArrowDown") {
        if (auth.loginModalOpen) return;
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
    <div className="h-screen w-screen flex flex-col bg-canvas text-ink-primary overflow-hidden border border-[var(--swiss-rule)]">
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

      {/* Unified Swiss Toast Viewport (bottom-right above 68px ConsoleBar) */}
      <ToastViewport bottomClassName="bottom-[80px]" />

      {/* Login Modal */}
      <LoginModal />

      {/* Global Zero-Wrapper Darkroom Tooltip Layer */}
      <TooltipLayer />
    </div>
  );
}
