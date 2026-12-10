import { describe, expect, it } from "vitest";
import { layoutPages } from "../viewer/layout";
import { firstHitFrom, hitPages, rectToBox, stepHit } from "./search";

describe("search helpers", () => {
  it("stepHit wraps", () => {
    expect(stepHit(0, 27, -1)).toBe(26); expect(stepHit(26, 27, 1)).toBe(0); expect(stepHit(3, 27, 1)).toBe(4); expect(stepHit(0, 0, 1)).toBe(0);
  });
  it("firstHitFrom and hitPages", () => {
    const hits = [{ page: 2, rects: [] }, { page: 5, rects: [] }, { page: 5, rects: [] }, { page: 9, rects: [] }];
    expect(firstHitFrom(hits, 0)).toBe(0); expect(firstHitFrom(hits, 5)).toBe(1); expect(firstHitFrom(hits, 6)).toBe(3); expect(firstHitFrom(hits, 10)).toBe(0);
    expect([...hitPages(hits)]).toEqual([2, 5, 9]);
  });
  it("rectToBox scales points to the page box", () => {
    const box = layoutPages([{ widthPt: 595, heightPt: 842 }], 1, 1)[0];
    expect(rectToBox({ x: 72, y: 90, w: 50, h: 12 }, { widthPt: 595, heightPt: 842 }, box)).toEqual(
      { left: expect.closeTo(96, 1), top: expect.closeTo(120, 0), width: expect.closeTo(66.667, 1), height: expect.closeTo(16, 1) });
  });
});
