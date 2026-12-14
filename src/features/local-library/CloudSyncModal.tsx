import { useCallback, useEffect, useRef, useState } from "react";
import { AlertTriangle, CloudDownload, CloudUpload, RefreshCw } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { getErrorMessage } from "@/services/tauriApi";
import { ModalShell } from "@/shell/components/ModalShell";
import { useAuthStore } from "@/stores/useAuthStore";
import { useLocalLibraryStore } from "@/stores/useLocalLibraryStore";
import type { CloudImportReport, SyncPreview, SyncReport } from "@/types/music";

type SyncModeTab = "push" | "import";

export function CloudSyncModal() {
  const {
    open,
    initialTab,
    targetPlaylistId,
    syncing,
    closeSyncModal,
    previewCloudSync,
    pushCloudSync,
    importFromCloud,
  } = useLocalLibraryStore(
    useShallow((s) => ({
      open: s.syncModalOpen,
      initialTab: s.syncModalTab,
      targetPlaylistId: s.syncTargetPlaylistId,
      syncing: s.syncing,
      closeSyncModal: s.closeSyncModal,
      previewCloudSync: s.previewCloudSync,
      pushCloudSync: s.pushCloudSync,
      importFromCloud: s.importFromCloud,
    }))
  );
  const { profile, openLoginModal } = useAuthStore(
    useShallow((s) => ({ profile: s.profile, openLoginModal: s.openLoginModal }))
  );

  const [tab, setTab] = useState<SyncModeTab>("push");
  const [loadingPreview, setLoadingPreview] = useState(false);
  const [preview, setPreview] = useState<SyncPreview | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [pushReport, setPushReport] = useState<SyncReport | null>(null);
  const [importReport, setImportReport] = useState<CloudImportReport | null>(null);
  const reqIdRef = useRef(0);

  const loadPreview = useCallback(async () => {
    if (!profile) return;
    const myId = ++reqIdRef.current;
    setLoadingPreview(true);
    setPreview(null);
    setPreviewError(null);
    try {
      const res = await previewCloudSync({
        removeCloudExtras: true,
        playlistIds: targetPlaylistId ? [targetPlaylistId] : null,
        syncAlbums: !targetPlaylistId,
      });
      if (reqIdRef.current !== myId) return;
      setPreview(res);
    } catch (err) {
      if (reqIdRef.current !== myId) return;
      setPreviewError(getErrorMessage(err));
    } finally {
      if (reqIdRef.current === myId) {
        setLoadingPreview(false);
      }
    }
  }, [previewCloudSync, profile, targetPlaylistId]);

  useEffect(() => {
    if (!open) {
      reqIdRef.current += 1;
      setLoadingPreview(false);
      return;
    }
    setTab(targetPlaylistId ? "push" : initialTab);
    setPushReport(null);
    setImportReport(null);
    setPreview(null);
    setPreviewError(null);
  }, [initialTab, open, targetPlaylistId]);

  useEffect(() => {
    if (open && tab === "push" && profile) {
      void loadPreview();
    }
  }, [loadPreview, open, profile, tab]);

  const handlePush = async () => {
    if (syncing || !profile || !preview || previewError) return;
    setPreviewError(null);
    setPushReport(null);
    try {
      const report = await pushCloudSync({
        removeCloudExtras: true,
        playlistIds: targetPlaylistId ? [targetPlaylistId] : null,
        syncAlbums: !targetPlaylistId,
        expectedPlanHash: preview.planHash,
      });
      setPreview(null);
      setPushReport(report);
    } catch (err) {
      setPreview(null);
      setPreviewError(getErrorMessage(err));
    }
  };

  const handleImport = async () => {
    if (syncing || !profile) return;
    setPreviewError(null);
    setImportReport(null);
    try {
      const report = await importFromCloud();
      setImportReport(report);
    } catch (err) {
      setPreviewError(getErrorMessage(err));
    }
  };

  const activeErrors =
    tab === "push" ? (pushReport?.errors ?? []) : (importReport?.errors ?? []);

  return (
    <ModalShell
      open={open}
      onClose={closeSyncModal}
      eyebrow="CLOUD SYNC · MANUAL"
      maxWidthClassName="max-w-[540px]"
    >
      <div className="p-5 space-y-4">
        {!profile ? (
          <div className="py-6 text-center space-y-3">
            <p className="text-body text-ink-secondary">
              登录网易云账号后，可将本地歌单与专辑手动推送至云端，或导入云端馆藏。
            </p>
            <button
              type="button"
              onClick={() => {
                closeSyncModal();
                openLoginModal();
              }}
              className="h-8 px-4 rounded-control bg-ink-primary text-ink-inverse text-body-sm font-semibold"
            >
              前往登录
            </button>
          </div>
        ) : (
          <>
            {!targetPlaylistId && (
              <div className="flex items-center gap-5 border-b border-hairline text-body-sm">
                <button
                  type="button"
                  disabled={syncing}
                  onClick={() => setTab("push")}
                  className={`pb-2 border-b-2 transition-colors ${
                    tab === "push"
                      ? "border-ink-primary text-ink-primary font-medium"
                      : "border-transparent text-ink-secondary hover:text-ink-primary"
                  }`}
                >
                  推送云端
                </button>
                <button
                  type="button"
                  disabled={syncing}
                  onClick={() => setTab("import")}
                  className={`pb-2 border-b-2 transition-colors ${
                    tab === "import"
                      ? "border-ink-primary text-ink-primary font-medium"
                      : "border-transparent text-ink-secondary hover:text-ink-primary"
                  }`}
                >
                  导入本地
                </button>
              </div>
            )}

            {tab === "push" ? (
              <div className="space-y-3.5">

                {loadingPreview ? (
                  <div className="py-8 text-center text-body-sm text-ink-muted">
                    正在比对本地与云端差异…
                  </div>
                ) : previewError ? (
                  <div className="p-3 rounded-cover border border-signal/40 bg-signal/5 text-body-sm text-ink-primary flex items-center justify-between gap-3">
                    <span className="select-text">{previewError}</span>
                    <button
                      type="button"
                      onClick={() => void loadPreview()}
                      className="h-7 px-2.5 rounded-control border border-hairline text-caption inline-flex items-center gap-1 shrink-0"
                    >
                      <RefreshCw className="w-3 h-3" />
                      <span>重试</span>
                    </button>
                  </div>
                ) : preview ? (
                  <div className="max-h-[220px] overflow-y-auto rounded-cover border border-hairline bg-canvas/70 divide-y divide-faint text-body-sm">
                    {preview.playlists.length === 0 &&
                    preview.albumsToSubscribe.length === 0 &&
                    preview.albumsToUnsubscribe.length === 0 ? (
                      <div className="py-7 text-center text-ink-muted">
                        本地与云端已一致，暂无待推送变更
                      </div>
                    ) : (
                      <>
                        {preview.playlists.map((item) => (
                          <div
                            key={item.localId}
                            className="px-3.5 py-2.5 flex items-center justify-between gap-3"
                          >
                            <span className="font-medium text-ink-primary truncate">
                              {item.name}
                            </span>
                            <span className="font-mono-num text-caption text-ink-secondary shrink-0">
                              {item.willCreate ? "新建云端歌单 · " : ""}
                              +{item.tracksToAdd}
                              {item.tracksToRemove > 0 ? ` / -${item.tracksToRemove}` : ""}
                              {item.metaChanged ? " · 更新信息" : ""}
                            </span>
                          </div>
                        ))}
                        {(preview.albumsToSubscribe.length > 0 ||
                          preview.albumsToUnsubscribe.length > 0) && (
                          <div className="px-3.5 py-2.5 flex items-center justify-between gap-3">
                            <span className="font-medium text-ink-primary">本地专辑收藏</span>
                            <span className="font-mono-num text-caption text-ink-secondary">
                              +{preview.albumsToSubscribe.length}
                              {preview.albumsToUnsubscribe.length > 0
                                ? ` / -${preview.albumsToUnsubscribe.length}`
                                : ""}
                            </span>
                          </div>
                        )}
                      </>
                    )}
                  </div>
                ) : null}

                {pushReport && (
                  <div className="p-3 rounded-cover border border-strong bg-elevated/60 text-body-sm text-ink-primary space-y-1">
                    <div className="font-medium">推送完成</div>
                    <div className="font-mono-num text-caption text-ink-secondary">
                      新建歌单 {pushReport.createdPlaylists} · 更新歌单 {pushReport.updatedPlaylists} · 新增曲目 {pushReport.addedTracks} · 移出曲目 {pushReport.removedTracks} · 收藏专辑 {pushReport.subscribedAlbums}
                      {pushReport.unsubscribedAlbums > 0
                        ? ` · 移出专辑 ${pushReport.unsubscribedAlbums}`
                        : ""}
                    </div>
                  </div>
                )}

                <div className="pt-2 flex items-center justify-end gap-2.5 border-t border-hairline">
                  <button
                    type="button"
                    disabled={syncing}
                    onClick={closeSyncModal}
                    className="h-8 px-4 rounded-control border border-hairline text-body-sm text-ink-secondary hover:text-ink-primary"
                  >
                    关闭
                  </button>
                  <button
                    type="button"
                    disabled={syncing || loadingPreview || Boolean(previewError) || !preview}
                    onClick={() => void handlePush()}
                    className="h-8 px-4 rounded-control bg-ink-primary hover:opacity-90 disabled:opacity-35 text-ink-inverse text-body-sm font-semibold inline-flex items-center gap-1.5"
                  >
                    <CloudUpload className="w-3.5 h-3.5" />
                    <span>{syncing ? "正在推送…" : "开始推送"}</span>
                  </button>
                </div>
              </div>
            ) : (
              <div className="space-y-4">
                <p className="text-body-sm text-ink-secondary leading-relaxed">
                  拉取当前账号的网易云歌单与已收藏专辑
                </p>

                {previewError && (
                  <div className="p-3 rounded-cover border border-signal/40 bg-signal/5 text-body-sm text-ink-primary select-text">
                    {previewError}
                  </div>
                )}

                {importReport && (
                  <div className="p-3 rounded-cover border border-strong bg-elevated/60 text-body-sm text-ink-primary space-y-1">
                    <div className="font-medium">导入完成</div>
                    <div className="font-mono-num text-caption text-ink-secondary">
                      新导入歌单 {importReport.importedPlaylists} · 更新歌单 {importReport.updatedPlaylists} · 合并专辑 {importReport.importedAlbums}
                    </div>
                  </div>
                )}

                <div className="pt-2 flex items-center justify-end gap-2.5 border-t border-hairline">
                  <button
                    type="button"
                    disabled={syncing}
                    onClick={closeSyncModal}
                    className="h-8 px-4 rounded-control border border-hairline text-body-sm text-ink-secondary hover:text-ink-primary"
                  >
                    关闭
                  </button>
                  <button
                    type="button"
                    disabled={syncing}
                    onClick={() => void handleImport()}
                    className="h-8 px-4 rounded-control bg-ink-primary hover:opacity-90 disabled:opacity-35 text-ink-inverse text-body-sm font-semibold inline-flex items-center gap-1.5"
                  >
                    <CloudDownload className="w-3.5 h-3.5" />
                    <span>{syncing ? "正在导入…" : "开始导入"}</span>
                  </button>
                </div>
              </div>
            )}

            {activeErrors.length > 0 && (
              <div className="p-3 rounded-cover border border-signal/40 bg-signal/5 space-y-1.5 max-h-[120px] overflow-y-auto">
                <div className="flex items-center gap-1.5 text-caption font-medium text-signal">
                  <AlertTriangle className="w-3.5 h-3.5" />
                  <span>部分项目处理失败（{activeErrors.length}）</span>
                </div>
                {activeErrors.map((err, idx) => (
                  <div
                    key={`${err.targetId}-${idx}`}
                    className="text-caption text-ink-secondary select-text"
                  >
                    [{err.name}] {err.message}
                  </div>
                ))}
              </div>
            )}
          </>
        )}
      </div>
    </ModalShell>
  );
}
