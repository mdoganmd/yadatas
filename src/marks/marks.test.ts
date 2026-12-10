import { describe, expect, it } from "vitest";
import { barsOverlap } from "./marks";

describe("barsOverlap", () => {
  it("side by side with room: no overlap; narrow: overlap; gap counts", () => {
    expect(barsOverlap({ left: 300, right: 900 }, { left: 1100, right: 1400 })).toBe(false);
    expect(barsOverlap({ left: 300, right: 900 }, { left: 800, right: 1100 })).toBe(true);
    expect(barsOverlap({ left: 300, right: 900 }, { left: 905, right: 1100 })).toBe(true); // 8 px pay içinde
    expect(barsOverlap({ left: 300, right: 900 }, { left: 910, right: 1100 })).toBe(false);
  });
});

import { hitMark, markBox, moveMark, resizedBox, resizeMark } from "./marks";
import type { Mark } from "../api/core";

describe("object geometry", () => {
  const img: Mark = { kind: "image", rect: { x: 100, y: 100, w: 100, h: 50 }, image: 1 };
  const ink: Mark = { kind: "ink", strokes: [[{ x: 10, y: 10 }, { x: 30, y: 20 }]], color: [0, 0, 0], width: 2, highlighter: false };
  it("box, hit and move", () => {
    expect(markBox(img)).toEqual({ x0: 100, y0: 100, x1: 200, y1: 150 });
    expect(hitMark(img, { x: 150, y: 120 })).toBe(true);
    expect(hitMark(img, { x: 150, y: 160 })).toBe(false);
    expect(hitMark(ink, { x: 20, y: 40 })).toBe(false); // kutuda ama çizgiden uzak
    expect(moveMark(img, 5, -5)).toEqual({ ...img, rect: { x: 105, y: 95, w: 100, h: 50 } });
  });
  it("resize keeps the ratio when locked and anchors the opposite corner", () => {
    const b = markBox(img)!;
    expect(resizedBox(b, "br", 100, 10, true)).toEqual({ x0: 100, y0: 100, x1: 300, y1: 200 });
    expect(resizedBox(b, "tl", -50, 0, true)).toEqual({ x0: 50, y0: 75, x1: 200, y1: 150 });
    expect(resizedBox(b, "br", 100, 10, false)).toEqual({ x0: 100, y0: 100, x1: 300, y1: 160 });
    expect(resizedBox(b, "br", -500, -500, false)).toMatchObject({ x1: 108, y1: 108 }); // en az 8 pt
  });
  it("resizeMark scales ink points", () => {
    const b = markBox(ink)!;
    const m = resizeMark(ink, { x0: 10, y0: 10, x1: 50, y1: 30 }) as Extract<Mark, { kind: "ink" }>;
    expect(m.strokes[0]).toEqual([{ x: 10, y: 10 }, { x: 50, y: 30 }]);
    expect(b).toEqual({ x0: 10, y0: 10, x1: 30, y1: 20 });
  });
});
