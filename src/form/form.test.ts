import { describe, expect, it } from "vitest";
import { checkStrokes, crossStrokes, formatToday } from "./form";

describe("form stamps", () => {
  it("formatToday tr and en", () => {
    const d = new Date(2026, 10, 20), s = new Date(2026, 0, 5);
    expect(formatToday("tr", d)).toBe("20.11.2026");
    expect(formatToday("en", d)).toBe("11/20/2026");
    expect(formatToday("tr", s)).toBe("05.01.2026");
    expect(formatToday("en", s)).toBe("01/05/2026");
  });

  it("check and cross strokes fit the box", () => {
    const r = { x: 100, y: 200, w: 20, h: 20 };
    const c = checkStrokes(r), x = crossStrokes(r);
    expect(c).toHaveLength(1);
    expect(x).toHaveLength(2);
    for (const p of [...c, ...x].flat()) {
      expect(p.x).toBeGreaterThanOrEqual(100); expect(p.x).toBeLessThanOrEqual(120);
      expect(p.y).toBeGreaterThanOrEqual(200); expect(p.y).toBeLessThanOrEqual(220);
    }
    expect(c[0].length).toBeGreaterThan(8);
  });
});
