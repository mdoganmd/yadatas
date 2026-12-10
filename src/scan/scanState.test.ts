import { describe, expect, it } from "vitest";
import vectors from "../../tests/fixtures/scan/quad_vectors.json";
import { DEFAULT_ADJUST, fullQuad, initialScan, quadValid, scanReducer, type ScanAction, type ScanQuad, type ScanState } from "./scanState";

const Q: ScanQuad = [[100, 50], [340, 60], [360, 280], [80, 270]];
const photo = (id: number, name = `p${id}.jpg`) => ({ id, path: `C:\\x\\${name}`, name, w: 440, h: 330, quad: Q, autoQuad: Q });
const run = (...actions: ScanAction[]): ScanState => actions.reduce(scanReducer, initialScan);
const names = (s: ScanState) => s.pages.map((p) => p.name);
const three = () => run({ t: "add", pages: [photo(1), photo(2), photo(3)] });

describe("scanReducer", () => {
  it("adds pages with default adjustments and selects the first", () => {
    const s = three();
    expect(names(s)).toEqual(["p1.jpg", "p2.jpg", "p3.jpg"]);
    expect(s.pages[0].adjust).toEqual(DEFAULT_ADJUST);
    expect(s.selected).toBe(s.pages[0].key);
  });

  it("never holds more than 200 pages, however the adds arrive", () => {
    const many = (from: number, n: number) => Array.from({ length: n }, (_, i) => photo(from + i));
    const s = run({ t: "add", pages: many(1, 150) }, { t: "add", pages: many(1000, 100) });
    expect(s.pages).toHaveLength(200);
    expect(scanReducer(s, { t: "add", pages: [photo(5000)] })).toBe(s);
  });

  it("the same photo added twice gives two independent pages", () => {
    let s = run({ t: "add", pages: [photo(1, "same.jpg")] }, { t: "add", pages: [photo(2, "same.jpg")] });
    const [a, b] = s.pages;
    expect(a.key).not.toBe(b.key);
    s = scanReducer(s, { t: "setQuad", key: a.key, quad: fullQuad(440, 330) });
    s = scanReducer(s, { t: "setAdjust", key: a.key, patch: { color: "bw" } });
    expect(s.pages[0].quad).toEqual(fullQuad(440, 330));
    expect(s.pages[1].quad).toEqual(Q);
    expect(s.pages[1].adjust.color).toBe("color");
  });

  it("apply-all copies only colour, brightness, contrast and shadow", () => {
    const [a, b] = three().pages;
    let s = three();
    s = scanReducer(s, { t: "setAdjust", key: a.key, patch: { color: "gray", brightness: 12, contrast: -5, shadow: false, rotation: 90, size: "a4" } });
    s = scanReducer(s, { t: "applyAll", key: a.key });
    for (const p of s.pages.slice(1)) {
      expect(p.adjust).toEqual({ ...DEFAULT_ADJUST, color: "gray", brightness: 12, contrast: -5, shadow: false });
    }
    expect(s.pages[0].adjust.rotation).toBe(90);
    expect(b.key).toBe(s.pages[1].key);
  });

  it("undo and redo cover add, remove, move, quad and rotation", () => {
    let s = three();
    const [a, b, c] = s.pages.map((p) => p.key);
    const steps: ScanAction[] = [
      { t: "remove", key: b }, { t: "move", key: c, at: 0 },
      { t: "setQuad", key: a, quad: fullQuad(440, 330) }, { t: "setAdjust", key: a, patch: { rotation: 90 } },
    ];
    const history = [s];
    for (const step of steps) { s = scanReducer(s, step); history.push(s); }
    expect(names(s)).toEqual(["p3.jpg", "p1.jpg"]);
    for (let i = steps.length - 1; i >= 0; i--) {
      s = scanReducer(s, { t: "undo" });
      expect(s.pages).toEqual(history[i].pages);
    }
    s = scanReducer(s, { t: "undo" });
    expect(s.pages).toEqual([]); // eklemenin kendisi de geri alınır
    for (let i = 0; i <= steps.length; i++) s = scanReducer(s, { t: "redo" });
    expect(s.pages).toEqual(history[steps.length].pages);
    expect(scanReducer(s, { t: "redo" })).toBe(s);
  });

  it("removing the selected page selects the next, else the previous", () => {
    const [a, b, c] = three().pages.map((p) => p.key);
    let s = scanReducer(three(), { t: "select", key: b });
    s = scanReducer(s, { t: "remove", key: b });
    expect(s.selected).toBe(c);
    s = scanReducer(s, { t: "remove", key: c });
    expect(s.selected).toBe(a);
    s = scanReducer(s, { t: "remove", key: a });
    expect(s.selected).toBeNull();
  });

  it("removing another page keeps the selection; undo of a removal brings the same page back", () => {
    const [a, b] = three().pages.map((p) => p.key);
    let s = scanReducer(three(), { t: "remove", key: b });
    expect(s.selected).toBe(a);
    s = scanReducer(s, { t: "undo" });
    expect(s.pages.map((p) => p.key)).toContain(b);
    expect(s.pages.find((p) => p.key === b)!.id).toBe(2);
  });

  it("clear empties pages and selection; undo and redo restore and re-empty", () => {
    let s = scanReducer(three(), { t: "clear" });
    expect(s.pages).toEqual([]);
    expect(s.selected).toBeNull();
    s = scanReducer(s, { t: "undo" });
    expect(names(s)).toEqual(["p1.jpg", "p2.jpg", "p3.jpg"]);
    expect(s.selected).toBe(s.pages[0].key);
    s = scanReducer(s, { t: "redo" });
    expect(s.pages).toEqual([]);
    expect(scanReducer(initialScan, { t: "clear" })).toBe(initialScan);
  });

  it("same-tag changes merge into one history step until sealed", () => {
    const a = three().pages[0].key;
    let s = three();
    for (const v of [5, 10, 15]) s = scanReducer(s, { t: "setAdjust", key: a, patch: { brightness: v }, tag: "adj:brightness" });
    expect(s.past).toHaveLength(2); // ekleme + tek kaydırıcı adımı
    s = scanReducer(s, { t: "seal" });
    s = scanReducer(s, { t: "setAdjust", key: a, patch: { brightness: 20 }, tag: "adj:brightness" });
    expect(s.past).toHaveLength(3);
    s = scanReducer(s, { t: "undo" });
    expect(s.pages[0].adjust.brightness).toBe(15);
  });

  it("changed marks a page without entering history", () => {
    const s0 = three(), a = s0.pages[0].key;
    const s = scanReducer(s0, { t: "changed", key: a });
    expect(s.pages[0].changed).toBe(true);
    expect(s.past).toBe(s0.past);
    expect(scanReducer(s, { t: "clearChanged" }).pages[0].changed).toBeUndefined();
  });

  it("the changed marker never comes back through undo or redo", () => {
    let s = three();
    const a = s.pages[0].key;
    s = scanReducer(s, { t: "changed", key: a });
    s = scanReducer(s, { t: "setAdjust", key: a, patch: { brightness: 5 } });
    expect(s.pages[0].changed).toBe(true);
    s = scanReducer(s, { t: "undo" });
    expect(s.pages[0].changed).toBeUndefined();
    s = scanReducer(s, { t: "redo" });
    expect(s.pages[0].changed).toBeUndefined();
  });

  it("a quad equal to the current one or for a missing page returns the same state", () => {
    const s = three(), a = s.pages[0].key;
    expect(scanReducer(s, { t: "setQuad", key: a, quad: Q.map(([x, y]) => [x, y]) as ScanQuad })).toBe(s);
    expect(scanReducer(s, { t: "setQuad", key: 999, quad: fullQuad(440, 330) })).toBe(s);
  });

  it("every undo, redo and edit changes the revision", () => {
    const s = three(), a = s.pages[0].key;
    const edited = scanReducer(s, { t: "setQuad", key: a, quad: fullQuad(440, 330) });
    expect(edited.rev).not.toBe(s.rev);
    const back = scanReducer(edited, { t: "undo" });
    expect(back.rev).not.toBe(s.rev); // başlangıç sürümüne dönmek de "son oluşturmadan sonra değişiklik" sayılır
  });
});

