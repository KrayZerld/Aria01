/**
 * Swiss Editorial Darkroom skeleton placeholders matching exact layout geometry
 * so page loads never flash raw spinners or shift layout vertically.
 */

export function TrackTableSkeleton({ rows = 8 }: { rows?: number }) {
  return (
    <div className="w-full" aria-busy="true" aria-label="正在加载曲目列表">
      <div className="grid grid-cols-[44px_minmax(0,1.5fr)_minmax(0,1fr)_64px_136px] xl:grid-cols-[48px_minmax(0,1.65fr)_minmax(0,1fr)_76px_152px] items-center h-9 px-3 border-b border-hairline">
        <div className="skeleton-block h-2.5 w-3 mx-auto rounded-[1px]" />
        <div className="skeleton-block h-2.5 w-10 rounded-[1px]" />
        <div className="skeleton-block h-2.5 w-10 rounded-[1px]" />
        <div className="skeleton-block h-2.5 w-8 mx-auto rounded-[1px]" />
        <div className="skeleton-block h-2.5 w-8 ml-auto rounded-[1px]" />
      </div>
      <div className="divide-y divide-faint">
        {Array.from({ length: rows }).map((_, i) => (
          <div
            key={i}
            className="grid grid-cols-[44px_minmax(0,1.5fr)_minmax(0,1fr)_64px_136px] xl:grid-cols-[48px_minmax(0,1.65fr)_minmax(0,1fr)_76px_152px] items-center h-[56px] px-3"
          >
            <div className="skeleton-block h-2.5 w-4 mx-auto rounded-[1px]" />
            <div className="flex items-center gap-3.5 min-w-0 pr-4">
              <div className="skeleton-block w-[38px] h-[38px] rounded-cover shrink-0" />
              <div className="min-w-0 flex-1 space-y-2">
                <div
                  className="skeleton-block h-3 rounded-[1px]"
                  style={{ width: `${46 + ((i * 19) % 34)}%` }}
                />
                <div
                  className="skeleton-block h-2.5 rounded-[1px]"
                  style={{ width: `${26 + ((i * 13) % 24)}%` }}
                />
              </div>
            </div>
            <div className="pr-4">
              <div
                className="skeleton-block h-2.5 rounded-[1px]"
                style={{ width: `${38 + ((i * 17) % 30)}%` }}
              />
            </div>
            <div className="skeleton-block h-4 w-7 mx-auto rounded-cover" />
            <div className="skeleton-block h-2.5 w-9 ml-auto rounded-[1px]" />
          </div>
        ))}
      </div>
    </div>
  );
}

export function CardGridSkeleton({ count = 14 }: { count?: number }) {
  return (
    <div
      className="grid grid-cols-2 sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-5 xl:grid-cols-6 2xl:grid-cols-7 gap-x-5 2xl:gap-x-6 gap-y-8"
      aria-busy="true"
      aria-label="正在加载画廊网格"
    >
      {Array.from({ length: count }).map((_, i) => (
        <div key={i} className="space-y-2.5 min-w-0">
          <div className="skeleton-block aspect-square w-full rounded-cover" />
          <div className="space-y-1.5">
            <div
              className="skeleton-block h-3 rounded-[1px]"
              style={{ width: `${58 + ((i * 17) % 32)}%` }}
            />
            <div
              className="skeleton-block h-2.5 rounded-[1px]"
              style={{ width: `${36 + ((i * 11) % 26)}%` }}
            />
          </div>
        </div>
      ))}
    </div>
  );
}

