// İmza görselini çerçeveleme (Görsel sekmesi): mürekkebi bulma, çerçeve ↔ görsel eşlemesi, kırpma dikdörtgeni.
// Hesaplar 512 px'lik önizleme pikselleri üzerinde yapılır; çekirdeğe giden kırpma görselin tamamına göre ORAN (0–1) olarak gider.

import type { Crop } from "../api/core";
export type { Crop };
export interface Box { x0: number; y0: number; x1: number; y1: number }
/** Görünüm: önizleme pikselinde çerçevenin ortasına gelen nokta (cx, cy) ve yakınlaştırma çarpanı (1 = tüm görsel sahneye sığar). */
export interface View { cx: number; cy: number; zoom: number }
export interface Geo { imgW: number; imgH: number; stageW: number; stageH: number; frameW: number; frameH: number }

export const MAX_ZOOM = 8;
const MARGIN = 0.12; // mürekkep kutusunun her kenarına eklenen pay (kutu boyunun oranı)

/** Sahneye sığdırma ölçeği (piksel/önizleme pikseli). */
export const baseScale = (g: Geo) => Math.min(g.stageW / g.imgW, g.stageH / g.imgH);
export const scaleOf = (g: Geo, v: View) => baseScale(g) * v.zoom;

/** Koyu (mürekkep) piksellerin sınırlayıcı kutusu; kâğıt zemini yok sayılır. Mürekkep yoksa null. Saydam pikseller beyaz sayılır. */
export function inkBox(rgba: ArrayLike<number>, w: number, h: number): Box | null {
  const luma = new Float32Array(w * h);
  const hist = new Uint32Array(256);
  for (let i = 0; i < w * h; i++) {
    const a = rgba[i * 4 + 3] / 255;
    const l = (0.299 * rgba[i * 4] + 0.587 * rgba[i * 4 + 1] + 0.114 * rgba[i * 4 + 2]) * a + 255 * (1 - a);
    luma[i] = l;
    hist[Math.min(255, Math.round(l))]++;
  }
  // Zemin parlaklığı: en parlak %20'lik dilimin başlangıcı (kâğıt görselin çoğunu kaplar).
  let acc = 0, bg = 255;
  for (let v = 255; v >= 0; v--) { acc += hist[v]; if (acc >= w * h * 0.2) { bg = v; break; } }
  if (bg < 60) return null; // tamamen koyu görsel: zemin ayırt edilemez
  const limit = bg * 0.5; // kâğıttaki gri baskı yazı (ör. "İmza:") mürekkep sayılmaz
  const isInk = (x: number, y: number) => luma[y * w + x] < limit;
  // Satır/sütun ancak "tam koyu" değilse (masa, gölge, kenar) ve en az 2 koyu piksel içeriyorsa mürekkebe aittir; üç turda daralır.
  let rowOk = new Uint8Array(h).fill(1), colOk = new Uint8Array(w).fill(1);
  for (let pass = 0; pass < 3; pass++) {
    const rows = new Uint32Array(h), cols = new Uint32Array(w);
    for (let y = 0; y < h; y++) if (rowOk[y]) for (let x = 0; x < w; x++) if (colOk[x] && isInk(x, y)) { rows[y]++; cols[x]++; }
    rowOk = rowOk.map((v, y) => (v && rows[y] >= 2 && rows[y] <= w * 0.5 ? 1 : 0)) as Uint8Array<ArrayBuffer>;
    colOk = colOk.map((v, x) => (v && cols[x] >= 2 && cols[x] <= h * 0.5 ? 1 : 0)) as Uint8Array<ArrayBuffer>;
  }
  const span = (ok: Uint8Array) => {
    const a = ok.indexOf(1), b = ok.lastIndexOf(1);
    return a < 0 ? null : ([a, b + 1] as const);
  };
  const xs = span(colOk), ys = span(rowOk);
  return xs && ys ? { x0: xs[0], y0: ys[0], x1: xs[1], y1: ys[1] } : null;
}

/** Mürekkep kutusunu (pay ile) çerçeveye sığdıran görünüm. */
export function fitInk(box: Box, g: Geo): View {
  const bw = (box.x1 - box.x0) * (1 + 2 * MARGIN), bh = (box.y1 - box.y0) * (1 + 2 * MARGIN);
  const s = Math.min(g.frameW / bw, g.frameH / bh);
  return clampView({ cx: (box.x0 + box.x1) / 2, cy: (box.y0 + box.y1) / 2, zoom: s / baseScale(g) }, g);
}

/** En küçük yakınlaştırma: görselin tamamı çerçeveye sığar (dar/yatay kırpılmış imza da tam görünsün). */
export const minZoom = (g: Geo) => Math.min(g.frameW / g.imgW, g.frameH / g.imgH) / baseScale(g);

/** Yakınlaştırmayı sınırlar; çerçeve görselden taşmaz (eksende görsel çerçeveden küçükse ortalanır). */
export function clampView(v: View, g: Geo): View {
  const zoom = Math.min(MAX_ZOOM, Math.max(minZoom(g), v.zoom)), s = baseScale(g) * zoom;
  const axis = (c: number, img: number, frame: number) => {
    const half = frame / 2 / s;
    return 2 * half >= img ? img / 2 : Math.min(img - half, Math.max(half, c));
  };
  return { zoom, cx: axis(v.cx, g.imgW, g.frameW), cy: axis(v.cy, g.imgH, g.frameH) };
}

/** Çerçevenin kapladığı önizleme alanı, görsel sınırlarına kırpılmış (önizleme pikseli). */
export function frameBox(v: View, g: Geo): Box {
  const s = scaleOf(g, v), hw = g.frameW / 2 / s, hh = g.frameH / 2 / s;
  return { x0: Math.max(0, v.cx - hw), y0: Math.max(0, v.cy - hh), x1: Math.min(g.imgW, v.cx + hw), y1: Math.min(g.imgH, v.cy + hh) };
}

/** Önizleme kutusunu kaynak görselin tamamına oranlı kırpmaya çevirir; görsel sınırlarına sıkıştırılır. */
export function cropOf(b: Box, imgW: number, imgH: number): Crop | null {
  const x0 = Math.min(1, Math.max(0, b.x0 / imgW)), x1 = Math.min(1, Math.max(0, b.x1 / imgW));
  const y0 = Math.min(1, Math.max(0, b.y0 / imgH)), y1 = Math.min(1, Math.max(0, b.y1 / imgH));
  return x1 - x0 > 0 && y1 - y0 > 0 ? { x: x0, y: y0, w: x1 - x0, h: y1 - y0 } : null;
}
