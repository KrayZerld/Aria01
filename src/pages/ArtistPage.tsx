import { useCallback, useEffect, useRef, useState } from "react";
import { Play, RefreshCw } from "lucide-react";
import { CoverImage } from "@/components/CoverImage";
import { CollectionDetailSkeleton } from "@/components/PageSkeletons";
import { TrackTable } from "@/components/TrackTable";
import { useCoverColor } from "@/hooks/useCoverColor";
import { getErrorMessage, tauriApi } from "@/services/tauriApi";
import { useNavStore } from "@/stores/useNavStore";
import { usePlayerStore } from "@/stores/usePlayerStore";
import type { ArtistDetail } from "@/types/music";
import { formatYear } from "@/utils/format";

interface ArtistPageProps {
  artistId: number;
}

export function ArtistPage({ artistId }: ArtistPageProps) {
  const [artist, setArtist] = useState<ArtistDetail | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const reqIdRef = useRef(0);
  const navigate = useNavStore((s) => s.navigate);
  const playTrackFromList = usePlayerStore((s) => s.playTrackFromList);
  const [ambientR, ambientG, ambientB] = useCoverColor(
    artist?.avatarUrl,
    360,
    Boolean(artist?.avatarUrl)
  );

  const loadArtist = useCallback(() => {
    const myReqId = ++reqIdRef.current;
    setLoading(true);
    setError(null);
    tauriApi
      .neteaseArtistDetail(artistId)
      .then((data) => {
        if (reqIdRef.current === myReqId) setArtist(data);
      })
      .catch((err) => {
        if (reqIdRef.current === myReqId) setError(getErrorMessage(err));
      })
      .finally(() => {
        if (reqIdRef.current === myReqId) setLoading(false);
      });
  }, [artistId]);

  useEffect(() => {
    loadArtist();
    return () => {
      reqIdRef.current += 1;
    };
  }, [loadArtist]);

  if (loading) {
    return <CollectionDetailSkeleton showCover />;
  }

  if (error || !artist) {
    return (
      <div className="py-20 text-center space-y-3">
        <p className="text-body-md text-ink-secondary select-text">
          无法加载歌手信息：{error ?? "未知错误"}
        </p>
        <button
          type="button"
          onClick={loadArtist}
          className="h-8 px-4 rounded-control border border-hairline hover:border-strong text-body-sm text-ink-primary inline-flex items-center gap-1.5 transition-colors"
        >
          <RefreshCw className="w-3.5 h-3.5" />
          <span>重试</span>
        </button>
      </div>
    );
  }

  const topTracks = artist.hotTracks.slice(0, 20);

  return (
    <div className="relative space-y-10">
      {/* Ultra-restrained Artist Header Ambient Wash (<= 7.5% opacity) */}
      {artist.avatarUrl && (
        <div
          aria-hidden="true"
          className="pointer-events-none absolute -top-10 -left-14 -right-14 h-[320px] z-0 transition-opacity duration-500"
          style={{
            background: `radial-gradient(ellipse 64% 88% at 16% 24%, rgba(${ambientR}, ${ambientG}, ${ambientB}, 0.075) 0%, rgba(${ambientR}, ${ambientG}, ${ambientB}, 0.025) 45%, rgba(9, 9, 11, 0) 78%)`,
          }}
        />
      )}

      {/* Artist Architectural Header */}
      <div className="relative z-10 flex flex-col sm:flex-row items-start sm:items-end gap-7 pb-8 border-b border-hairline">
        <div className="w-[152px] h-[152px] rounded-cover shrink-0 overflow-hidden cover-frame shadow-2xl">
          <CoverImage
            src={artist.avatarUrl}
            alt={artist.name}
            size={360}
            className="w-full h-full"
          />
        </div>
        <div className="min-w-0 flex-1 space-y-2.5">
          <div className="font-mono-num text-micro tracking-[0.14em] uppercase text-ink-muted">
            ARTIST ARCHIVE
          </div>
          <h1 className="text-[38px] sm:text-[44px] font-semibold tracking-[-0.035em] leading-[1.05] text-ink-primary truncate">
            {artist.name}
          </h1>
          {artist.briefDesc && (
            <p className="text-body-md text-ink-secondary line-clamp-2 max-w-[740px] leading-relaxed">
              {artist.briefDesc}
            </p>
          )}
          <div className="pt-2">
            <button
              type="button"
              onClick={() => {
                const idx = topTracks.findIndex((t) => t.playable);
                if (idx >= 0) void playTrackFromList(topTracks, idx);
              }}
              disabled={topTracks.length === 0}
              className="h-9 px-5 rounded-control bg-ink-primary hover:opacity-90 disabled:opacity-35 text-ink-inverse text-body font-semibold inline-flex items-center gap-2 transition-opacity"
            >
              <Play className="w-3.5 h-3.5 fill-current" />
              <span>播放热门曲目</span>
            </button>
          </div>
        </div>
      </div>

      {/* Hot Tracks */}
      <section className="space-y-3.5">
        <div className="font-mono-num text-micro font-medium tracking-[0.14em] uppercase text-ink-muted">
          TOP TRACKS
        </div>
        <TrackTable tracks={topTracks} />
      </section>

      {/* Discography Gallery */}
      {artist.albums.length > 0 && (
        <section className="space-y-4">
          <div className="font-mono-num text-micro font-medium tracking-[0.14em] uppercase text-ink-muted">
            DISCOGRAPHY ({artist.albums.length})
          </div>
          <div className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6 2xl:grid-cols-7 gap-x-5 2xl:gap-x-6 gap-y-8">
            {artist.albums.map((alb) => (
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
                  <div className="font-mono-num text-caption text-ink-secondary">
                    {formatYear(alb.publishTime)} · {alb.size} 首
                  </div>
                </div>
              </button>
            ))}
          </div>
        </section>
      )}
    </div>
  );
}
