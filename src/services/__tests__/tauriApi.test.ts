import { describe, expect, it } from "vitest";
import { resolveCoverRequestSize } from "@/services/tauriApi";

describe("resolveCoverRequestSize (HiDPI / 4K cover bucketing)", () => {
  it("quantizes logical cover sizes into stable buckets across 1x, 1.5x, and 2x DPR", () => {
    // 1x standard display
    expect(resolveCoverRequestSize(96, 1)).toBe(96);
    expect(resolveCoverRequestSize(360, 1)).toBe(360);
    expect(resolveCoverRequestSize(720, 1)).toBe(900);

    // 4K 150% display (DPR = 1.5)
    expect(resolveCoverRequestSize(96, 1.5)).toBe(160);
    expect(resolveCoverRequestSize(360, 1.5)).toBe(640);
    expect(resolveCoverRequestSize(720, 1.5)).toBe(1200);

    // 4K 200% display (DPR = 2.0) caps cleanly at 1200
    expect(resolveCoverRequestSize(96, 2)).toBe(240);
    expect(resolveCoverRequestSize(360, 2)).toBe(900);
    expect(resolveCoverRequestSize(720, 2)).toBe(1200);
  });

  it("handles missing or invalid inputs gracefully", () => {
    expect(resolveCoverRequestSize(undefined, 1.5)).toBeUndefined();
    expect(resolveCoverRequestSize(0, 1.5)).toBeUndefined();
    expect(resolveCoverRequestSize(-10, 1.5)).toBeUndefined();
    expect(resolveCoverRequestSize(360, Number.NaN)).toBe(360);
  });
});
