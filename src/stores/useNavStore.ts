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

interface NavState {
  history: NavRoute[];
  index: number;
  current: NavRoute;
  canGoBack: boolean;
  canGoForward: boolean;
  navigate: (route: NavRoute) => void;
  goBack: () => void;
  goForward: () => void;
}

const initialRoute: NavRoute = { page: "daily" };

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
}));
