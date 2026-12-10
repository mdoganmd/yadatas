import { anchorAt, anchorPoint, bookGapDevicePx, contentWidth, currentPage, layoutBook, layoutPages, pageLeft, scrollTopFor, totalHeight, viewPosAt, visibleRange, zoomTarget } from "./layout";
import type { PageBox } from "./layout";
import { bookRows } from "./book";

const A4 = { widthPt: 595, heightPt: 842 }, A3L = { widthPt: 1191, heightPt: 842 };

describe("layout", () => {
  const b = layoutPages([A4, A3L, A4], 1, 1);
  it("lays out mixed page sizes", () => {
    expect(b[0]).toMatchObject({ index: 0, top: 0 });
    expect(b[0].width).toBe(793); expect(b[0].height).toBe(1123); // 793.33 × 1122.67 pt-px, piksel ızgarasına oturur
    expect(b[1].top).toBe(1123 + 16); expect(b[1].width).toBe(1588);
    expect(totalHeight(b)).toBeCloseTo(3 * 1123 + 2 * 16, 0);
    expect(layoutPages([A4], 2, 1)[0].width).toBe(1587);
    expect(layoutPages([], 1, 1)).toEqual([]);
  });
  it("computes the visible range", () => {
    expect(visibleRange(b, 0, 900)).toEqual({ first: 0, last: 0 });
    expect(visibleRange(b, 1000, 900)).toEqual({ first: 0, last: 1 });
    expect(visibleRange(b, 1e9, 900)).toEqual({ first: 2, last: 2 });
    expect(visibleRange([], 0, 900)).toEqual({ first: 0, last: -1 });
  });
  it("finds the current page", () => {
    expect(currentPage(b, 0, 900)).toBe(0);
    expect(currentPage(b, 1123 + 16 - 400, 900)).toBe(1);
  });
  it("snaps every page box to the device pixel grid and requests matching bitmap dims", () => {
    for (const dpr of [1, 1.25, 1.5]) for (const zoom of [1, 1.1, 1.75]) {
      const pages = [A4, A3L, A4], boxes = layoutPages(pages, zoom, dpr), cw = contentWidth(boxes, 1000, zoom, dpr);
      boxes.forEach((bx, i) => {
        for (const v of [bx.width, bx.height, bx.top, pageLeft(bx, cw, dpr)]) expect(Math.abs(v * dpr - Math.round(v * dpr))).toBeLessThan(1e-9);
        // çekirdeğin çıkaracağı bitmap boyutu (MuPDF: dışa yuvarlama, 0.001 payı)
        expect(Math.ceil(pages[i].widthPt * bx.scale - 0.001)).toBe(Math.round(bx.width * dpr));
        expect(Math.ceil(pages[i].heightPt * bx.scale - 0.001)).toBe(Math.round(bx.height * dpr));
      });
    }
  });
  it("centres every page on one axis, wide pages overflowing equally", () => {
    const boxes = layoutPages([A4, A3L], 1, 1), cw = contentWidth(boxes, 800, 1, 1);
    expect(cw).toBe(boxes[1].width + 32);
    const mid = (bx: PageBox) => pageLeft(bx, cw, 1) + bx.width / 2;
    expect(Math.abs(mid(boxes[0]) - mid(boxes[1]))).toBeLessThanOrEqual(0.5);
    expect(contentWidth(boxes, 5000, 1, 1)).toBe(5000);
  });
  it("computes the visible range by binary search on very long documents", () => {
    const big = layoutPages(Array(100000).fill(A4), 1, 1); const t0 = performance.now();
    for (let i = 0; i < 1000; i++) visibleRange(big, i * 5000, 900);
    expect(performance.now() - t0).toBeLessThan(200);
  });
  it("maps scroll position to a view position and back", () => {
    const b3 = layoutPages([A4, A4, A4], 1, 1), H = b3[0].height, G = 16; // kutu yüksekliği piksele oturmuş (1123)
    expect(viewPosAt(b3, 0, 900).page).toBe(1); expect(viewPosAt(b3, 0, 900).offsetFrac).toBeCloseTo(450 / H, 4);
    expect(viewPosAt(b3, 1250, 900).page).toBe(2); expect(viewPosAt(b3, 1250, 900).offsetFrac).toBeCloseTo(0.5, 3);
    expect(viewPosAt(b3, H + G / 2 - 450, 900)).toEqual({ page: 1, offsetFrac: 1 });
    expect(viewPosAt([], 0, 900)).toEqual({ page: 0, offsetFrac: 0 });
    expect(scrollTopFor(b3, { page: 2, offsetFrac: 0.5 }, 900)).toBeCloseTo(H + G + H / 2 - 450, 1);
    expect(scrollTopFor(b3, { page: 1, offsetFrac: 0 }, 900)).toBe(0);
    expect(scrollTopFor(b3, { page: 99, offsetFrac: 0.5 }, 900)).toBeCloseTo(2 * (H + G) + H / 2 - 450, 1);
    for (const top of [0, 777, 1250, 2000]) expect(scrollTopFor(b3, viewPosAt(b3, top, 900), 900)).toBeCloseTo(top, 1);
  });
  it("keeps the document point under the anchor across zooms (mixed sizes, dpr 1.25)", () => {
    const pages = [A3L, A4, A4, A3L, A4];
    const at = (z: number) => { const bx = layoutPages(pages, z, 1.25); return { bx, cw: contentWidth(bx, 900, z, 1.25) }; };
    for (const [z0, z1] of [[1, 1.5], [1.5, 0.75], [1, 1.1], [0.5, 2], [2, 1]]) {
      const a = at(z0), b = at(z1);
      for (let i = 0; i < pages.length; i++) for (const [fx, fy] of [[0.1, 0.1], [0.5, 0.5], [0.9, 0.3], [0.3, 0.8]]) {
        const bx = a.bx[i], x = a.cw / 2 + (fx - 0.5) * bx.width, y = bx.top + fy * bx.height;
        const p = anchorPoint(b.bx, b.cw, anchorAt(a.bx, a.cw, x, y));
        const k = b.bx[i].scale / bx.scale; // gerçek sayfa noktası: aynı pt, yeni ölçek
        expect(Math.abs(p.y - (b.bx[i].top + (y - bx.top) * k))).toBeLessThan(1);
        expect(Math.abs(p.x - (b.cw / 2 + (x - a.cw / 2) * (b.bx[0].width / a.bx[0].width)))).toBeLessThan(1);
      }
    }
  });
  it("keeps a point in the gap between pages at the same distance below the page", () => {
    const a = layoutPages([A4, A4], 1, 1), b = layoutPages([A4, A4], 3, 1);
    const y = a[0].top + a[0].height + 5, k = b[0].scale / a[0].scale; // boşluk yakınlaştırmayla ölçeklenir
    expect(Math.abs(anchorPoint(b, 1000, anchorAt(a, 1000, 500, y)).y - (b[0].top + b[0].height + 5 * k))).toBeLessThan(1e-6);
  });
  it("scales the page gap and side margin with zoom", () => {
    for (const [z, g] of [[0.25, 4], [0.5, 8], [1, 16], [2, 32], [3, 48], [4, 64]]) {
      const bx = layoutPages([A4, A4], z, 1);
      expect(bx[1].top - bx[0].top - bx[0].height).toBe(g);
      expect(contentWidth(bx, 0, z, 1)).toBe(bx[0].width + 2 * g);
    }
  });
  it("preview and committed layout agree for pages far from the anchor (within 1.5 px)", () => {
    const pages = Array(8).fill(A4), areaW = 900, view = { clientH: 700, areaW, left0: 20 };
    const at = (z: number) => { const bx = layoutPages(pages, z, 1); return { boxes: bx, contentW: contentWidth(bx, areaW, z, 1) }; };
    for (const [z0, z1] of [[0.75, 1.5], [1.5, 3], [1.5, 0.75]]) { // sayfa genişliği tam piksel: yuvarlama farkı karışmasın
      const a = at(z0), b = at(z1), scroll = { top: a.boxes[1].top, left: 0 };
      const anchor = anchorAt(a.boxes, a.contentW, 400, scroll.top + 100), t = zoomTarget(a, b, anchor, scroll, 400, 100, view);
      for (const j of [3, 4, 5, 6]) {
        const preview = t.s * a.boxes[j].top + t.ty - scroll.top, commit = b.boxes[j].top - t.top;
        expect(Math.abs(preview - commit)).toBeLessThan(1.5);
      }
    }
  });
  it("handles an empty document", () => {
    expect(anchorPoint([], 800, anchorAt([], 800, 10, 10))).toEqual({ x: 400, y: 0 });
  });
  describe("zoomTarget", () => {
    const pages = [A3L, A4, A4, A3L, A4], areaW = 900, clientH = 700, left0 = 20;
    const at = (z: number) => { const bx = layoutPages(pages, z, 1.25); return { boxes: bx, contentW: contentWidth(bx, areaW, z, 1.25) }; };
    const view = { clientH, areaW, left0 };
    const run = (z0: number, z1: number, scroll: { top: number; left: number }, ax: number, ay: number) => {
      const a = at(z0), b = at(z1), anchor = anchorAt(a.boxes, a.contentW, scroll.left + ax - left0, scroll.top + ay);
      return { a, b, anchor, t: zoomTarget(a, b, anchor, scroll, ax, ay, view) };
    };
    it("preview and commit put the anchor on the same screen point (screen = coord + left0 - scroll)", () => {
      for (const [z0, z1, top, left, ay] of [[1, 1.5, 2000, 100, 300], [1.5, 0.75, 3000, 400, 100], [1, 1.1, 0, 0, 0], [0.5, 2, 800, 0, 650]]) {
        const { a, b, anchor, t } = run(z0, z1, { top, left }, 400, ay);
        const p0 = anchorPoint(a.boxes, a.contentW, anchor), p1 = anchorPoint(b.boxes, b.contentW, anchor);
        expect(t.s * p0.x + t.tx + left0 - left).toBeCloseTo(p1.x + left0 - t.left, 6);
        expect(t.s * p0.y + t.ty - top).toBeCloseTo(p1.y - t.top, 6);
        // FLIP start: the new layout under the start transform shows the anchor where the old view had it
        expect(p1.x / t.s + t.fx + left0 - t.left).toBeCloseTo(p0.x + left0 - left, 6);
        expect(p1.y / t.s + t.fy - t.top).toBeCloseTo(p0.y - top, 6);
      }
    });
    it("holds the anchor on the cursor when nothing clamps", () => {
      const { b, anchor, t } = run(1, 1.5, { top: 3000, left: 200 }, 400, 300);
      const p1 = anchorPoint(b.boxes, b.contentW, anchor);
      expect(t.top).toBeCloseTo(p1.y - 300, 6);
      expect(t.left).toBeCloseTo(p1.x + left0 - 400, 6);
    });
    it("clamps at the top, at the bottom, and centres (scrollLeft 0) when the content fits the width", () => {
      expect(run(1.5, 1, { top: 100, left: 0 }, 400, 300).t.top).toBe(0);
      const z = run(1, 0.25, { top: 1e6, left: 0 }, 400, 300);
      expect(z.t.top).toBeCloseTo(Math.max(0, totalHeight(z.b.boxes) - clientH), 6);
      const fit = run(1.5, 0.5, { top: 1000, left: 300 }, 400, 300);
      expect(fit.b.contentW).toBe(areaW);
      expect(fit.t.left).toBe(0);
      const wide = run(0.5, 2, { top: 1000, left: 0 }, 400, 300);
      expect(wide.t.left).toBeLessThanOrEqual(wide.b.contentW - areaW);
      expect(wide.t.left).toBeGreaterThan(0);
    });
  });
});

