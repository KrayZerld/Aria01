import { useEffect } from "react";
import { ConsoleBar } from "@/components/ConsoleBar";
import { HeroPlayerOverlay } from "@/components/HeroPlayerOverlay";
import { LoginModal } from "@/components/LoginModal";
import { Masthead } from "@/components/Masthead";
import { QueueDrawer } from "@/components/QueueDrawer";
import { AboutPage } from "@/pages/AboutPage";
import { ArchiveLibraryPage } from "@/pages/ArchiveLibraryPage";
import { ArtistPage } from "@/pages/ArtistPage";
import { CollectionDetailPage } from "@/pages/CollectionDetailPage";
import { DailyIssuePage } from "@/pages/DailyIssuePage";
import { PersonalFmPage } from "@/pages/PersonalFmPage";
import { SearchPage } from "@/pages/SearchPage";
import { SettingsPage } from "@/pages/SettingsPage";
import { useAuthStore } from "@/stores/useAuthStore";
import { useNavStore } from "@/stores/useNavStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import { useSettingsStore } from "@/stores/useSettingsStore";

export default function App() {
  const current = useNavStore((s) => s.current);
  const bootstrapAuth = useAuthStore((s) => s.bootstrap);
  const loadSettings = useSettingsStore((s) => s.loadSettings);
  const initPlayer = usePlayerStore((s) => s.initPlayer);
  const bindMediaControlListener = usePlayerStore(
    (s) => s.bindMediaControlListener
  );
  const toastMessage = usePlayerStore((s) => s.toastMessage);
  const dismissToast = usePlayerStore((s) => s.dismissToast);

  useEffect(() => {
    void (async () => {
      await loadSettings();
      await Promise.all([bootstrapAuth(), initPlayer()]);
    })();
  }, [bootstrapAuth, initPlayer, loadSettings]);

  // Properly bind & clean up Tauri system media control listener (React StrictMode safe)
  useEffect(() => {
    return bindMediaControlListener();
  }, [bindMediaControlListener]);

  // Essential minimal keyboard shortcuts: Space (Play/Pause), Escape (Close Overlays/Modals)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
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
      if (e.code === "Space" && !e.ctrlKey && !e.metaKey && !e.altKey) {
        if (auth.loginModalOpen) return;
        e.preventDefault();
        void player.togglePlay();
      } else if (e.key === "Escape") {
        if (auth.loginModalOpen) {
          auth.closeLoginModal();
        } else if (player.heroOpen) {
          player.closeHero();
        } else if (player.queueOpen) {
          player.closeQueue();
        }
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

  return (
    <div className="h-screen w-screen flex flex-col bg-canvas text-ink-primary overflow-hidden">
      {/* Layer 1: 48px Editorial Masthead (Zero Left Sidebar) */}
      <Masthead />

      {/* Layer 2: 100% Full-Width Unobstructed Canvas */}
      <main className="flex-1 min-h-0 overflow-y-auto bg-canvas">
        <div className="w-full px-6 sm:px-10 py-8 sm:py-10">
          {renderMainView()}
        </div>
      </main>

      {/* Overlay A: Darkroom Exhibition Mode (Full Scrollable Lyrics + Pure Gallery) */}
      <HeroPlayerOverlay />

      {/* Overlay B: Architectural 1px Edge Queue Sheet */}
      <QueueDrawer />

      {/* Layer 3: 68px Architectural Full-Width Console Bar */}
      <ConsoleBar />

      {/* Minimal Toast Notification */}
      {toastMessage && (
        <button
          type="button"
          onClick={dismissToast}
          className="fixed top-[60px] left-1/2 -translate-x-1/2 z-50 px-3.5 py-1.5 rounded-control bg-elevated border border-strong text-[12px] text-ink-primary shadow-xl select-text"
        >
          {toastMessage}
        </button>
      )}

      {/* Login Modal */}
      <LoginModal />
    </div>
  );
}
