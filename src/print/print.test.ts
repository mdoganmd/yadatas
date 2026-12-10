import { expect, it } from "vitest";
import { defaultOrientation, landscapeFor, placeOnPaper, printPages, sheetLandscape, sheetLayout, type PerSheet } from "./print";

it("printPages all/current/odd/even", () => {
  expect(printPages("all", "", 2, 4)).toEqual({ ok: true, pages: [0, 1, 2, 3] });
  expect(printPages("current", "", 2, 4)).toEqual({ ok: true, pages: [1] });
  expect(printPages("odd", "", 2, 4)).toEqual({ ok: true, pages: [0, 2] });
  expect(printPages("even", "", 2, 4)).toEqual({ ok: true, pages: [1, 3] });
  expect(printPages("even", "", 1, 1)).toEqual({ ok: true, pages: [] });
});
it('range "1-3, 7" of 40', () => {
  expect(printPages("range", "1-3, 7", 1, 40)).toEqual({ ok: true, pages: [0, 1, 2, 6] });
});
it("range errors pass through with the bad part", () => {
  expect(printPages("range", "1-3, 41", 1, 40)).toEqual({ ok: false, error: "outOfRange", at: "41" });
  expect(printPages("range", "2-1", 1, 40)).toEqual({ ok: false, error: "reversed", at: "2-1" });
});
it("placeOnPaper same examples as the Rust place tests", () => {
  // Rust A4: 2480 × 3508 at 300 dpi; convert points back to pixels for comparison.
  const paper = { widthPt: 2480 * 72 / 300, heightPt: 3508 * 72 / 300, printable: { x: 0, y: 0, w: 2480 * 72 / 300, h: 3508 * 72 / 300 } };
  const place = (w: number, h: number, scale: Parameters<typeof placeOnPaper>[3]) => {
    const r = placeOnPaper({ widthPt: w, heightPt: h }, paper, false, scale);
    return [r.x, r.y, r.w, r.h].map((v) => Math.round(v * 300 / 72));
  };
  expect(place(100, 100, "fit")).toEqual([0, 514, 2480, 2480]);
  const a4 = place(595, 842, "fit");
  expect(Math.abs(a4[0])).toBeLessThanOrEqual(2); expect(Math.abs(a4[1])).toBeLessThanOrEqual(2);
  expect(Math.abs(a4[2] - 2480)).toBeLessThanOrEqual(8); expect(Math.abs(a4[3] - 3508)).toBeLessThanOrEqual(8);
  expect(place(72, 144, "actual")).toEqual([0, 0, 300, 600]);
  expect(place(1000, 1000, "actual")).toEqual([0, 0, 4167, 4167]);
  expect(place(72, 144, { percent: 50 })).toEqual([0, 0, 150, 300]);
  expect(placeOnPaper({ widthPt: 595, heightPt: 842 }, paper, true, "fit").paperW).toBe(paper.heightPt);
});

it("landscapeFor mirrors the Rust landscape_for tests", () => {
  expect(landscapeFor({ widthPt: 842, heightPt: 595 }, "auto")).toBe(true);
  expect(landscapeFor({ widthPt: 10, heightPt: 20 }, "landscape")).toBe(true);
  expect(landscapeFor({ widthPt: 842, heightPt: 595 }, "portrait")).toBe(false);
  expect(landscapeFor({ widthPt: 595, heightPt: 842 }, "auto")).toBe(false);
  expect(landscapeFor({ widthPt: 500, heightPt: 500 }, "auto")).toBe(false);
});

// Same tables as the Rust nup tests (72 dpi, so px = pt): 596 × 840 paper, 6 pt gap.
const sheet = { widthPt: 596, heightPt: 840, printable: { x: 0, y: 0, w: 596, h: 840 } };
const rects = (n: PerSheet, landscape: boolean) => sheetLayout(sheet, n, landscape, [], "fit").cells.map((r) => [r.x, r.y, r.w, r.h]);
it("sheetLayout cells equal the Rust nup_cells table", () => {
  expect(rects(2, false)).toEqual([[0, 0, 295, 840], [301, 0, 295, 840]]);
  expect(rects(4, false)).toEqual([[0, 0, 295, 417], [301, 0, 295, 417], [0, 423, 295, 417], [301, 423, 295, 417]]);
  expect(rects(6, false)).toEqual([[0, 0, 295, 276], [301, 0, 295, 276], [0, 282, 295, 276], [301, 282, 295, 276], [0, 564, 295, 276], [301, 564, 295, 276]]);
  expect(rects(6, true)).toEqual([[0, 0, 276, 295], [282, 0, 276, 295], [564, 0, 276, 295], [0, 301, 276, 295], [282, 301, 276, 295], [564, 301, 276, 295]]);
  expect(rects(2, true)).toEqual([[0, 0, 417, 596], [423, 0, 417, 596]]);
});
it("sheetLayout fits pages in cells, centred horizontally and top-aligned, like place_in_sheet", () => {
  const l = sheetLayout(sheet, 2, false, [{ widthPt: 295, heightPt: 420 }, { widthPt: 295, heightPt: 420 }], "actual");
  expect(l.items.map((r) => [r.x, r.y, r.w, r.h])).toEqual([[0, 0, 295, 420], [301, 0, 295, 420]]);
  expect(sheetLayout(sheet, 2, false, [{ widthPt: 99, heightPt: 840 }], "fit").items.map((r) => [r.x, r.y, r.w, r.h])).toEqual([[98, 0, 99, 840]]);
  expect([l.paperW, l.paperH]).toEqual([596, 840]);
  // Fewer pages than cells: only the pages given are placed (last sheet).
  expect(sheetLayout(sheet, 4, false, [{ widthPt: 295, heightPt: 417 }], "fit").items).toHaveLength(1);
  // One per sheet keeps the scale rule and the printable clip.
  const one = sheetLayout({ ...sheet, printable: { x: 10, y: 20, w: 500, h: 700 } }, 1, true, [{ widthPt: 100, heightPt: 100 }], { percent: 50 });
  expect(one.items).toEqual([{ x: 20, y: 10, w: 50, h: 50 }]);
  expect(one.clip).toEqual({ x: 20, y: 10, w: 700, h: 500 });
});
it("sheetLandscape and defaultOrientation mirror the Rust rule", () => {
  const tall = { widthPt: 595, heightPt: 842 }, wide = { widthPt: 842, heightPt: 595 };
  expect(sheetLandscape(1, wide, "auto")).toBe(true); expect(sheetLandscape(1, tall, "auto")).toBe(false);
  expect(sheetLandscape(2, tall, "auto")).toBe(true); expect(sheetLandscape(6, tall, "auto")).toBe(true);
  expect(sheetLandscape(4, wide, "auto")).toBe(false);
  expect(sheetLandscape(2, wide, "portrait")).toBe(false); expect(sheetLandscape(4, tall, "landscape")).toBe(true);
  expect([1, 2, 4, 6].map((n) => defaultOrientation(n as PerSheet))).toEqual(["auto", "landscape", "portrait", "landscape"]);
});