// --- 3C-4: tek sütun eşdeğerliği (eski işlevlerin satır içi kopyaları) ve kitap düzeni ---
const rng = (seed: number) => () => (seed = (seed * 1664525 + 1013904223) >>> 0) / 2 ** 32;
const randPages = (n: number) => { const r = rng(7); return Array.from({ length: n }, () => ({ widthPt: 300 + Math.floor(r() * 700), heightPt: 300 + Math.floor(r() * 700) })); };
const oldLayout = (pages: { widthPt: number; heightPt: number }[], zoom: number, dpr: number) => {
  let topDev = 0; const gapDev = Math.round(16 * zoom * dpr);
  return pages.map((p, index) => {
    const wDev = Math.max(1, Math.round(p.widthPt * (96 / 72) * zoom * dpr)), scale = wDev / p.widthPt, hDev = Math.ceil(p.heightPt * scale - 0.001);
    const box = { index, top: topDev / dpr, width: wDev / dpr, height: hDev / dpr, scale }; topDev += hDev + gapDev; return box;
  });
};
const oldAnchorAt = (boxes: { top: number; height: number; scale: number }[], cw: number, x: number, y: number) => {
  let lo = 0, hi = boxes.length; while (lo < hi) { const m = (lo + hi) >> 1; if (boxes[m].top > y) hi = m; else lo = m + 1; }
  const i = Math.max(0, lo - 1), b = boxes[i];
  return { page: i, v: (Math.min(y, b.top + b.height) - b.top) / b.scale, over: Math.max(0, y - b.top - b.height) / b.scale, u: (x - cw / 2) / b.scale };
};
const oldAnchorPoint = (boxes: { top: number; height: number; scale: number }[], cw: number, a: { page: number; v: number; over: number; u: number }) => {
  const b = boxes[Math.min(boxes.length - 1, a.page)];
  return { x: cw / 2 + a.u * b.scale, y: a.over > 0 ? b.top + b.height + a.over * b.scale : b.top + a.v * b.scale };
};
const oldLeft = (width: number, cw: number, dpr: number) => Math.round(((cw - width) / 2) * dpr) / dpr;
const oldVisible = (b: PageBox[], st: number, vh: number) => {
  const n = b.length, ft = (p: (i: number) => boolean) => { let lo = 0, hi = n; while (lo < hi) { const m = (lo + hi) >> 1; if (p(m)) hi = m; else lo = m + 1; } return lo; };
  const first = Math.min(n - 1, ft((i) => b[i].top + b[i].height > st));
  return { first, last: Math.max(first, ft((i) => b[i].top >= st + vh) - 1) };
};
const oldCurrent = (b: PageBox[], st: number, vh: number) => {
  let lo = 0, hi = b.length; const mid = st + vh / 2;
  while (lo < hi) { const m = (lo + hi) >> 1; if (b[m].top > mid) hi = m; else lo = m + 1; }
  return Math.max(0, lo - 1);
};