export function CollectionDetailSkeleton({ showCover = true }: { showCover?: boolean }) {
  return (
    <div className="space-y-8" aria-busy="true" aria-label="正在加载详情页">
      {showCover ? (
        <div className="flex flex-col sm:flex-row items-start sm:items-end gap-7 pb-8 border-b border-hairline">
          <div className="skeleton-block w-[172px] h-[172px] shrink-0 rounded-cover" />
          <div className="min-w-0 flex-1 space-y-3">
            <div className="skeleton-block h-2.5 w-36 rounded-[1px]" />
            <div className="skeleton-block h-9 w-72 max-w-full rounded-[2px]" />
            <div className="skeleton-block h-3.5 w-44 rounded-[1px]" />
            <div className="pt-2 flex items-center gap-3">
              <div className="skeleton-block h-9 w-28 rounded-control" />
              <div className="skeleton-block h-9 w-24 rounded-control" />
            </div>
          </div>
        </div>
      ) : (
        <div className="pb-6 border-b border-hairline flex items-end justify-between gap-4">
          <div className="space-y-2.5">
            <div className="skeleton-block h-2.5 w-36 rounded-[1px]" />
            <div className="skeleton-block h-10 w-44 rounded-[2px]" />
          </div>
          <div className="skeleton-block h-9 w-28 rounded-control" />
        </div>
      )}
      <TrackTableSkeleton rows={9} />
    </div>
  );
}

export function DailyIssueSkeleton() {
  return (
    <div className="space-y-10" aria-busy="true" aria-label="正在加载每日推荐">
      <section className="grid grid-cols-1 lg:grid-cols-12 gap-8 2xl:gap-12 pb-9 border-b border-hairline items-end">
        <div className="lg:col-span-6 space-y-4">
          <div className="skeleton-block h-3 w-44 rounded-[1px]" />
          <div className="skeleton-block h-12 w-56 rounded-[2px]" />
          <div className="skeleton-block h-4 w-72 max-w-full rounded-[1px]" />
          <div className="pt-2 flex items-center gap-3">
            <div className="skeleton-block h-9 w-28 rounded-control" />
            <div className="skeleton-block h-9 w-24 rounded-control" />
          </div>
        </div>
        <div className="lg:col-span-6 grid grid-cols-3 gap-4">
          {[0, 1, 2].map((i) => (
            <div key={i} className="space-y-2.5">
              <div className="skeleton-block aspect-square w-full rounded-cover" />
              <div className="skeleton-block h-3 w-3/4 rounded-[1px]" />
              <div className="skeleton-block h-2.5 w-1/2 rounded-[1px]" />
            </div>
          ))}
        </div>
      </section>
      <TrackTableSkeleton rows={8} />
    </div>
  );
}

