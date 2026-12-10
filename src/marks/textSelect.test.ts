import { describe, expect, it } from "vitest";
import type { QuadPt, TextLine } from "../api/core";
import { selectRange, wordAt } from "./textSelect";

// Her karakter 10 x 10 pt; satır i, y = 20 * i.
const quad = (x: number, y: number): QuadPt => ({ ul: { x, y }, ur: { x: x + 10, y }, ll: { x, y: y + 10 }, lr: { x: x + 10, y: y + 10 } });
const line = (s: string, i: number, rot = false): TextLine => ({
  chars: [...s].map((c, k) => ({ c, quad: rot ? quad(20 * i, 10 * k) : quad(10 * k, 20 * i) })),
});
const L = [line("Merhaba dunya", 0), line("ikinci satir", 1), line("Çğİş okul", 2)];
const at = (l: number, ch: number) => ({ x: ch * 10 + 5, y: l * 20 + 5 });

describe("textSelect", () => {
  it("selects across lines in reading order", () => {
    const s = selectRange(L, at(0, 8), at(1, 5));
    expect(s.text).toBe("dunya\nikinci");
    expect(s.quads).toHaveLength(2);
    expect(s.start).toEqual({ line: 0, ch: 8 });
    expect(s.end).toEqual({ line: 1, ch: 5 });
  });
  it("backwards drag gives same text", () => {
    expect(selectRange(L, at(1, 5), at(0, 8))).toEqual(selectRange(L, at(0, 8), at(1, 5)));
  });
  it("rotated page quads", () => {
    const R = [line("abcdef", 0, true)];
    const s = selectRange(R, { x: 5, y: 15 }, { x: 5, y: 35 });
    expect(s.text).toBe("bcd");
    expect(s.quads[0].ul).toEqual({ x: 0, y: 10 });
    expect(s.quads[0].lr).toEqual({ x: 10, y: 40 });
  });
  it('double-click selects word with Turkish letters ("Çğİş")', () => {
    expect(wordAt(L, at(2, 1))?.text).toBe("Çğİş");
    expect(wordAt(L, at(2, 7))?.text).toBe("okul");
    expect(wordAt(L, at(2, 4))).toBeNull(); // boşluk
  });
  it("double-click keeps combining marks in the word (decomposed İ and ş)", () => {
    const D = [line("İş ok", 0)];
    expect(wordAt(D, at(0, 1))?.text).toBe("İş");
  });
  it("selection stays within one page", () => {
    const s = selectRange(L, { x: -500, y: -500 }, { x: 9999, y: 9999 });
    expect(s.text).toBe("Merhaba dunya\nikinci satir\nÇğİş okul");
  });
});