describe("single column equivalence", () => {
  it("keeps every old result", () => {
    const pages = randPages(50);
    for (const zoom of [0.5, 1, 1.37, 2]) for (const dpr of [1, 1.25, 1.5]) {
      const bx = layoutPages(pages, zoom, dpr), cw = contentWidth(bx, 900, zoom, dpr);
      expect(bx.map(({ index, top, width, height, scale }) => ({ index, top, width, height, scale }))).toEqual(oldLayout(pages, zoom, dpr));
      const margin = Math.round(16 * zoom * dpr) / dpr;
      expect(cw).toBe(Math.max(Math.max(...bx.map((b) => b.width)) + 2 * margin, 900));
      bx.forEach((b) => { expect(b.rowTop).toBe(b.top); expect(b.rowH).toBe(b.height); expect(pageLeft(b, cw, dpr)).toBe(oldLeft(b.width, cw, dpr)); });
      for (const st of [0, 333, 5000, 1e5, 1e9]) {
        expect(visibleRange(bx, st, 800)).toEqual(oldVisible(bx, st, 800));
        expect(currentPage(bx, st, 800)).toBe(oldCurrent(bx, st, 800));
        const vp = viewPosAt(bx, st, 800), i = oldCurrent(bx, st, 800), b = bx[i];
        expect(vp).toEqual({ page: i + 1, offsetFrac: Math.min(1, Math.max(0, (st + 400 - b.top) / b.height)) });
        expect(scrollTopFor(bx, vp, 800)).toBe(Math.max(0, b.top + vp.offsetFrac * b.height - 400));
        const a = anchorAt(bx, cw, 123, st);
        expect(a).toEqual(oldAnchorAt(bx, cw, 123, st));
        expect(anchorPoint(bx, cw, a)).toEqual(oldAnchorPoint(bx, cw, a));
      }
    }
  });
});

