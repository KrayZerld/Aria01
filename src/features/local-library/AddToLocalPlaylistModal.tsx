import { useEffect, useState, type FormEvent } from "react";
import { Check, ListMusic, Plus } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { CoverImage } from "@/components/CoverImage";
import { SyncStatusBadge } from "@/features/local-library/SyncStatusBadge";
import { ModalShell } from "@/shell/components/ModalShell";
import { useLocalLibraryStore } from "@/stores/useLocalLibraryStore";

export function AddToLocalPlaylistModal() {
  const {
    track,
    playlists,
    syncing,
    closeAddToPlaylist,
    addTracksToPlaylist,
    createPlaylist,
  } = useLocalLibraryStore(
    useShallow((s) => ({
      track: s.addToPlaylistTrack,
      playlists: s.playlists,
      syncing: s.syncing,
      closeAddToPlaylist: s.closeAddToPlaylist,
      addTracksToPlaylist: s.addTracksToPlaylist,
      createPlaylist: s.createPlaylist,
    }))
  );

  const [quickName, setQuickName] = useState("");
  const [busyId, setBusyId] = useState<string | null>(null);

  useEffect(() => {
    if (track) {
      setQuickName("");
      setBusyId(null);
    }
  }, [track]);

  const handleSelect = async (playlistId: string) => {
    if (!track || busyId || syncing) return;
    setBusyId(playlistId);
    try {
      const updated = await addTracksToPlaylist(playlistId, [track]);
      if (updated) {
        closeAddToPlaylist();
      }
    } finally {
      setBusyId(null);
    }
  };

  const handleQuickCreate = async (e: FormEvent) => {
    e.preventDefault();
    const trimmed = quickName.trim();
    if (!track || !trimmed || busyId || syncing) return;
    setBusyId("__new__");
    try {
      const created = await createPlaylist(trimmed);
      if (created) {
        const updated = await addTracksToPlaylist(created.id, [track]);
        if (updated) {
          closeAddToPlaylist();
        }
      }
    } finally {
      setBusyId(null);
    }
  };

  return (
    <ModalShell
      open={Boolean(track)}
      onClose={closeAddToPlaylist}
      eyebrow="LOCAL LIBRARY · ADD TRACK"
      maxWidthClassName="max-w-[460px]"
    >
      {track && (
        <div className="p-5 space-y-4">
          <div className="flex items-center gap-3 p-2.5 rounded-cover bg-canvas border border-hairline">
            <div className="w-10 h-10 rounded-cover overflow-hidden cover-frame shrink-0">
              <CoverImage src={track.coverUrl} alt={track.name} size={96} className="w-full h-full" />
            </div>
            <div className="min-w-0 flex-1">
              <div className="text-body font-medium text-ink-primary truncate">
                {track.name}
              </div>
              <div className="text-caption text-ink-secondary truncate">
                {track.artists.map((a) => a.name).join(" / ")}
              </div>
            </div>
          </div>

          <form onSubmit={(e) => void handleQuickCreate(e)} className="flex items-center gap-2">
            <input
              type="text"
              value={quickName}
              maxLength={80}
              onChange={(e) => setQuickName(e.target.value)}
              placeholder="输入名称，快速新建本地歌单并加入…"
              className="flex-1 h-8 px-3 rounded-control bg-canvas border border-hairline focus:border-strong outline-none text-body-sm text-ink-primary placeholder:text-ink-muted"
            />
            <button
              type="submit"
              disabled={!quickName.trim() || busyId !== null || syncing}
              className="h-8 px-3 rounded-control bg-ink-primary hover:opacity-90 disabled:opacity-35 text-ink-inverse text-label font-semibold inline-flex items-center gap-1 shrink-0 transition-opacity"
            >
              <Plus className="w-3.5 h-3.5" />
              <span>新建并加入</span>
            </button>
          </form>

          <div className="max-h-[280px] overflow-y-auto divide-y divide-faint border border-hairline rounded-cover bg-canvas/60">
            {playlists.length === 0 ? (
              <div className="py-10 text-center text-body-sm text-ink-muted">
                暂无本地歌单，请在上方快速新建
              </div>
            ) : (
              playlists.map((pl) => {
                const exists = pl.tracks.some((t) => t.id === track.id);
                return (
                  <button
                    key={pl.id}
                    type="button"
                    disabled={busyId !== null || syncing}
                    onClick={() => void handleSelect(pl.id)}
                    className="w-full px-3 py-2.5 flex items-center gap-3 hover:bg-white/[0.03] disabled:opacity-50 text-left transition-colors"
                  >
                    <div className="w-9 h-9 rounded-cover overflow-hidden cover-frame shrink-0 bg-elevated flex items-center justify-center">
                      {pl.coverUrl ? (
                        <CoverImage src={pl.coverUrl} alt={pl.name} size={96} className="w-full h-full" />
                      ) : (
                        <ListMusic className="w-4 h-4 text-ink-muted" />
                      )}
                    </div>
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2 min-w-0">
                        <span className="text-body-sm font-medium text-ink-primary truncate">
                          {pl.name}
                        </span>
                        <SyncStatusBadge playlist={pl} />
                      </div>
                      <div className="font-mono-num text-caption text-ink-muted">
                        {pl.tracks.length} 首曲目
                      </div>
                    </div>
                    {exists && (
                      <span className="text-signal inline-flex items-center gap-1 text-caption shrink-0">
                        <Check className="w-3.5 h-3.5" />
                        <span>已收录</span>
                      </span>
                    )}
                  </button>
                );
              })
            )}
          </div>
        </div>
      )}
    </ModalShell>
  );
}
