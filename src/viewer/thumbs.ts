import type { PageSizePt } from "../api/core";
import type { PageBox } from "./layout";

export const THUMB_W_PX = 72, THUMB_LABEL_PX = 18, THUMB_PAD_PX = 6, THUMB_GAP_PX = 8, THUMB_TOP_PX = 12;
export const THUMBS_W_DEFAULT = 116, THUMBS_W_MAX = 186; // 116 x 1,6 = 185,6; tokens.css --thumbs-w ile aynı
export const THUMB_GENERATION = Number.MAX_SAFE_INTEGER; // küçük resim istekleri ana görünümün nesil artışıyla iptal edilmez
export const THUMB_CACHE_BYTES = 32 * 1024 * 1024;

export const clampThumbsWidth = (w: number): number => Math.min(THUMBS_W_MAX, Math.max(THUMBS_W_DEFAULT, Math.round(w))) // Rust u32: tam sayı;
export const thumbWidth = (panelW: number): number => Math.round((panelW * THUMB_W_PX) / THUMBS_W_DEFAULT);

export const thumbScale = (page: PageSizePt, dpr: number, thumbW = THUMB_W_PX): number => (thumbW * dpr) / page.widthPt;

export function layoutThumbs(pages: PageSizePt[], thumbW = THUMB_W_PX): PageBox[] {
  let top = THUMB_TOP_PX;
  return pages.map((p, index) => {
    const height = (thumbW * p.heightPt) / p.widthPt + THUMB_LABEL_PX + 2 * THUMB_PAD_PX;
    const box = { index, top, width: thumbW, height, rowTop: top, rowH: height };
    top += height + THUMB_GAP_PX;
    return box;
  });
}
