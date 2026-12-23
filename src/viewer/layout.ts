import type { PageSizePt } from "../api/core";
import { bookRows, rowAlign } from "./book";

export const PT_TO_PX = 96 / 72, PAGE_GAP_PX = 16;
export const pageGapDevicePx = (zoom: number, dpr: number) => Math.round(PAGE_GAP_PX * zoom * dpr);
/** Boşluklu kitapta çift sayfanın arası (aygıt pikseli); eksende sol yarı `floor(g/2)`, sağ yarı kalanıdır. */
export const bookGapDevicePx = (zoom: number, dpr: number) => Math.round(PAGE_GAP_PX / 2 * zoom * dpr);

/** `dx`: yalnız kitap düzeninde, sayfa sol kenarının içerik eksenine uzaklığı; `rowTop`/`rowH`: sayfanın satırı (tek sütunda kendi top/height'ı). */
export interface PageBox { index: number; top: number; width: number; height: number; dx?: number; rowTop: number; rowH: number }
/** Ana görünümün sayfa kutusu: `scale` o sayfanın çekirdekten istenen çizim ölçeği. */
export interface RenderBox extends PageBox { scale: number }

// MuPDF'in piksel kutusu: dışa yuvarlama, 0.001 payıyla (kayan nokta artığı bir piksel eklemesin).
const ceilPx = (v: number) => Math.ceil(v - 0.001);

/** Genişlik, yükseklik ve üst konum aygıt piksel ızgarasına oturur; `scale` bu genişliği tam verir (çekirdek bitmap'i width×dpr × height×dpr çıkarır). */
export function layoutPages(pages: PageSizePt[], zoom: number, dpr: number): RenderBox[] {
  let topDev = 0; // aygıt pikselinde tam sayı toplanır; kesir birikmesin
  const gapDev = pageGapDevicePx(zoom, dpr); // boşluk yakınlaştırmayla ölçeklenir
  return pages.map((p, index) => {
    const wDev = Math.max(1, Math.round(p.widthPt * PT_TO_PX * zoom * dpr));
    const scale = wDev / p.widthPt;
    const hDev = ceilPx(p.heightPt * scale);
    const box = { index, top: topDev / dpr, width: wDev / dpr, height: hDev / dpr, scale, rowTop: topDev / dpr, rowH: hDev / dpr };
    topDev += hDev + gapDev;
    return box;
  });
}

/** Kitap düzeni: her satır eksende buluşur, satır içinde dikey ortalı; tek sayfalar kurala göre sağa/sola/ortaya (spec §6.2). `gapped`: sağ/sol sayfalar eksenden yarım boşluk uzaklaşır, ortalı satır etkilenmez. */
export function layoutBook(pages: PageSizePt[], zoom: number, dpr: number, coverAlone: boolean, gapped = false): RenderBox[] {
  const gapDev = pageGapDevicePx(zoom, dpr), bg = gapped ? bookGapDevicePx(zoom, dpr) : 0, lo = Math.floor(bg / 2) / dpr, hi = (bg - Math.floor(bg / 2)) / dpr, out: RenderBox[] = new Array(pages.length);
  let topDev = 0;
  bookRows(pages, coverAlone).forEach((row, ri) => {
    const dims = row.map((i) => {
      const p = pages[i], wDev = Math.max(1, Math.round(p.widthPt * PT_TO_PX * zoom * dpr)), scale = wDev / p.widthPt;
      return { wDev, scale, hDev: ceilPx(p.heightPt * scale) };
    });
    const rowHDev = Math.max(...dims.map((d) => d.hDev)), align = rowAlign(row, ri, pages, coverAlone);
    row.forEach((i, k) => {
      const d = dims[k], w = d.wDev / dpr;
      const dx = align === "pair" ? (k === 0 ? -w - lo : hi) : align === "right" ? hi : align === "left" ? -w - lo : -Math.floor(d.wDev / 2) / dpr;
      out[i] = { index: i, top: (topDev + Math.floor((rowHDev - d.hDev) / 2)) / dpr, width: w, height: d.hDev / dpr, scale: d.scale, dx, rowTop: topDev / dpr, rowH: rowHDev / dpr };
    });
    topDev += rowHDev + gapDev;
  });
  return out;
}

