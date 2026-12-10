import type { PageSizePt, RectPt, SearchHit } from "../api/core";
import type { PageBox } from "../viewer/layout";

export const SEARCH_CHUNK = 20, SEARCH_MAX_HITS = 10_000, SEARCH_DEBOUNCE_MS = 250;
/** Çekirdekteki `MAX_QUERY_CHARS` ile aynı olmalı. */
export const SEARCH_MAX_QUERY = 256;

export const stepHit = (current: number, total: number, dir: 1 | -1) => (total === 0 ? 0 : (current + dir + total) % total);

export function firstHitFrom(hits: SearchHit[], pageIndex: number): number {
  const i = hits.findIndex((h) => h.page >= pageIndex);
  return i < 0 ? 0 : i;
}

export const hitPages = (hits: SearchHit[]): Set<number> => new Set(hits.map((h) => h.page));

/** Sayfa kutusu içindeki CSS piksel konumu: box.width / page.widthPt oranıyla ölçeklenir. */
export function rectToBox(r: RectPt, page: PageSizePt, box: PageBox) {
  const k = box.width / page.widthPt;
  return { left: r.x * k, top: r.y * k, width: r.w * k, height: r.h * k };
}
