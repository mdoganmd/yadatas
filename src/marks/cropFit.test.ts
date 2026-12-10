import { describe, expect, it } from "vitest";
import { baseScale, clampView, minZoom, cropOf, fitInk, frameBox, type Geo, inkBox, MAX_ZOOM } from "./cropFit";

/** Açık kâğıt üstünde `ink` kutularında koyu dikdörtgenler. */
function paper(w: number, h: number, inks: [number, number, number, number][], bg = [240, 238, 230]) {
  const d = new Uint8ClampedArray(w * h * 4);
  for (let i = 0; i < w * h; i++) d.set([...bg, 255], i * 4);
  for (const [x0, y0, x1, y1] of inks) for (let y = y0; y < y1; y++) for (let x = x0; x < x1; x++) d.set([20, 30, 80, 255], (y * w + x) * 4);
  return d;
}
const G: Geo = { imgW: 400, imgH: 300, stageW: 390, stageH: 180, frameW: 280, frameH: 112 };

describe("inkBox", () => {
  it("finds a dark stroke on light paper and ignores specks", () => {
    const d = paper(400, 300, [[100, 120, 260, 135]]);
    d.set([0, 0, 0, 255], (5 * 400 + 7) * 4); // tek tük leke
    expect(inkBox(d, 400, 300)).toEqual({ x0: 100, y0: 120, x1: 260, y1: 135 });
  });
  it("ignores a dark table border and grey printed text around the signature", () => {
    const d = paper(400, 300, [[0, 0, 400, 40], [0, 0, 30, 300], [370, 0, 400, 300], [0, 270, 400, 300]]); // koyu çerçeve
    for (let y = 200; y < 210; y++) for (let x = 60; x < 100; x++) d.set([135, 135, 135, 255], (y * 400 + x) * 4); // gri baskı yazı
    for (let y = 120; y < 135; y++) for (let x = 140; x < 280; x++) d.set([20, 30, 80, 255], (y * 400 + x) * 4);
    expect(inkBox(d, 400, 300)).toEqual({ x0: 140, y0: 120, x1: 280, y1: 135 });
  });
  it("returns null for a blank page and treats transparent pixels as paper", () => {
    expect(inkBox(paper(50, 50, []), 50, 50)).toBeNull();
    const t = new Uint8ClampedArray(50 * 50 * 4); // tümü saydam siyah
    expect(inkBox(t, 50, 50)).toBeNull();
  });
});

describe("fit and crop", () => {
  it("fitInk centres the ink with margin inside the frame", () => {
    const box = { x0: 100, y0: 120, x1: 260, y1: 135 };
    const v = fitInk(box, G), b = frameBox(v, G);
    expect(v.cx).toBe(180);
    expect(v.cy).toBe(127.5);
    // mürekkep tamamen çerçevede ve çevresinde pay var
    expect(b.x0).toBeLessThan(box.x0);
    expect(b.x1).toBeGreaterThan(box.x1);
    expect(b.y0).toBeLessThan(box.y0);
    expect(b.y1).toBeGreaterThan(box.y1);
    expect(v.zoom).toBeGreaterThan(1);
  });
  it("zoom is clamped and the frame stays inside the image", () => {
    const v = clampView({ cx: -5, cy: 999, zoom: 100 }, G), b = frameBox(v, G);
    expect(v.zoom).toBe(MAX_ZOOM);
    expect(b.x0).toBeGreaterThanOrEqual(0);
    expect(b.y1).toBeLessThanOrEqual(G.imgH);
    expect(frameBox(clampView({ cx: 10, cy: 10, zoom: 1 }, G), G).x0).toBe(0);
  });
  it("the whole image can always be zoomed to fit inside the frame, even a wide one", () => {
    const wide: Geo = { imgW: 600, imgH: 200, stageW: 390, stageH: 180, frameW: 280, frameH: 112 };
    const v = clampView({ cx: 300, cy: 100, zoom: 0.01 }, wide), b = frameBox(v, wide);
    expect(v.zoom).toBeCloseTo(minZoom(wide));
    expect(v.zoom).toBeLessThan(1);
    expect([b.x0, b.x1, b.y0, b.y1]).toEqual([0, 600, 0, 200]);
  });
  it("fitInk never cuts ink: full-width ink in a 3:1 image lies inside the frame", () => {
    const wide: Geo = { imgW: 600, imgH: 200, stageW: 390, stageH: 180, frameW: 280, frameH: 112 };
    for (const box of [{ x0: 0, y0: 30, x1: 600, y1: 170 }, { x0: 0, y0: 0, x1: 120, y1: 200 }, { x0: 500, y0: 20, x1: 600, y1: 60 }]) {
      const b = frameBox(fitInk(box, wide), wide);
      expect(b.x0).toBeLessThanOrEqual(box.x0);
      expect(b.x1).toBeGreaterThanOrEqual(box.x1);
      expect(b.y0).toBeLessThanOrEqual(box.y0);
      expect(b.y1).toBeGreaterThanOrEqual(box.y1);
    }
  });
  it("maps preview pixels to fractions of the source and clamps them", () => {
    expect(cropOf({ x0: 100, y0: 75, x1: 300, y1: 225 }, 400, 300)).toEqual({ x: 0.25, y: 0.25, w: 0.5, h: 0.5 });
    expect(cropOf({ x0: -50, y0: -10, x1: 900, y1: 400 }, 400, 300)).toEqual({ x: 0, y: 0, w: 1, h: 1 });
    expect(cropOf({ x0: 500, y0: 0, x1: 600, y1: 10 }, 400, 300)).toBeNull();
  });
  it("whole image view fits the stage", () => {
    expect(baseScale(G)).toBe(0.6);
  });
});
