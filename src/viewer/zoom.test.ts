import { formatZoom, parseZoomInput, stepZoom, wheelZoomFactor } from "./zoom";

describe("zoom", () => {
  it("parses valid input and clamps to the limits", () => {
    expect(parseZoomInput("150")).toBe(1.5);
    expect(parseZoomInput(" 150 % ")).toBe(1.5);
    expect(parseZoomInput("87,5")).toBe(0.875);
    expect(parseZoomInput("900")).toBe(4);
    expect(parseZoomInput("3")).toBe(0.25);
  });
  it("accepts a leading percent sign, not both", () => {
    expect(parseZoomInput("%150")).toBe(1.5);
    expect(parseZoomInput(" % 150 ")).toBe(1.5);
    expect(parseZoomInput("%150%")).toBeNull();
  });
  it("rejects invalid input", () => {
    for (const bad of ["", "abc", "-50", "0", "NaN", "1e999", "1e2", "1E2", "2e-1"]) expect(parseZoomInput(bad)).toBeNull();
  });
  it("steps with rounding and clamping", () => {
    expect(stepZoom(1, 1)).toBe(1.1);
    expect(stepZoom(0.3, -1)).toBe(0.25);
    expect(stepZoom(4, 1)).toBe(4);
  });
  it("picks the wheel factor: mouse notch ~10%, pinch fast, line/page modes converted", () => {
    expect(wheelZoomFactor(-100, 0, 900)).toBeCloseTo(Math.exp(0.1), 6);
    expect(wheelZoomFactor(-120, 0, 900)).toBeCloseTo(Math.exp(0.12), 6);
    expect(wheelZoomFactor(-4, 0, 900)).toBeCloseTo(Math.exp(0.04), 6); // small integer = pinch
    expect(wheelZoomFactor(-2.5, 0, 900)).toBeCloseTo(Math.exp(0.025), 6);
    expect(wheelZoomFactor(-66.67, 0, 900)).toBeCloseTo(Math.exp(0.06667), 6); // fractional notch at 150% scaling stays a mouse notch
    expect(wheelZoomFactor(-49.5, 0, 900)).toBeCloseTo(Math.exp(0.495), 6); // below 50 = pinch
    expect(wheelZoomFactor(-3, 1, 900)).toBeCloseTo(Math.exp(0.099), 6); // 3 lines = 99 px
    expect(wheelZoomFactor(-1, 2, 900)).toBeCloseTo(Math.exp(0.9), 6); // one page
    expect(wheelZoomFactor(0, 0, 900)).toBe(1);
  });
  it("formats as an integer percent", () => {
    expect(formatZoom(1.5)).toBe("150%");
    expect(formatZoom(0.875)).toBe("88%");
  });
});
