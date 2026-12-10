import type { PageSizePt, PaperInfo, PrintRequest } from "../api/core";
import { parseRanges, type RangeResult } from "../tools/ranges";

export type PageMode = "all" | "current" | "range" | "odd" | "even";
export type PrintScale = PrintRequest["scale"];
type RangeError = Extract<RangeResult, { ok: false }>["error"];

export function printPages(mode: PageMode, rangeText: string, current: number, pageCount: number): { ok: true; pages: number[] } | { ok: false; error: RangeError; at: string } {
  if (mode === "range") {
    const r = parseRanges(rangeText, pageCount);
    return r.ok ? { ok: true, pages: r.parts.flat() } : r;
  }
  const pages = Array.from({ length: pageCount }, (_, i) => i);
  return { ok: true, pages: pages.filter((p) => mode === "all" || (mode === "current" ? p === current - 1 : mode === "odd" ? p % 2 === 0 : p % 2 === 1)) };
}

type Rect = { x: number; y: number; w: number; h: number };
export type PerSheet = 1 | 2 | 4 | 6;
export const PER_SHEET: PerSheet[] = [1, 2, 4, 6];
const NUP_GAP_PT = 6; // same as Rust NUP_GAP_PT

/** Paper as printed in the chosen orientation, and its printable area in that orientation. */
function oriented(paper: PaperInfo, landscape: boolean) {
  const swap = (paper.widthPt > paper.heightPt) !== landscape;
  const r = paper.printable;
  return { paperW: swap ? paper.heightPt : paper.widthPt, paperH: swap ? paper.widthPt : paper.heightPt, area: swap ? { x: r.y, y: r.x, w: r.h, h: r.w } : r };
}

/** Fit centers in the printable area; actual/percent start at its top left, without rotating the page. */
export function placeOnPaper(page: PageSizePt, paper: PaperInfo, landscape: boolean, scale: PrintScale) {
  const { paperW, paperH, area } = oriented(paper, landscape);
  const k = scale === "fit" ? Math.min(area.w / page.widthPt, area.h / page.heightPt) : scale === "actual" ? 1 : scale.percent / 100;
  const w = page.widthPt * k, h = page.heightPt * k;
  return { paperW, paperH, x: area.x + (scale === "fit" ? (area.w - w) / 2 : 0), y: area.y + (scale === "fit" ? (area.h - h) / 2 : 0), w, h };
}

/** Same rule as Rust `nup_grid`: [columns, rows]. */
const nupGrid = (n: PerSheet, landscape: boolean): [number, number] => n === 2 ? [2, 1] : n === 4 ? [2, 2] : n === 6 ? (landscape ? [3, 2] : [2, 3]) : [1, 1];

/**
 * One sheet as printed (same numbers as Rust `nup_cells` / `place_in_sheet`): the paper, the printable clip,
 * the grid cells and where each page of the sheet goes. With one page per sheet `scale` applies; with more,
 * every page is fitted to its cell, centred horizontally and top-aligned.
 */
export function sheetLayout(paper: PaperInfo, n: PerSheet, landscape: boolean, pages: PageSizePt[], scale: PrintScale) {
  const { paperW, paperH, area } = oriented(paper, landscape);
  if (n === 1) {
    const p = pages.length ? placeOnPaper(pages[0], paper, landscape, scale) : null;
    return { paperW, paperH, clip: area, cells: [area], items: p ? [{ x: p.x, y: p.y, w: p.w, h: p.h }] : [] };
  }
  const [cols, rows] = nupGrid(n, landscape);
  const w = Math.floor((area.w - NUP_GAP_PT * (cols - 1)) / cols), h = Math.floor((area.h - NUP_GAP_PT * (rows - 1)) / rows);
  const cells: Rect[] = Array.from({ length: cols * rows }, (_, i) => ({ x: area.x + (i % cols) * (w + NUP_GAP_PT), y: area.y + Math.floor(i / cols) * (h + NUP_GAP_PT), w, h }));
  const items = pages.map((page, i) => {
    const c = cells[i], k = Math.min(c.w / page.widthPt, c.h / page.heightPt), pw = page.widthPt * k, ph = page.heightPt * k;
    return { x: c.x + (c.w - pw) / 2, y: c.y, w: pw, h: ph };
  });
  return { paperW, paperH, clip: area, cells, items };
}

/** Orientation the dialog picks when pages per sheet changes (the user may change it afterwards). */
export const defaultOrientation = (n: PerSheet): PrintRequest["orientation"] => n === 1 ? "auto" : n === 4 ? "portrait" : "landscape";

/** Same rule as Rust `landscape_for`: auto follows the page's own shape. */
export const landscapeFor = (page: PageSizePt, o: PrintRequest["orientation"]) => o === "auto" ? page.widthPt > page.heightPt : o === "landscape";

/** Same rule as Rust `sheet_landscape`: with several pages per sheet "auto" is the suggested orientation (2 and 6 landscape, 4 portrait). */
export const sheetLandscape = (n: PerSheet, first: PageSizePt, o: PrintRequest["orientation"]) => n > 1 && o === "auto" ? n !== 4 : landscapeFor(first, o);
