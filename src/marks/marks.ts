import type { Mark, PageSizePt, PointPt, RectPt, Rgb } from "../api/core";
import { currentLang } from "../i18n";
import { HIGHLIGHT_COLORS, LINE_COLORS } from "./ColorDots";

export type MarkTool = "select" | "pen" | "highlighter" | "eraser" | "note" | "text" | "image" | "signature";
export const MARK_TOOLS: readonly MarkTool[] = ["select", "pen", "highlighter", "eraser", "note", "text", "image", "signature"];
// Kalınlık kademeleri (pt; K, kalinlik.html B): kalem İnce/Orta/Kalın, vurgulayıcı Dar/Orta/Geniş.
export const PEN_WIDTHS = [1.5, 3, 5] as const;
export const HL_WIDTHS = [10, 16, 24] as const;
// Çekirdek vurgulayıcıyı bu saydamlıkla çizer (marks_draw.rs HIGHLIGHT_OPACITY).
export const HL_OPACITY = 0.45;

// Renk indeksi: 0–3 hazır noktalar, 4 son özel renk.
export interface MarkState { open: boolean; tool: MarkTool; penColor: number; hlColor: number; penWidth: number; hlWidth: number; custom: Rgb | null }
export const initialMarkState: MarkState = { open: false, tool: "select", penColor: 1, hlColor: 3, penWidth: 1, hlWidth: 1, custom: null };

export const colorAt = (palette: readonly Rgb[], i: number, custom: Rgb | null): Rgb => (i >= palette.length && custom ? custom : palette[Math.min(i, palette.length - 1)]);
export const HIGHLIGHT_RGB: readonly Rgb[] = HIGHLIGHT_COLORS.map((c) => c.rgb);

/** Kalem ve vurgulayıcının çizim özellikleri; başka araçta null. */
export function inkSpec(s: MarkState): { color: Rgb; width: number; highlighter: boolean } | null {
  if (s.tool === "pen") return { color: colorAt(LINE_COLORS, s.penColor, s.custom), width: PEN_WIDTHS[s.penWidth], highlighter: false };
  if (s.tool === "highlighter") return { color: colorAt(HIGHLIGHT_RGB, s.hlColor, s.custom), width: HL_WIDTHS[s.hlWidth], highlighter: true };
  return null;
}
/** Fareyi yalnız o araç kullanır: metin seçilmez, bağlantı izlenmez. */
export const isDrawing = (s: Pick<MarkState, "open" | "tool">) => s.open && s.tool !== "select";

const dist2 = (p: PointPt, a: PointPt, b: PointPt) => {
  const dx = b.x - a.x, dy = b.y - a.y, l = dx * dx + dy * dy;
  const u = l === 0 ? 0 : Math.max(0, Math.min(1, ((p.x - a.x) * dx + (p.y - a.y) * dy) / l));
  return (p.x - a.x - u * dx) ** 2 + (p.y - a.y - u * dy) ** 2;
};
const ERASE_SLACK_PT = 4; // ince çizgiye de tıklanabilsin
/** Nokta, çizgilerden birine kalınlığın yarısı + pay kadar yakın mı. */
export function inkHit(strokes: PointPt[][], p: PointPt, width: number): boolean {
  const r = (width / 2 + ERASE_SLACK_PT) ** 2;
  return strokes.some((s) => (s.length === 1 ? dist2(p, s[0], s[0]) <= r : s.some((q, i) => i > 0 && dist2(p, s[i - 1], q) <= r)));
}

export const rgbToHex = ([r, g, b]: Rgb) => [r, g, b].map((v) => v.toString(16).padStart(2, "0")).join("");
export const hexToRgb = (h: string): Rgb | null => (/^[0-9a-fA-F]{6}$/.test(h) ? [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16)) as Rgb : null);
// h 0–360, s ve v 0–1
export function hsvToRgb(h: number, s: number, v: number): Rgb {
  const f = (n: number) => { const k = (n + h / 60) % 6; return v - v * s * Math.max(0, Math.min(k, 4 - k, 1)); };
  return [f(5), f(3), f(1)].map((x) => Math.round(x * 255)) as Rgb;
}
export function rgbToHsv([r, g, b]: Rgb): { h: number; s: number; v: number } {
  const [R, G, B] = [r / 255, g / 255, b / 255], mx = Math.max(R, G, B), d = mx - Math.min(R, G, B);
  const h = d === 0 ? 0 : mx === R ? ((G - B) / d + 6) % 6 : mx === G ? (B - R) / d + 2 : (R - G) / d + 4;
  return { h: h * 60, s: mx === 0 ? 0 : d / mx, v: mx };
}

/** İki çubuk yatayda (aralık payıyla) üst üste biniyor mu; biniyorsa araç çubuğu arama çubuğunun altına iner. */
export const barsOverlap = (a: { left: number; right: number }, b: { left: number; right: number }, gap = 8) => a.left < b.right + gap && b.left < a.right + gap;