describe("layoutBook", () => {
  const pages = randPages(50);
  it("snaps to the device pixel grid and joins pairs on the axis", () => {
    const sets: [typeof pages, number][] = [[pages, 0.5], [pages, 1], [pages, 1.37], [Array(9).fill(A4), 0.5]]; // küçük sayfa: contentW === areaW
    for (const [ps, zoom] of sets) for (const dpr of [1, 1.25, 1.5]) for (const areaW of [900, 604, 902, 1353, 5001]) {
      const bx = layoutBook(ps, zoom, dpr, true), cw = contentWidth(bx, areaW, zoom, dpr);
      const g = (v: number) => Math.abs(v * dpr - Math.round(v * dpr));
      bx.forEach((b) => { for (const v of [b.top, pageLeft(b, cw, dpr), b.width, b.height]) expect(g(v)).toBeLessThan(1e-6); });
      bookRows(ps, true).filter((r) => r.length === 2).forEach(([l, r]) => {
        expect(Math.round((pageLeft(bx[l], cw, dpr) + bx[l].width) * dpr)).toBe(Math.round(pageLeft(bx[r], cw, dpr) * dpr));
      });
    }
  });
  it("places single pages, pairs and landscape per the row rules, vertically centred", () => {
    const dpr = 1.5, tall = { widthPt: 595, heightPt: 1000 }, ps = [A4, A4, tall, A3L, A4];
    const bx = layoutBook(ps, 1, dpr, true); // [[0],[1,2],[3],[4]]
    expect(bx[0].dx).toBe(0);
    expect(bx[1].dx).toBe(-bx[1].width); expect(bx[2].dx).toBe(0);
    expect(bx[3].dx).toBe(-Math.floor(Math.round(bx[3].width * dpr) / 2) / dpr);
    expect(bx[4].dx).toBe(-bx[4].width);
    expect(bx[2].rowH).toBe(Math.max(bx[1].height, bx[2].height)); expect(bx[1].rowH).toBe(bx[2].rowH);
    expect(bx[1].top).toBeGreaterThan(bx[1].rowTop); expect(bx[2].top).toBe(bx[2].rowTop);
    expect(Math.abs((bx[1].top - bx[1].rowTop) * dpr - Math.round((bx[1].top - bx[1].rowTop) * dpr))).toBeLessThan(1e-6);
  });
  it("visible range of a 300 page book covers at most two rows", () => {
    const bx = layoutBook(Array(300).fill(A4), 1, 1, true), rowH = bx[1].rowH;
    for (const st of [0, 5000, 50000, 99999]) {
      const { first, last } = visibleRange(bx, st, rowH);
      expect(last - first + 1).toBeLessThanOrEqual(4);
    }
  });
  it("current page is the left page of the row at the window middle", () => {
    const bx = layoutBook([A4, A4, A4, A4, A4], 1, 1, true); // [[0],[1,2],[3,4]]
    expect(currentPage(bx, bx[1].rowTop - 400 + bx[1].rowH / 2, 800)).toBe(1);
    expect(totalHeight(bx)).toBe(bx[3].rowTop + bx[3].rowH);
  });
  it("book: anchorAt picks the right page of a pair by the axis and survives a zoom change", () => {
    const ps = [A4, A4, A4, A4, A4], at = (z: number) => { const bx = layoutBook(ps, z, 1, true); return { bx, cw: contentWidth(bx, 3000, z, 1) }; };
    const a = at(1), b = at(1.5), r = a.bx[2], x = a.cw / 2 + r.width * 0.4, y = r.top + r.height * 0.3;
    const anchor = anchorAt(a.bx, a.cw, x, y);
    expect(anchor.page).toBe(2);
    expect(anchorAt(a.bx, a.cw, a.cw / 2 - r.width * 0.4, y).page).toBe(1);
    const p = anchorPoint(b.bx, b.cw, anchor), k = b.bx[2].scale / r.scale;
    expect(Math.abs(p.x - (b.cw / 2 + (x - a.cw / 2) * k))).toBeLessThanOrEqual(1);
    expect(Math.abs(p.y - (b.bx[2].top + (y - r.top) * k))).toBeLessThanOrEqual(1);
  });
  it("book: a point in the vertical margin of the shorter page of a pair keeps its place across zooms (dpr 1 and 1.25)", () => {
    const ps = [A4, A4, { widthPt: 595, heightPt: 700 }];
    for (const dpr of [1, 1.25]) {
      const at = (z: number) => { const bx = layoutBook(ps, z, dpr, true); return { bx, cw: contentWidth(bx, 3000, z, dpr) }; };
      const a = at(1), b = at(1.7), r = a.bx[2], x = a.cw / 2 + r.width * 0.5, y = r.rowTop + 5; // kısa sağ sayfanın üstündeki boşluk
      expect(y).toBeLessThan(r.top);
      const anchor = anchorAt(a.bx, a.cw, x, y);
      expect(anchor.page).toBe(2);
      const p = anchorPoint(b.bx, b.cw, anchor), k = b.bx[2].scale / r.scale;
      expect(Math.abs(p.y - (b.bx[2].top + (y - r.top) * k))).toBeLessThanOrEqual(1);
      expect(Math.abs(p.x - (b.cw / 2 + (x - a.cw / 2) * k))).toBeLessThanOrEqual(1);
    }
  });
});

