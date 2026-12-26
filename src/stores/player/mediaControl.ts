import { listen } from "@tauri-apps/api/event";

export interface MediaControlHandlers {
  onToggle: () => void;
  onPlay?: () => void;
  onPause?: () => void;
  onStop?: () => void;
  onNext: () => void;
  onPrevious: () => void;
}

export interface MediaControlBinding {
  ready: Promise<boolean>;
  dispose: () => void;
}

/**
 * React StrictMode-safe Tauri tray playback-control event listener binder.
 * Exposes `ready` so callers can await listener registration BEFORE signalling `appMainReady`,
 * preventing cold-wakeup tray actions from firing into an unregistered listener.
 */
export function bindTauriMediaControlListener(
  getHandlers: () => MediaControlHandlers
): MediaControlBinding {
  let disposed = false;
  let unlisten: (() => void) | null = null;

  const ready = listen<{ action: string }>(
    "aria://media-control",
    (event) => {
      if (disposed) return;
      const { action } = event.payload;
      const handlers = getHandlers();
      switch (action) {
        case "toggle":
          handlers.onToggle();
          break;
        case "play":
          (handlers.onPlay ?? handlers.onToggle)();
          break;
        case "pause":
          (handlers.onPause ?? handlers.onToggle)();
          break;
        case "stop":
          (handlers.onStop ?? handlers.onPause ?? handlers.onToggle)();
          break;
        case "next":
          handlers.onNext();
          break;
        case "previous":
          handlers.onPrevious();
          break;
      }
    }
  )
    .then((fn) => {
      if (disposed) {
        fn();
        return false;
      }
      unlisten = fn;
      return true;
    })
    .catch(() => {
      // Expected outside Tauri runtime (e.g. unit tests / browser preview)
      return false;
    });

  return {
    ready,
    dispose: () => {
      disposed = true;
      if (unlisten) {
        unlisten();
        unlisten = null;
      }
    },
  };
}