/** Kaydırılan içeriğin genişliği: eksenden en uzak sayfa kenarının iki katı + iki yan boşluk (sayfa boşluğu gibi yakınlaştırmayla ölçeklenir, aygıt pikseline oturur), en az serbest alan. */
export function contentWidth(boxes: PageBox[], areaW: number, zoom: number, dpr: number): number {
  const margin = pageGapDevicePx(zoom, dpr) / dpr;
  const extent = (b: PageBox) => (b.dx === undefined ? b.width : 2 * Math.max(-b.dx, b.dx + b.width));
  return Math.max(boxes.reduce((m, b) => Math.max(m, extent(b)), 0) + 2 * margin, areaW);
}

/** Tek sütunda sayfanın ortası içeriğin ortak dikey ekseninde; kitapta `dx` eksene göre; aygıt pikseline oturur. */
export function pageLeft(box: PageBox, contentW: number, dpr: number): number {
  return box.dx === undefined ? Math.round(((contentW - box.width) / 2) * dpr) / dpr : (Math.round((contentW / 2) * dpr) + Math.round(box.dx * dpr)) / dpr; // eksen ve dx ayrı yuvarlanır: çift sayfa dikişi kaymaz
}

/** `.pages` koordinatındaki (x, y) noktasının sayfası: en yakın satır, satırda yatayda en yakın sayfa (boşluk ve kenar boşlukları kenetlenir). */
export function pageAt(boxes: PageBox[], contentW: number, dpr: number, x: number, y: number): number {
  const away = (v: number, lo: number, size: number) => Math.max(lo - v, 0, v - lo - size);
  let best = 0, by = Infinity, bx = Infinity;
  for (const b of boxes) {
    const dy = away(y, b.rowTop, b.rowH), dx = away(x, pageLeft(b, contentW, dpr), b.width);
    if (dy < by || (dy === by && dx < bx)) { best = b.index; by = dy; bx = dx; }
  }
  return best;
}

export function totalHeight(boxes: PageBox[]): number {
  const l = boxes[boxes.length - 1];
  return l ? l.rowTop + l.rowH : 0;
}

// Smallest i in [0, n] for which pred(i) is true (pred must be monotone).
function firstTrue(n: number, pred: (i: number) => boolean): number {
  let lo = 0, hi = n;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (pred(mid)) hi = mid; else lo = mid + 1;
  }
  return lo;
}

export function visibleRange(boxes: PageBox[], scrollTop: number, viewportH: number): { first: number; last: number } {
  const n = boxes.length;
  if (n === 0) return { first: 0, last: -1 };
  const first = Math.min(n - 1, firstTrue(n, (i) => boxes[i].rowTop + boxes[i].rowH > scrollTop));
  const last = Math.max(first, firstTrue(n, (i) => boxes[i].rowTop >= scrollTop + viewportH) - 1);
  return { first, last };
}

export function currentPage(boxes: PageBox[], scrollTop: number, viewportH: number): number {
  const mid = scrollTop + viewportH / 2;
  const k = Math.max(0, firstTrue(boxes.length, (i) => boxes[i].rowTop > mid) - 1);
  return firstTrue(k, (i) => boxes[i].rowTop >= boxes[k].rowTop); // satırın ilk sayfası
}

export interface ViewPos { page: number; offsetFrac: number }
export interface JumpTarget extends ViewPos { viewY?: number }

/** Page (1-based) under the viewport centre and the centre's fraction within it; empty document → page 0. */
export function viewPosAt(boxes: PageBox[], scrollTop: number, viewportH: number): ViewPos {
  if (boxes.length === 0) return { page: 0, offsetFrac: 0 };
  const i = currentPage(boxes, scrollTop, viewportH), b = boxes[i];
  const frac = (scrollTop + viewportH / 2 - b.top) / b.height;
  return { page: i + 1, offsetFrac: Math.min(1, Math.max(0, frac)) };
}

