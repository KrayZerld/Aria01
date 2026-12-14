import { useEffect, useState, type FormEvent } from "react";
import { useShallow } from "zustand/react/shallow";
import { ModalShell } from "@/shell/components/ModalShell";
import { useLocalLibraryStore } from "@/stores/useLocalLibraryStore";

export function LocalPlaylistFormModal() {
  const { playlistForm, syncing, closePlaylistForm, createPlaylist, updatePlaylist } =
    useLocalLibraryStore(
      useShallow((s) => ({
        playlistForm: s.playlistForm,
        syncing: s.syncing,
        closePlaylistForm: s.closePlaylistForm,
        createPlaylist: s.createPlaylist,
        updatePlaylist: s.updatePlaylist,
      }))
    );

  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [submitting, setSubmitting] = useState(false);

  useEffect(() => {
    if (playlistForm.open) {
      setName(playlistForm.initialName ?? "");
      setDescription(playlistForm.initialDescription ?? "");
      setSubmitting(false);
    }
  }, [playlistForm]);

  const trimmedName = name.trim();
  const isEdit = playlistForm.mode === "edit" && Boolean(playlistForm.editingId);

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    if (!trimmedName || submitting || syncing) return;
    setSubmitting(true);
    try {
      const ok = isEdit && playlistForm.editingId
        ? await updatePlaylist(playlistForm.editingId, trimmedName, description.trim())
        : await createPlaylist(trimmedName, description.trim());
      if (ok) {
        closePlaylistForm();
      }
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <ModalShell
      open={playlistForm.open}
      onClose={closePlaylistForm}
      eyebrow={isEdit ? "LOCAL PLAYLIST · EDIT" : "LOCAL PLAYLIST · NEW"}
      maxWidthClassName="max-w-[460px]"
    >
      <form onSubmit={(e) => void handleSubmit(e)} className="p-5 space-y-4">
        <div className="space-y-1.5">
          <label
            htmlFor="local-pl-name"
            className="block font-mono-num text-micro tracking-[0.12em] uppercase text-ink-muted"
          >
            歌单名称 *
          </label>
          <input
            id="local-pl-name"
            type="text"
            value={name}
            maxLength={80}
            autoFocus
            onChange={(e) => setName(e.target.value)}
            placeholder="例如：深夜听觉暗房"
            className="w-full h-9 px-3 rounded-control bg-canvas border border-hairline focus:border-strong outline-none text-body text-ink-primary placeholder:text-ink-muted"
          />
        </div>

        <div className="space-y-1.5">
          <label
            htmlFor="local-pl-desc"
            className="block font-mono-num text-micro tracking-[0.12em] uppercase text-ink-muted"
          >
            简介（可选）
          </label>
          <textarea
            id="local-pl-desc"
            rows={3}
            value={description}
            maxLength={500}
            onChange={(e) => setDescription(e.target.value)}
            placeholder="记录这张本地歌单的氛围或主题…"
            className="w-full p-3 rounded-control bg-canvas border border-hairline focus:border-strong outline-none text-body text-ink-primary placeholder:text-ink-muted resize-none"
          />
        </div>

        <p className="text-caption text-ink-muted leading-relaxed">
          仅保存在本地曲库，随时可在曲库页手动同步至网易云。
        </p>

        <div className="pt-2 flex items-center justify-end gap-2.5 border-t border-hairline">
          <button
            type="button"
            onClick={closePlaylistForm}
            className="h-8 px-4 rounded-control border border-hairline hover:border-strong text-body-sm text-ink-secondary hover:text-ink-primary transition-colors"
          >
            取消
          </button>
          <button
            type="submit"
            disabled={!trimmedName || submitting || syncing}
            className="h-8 px-4 rounded-control bg-ink-primary hover:opacity-90 disabled:opacity-35 text-ink-inverse text-body-sm font-semibold transition-opacity"
          >
            {submitting ? "保存中…" : isEdit ? "保存修改" : "创建歌单"}
          </button>
        </div>
      </form>
    </ModalShell>
  );
}