describe("layoutBook gapped", () => {
  const near = (a: number, b: number) => expect(a).toBeCloseTo(b, 9);
  it("gapped pair splits gap around the axis", () => {
    for (const dpr of [1, 1.25, 1.5]) for (const zoom of [0.5, 1, 1.37]) {
      const bx = layoutBook([A4, A4, A4], zoom, dpr, true, true), g = bookGapDevicePx(zoom, dpr); // [[0],[1,2]]
      near(bx[1].dx!, -bx[1].width - Math.floor(g / 2) / dpr);
      near(bx[2].dx!, (g - Math.floor(g / 2)) / dpr);
      near((bx[2].dx! - (bx[1].dx! + bx[1].width)) * dpr, g); // iki sayfanın arası tam g cihaz pikseli
    }
  });
  it("gapped cover aligns with right pages", () => {
    const bx = layoutBook([A4, A4, A4], 1, 1.25, true, true);
    expect(bx[0].dx).toBe(bx[2].dx);
  });
  it("gapped lone last page", () => {
    const dpr = 1.25, bx = layoutBook([A4, A4, A4, A3L], 1, dpr, false, true), g = bookGapDevicePx(1, dpr); // [[0,1],[2],[3 yatay]]
    near(bx[2].dx!, -bx[2].width - Math.floor(g / 2) / dpr);
    expect(bx[3].dx).toBe(layoutBook([A4, A4, A4, A3L], 1, dpr, false, false)[3].dx); // ortalı satıra boşluk eklenmez
  });
  it("joined unchanged", () => {
    const ps = randPages(30);
    for (const dpr of [1, 1.25, 1.5]) for (const ca of [true, false]) expect(layoutBook(ps, 1.1, dpr, ca, false)).toEqual(layoutBook(ps, 1.1, dpr, ca));
    expect(layoutBook([A4, A4, A4], 1, 1, true)[1].dx).toBe(-layoutBook([A4, A4, A4], 1, 1, true)[1].width);
  });
  it("contentWidth grows with the gap", () => {
    const j = layoutBook([A4, A4, A4], 1, 1, true), g = layoutBook([A4, A4, A4], 1, 1, true, true);
    const bg = bookGapDevicePx(1, 1);
    expect(contentWidth(g, 0, 1, 1) - contentWidth(j, 0, 1, 1)).toBeCloseTo(2 * (bg - Math.floor(bg / 2)), 9); // eksenin sağ yanı hi = bg - floor(bg/2) kadar açılır, iki yan
  });
});