describe("quadValid", () => {
  it("accepts a clockwise convex quad inside the photo", () => {
    expect(quadValid(Q, 440, 330)).toBe(true);
    expect(quadValid(fullQuad(440, 330), 440, 330)).toBe(true);
  });
  it("rejects bow-ties, anti-clockwise order, outside points, tiny area and NaN", () => {
    expect(quadValid([[0, 0], [440, 330], [440, 0], [0, 330]], 440, 330)).toBe(false);
    expect(quadValid([[0, 0], [0, 330], [440, 330], [440, 0]], 440, 330)).toBe(false);
    expect(quadValid([[-1, 0], [440, 0], [440, 330], [0, 330]], 440, 330)).toBe(false);
    expect(quadValid([[0, 0], [441, 0], [440, 330], [0, 330]], 440, 330)).toBe(false);
    expect(quadValid([[0, 0], [50, 0], [50, 50], [0, 50]], 440, 330)).toBe(false);
    expect(quadValid([[Number.NaN, 0], [440, 0], [440, 330], [0, 330]], 440, 330)).toBe(false);
  });
});

describe("quadValid shared vectors", () => {
  it("agrees with the expected value of every case (the Rust test reads the same file)", () => {
    expect(vectors.cases.length).toBeGreaterThanOrEqual(12);
    for (const c of vectors.cases) expect([c.name, quadValid(c.quad as ScanQuad, c.w, c.h)]).toEqual([c.name, c.valid]);
  });
});
