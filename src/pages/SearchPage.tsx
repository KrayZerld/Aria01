import { useEffect, useState } from "react";
import { Loader2 } from "lucide-react";
import { CoverImage } from "@/components/CoverImage";
import { TrackTable } from "@/components/TrackTable";
import { tauriApi } from "@/services/tauriApi";
import { useNavStore } from "@/stores/useNavStore";
import type { SearchResult } from "@/types/music";
import { formatYear } from "@/utils/format";

type SearchTab = "songs" | "playlists" | "albums";

const TAB_TYPE_CODE: Record<SearchTab, number> = {
  songs: 1,
  playlists: 1000,
  albums: 10,
};

interface SearchPageProps {
  query: string;
}

export function SearchPage({ query }: SearchPageProps) {
  const [tab, setTab] = useState<SearchTab>("songs");
  const [result, setResult] = useState<SearchResult | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const navigate = useNavStore((s) => s.navigate);

  useEffect(() => {
    const trimmed = query.trim();
    if (!trimmed) {
      setResult(null);
      return;
    }

    let active = true;
    setLoading(true);
    setError(null);
    tauriApi
      .neteaseSearch(trimmed, TAB_TYPE_CODE[tab], 48, 0)
      .then((res) => {
        if (active) setResult(res);
      })
      .catch((err) => {
        if (active) setError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => {
        if (active) setLoading(false);
      });

    return () => {
      active = false;
    };
  }, [query, tab]);

  const tabClass = (active: boolean) =>
    `pb-2.5 text-[12.5px] font-medium border-b-2 transition-colors ${
      active
        ? "border-ink-primary text-ink-primary"
        : "border-transparent text-ink-secondary hover:text-ink-primary"
    }`;

  return (
    <div className="space-y-7">
      {/* Header + Minimal Underline Tabs */}
      <div className="border-b border-hairline">
        <div className="font-mono-num text-[10.5px] tracking-[0.14em] uppercase text-ink-muted">
          SEARCH INDEX
        </div>
        <h1 className="mt-1.5 mb-5 text-[34px] font-semibold tracking-[-0.03em] text-ink-primary leading-tight">
          搜索 “{query}”
        </h1>
        <div className="flex items-center gap-7">
          <button
            type="button"
            onClick={() => setTab("songs")}
            className={tabClass(tab === "songs")}
          >
            单曲
          </button>
          <button
            type="button"
            onClick={() => setTab("playlists")}
            className={tabClass(tab === "playlists")}
          >
            歌单
          </button>
          <button
            type="button"
            onClick={() => setTab("albums")}
            className={tabClass(tab === "albums")}
          >
            专辑
          </button>
        </div>
      </div>

      {loading ? (
        <div className="h-56 flex items-center justify-center text-ink-secondary gap-2 text-[13px]">
          <Loader2 className="w-4 h-4 animate-spin text-ink-primary" />
          <span>正在检索...</span>
        </div>
      ) : error ? (
        <div className="py-16 text-center text-[13px] text-ink-secondary">
          搜索失败：{error}
        </div>
      ) : !result ? null : tab === "songs" ? (
        <TrackTable tracks={result.tracks} emptyText="未找到相关单曲" />
      ) : tab === "playlists" ? (
        result.playlists.length === 0 ? (
          <div className="py-16 text-center text-[13px] text-ink-muted">
            未找到相关歌单
          </div>
        ) : (
          <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6 gap-x-5 gap-y-8">
            {result.playlists.map((pl) => (
              <button
                key={pl.id}
                type="button"
                onClick={() => navigate({ page: "playlist", id: pl.id })}
                className="group text-left space-y-2.5 min-w-0"
              >
                <div className="aspect-square w-full rounded-cover overflow-hidden cover-frame">
                  <CoverImage
                    src={pl.coverUrl}
                    alt={pl.name}
                    size={360}
                    className="w-full h-full group-hover:scale-[1.04] transition-transform duration-500"
                  />
                </div>
                <div className="min-w-0 space-y-0.5">
                  <div className="text-[13px] font-medium text-ink-primary truncate group-hover:underline">
                    {pl.name}
                  </div>
                  <div className="text-[11.5px] text-ink-secondary truncate">
                    {pl.creatorName} ·{" "}
                    <span className="font-mono-num">{pl.trackCount}</span> 首
                  </div>
                </div>
              </button>
            ))}
          </div>
        )
      ) : result.albums.length === 0 ? (
        <div className="py-16 text-center text-[13px] text-ink-muted">
          未找到相关专辑
        </div>
      ) : (
        <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6 gap-x-5 gap-y-8">
          {result.albums.map((alb) => (
            <button
              key={alb.id}
              type="button"
              onClick={() => navigate({ page: "album", id: alb.id })}
              className="group text-left space-y-2.5 min-w-0"
            >
              <div className="aspect-square w-full rounded-cover overflow-hidden cover-frame">
                <CoverImage
                  src={alb.coverUrl}
                  alt={alb.name}
                  size={360}
                  className="w-full h-full group-hover:scale-[1.04] transition-transform duration-500"
                />
              </div>
              <div className="min-w-0 space-y-0.5">
                <div className="text-[13px] font-medium text-ink-primary truncate group-hover:underline">
                  {alb.name}
                </div>
                <div className="text-[11.5px] text-ink-secondary truncate">
                  {alb.artistName}
                  {alb.publishTime > 0 && (
                    <span className="font-mono-num">
                      {" "}
                      · {formatYear(alb.publishTime)}
                    </span>
                  )}
                </div>
              </div>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
