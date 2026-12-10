export const COARSE_FACTOR = 0.25;

export interface RenderRequest { index: number; scale: number; coarse: boolean }

/** Sıra: görünür sayfaların kaba hali, görünür sayfaların net hali (varsa demir sayfası ilk), sonraki sayfa, önceki sayfa. Önbellekte olanlar atlanır. */
export function planRequests(
  visible: { first: number; last: number },
  pageCount: number,
  scaleOf: (index: number) => number,
  isCached: (index: number, scale: number) => boolean,
  anchorPage?: number,
): RenderRequest[] {
  const { first, last } = visible;
  if (last < first || pageCount <= 0) return [];
  const out: RenderRequest[] = [];
  const pages: number[] = [];
  for (let i = first; i <= last; i++) if (!isCached(i, scaleOf(i))) pages.push(i);
  for (const i of pages) if (!isCached(i, scaleOf(i) * COARSE_FACTOR)) out.push({ index: i, scale: scaleOf(i) * COARSE_FACTOR, coarse: true });
  for (const i of anchorPage !== undefined && pages.includes(anchorPage) ? [anchorPage, ...pages.filter((p) => p !== anchorPage)] : pages) out.push({ index: i, scale: scaleOf(i), coarse: false });
  for (const i of [last + 1, first - 1]) {
    if (i >= 0 && i < pageCount && !isCached(i, scaleOf(i))) out.push({ index: i, scale: scaleOf(i), coarse: false });
  }
  return out;
}