export function PersonalFmSkeleton() {
  return (
    <div
      className="min-h-[var(--page-min-h)] flex flex-col justify-between gap-10"
      aria-busy="true"
      aria-label="正在调谐私人 FM 频率"
    >
      {/* Preserved Real Frequency Masthead — Zero Header Flicker */}
      <div className="flex items-center justify-between border-b border-hairline pb-4">
        <div className="flex items-center gap-2.5 font-mono-num text-caption tracking-[0.14em] uppercase text-ink-secondary">
          <span className="w-1.5 h-1.5 rounded-full bg-signal signal-pulse" />
          <span>PERSONAL FM · CHANNEL 02</span>
        </div>
        <span className="font-mono-num text-2xs tracking-[0.14em] uppercase text-ink-muted">
          TUNING
        </span>
      </div>

      {/* Asymmetric Golden Stage — Exact 1:1 Geometry */}
      <div className="w-full max-w-[1340px] mx-auto flex flex-col md:flex-row items-center justify-center gap-10 lg:gap-16 2xl:gap-20 py-2">
        <div
          className="flex flex-col items-start shrink-0"
          style={{ width: "clamp(240px, min(32vw, 50vh), 540px)" }}
        >
          <div className="skeleton-block w-full aspect-square rounded-cover border border-hairline" />
          <div className="mt-3 h-4 w-full flex items-center justify-between">
            <div className="skeleton-block h-2.5 w-28 rounded-[1px]" />
            <div className="skeleton-block h-2.5 w-16 rounded-[1px]" />
          </div>
        </div>

        <div className="flex-1 w-full max-w-[580px] min-w-0">
          <div className="h-[168px] lg:h-[188px] 2xl:h-[208px] flex flex-col justify-end overflow-hidden">
            <div className="skeleton-block h-3.5 w-36 mb-3 rounded-[1px]" />
            <div className="skeleton-block h-9 lg:h-11 2xl:h-12 w-4/5 rounded-[2px]" />
            <div className="skeleton-block h-9 lg:h-11 2xl:h-12 w-3/5 mt-2 rounded-[2px]" />
            <div className="skeleton-block h-4 w-44 mt-3.5 rounded-[1px]" />
          </div>

          <div className="mt-6 flex flex-wrap items-center gap-3">
            <div className="skeleton-block h-10 w-[124px] shrink-0 rounded-control" />
            <div className="skeleton-block h-10 w-[96px] shrink-0 rounded-control" />
            <div className="skeleton-block h-10 w-[96px] shrink-0 rounded-control" />
            <div className="skeleton-block h-10 w-[96px] shrink-0 rounded-control" />
          </div>
        </div>
      </div>

      {/* Upcoming FM Strip — 4-Card Exact Geometry */}
      <div className="w-full max-w-[1340px] mx-auto border-t border-hairline pt-5">
        <div className="font-mono-num text-2xs tracking-[0.14em] uppercase text-ink-muted mb-3">
          UPCOMING IN THIS FREQUENCY
        </div>
        <div className="grid grid-cols-4 gap-3 min-h-[54px]">
          {[0, 1, 2, 3].map((i) => (
            <div
              key={i}
              className="h-[54px] flex items-center gap-3 p-2 rounded-cover border border-hairline min-w-0"
            >
              <div className="skeleton-block w-9 h-9 shrink-0 rounded-cover" />
              <div className="min-w-0 flex-1 space-y-1.5">
                <div
                  className="skeleton-block h-3 rounded-[1px]"
                  style={{ width: `${58 + i * 9}%` }}
                />
                <div
                  className="skeleton-block h-2.5 rounded-[1px]"
                  style={{ width: `${38 + i * 7}%` }}
                />
              </div>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}

export function ArchiveLibrarySkeleton() {
  return (
    <div className="space-y-9" aria-busy="true" aria-label="正在加载曲库">
      <div className="flex flex-wrap items-end justify-between gap-4 pb-6 border-b border-hairline">
        <div className="space-y-2.5">
          <div className="skeleton-block h-2.5 w-28 rounded-[1px]" />
          <div className="skeleton-block h-10 w-24 rounded-[2px]" />
        </div>
        <div className="flex items-center gap-7">
          <div className="skeleton-block h-5 w-14 rounded-[1px]" />
          <div className="skeleton-block h-5 w-14 rounded-[1px]" />
        </div>
      </div>

      <section className="grid grid-cols-1 sm:grid-cols-12 border border-hairline bg-surface rounded-cover overflow-hidden">
        <div className="sm:col-span-8 p-6 sm:p-7 flex flex-col justify-between gap-5">
          <div className="space-y-2.5">
            <div className="skeleton-block h-2.5 w-40 rounded-[1px]" />
            <div className="skeleton-block h-7 w-48 rounded-[2px]" />
            <div className="skeleton-block h-3.5 w-72 max-w-full rounded-[1px]" />
          </div>
          <div className="flex items-center gap-3">
            <div className="skeleton-block h-8 w-24 rounded-control" />
            <div className="skeleton-block h-8 w-28 rounded-control" />
          </div>
        </div>
        <div className="sm:col-span-4 border-t sm:border-t-0 sm:border-l border-hairline p-6 flex items-center justify-center bg-canvas/60">
          <div className="skeleton-block w-[124px] h-[124px] rounded-cover" />
        </div>
      </section>

      <CardGridSkeleton count={14} />
    </div>
  );
}

export function AccountCardSkeleton() {
  return (
    <div
      className="h-11 flex items-center justify-between gap-4"
      aria-busy="true"
      aria-label="正在同步账号状态"
    >
      <div className="flex items-center gap-3.5 min-w-0">
        <div className="skeleton-block w-11 h-11 rounded-cover shrink-0" />
        <div className="space-y-2">
          <div className="skeleton-block h-3.5 w-28 rounded-[1px]" />
          <div className="skeleton-block h-2.5 w-20 rounded-[1px]" />
        </div>
      </div>
      <div className="skeleton-block h-8 w-24 rounded-control shrink-0" />
    </div>
  );
}
