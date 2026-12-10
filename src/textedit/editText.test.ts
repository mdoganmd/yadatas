import { describe, expect, it, vi } from "vitest";
import type { LineInfo } from "../api/core";
import { lineAt, samplePageColor } from "./editText";

const line: LineInfo = {
  rect: { x: 10, y: 20, w: 40, h: 10 }, baseline: 28, text: "Ada",
  size: 12, color: [0, 0, 0], bold: false, italic: false,
  font: "Garamond", nearest: "timesNewRoman", original: "Garamond", status: "editable",
};

describe("lineAt", () => {
  it("returns the exact line at either boundary and misses outside an edge", () => {
    expect(lineAt([line], 10, 20)).toBe(line);
    expect(lineAt([line], 50, 30)).toBe(line);
    expect(lineAt([line], 50.01, 30)).toBeNull();
    expect(lineAt([], 10, 20)).toBeNull();
  });

  it("selects the nearest row when line bounds overlap", () => {
    const next = { ...line, rect: { ...line.rect, y: 28 }, baseline: 36 };
    expect(lineAt([line, next], 20, 29.5)).toBe(next);
  });
});

describe("samplePageColor", () => {
  it("samples four pixels outside the line and takes the median of each channel", () => {
    const canvas = document.createElement("canvas");
    const getImageData = vi.fn()
      .mockReturnValueOnce({ data: [210, 215, 220, 255] })
      .mockReturnValueOnce({ data: [20, 25, 30, 255] })
      .mockReturnValueOnce({ data: [220, 225, 230, 255] })
      .mockReturnValueOnce({ data: [212, 217, 222, 255] });
    vi.spyOn(canvas, "getContext").mockReturnValue({ getImageData } as unknown as CanvasRenderingContext2D);
    expect(samplePageColor(canvas, line.rect, 2)).toBe("rgb(211, 216, 221)");
    expect(getImageData.mock.calls).toEqual([[19, 39, 1, 1], [100, 39, 1, 1], [19, 60, 1, 1], [100, 60, 1, 1]]);
  });
});