export function scrollTopFor(boxes: PageBox[], pos: JumpTarget, viewportH: number, top0 = 0): number {
  if (boxes.length === 0) return 0;
  const b = boxes[Math.min(boxes.length, Math.max(1, pos.page)) - 1];
  return Math.max(0, top0 + b.top + pos.offsetFrac * b.height - (pos.viewY ?? viewportH / 2));
}

/** Belge noktası: sayfa, sayfa içindeki konumu ve eksenden yatay uzaklığı ölçek birimiyle (pt ile orantılı; piksel oturtması ölçekleri tam oranda değiştirmez), sayfanın altındaki boşluktaysa `over` aynı birimle (boşluk de yakınlaştırmayla ölçeklenir). */
export interface Anchor { page: number; v: number; over: number; u: number }

/** İçerik (`.pages`) koordinatındaki (x, y) noktasının belge karşılığı; yakınlaştırma sonrası `anchorPoint` aynı noktayı yeni düzende verir. */
export function anchorAt(boxes: RenderBox[], contentW: number, x: number, y: number): Anchor {
  if (boxes.length === 0) return { page: 0, v: 0, over: 0, u: 0 };
  const j = Math.max(0, firstTrue(boxes.length, (k) => boxes[k].rowTop > y) - 1);
  const i = j > 0 && boxes[j - 1].rowTop === boxes[j].rowTop && x < contentW / 2 ? j - 1 : j, b = boxes[i]; // kitapta çift satırda eksenin solu sol sayfadır
  return { page: i, v: (Math.min(y, b.top + b.height) - b.top) / b.scale, over: Math.max(0, y - b.top - b.height) / b.scale, u: (x - contentW / 2) / b.scale };
}

export function anchorPoint(boxes: RenderBox[], contentW: number, a: Anchor): { x: number; y: number } {
  if (boxes.length === 0) return { x: contentW / 2, y: 0 };
  const b = boxes[Math.min(boxes.length - 1, a.page)];
  return { x: contentW / 2 + a.u * b.scale, y: a.over > 0 ? b.top + b.height + a.over * b.scale : b.top + a.v * b.scale };
}

export interface LayoutAt { boxes: RenderBox[]; contentW: number }
/** `left0` ve `top0`: canvas dolgusunun sayfa koordinatına ofseti; `areaW`: yan panellerin bıraktığı serbest genişlik. */
export interface ZoomView { clientH: number; areaW: number; left0: number; top0?: number }
const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

/**
 * Demir `anchor` ekranda (ax, ay)'de kalacak şekilde `next` düzeninde uygulanacak kaydırma (taşma sınırlarına kırpılmış, tam olarak
 * uygulamanın ayarlayacağı değer) ve ona uyan geçiş dönüşümleri.
 *  - `tx,ty,s`: `translate(tx,ty) scale(s)` (origin 0 0), eski düzende eski kaydırmayla görünen sayfayı demirin yeni yerine koyar (canlı önizleme);
 *  - `fx,fy`: `translate(fx,fy) scale(1/s)`, yeni düzeni eski görünümün demir konumuna oturtur (FLIP başlangıcı).
 */
export function zoomTarget(prev: LayoutAt, next: LayoutAt, anchor: Anchor, scroll: { top: number; left: number }, ax: number, ay: number, v: ZoomView) {
  const p0 = anchorPoint(prev.boxes, prev.contentW, anchor), p1 = anchorPoint(next.boxes, next.contentW, anchor);
  const i = Math.min(prev.boxes.length - 1, anchor.page);
  const s = i < 0 ? 1 : next.boxes[i].scale / prev.boxes[i].scale;
  const top0 = v.top0 ?? 0;
  const top = clamp(top0 + p1.y - ay, 0, Math.max(0, top0 + totalHeight(next.boxes) - v.clientH));
  const left = clamp(p1.x + v.left0 - ax, 0, Math.max(0, next.contentW - v.areaW));
  return {
    top, left, s,
    tx: p1.x - s * p0.x + scroll.left - left, ty: p1.y - s * p0.y + scroll.top - top,
    fx: p0.x - p1.x / s + left - scroll.left, fy: p0.y - p1.y / s + top - scroll.top,
  };
}
