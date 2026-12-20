import { beforeEach, describe, expect, it } from "vitest";
import { useNavStore } from "@/stores/useNavStore";
import type { NavRoute } from "@/types/music";

describe("useNavStore routing", () => {
  beforeEach(() => {
    useNavStore.setState({
      history: [{ page: "daily" }],
      index: 0,
      current: { page: "daily" },
      canGoBack: false,
      canGoForward: false,
    });
  });

  it("navigates between distinct playlist ids and deduplicates identical ids", () => {
    const store = useNavStore.getState();
    store.navigate({ page: "playlist", id: 1001 });
    expect(useNavStore.getState().current).toEqual({
      page: "playlist",
      id: 1001,
    });

    // Identical playlist route is deduplicated
    useNavStore.getState().navigate({ page: "playlist", id: 1001 });
    expect(useNavStore.getState().history).toHaveLength(2);

    // Distinct playlist id navigates cleanly
    useNavStore.getState().navigate({ page: "playlist", id: 1002 });
    expect(useNavStore.getState().current).toEqual({
      page: "playlist",
      id: 1002,
    });
    expect(useNavStore.getState().history).toHaveLength(3);
  });

  it("preserves valid cloud routes during hibernate restoreHistory and filters unsupported legacy routes", () => {
    useNavStore.getState().restoreHistory(
      [
        { page: "library" },
        { page: "playlist", id: 2001 },
        { page: "localPlaylist", id: "lp_legacy" } as unknown as NavRoute,
      ],
      1
    );
    expect(useNavStore.getState().history).toEqual([
      { page: "library" },
      { page: "playlist", id: 2001 },
    ]);
    expect(useNavStore.getState().current).toEqual({
      page: "playlist",
      id: 2001,
    });
  });

  it("preserves the exact active route when invalid legacy routes precede current index", () => {
    useNavStore.getState().restoreHistory(
      [
        { page: "localPlaylist", id: "lp_old" } as unknown as NavRoute,
        { page: "album", id: 3001 },
        { page: "recent" },
      ],
      1
    );
    expect(useNavStore.getState().history).toEqual([
      { page: "album", id: 3001 },
      { page: "recent" },
    ]);
    expect(useNavStore.getState().index).toBe(0);
    expect(useNavStore.getState().current).toEqual({ page: "album", id: 3001 });
  });

  it("keeps default route untouched when every entry in legacy history is invalid", () => {
    useNavStore.getState().restoreHistory(
      [{ page: "localPlaylist", id: "lp_only" } as unknown as NavRoute],
      0
    );
    expect(useNavStore.getState().current).toEqual({ page: "daily" });
    expect(useNavStore.getState().history).toEqual([{ page: "daily" }]);
  });
});
