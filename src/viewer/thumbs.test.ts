import { describe, expect, it } from "vitest";
import { clampThumbsWidth, layoutThumbs, thumbScale, thumbWidth } from "./thumbs";

const A4 = { widthPt: 595, heightPt: 842 }, A3L = { widthPt: 1191, heightPt: 842 };

describe("thumbs", () => {
  it("scales to the thumbnail width at the device pixel ratio", () => {
    expect(thumbScale(A4, 1)).toBeCloseTo(72 / 595, 6);
    expect(thumbScale(A4, 1.5)).toBeCloseTo(108 / 595, 6);
  });
  it("lays thumbnails out top to bottom", () => {
    const t = layoutThumbs([A4, A3L]);
    expect(t[0]).toMatchObject({ index: 0, top: 12, width: 72 });
    expect(t[0].height).toBeCloseTo((72 * 842) / 595 + 18 + 12, 2);
    expect(t[1].top).toBeCloseTo(12 + t[0].height + 8, 2);
    expect(t[1].height).toBeCloseTo((72 * 842) / 1191 + 30, 2);
    expect(layoutThumbs([])).toEqual([]);
  });
  it("clamp keeps 116..186", () => {
    expect([clampThumbsWidth(50), clampThumbsWidth(150), clampThumbsWidth(999)]).toEqual([116, 150, 186]);
  });
  it("clamp rounds to whole pixels", () => {
    expect([clampThumbsWidth(150.4), clampThumbsWidth(150.6)]).toEqual([150, 151]);
  });
  it("thumbnail width follows the panel", () => {
    expect(thumbWidth(116)).toBe(72);
    expect(thumbWidth(186)).toBe(115);
  });
  it("layout uses the given width", () => {
    const t = layoutThumbs([A4], 115);
    expect(t[0].width).toBe(115);
    expect(t[0].height).toBeCloseTo((115 * 842) / 595 + 30, 2);
    expect(thumbScale(A4, 1, 115)).toBeCloseTo(115 / 595, 6);
  });
});
