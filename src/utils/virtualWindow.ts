export interface VirtualWindowInput {
  itemCount: number;
  rowHeight: number;
  overscan: number;
  visibleTop: number;
  viewportHeight: number;
  threshold: number;
}

export interface VirtualWindowResult {
  virtualized: boolean;
  startIndex: number;
  endIndex: number;
  topPadPx: number;
  bottomPadPx: number;
}

/**
 * Pure virtual list window calculation shared by `TrackTable` and `QueueDrawer`.
 */
export function computeVirtualWindow({
  itemCount,
  rowHeight,
  overscan,
  visibleTop,
  viewportHeight,
  threshold,
}: VirtualWindowInput): VirtualWindowResult {
  if (itemCount <= 0) {
    return {
      virtualized: false,
      startIndex: 0,
      endIndex: 0,
      topPadPx: 0,
      bottomPadPx: 0,
    };
  }

  if (itemCount <= threshold) {
    return {
      virtualized: false,
      startIndex: 0,
      endIndex: itemCount,
      topPadPx: 0,
      bottomPadPx: 0,
    };
  }

  const safeRowHeight = Math.max(1, rowHeight);
  const safeTop = Math.max(0, visibleTop);
  const safeHeight = viewportHeight > 0 ? viewportHeight : 600;

  const startIndex = Math.max(
    0,
    Math.min(itemCount, Math.floor(safeTop / safeRowHeight) - overscan)
  );
  const endIndex = Math.max(
    startIndex,
    Math.min(
      itemCount,
      Math.ceil((safeTop + safeHeight) / safeRowHeight) + overscan
    )
  );

  return {
    virtualized: true,
    startIndex,
    endIndex,
    topPadPx: startIndex * safeRowHeight,
    bottomPadPx: Math.max(0, (itemCount - endIndex) * safeRowHeight),
  };
}
