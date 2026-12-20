import { create } from "zustand";
import type { NavRoute } from "@/types/music";

function routesEqual(a: NavRoute, b: NavRoute): boolean {
  if (a.page !== b.page) return false;
  if (a.page === "playlist" && b.page === "playlist") return a.id === b.id;
  if (a.page === "album" && b.page === "album") return a.id === b.id;
  if (a.page === "artist" && b.page === "artist") return a.id === b.id;
  if (a.page === "search" && b.page === "search") return a.query === b.query;
  return true;
}

const VALID_PAGES = new Set<NavRoute["page"]>([
  "daily",
  "fm",
  "library",
  "liked",
  "recent",
  "playlist",
  "album",
  "artist",
  "search",
  "settings",
  "about",
]);

function isValidNavRoute(val: unknown): val is NavRoute {
  if (!val || typeof val !== "object" || !("page" in val)) return false;
  const page = (val as { page: unknown }).page;
  if (typeof page !== "string" || !VALID_PAGES.has(page as NavRoute["page"])) {
    return false;
  }
  if (page === "playlist" || page === "album" || page === "artist") {
    const id = (val as { id?: unknown }).id;
    return typeof id === "number" && Number.isFinite(id);
  }
  if (page === "search") {
    const query = (val as { query?: unknown }).query;
    return typeof query === "string";
  }
  return true;
}

interface NavState {
  history: NavRoute[];
  index: number;
  current: NavRoute;
  canGoBack: boolean;
  canGoForward: boolean;
  navigate: (route: NavRoute) => void;
  goBack: () => void;
  goForward: () => void;
  restoreHistory: (history: NavRoute[], index: number) => void;
}

const initialRoute: NavRoute = { page: "daily" };
const MAX_NAV_HISTORY = 100;

export const useNavStore = create<NavState>((set, get) => ({
  history: [initialRoute],
  index: 0,
  current: initialRoute,
  canGoBack: false,
  canGoForward: false,

  navigate: (route) => {
    const { history, index, current } = get();
    if (routesEqual(current, route)) return;
    const nextHistory = history.slice(0, index + 1);
    nextHistory.push(route);
    if (nextHistory.length > MAX_NAV_HISTORY) {
      nextHistory.splice(0, nextHistory.length - MAX_NAV_HISTORY);
    }
    const nextIndex = nextHistory.length - 1;
    set({
      history: nextHistory,
      index: nextIndex,
      current: route,
      canGoBack: nextIndex > 0,
      canGoForward: false,
    });
  },

  goBack: () => {
    const { history, index } = get();
    if (index <= 0) return;
    const nextIndex = index - 1;
    set({
      index: nextIndex,
      current: history[nextIndex],
      canGoBack: nextIndex > 0,
      canGoForward: nextIndex < history.length - 1,
    });
  },

  goForward: () => {
    const { history, index } = get();
    if (index >= history.length - 1) return;
    const nextIndex = index + 1;
    set({
      index: nextIndex,
      current: history[nextIndex],
      canGoBack: nextIndex > 0,
      canGoForward: nextIndex < history.length - 1,
    });
  },

  restoreHistory: (history, index) => {
    if (!Array.isArray(history) || history.length === 0) return;
    const rawTarget = Math.max(
      0,
      Math.min(Math.floor(Number.isFinite(index) ? index : 0), history.length - 1)
    );
    const valid: NavRoute[] = [];
    let mappedIndex = -1;

    for (let i = 0; i < history.length; i += 1) {
      const item = history[i];
      if (isValidNavRoute(item)) {
        valid.push(item);
        if (i <= rawTarget) {
          mappedIndex = valid.length - 1;
        }
      }
    }

    if (valid.length === 0) return;
    if (mappedIndex < 0) mappedIndex = 0;

    const bounded =
      valid.length > MAX_NAV_HISTORY
        ? valid.slice(valid.length - MAX_NAV_HISTORY)
        : valid;
    const trimmedCount = valid.length - bounded.length;
    const safeIndex = Math.max(
      0,
      Math.min(mappedIndex - trimmedCount, bounded.length - 1)
    );
    set({
      history: bounded,
      index: safeIndex,
      current: bounded[safeIndex],
      canGoBack: safeIndex > 0,
      canGoForward: safeIndex < bounded.length - 1,
    });
  },
}));
