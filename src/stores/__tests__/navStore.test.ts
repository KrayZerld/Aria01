import { beforeEach, describe, expect, it } from "vitest";
import { useNavStore } from "@/stores/useNavStore";

describe("useNavStore localPlaylist routing", () => {
  beforeEach(() => {
    useNavStore.setState({
      history: [{ page: "daily" }],
      index: 0,
      current: { page: "daily" },
      canGoBack: false,
      canGoForward: false,
    });
  });

  it("navigates between distinct localPlaylist ids and deduplicates identical ids", () => {
    const store = useNavStore.getState();
    store.navigate({ page: "localPlaylist", id: "lp_a" });
    expect(useNavStore.getState().current).toEqual({
      page: "localPlaylist",
      id: "lp_a",
    });

    // Identical localPlaylist route is deduplicated
    useNavStore.getState().navigate({ page: "localPlaylist", id: "lp_a" });
    expect(useNavStore.getState().history).toHaveLength(2);

    // Distinct localPlaylist id navigates cleanly
    useNavStore.getState().navigate({ page: "localPlaylist", id: "lp_b" });
    expect(useNavStore.getState().current).toEqual({
      page: "localPlaylist",
      id: "lp_b",
    });
    expect(useNavStore.getState().history).toHaveLength(3);
  });

  it("preserves valid localPlaylist routes during hibernate restoreHistory and rejects empty ids", () => {
    useNavStore.getState().restoreHistory(
      [
        { page: "library" },
        { page: "localPlaylist", id: "lp_a" },
        { page: "localPlaylist", id: "" },
      ],
      1
    );
    expect(useNavStore.getState().history).toEqual([
      { page: "library" },
      { page: "localPlaylist", id: "lp_a" },
    ]);
    expect(useNavStore.getState().current).toEqual({
      page: "localPlaylist",
      id: "lp_a",
    });
  });
});
