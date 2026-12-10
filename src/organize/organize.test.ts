import { describe, expect, it } from "vitest";
import type { PageRef } from "../api/core";
import { type Draft, draftReducer, newDraft } from "./organize";

const refs = (n: number): PageRef[] => Array.from({ length: n }, (_, i) => ({ source: 0, page: i, rotation: 0 }));
const draft = (n: number, selected: number[] = []): Draft => ({ ...newDraft(refs(n)), selected: new Set(selected) });
const order = (d: Draft) => d.pages.map((p) => p.page);

describe("draftReducer", () => {
  it("move multiple keeps relative order", () => {
    const d = draftReducer(draft(6, [1, 3]), { type: "move", from: [1, 3], to: 5 });
    expect(order(d)).toEqual([0, 2, 4, 1, 3, 5]);
    expect([...d.selected].sort()).toEqual([3, 4]);
    expect(order(draftReducer(draft(6), { type: "move", from: [4, 2], to: 0 }))).toEqual([2, 4, 0, 1, 3, 5]);
  });
  it("a move that changes nothing is not a history step", () => {
    const d = draft(4);
    expect(draftReducer(d, { type: "move", from: [1], to: 2 })).toBe(d);
  });
  it("rotate wraps 270→0 and 90 steps", () => {
    let d = draft(2, [0]);
    d = draftReducer(d, { type: "rotate", dir: 1 });
    expect(d.pages[0].rotation).toBe(90);
    d = draftReducer(d, { type: "rotate", dir: -1 });
    d = draftReducer(d, { type: "rotate", dir: -1 });
    expect(d.pages[0].rotation).toBe(270);
    d = draftReducer(d, { type: "rotate", dir: 1 });
    expect(d.pages[0].rotation).toBe(0);
    expect(d.pages[1].rotation).toBe(0);
    const none = draft(2);
    expect(draftReducer(none, { type: "rotate", dir: 1 })).toBe(none);
  });
  it("delete selected", () => {
    const d = draftReducer(draft(4, [1, 2]), { type: "delete" });
    expect(order(d)).toEqual([0, 3]);
    expect(d.selected.size).toBe(0);
    const none = draft(4);
    expect(draftReducer(none, { type: "delete" })).toBe(none);
  });
  it("cannot delete all pages", () => {
    const d = draft(3, [0, 1, 2]);
    expect(draftReducer(d, { type: "delete" })).toBe(d);
  });
  it("insert after selection", () => {
    const add: PageRef[] = [{ source: 1, page: 0, rotation: 0 }, { source: 1, page: 1, rotation: 0 }];
    const d = draftReducer(draft(3), { type: "insert", at: 2, pages: add });
    expect(d.pages.map((p) => `${p.source}:${p.page}`)).toEqual(["0:0", "0:1", "1:0", "1:1", "0:2"]);
    expect([...d.selected]).toEqual([2, 3]);
  });
  it("range select", () => {
    let d = draftReducer(draft(6), { type: "select", index: 1, mode: "single" });
    d = draftReducer(d, { type: "select", index: 4, mode: "range" });
    expect([...d.selected].sort()).toEqual([1, 2, 3, 4]);
    d = draftReducer(d, { type: "select", index: 0, mode: "range" }); // anchor stays at 1
    expect([...d.selected].sort()).toEqual([0, 1]);
    d = draftReducer(d, { type: "select", index: 5, mode: "toggle" });
    expect(d.selected.has(5)).toBe(true);
    d = draftReducer(d, { type: "select", index: 5, mode: "toggle" });
    expect(d.selected.has(5)).toBe(false);
    expect(draftReducer(d, { type: "selectAll" }).selected.size).toBe(6);
  });
  it("undo redo draft", () => {
    let d = draft(3, [0]);
    d = draftReducer(d, { type: "rotate", dir: 1 });
    d = draftReducer(d, { type: "delete" });
    expect(d.pages.length).toBe(2);
    d = draftReducer(d, { type: "undo" });
    expect(d.pages.length).toBe(3);
    expect(d.pages[0].rotation).toBe(90);
    d = draftReducer(d, { type: "undo" });
    expect(d.pages[0].rotation).toBe(0);
    expect(draftReducer(d, { type: "undo" })).toBe(d);
    d = draftReducer(d, { type: "redo" });
    expect(d.pages[0].rotation).toBe(90);
    d = draftReducer(d, { type: "select", index: 0, mode: "single" });
    d = draftReducer(d, { type: "rotate", dir: 1 }); // new edit clears redo
    expect(d.future.length).toBe(0);
  });
});
