import { useCallback, useEffect, useRef, useState } from "react";
import { Loader2, RefreshCw } from "lucide-react";
import { CoverImage } from "@/components/CoverImage";
import { CardGridSkeleton, TrackTableSkeleton } from "@/components/PageSkeletons";
import { TrackTable } from "@/components/TrackTable";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useNavStore } from "@/stores/useNavStore";
import type { SearchResult } from "@/types/music";
import { formatYear } from "@/utils/format";

type SearchTab = "songs" | "artists" | "playlists" | "albums";

const PAGE_SIZE = 30;

const TAB_TYPE_CODE: Record<SearchTab, number> = {
  songs: 1,
  artists: 100,
  playlists: 1000,
  albums: 10,
};

interface SearchPageProps {
  query: string;
}

function mergeUniqueById<T extends { id: number }>(prev: T[], next: T[]): T[] {
  const seen = new Set(prev.map((item) => item.id));
  const merged = [...prev];
  for (const item of next) {
    if (!seen.has(item.id)) {
      seen.add(item.id);
      merged.push(item);
    }
  }
  return merged;
}

export function SearchPage({ query }: SearchPageProps) {
  const [tab, setTab] = useState<SearchTab>("songs");
  const [result, setResult] = useState<SearchResult | null>(null);
  const [offset, setOffset] = useState(0);
  const [loading, setLoading] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [loadMoreError, setLoadMoreError] = useState<string | null>(null);
  const navigate = useNavStore((s) => s.navigate);
  const reqIdRef = useRef(0);

  const runSearch = useCallback(() => {
    const trimmed = query.trim();
    const myReqId = ++reqIdRef.current;
    if (!trimmed) {
      setResult(null);
      setOffset(0);
      setLoading(false);
      setLoadingMore(false);
      setError(null);
      setLoadMoreError(null);
      return;
    }

    setResult(null);
    setLoading(true);
    setLoadingMore(false);
    setError(null);
    setLoadMoreError(null);
    setOffset(0);
    tauriApi
      .neteaseSearch(trimmed, TAB_TYPE_CODE[tab], PAGE_SIZE, 0)
      .then((res) => {
        if (reqIdRef.current !== myReqId) return;
        setResult(res);
        setOffset(PAGE_SIZE);
      })
      .catch((err) => {
        if (reqIdRef.current !== myReqId) return;
        setError(getErrorMessage(err));
      })
      .finally(() => {
        if (reqIdRef.current === myReqId) {
          setLoading(false);
        }
      });
  }, [query, tab]);

  useEffect(() => {
    runSearch();
    return () => {
      reqIdRef.current += 1;
    };
  }, [runSearch]);

  const handleLoadMore = async () => {
    const trimmed = query.trim();
    if (!trimmed || !result || !result.hasMore || loadingMore || loading) return;

    const myReqId = ++reqIdRef.current;
    setLoadingMore(true);
    setLoadMoreError(null);
    try {
      const next = await tauriApi.neteaseSearch(
        trimmed,
        TAB_TYPE_CODE[tab],
        PAGE_SIZE,
        offset
      );
      if (reqIdRef.current !== myReqId) return;
      setResult((prev) => {
        if (!prev) return next;
        return {
          tracks: mergeUniqueById(prev.tracks, next.tracks),
          playlists: mergeUniqueById(prev.playlists, next.playlists),
          albums: mergeUniqueById(prev.albums, next.albums),
          artists: mergeUniqueById(prev.artists, next.artists),
          hasMore: next.hasMore,
          total: next.total || prev.total,
        };
      });
      setOffset((prev) => prev + PAGE_SIZE);
    } catch (err) {
      if (reqIdRef.current === myReqId) {
        setLoadMoreError(getErrorMessage(err));
      }
    } finally {
      if (reqIdRef.current === myReqId) {
        setLoadingMore(false);
      }
    }
  };

  const tabClass = (active: boolean) =>
    `pb-2.5 text-body font-medium border-b-2 transition-colors ${
      active
        ? "border-ink-primary text-ink-primary"
        : "border-transparent text-ink-secondary hover:text-ink-primary"
    }`;

  const renderLoadMore = () => {
    if (!result || !result.hasMore) return null;
    return (
      <div className="pt-4 flex flex-col items-center gap-2">
        {loadMoreError && (
          <p className="text-body-sm text-signal select-text">
            加载更多失败：{loadMoreError}
          </p>
        )}
        <button
          type="button"
          disabled={loadingMore}
          onClick={() => void handleLoadMore()}
          className="h-9 px-6 rounded-control border border-hairline hover:border-strong text-body-sm text-ink-primary inline-flex items-center gap-2 disabled:opacity-45 transition-colors"
        >
          {loadingMore && <Loader2 className="w-3.5 h-3.5 animate-spin" />}
          <span>
            {loadingMore
              ? "加载中..."
              : loadMoreError
                ? "重试加载更多"
                : "加载更多"}
          </span>
        </button>
      </div>
    );
  };

  return (
    <div className="space-y-7">
      {/* Header + Minimal Underline Tabs */}
      <div className="border-b border-hairline">
        <div className="flex items-center gap-2 font-mono-num text-micro tracking-[0.14em] uppercase text-ink-muted">
          <span className="w-1.5 h-1.5 rounded-full bg-signal" />
          <span>SEARCH INDEX</span>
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
            onClick={() => setTab("artists")}
            className={tabClass(tab === "artists")}
          >
            歌手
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
        tab === "songs" ? (
          <TrackTableSkeleton rows={10} />
        ) : (
          <CardGridSkeleton count={14} />
        )
      ) : error ? (
        <div className="py-16 text-center space-y-3">
          <p className="text-body-md text-ink-secondary select-text">
            搜索失败：{error}
          </p>
          <button
            type="button"
            onClick={runSearch}
            className="h-8 px-4 rounded-control border border-hairline hover:border-strong text-body-sm text-ink-primary inline-flex items-center gap-1.5 transition-colors"
          >
            <RefreshCw className="w-3.5 h-3.5" />
            <span>重试</span>
          </button>
        </div>
      ) : !result ? null : tab === "songs" ? (
        <div className="space-y-4">
          <TrackTable tracks={result.tracks} emptyText="未找到相关单曲" />
          {renderLoadMore()}
        </div>
      ) : tab === "artists" ? (
        result.artists.length === 0 ? (
          <div className="py-16 text-center text-body-md text-ink-muted">
            未找到相关歌手
          </div>
        ) : (
          <div className="space-y-4">
            <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6 2xl:grid-cols-7 gap-x-5 2xl:gap-x-6 gap-y-8">
              {result.artists.map((artist) => (
                <button
                  key={artist.id}
                  type="button"
                  onClick={() => navigate({ page: "artist", id: artist.id })}
                  className="group text-left space-y-2.5 min-w-0"
                >
                  <div className="aspect-square w-full rounded-cover overflow-hidden cover-frame">
                    <CoverImage
                      src={artist.avatarUrl}
                      alt={artist.name}
                      size={360}
                      className="w-full h-full group-hover:scale-[1.04] transition-transform duration-500"
                    />
                  </div>
                  <div className="min-w-0 space-y-0.5">
                    <div className="text-body-md font-medium text-ink-primary truncate group-hover:underline">
                      {artist.name}
                    </div>
                    <div className="text-label text-ink-secondary truncate font-mono-num">
                      {artist.albumSize > 0
                        ? `${artist.albumSize} 张专辑`
                        : "ARTIST"}
                      {artist.musicSize > 0 ? ` · ${artist.musicSize} 首` : ""}
                    </div>
                  </div>
                </button>
              ))}
            </div>
            {renderLoadMore()}
          </div>
        )
      ) : tab === "playlists" ? (
        result.playlists.length === 0 ? (
          <div className="py-16 text-center text-body-md text-ink-muted">
            未找到相关歌单
          </div>
        ) : (
          <div className="space-y-4">
            <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6 2xl:grid-cols-7 gap-x-5 2xl:gap-x-6 gap-y-8">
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
                    <div className="text-body-md font-medium text-ink-primary truncate group-hover:underline">
                      {pl.name}
                    </div>
                    <div className="text-label text-ink-secondary truncate">
                      {pl.creatorName} ·{" "}
                      <span className="font-mono-num">{pl.trackCount}</span> 首
                    </div>
                  </div>
                </button>
              ))}
            </div>
            {renderLoadMore()}
          </div>
        )
      ) : result.albums.length === 0 ? (
        <div className="py-16 text-center text-body-md text-ink-muted">
          未找到相关专辑
        </div>
      ) : (
        <div className="space-y-4">
          <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6 2xl:grid-cols-7 gap-x-5 2xl:gap-x-6 gap-y-8">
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
                  <div className="text-body-md font-medium text-ink-primary truncate group-hover:underline">
                    {alb.name}
                  </div>
                  <div className="text-label text-ink-secondary truncate">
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
          {renderLoadMore()}
        </div>
      )}
    </div>
  );
}
