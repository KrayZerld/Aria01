export { BrandLockup, type BrandLockupProps } from "./components/BrandLockup";
export { ModalShell, type ModalShellProps } from "./components/ModalShell";
export {
  ToastViewport,
  type ToastViewportProps,
} from "./components/ToastViewport";
export { TooltipLayer } from "./components/TooltipLayer";
export {
  WindowControls,
  type WindowControlsProps,
} from "./components/WindowControls";

export { copyToClipboard } from "./lib/clipboard";
export {
  BASE_OVERLAY_Z_INDEX,
  MAX_OVERLAY_Z_INDEX,
  ensureOverlayFocusTracker,
  getOverlayCount,
  isTopOverlay,
  popOverlay,
  pushOverlay,
} from "./lib/overlayStack";
export {
  TauriCommandError,
  detectIsMacOS,
  formatError,
  invokeTyped,
  isBackendErrorPayload,
  isTauriCommandError,
  isTauriRuntime,
  type BackendErrorPayload,
} from "./lib/tauriRuntime";
export {
  useToastStore as useShellToastStore,
  type ToastItem,
  type ToastKind,
} from "./lib/useToastStore";
export { useNativeTrafficLights } from "./lib/useNativeTrafficLights";
export {
  DEFAULT_NO_DRAG_SELECTOR,
  useWindowDrag,
  type UseWindowDragOptions,
} from "./lib/useWindowDrag";
export { useWindowMaximized } from "./lib/useWindowMaximized";
