import { beforeEach, expect, it, vi } from "vitest";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { tauriApi } from "@/services/tauriApi";
import { copyToClipboard, isTauriRuntime } from "@/shell";
import { copyPath, initialPathState, loadPaths, SettingsPage } from "../SettingsPage";

vi.mock("@/shell", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/shell")>()),
  isTauriRuntime: vi.fn(),
  copyToClipboard: vi.fn(),
}));

const paths = {
  stateConfigPath: "C:/Aria/state.json",
  audioCacheDir: "C:/Aria/cache/audio",
  coverCacheDir: "C:/Aria/cache/covers",
};

beforeEach(() => {
  vi.restoreAllMocks();
  vi.clearAllMocks();
  vi.mocked(isTauriRuntime).mockReturnValue(true);
});

it.each([
  [false, "preview", "预览模式"],
  [true, "loading", "正在加载路径"],
] as const)("disables all three path buttons in runtime=%s (%s)", async (runtime, status, hint) => {
  vi.mocked(isTauriRuntime).mockReturnValue(runtime);
  const state = initialPathState();
  expect(state.status).toBe(status);
  const html = renderToStaticMarkup(createElement(SettingsPage)).split("04 · STORAGE")[1];
  expect(html).toContain(hint);
  expect(html.match(/<button[^>]* disabled/g)).toHaveLength(3);
  expect(html.includes("cache/audio")).toBe(!runtime);
  await copyPath(state.paths, "audioCacheDir");
  expect(copyToClipboard).not.toHaveBeenCalled();
});

it("blocks copying after IPC failure or incomplete data until retry succeeds", async () => {
  vi.spyOn(tauriApi, "appGetPaths")
    .mockRejectedValueOnce(new Error("IPC failed"))
    .mockResolvedValueOnce({ ...paths, audioCacheDir: " " })
    .mockResolvedValueOnce(paths);
  for (let attempt = 0; attempt < 2; attempt++) {
    const state = await loadPaths();
    expect(state.status).toBe("error");
    await copyPath(state.paths, "stateConfigPath");
  }
  expect(copyToClipboard).not.toHaveBeenCalled();
  expect(await loadPaths()).toEqual({ status: "ready", paths });
});

it("targets the correct row for manual fallback and clears it on success", async () => {
  vi.mocked(copyToClipboard).mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  expect(await copyPath(paths, "coverCacheDir")).toEqual({
    failedCopyId: "coverCacheDir",
    copiedId: null,
  });
  expect(await copyPath(paths, "audioCacheDir")).toEqual({
    failedCopyId: null,
    copiedId: "audioCacheDir",
  });
  expect(copyToClipboard).toHaveBeenNthCalledWith(1, paths.coverCacheDir);
  expect(copyToClipboard).toHaveBeenNthCalledWith(2, paths.audioCacheDir);
});