// --- Nesneler: sınır kutusu, vurma, taşıma, boyutlama (ekran/sayfa pt koordinatı) ---
export interface Box { x0: number; y0: number; x1: number; y1: number }
export type Corner = "tl" | "tr" | "bl" | "br";
export const NOTE_PT = 20; // çekirdekteki not simgesi boyu
const MIN_PT = 8;
export function markBox(m: Mark): Box | null {
  switch (m.kind) {
    case "textMarkup": {
      const p = m.quads.flatMap((q) => [q.ul, q.ur, q.ll, q.lr]);
      return p.length ? { x0: Math.min(...p.map((a) => a.x)), y0: Math.min(...p.map((a) => a.y)), x1: Math.max(...p.map((a) => a.x)), y1: Math.max(...p.map((a) => a.y)) } : null;
    }
    case "ink": {
      const p = m.strokes.flat();
      return p.length ? { x0: Math.min(...p.map((a) => a.x)), y0: Math.min(...p.map((a) => a.y)), x1: Math.max(...p.map((a) => a.x)), y1: Math.max(...p.map((a) => a.y)) } : null;
    }
    case "note": return { x0: m.at.x, y0: m.at.y, x1: m.at.x + NOTE_PT, y1: m.at.y + NOTE_PT };
    default: return { x0: m.rect.x, y0: m.rect.y, x1: m.rect.x + m.rect.w, y1: m.rect.y + m.rect.h };
  }
}
/** Nokta nesneye değiyor mu: çizgide çizgiye yakınlık, ötekilerde kutu. Notlar kendi rozetiyle açılır. */
export function hitMark(m: Mark, p: PointPt): boolean {
  if (m.kind === "note") return false;
  if (m.kind === "ink") return inkHit(m.strokes, p, m.width);
  const b = markBox(m);
  return !!b && p.x >= b.x0 && p.x <= b.x1 && p.y >= b.y0 && p.y <= b.y1;
}
/** Metne bağlı işaret (vurgu, altı/üstü çizgi) ve not taşınmaz. */
export const isMovable = (m: Mark) => m.kind !== "textMarkup" && m.kind !== "note";
export const isResizable = (m: Mark) => isMovable(m);
export const keepsRatio = (m: Mark) => m.kind === "image" || m.kind === "signature" || (m.kind === "ink" && !!m.stamp); // ✓/✗ oranı korur; kalem ve vurgulayıcı serbest
export function moveMark(m: Mark, dx: number, dy: number): Mark {
  switch (m.kind) {
    case "ink": return { ...m, strokes: m.strokes.map((s) => s.map((p) => ({ x: p.x + dx, y: p.y + dy }))) };
    case "textMarkup": case "note": return m;
    default: return { ...m, rect: { ...m.rect, x: m.rect.x + dx, y: m.rect.y + dy } };
  }
}
/** Köşe (corner) dx, dy kadar çekilince kutu; karşı köşe sabit. `lock`: oran korunur. */
export function resizedBox(b: Box, corner: Corner, dx: number, dy: number, lock: boolean, page?: PageSizePt): Box {
  const w0 = b.x1 - b.x0, h0 = b.y1 - b.y0, sx = corner.endsWith("r") ? 1 : -1, sy = corner.startsWith("b") ? 1 : -1;
  let w = Math.max(MIN_PT, w0 + sx * dx), h = Math.max(MIN_PT, h0 + sy * dy);
  if (lock && w0 > 0 && h0 > 0) { let s = Math.max(w / w0, h / h0); if (page) s = Math.min(s, ((sx > 0 ? page.widthPt - b.x0 : b.x1) / w0), ((sy > 0 ? page.heightPt - b.y0 : b.y1) / h0)); w = w0 * s; h = h0 * s; } // oranlı boyutlama sayfa dışına taşmaz
  const x0 = sx > 0 ? b.x0 : b.x1 - w, y0 = sy > 0 ? b.y0 : b.y1 - h;
  return { x0, y0, x1: x0 + w, y1: y0 + h };
}
/** Nesnenin mevcut kutusunu `to` kutusuna oturtur. */
export function resizeMark(m: Mark, to: Box): Mark {
  const b = markBox(m);
  if (!b) return m;
  if (m.kind === "ink") {
    const w0 = b.x1 - b.x0, h0 = b.y1 - b.y0, fx = w0 > 0 ? (to.x1 - to.x0) / w0 : 1, fy = h0 > 0 ? (to.y1 - to.y0) / h0 : 1;
    return { ...m, strokes: m.strokes.map((s) => s.map((p) => ({ x: to.x0 + (p.x - b.x0) * fx, y: to.y0 + (p.y - b.y0) * fy }))) };
  }
  if (m.kind === "textMarkup" || m.kind === "note") return m;
  return { ...m, rect: { x: to.x0, y: to.y0, w: to.x1 - to.x0, h: to.y1 - to.y0 } };
}

/** Yerleştirilen imzanın en büyük boyutu (pt); doğal boyut daha küçükse o kalır. */
export const SIGNATURE_WIDTH_PT = 160, SIGNATURE_HEIGHT_PT = 80;
/** Görseli sayfaya sığdırır: oran korunur, doğal boyutun (`maxW`/`maxH` dahil) üstüne büyümez; merkez `c`, sayfa dışına taşmaz. */
export function fitRect(nat: { w: number; h: number }, page: PageSizePt, c: PointPt, maxW = Infinity, maxH = Infinity): RectPt {
  const s = Math.min(1, maxW / nat.w, maxH / nat.h, page.widthPt / nat.w, page.heightPt / nat.h), w = nat.w * s, h = nat.h * s;
  return { x: Math.max(0, Math.min(c.x - w / 2, page.widthPt - w)), y: Math.max(0, Math.min(c.y - h / 2, page.heightPt - h)), w, h };
}
/** Saklanan imzanın tarihi (ms → "18 Kasım 2026"). */
export const signatureDate = (ms: number) => new Date(ms).toLocaleDateString(currentLang(), { day: "numeric", month: "long", year: "numeric" });
