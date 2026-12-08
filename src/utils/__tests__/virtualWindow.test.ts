import { describe, expect, it } from "vitest";
import { computeVirtualWindow } from "@/utils/virtualWindow";

describe("computeVirtualWindow", () => {
  it("disables virtualization for lists at or below threshold", () => {
    const win = computeVirtualWindow({
      itemCount: 80,
      rowHeight: 56,
      overscan: 12,
      visibleTop: 500,
      viewportHeight: 600,
      threshold: 80,
    });
    expect(win).toEqual({
      virtualized: false,
      startIndex: 0,
      endIndex: 80,
      topPadPx: 0,
      bottomPadPx: 0,
    });
  });

  it("computes bounded visible slice and spacer padding for long lists", () => {
    const win = computeVirtualWindow({
      itemCount: 500,
      rowHeight: 56,
      overscan: 10,
      visibleTop: 56 * 100, // scrolled to row 100
      viewportHeight: 56 * 10, // 10 visible rows
      threshold: 80,
    });
    expect(win.virtualized).toBe(true);
    expect(win.startIndex).toBe(90);
    expect(win.endIndex).toBe(120);
    expect(win.topPadPx).toBe(90 * 56);
    expect(win.bottomPadPx).toBe((500 - 120) * 56);
  });

  it("clamps cleanly when switching to a shorter list or top-of-list scroll reset", () => {
    const resetWin = computeVirtualWindow({
      itemCount: 120,
      rowHeight: 56,
      overscan: 12,
      visibleTop: 0,
      viewportHeight: 560,
      threshold: 80,
    });
    expect(resetWin.startIndex).toBe(0);
    expect(resetWin.endIndex).toBe(22);
    expect(resetWin.topPadPx).toBe(0);

    const emptyWin = computeVirtualWindow({
      itemCount: 0,
      rowHeight: 56,
      overscan: 12,
      visibleTop: 400,
      viewportHeight: 600,
      threshold: 80,
    });
    expect(emptyWin).toEqual({
      virtualized: false,
      startIndex: 0,
      endIndex: 0,
      topPadPx: 0,
      bottomPadPx: 0,
    });
  });
});
