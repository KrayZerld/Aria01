import type { LocalPlaylist } from "@/types/music";

interface SyncStatusBadgeProps {
  playlist?: Pick<LocalPlaylist, "cloudPlaylistId" | "dirty">;
  syncedToCloud?: boolean;
}

export function SyncStatusBadge({
  playlist,
  syncedToCloud,
}: SyncStatusBadgeProps) {
  let label = "仅本地";
  let tone = "border-hairline text-ink-muted";

  if (playlist) {
    if (playlist.cloudPlaylistId == null) {
      label = "仅本地";
      tone = "border-hairline text-ink-muted";
    } else if (playlist.dirty) {
      label = "待同步";
      tone = "border-signal/40 text-signal";
    } else {
      label = "已同步";
      tone = "border-strong text-ink-secondary";
    }
  } else if (syncedToCloud) {
    label = "已同步";
    tone = "border-strong text-ink-secondary";
  }

  return (
    <span
      className={`inline-flex items-center px-1.5 py-[2px] rounded-cover border font-mono-num text-[10px] leading-none tracking-[0.06em] shrink-0 select-none ${tone}`}
    >
      {label}
    </span>
  );
}
