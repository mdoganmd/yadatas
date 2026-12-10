import { describe, expect, it } from "vitest";
import { markersToParts, parseRanges, partsToText, previewStem, splitEach, splitEvery, toggleCut } from "./ranges";

const seq = (a: number, b: number) => Array.from({ length: b - a + 1 }, (_, i) => a + i);

describe("parseRanges", () => {
  it("parses ranges into 0-based parts", () => {
    expect(parseRanges("1-3, 4-10, 11-48", 48)).toEqual({ ok: true, parts: [[0, 1, 2], seq(3, 9), seq(10, 47)] });
  });
  it("supports single pages and open-ended ranges", () => {
    expect(parseRanges("1-3,5,9-", 12)).toEqual({ ok: true, parts: [[0, 1, 2], [4], seq(8, 11)] });
  });
  it("ignores spaces", () => {
    expect(parseRanges(" 2 - 3 ,5 ", 12)).toEqual({ ok: true, parts: [[1, 2], [4]] });
  });
  it("reports reversed, overlap, out of range, syntax and empty", () => {
    expect(parseRanges("5-3", 48)).toEqual({ ok: false, error: "reversed", at: "5-3" });
    expect(parseRanges("1-5,4-6", 48)).toEqual({ ok: false, error: "overlap", at: "4-6" });
    expect(parseRanges("0", 48)).toMatchObject({ ok: false, error: "outOfRange", at: "0" });
    expect(parseRanges("49", 48)).toMatchObject({ ok: false, error: "outOfRange", at: "49" });
    expect(parseRanges("1-49", 48)).toMatchObject({ ok: false, error: "outOfRange", at: "1-49" });
    expect(parseRanges("1-a", 48)).toEqual({ ok: false, error: "syntax", at: "1-a" });
    expect(parseRanges("1,,3", 48)).toMatchObject({ ok: false, error: "syntax" });
    expect(parseRanges("1 2", 48)).toMatchObject({ ok: false, error: "syntax", at: "1 2" });
    expect(parseRanges("", 48)).toMatchObject({ ok: false, error: "empty" });
    expect(parseRanges("  ", 48)).toMatchObject({ ok: false, error: "empty" });
  });
});

describe("parseRanges leniency", () => {
  it("ignores one trailing comma and accepts en/em dashes", () => {
    expect(parseRanges("1-3,", 12)).toEqual(parseRanges("1-3", 12));
    expect(parseRanges(",,", 12)).toMatchObject({ ok: false, error: "syntax" });
    expect(parseRanges("1,,", 12)).toMatchObject({ ok: false, error: "syntax" });
    expect(parseRanges("1–3, 5—10", 12)).toEqual(parseRanges("1-3, 5-10", 12));
  });
});

describe("toggleCut", () => {
  it("splits inside a part and keeps excluded pages", () => {
    const parts = (parseRanges("1-3, 9-12", 12) as { parts: number[][] }).parts;
    expect(partsToText(toggleCut(parts, 9))).toBe("1-3, 9-10, 11-12");
  });
  it("merges adjacent parts and keeps the typed order", () => {
    const parts = (parseRanges("9-12, 1-3, 4-8", 12) as { parts: number[][] }).parts;
    expect(partsToText(toggleCut(parts, 2))).toBe("9-12, 1-8");
    expect(partsToText(toggleCut(parts, 10))).toBe("9-11, 12, 1-3, 4-8");
  });
  it("merges a part that ends at p with the part starting at p+1, wherever it is", () => {
    const parts = (parseRanges("4-8, 9-12, 1-3", 12) as { parts: number[][] }).parts;
    expect(partsToText(toggleCut(parts, 2))).toBe("9-12, 1-8");
  });
  it("does nothing where a gap or an excluded page is", () => {
    const parts = (parseRanges("1-3, 9-12", 12) as { parts: number[][] }).parts;
    expect(toggleCut(parts, 2)).toBe(parts);
    expect(toggleCut(parts, 5)).toBe(parts);
  });
});

describe("split helpers", () => {
  it("splitEvery makes equal chunks and a shorter tail", () => {
    expect(splitEvery(5, 12).map((p) => p.length)).toEqual([5, 5, 2]);
    expect(splitEvery(5, 12)[2]).toEqual([10, 11]);
    expect(splitEvery(0, 12)).toEqual([]);
    expect(splitEvery(2.5, 12)).toEqual([]);
  });
  it("splitEach gives one part per page", () => {
    expect(splitEach(3)).toEqual([[0], [1], [2]]);
  });
  it("markers and text show the same state", () => {
    const parts = markersToParts([2, 9], 48);
    expect(parts).toEqual([[0, 1, 2], seq(3, 9), seq(10, 47)]);
    expect(partsToText(parts)).toBe("1-3, 4-10, 11-48");
    expect(markersToParts([], 3)).toEqual([[0, 1, 2]]);
    expect(markersToParts([9, 2, 2, 47], 48)).toEqual([[0, 1, 2], seq(3, 9), seq(10, 47)]); // son sayfadan sonra işaret olmaz
    expect(partsToText([[4]])).toBe("5");
  });
});

describe("previewStem (mirrors part_stem in crates/core/src/names.rs)", () => {
  it("uses the same English names for single pages, ranges and selections", () => {
    expect(previewStem("report", [1], "en")).toBe("report_1");
    expect(previewStem("report", [1, 2, 3], "en")).toBe("report_1-3");
    expect(previewStem("report", [5, 6, 12], "en")).toBe("report_5-6-12");
    expect(previewStem("report", [1, 3, 5, 7, 9, 11], "en")).toBe("report_selected");
  });
  it("uses the same examples as the Rust test", () => {
    expect(previewStem("rapor", [1, 2, 3])).toBe("rapor_1-3");
    expect(previewStem("rapor", [5])).toBe("rapor_5");
    expect(previewStem("rapor", [5, 6, 12])).toBe("rapor_5-6-12");
    expect(previewStem("rapor", [1, 3, 5, 7, 9, 11])).toBe("rapor_secili");
  });
  it("sorts and dedups like the core", () => {
    expect(previewStem("rapor", [3, 1, 2, 2])).toBe("rapor_1-3");
    expect(previewStem("rapor", [])).toBe("rapor_secili");
  });
});
