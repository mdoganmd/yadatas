import { act, renderHook } from "@testing-library/react";
import { vi } from "vitest";
import type { DocInfo, Resume } from "../api/core";
import { activeTab, initialTabs, openTargetId, TAB_SOFT_LIMIT, tabsReducer, tabWithDoc } from "./tabs";
import { useTabs } from "./useTabs";

const doc = (id: number, resume: Resume | null = null): DocInfo =>
  ({ docId: id, pageCount: 1, pages: [{ widthPt: 595, heightPt: 842 }], fileName: `d${id}.pdf`, resume, keys: ["k0"], renderKeys: ["k0"], signed: false, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true } });

describe("tabs", () => {
  const s0 = initialTabs;
  it("counts document edits and real undo/redo, including edits during save", () => {
    const now = vi.spyOn(Date, "now").mockReturnValue(100);
    try {
      let s = tabsReducer(s0, { type: "openStart", path: "a", fileName: "a" });
      const base = doc(7);
      const apply = (a: Parameters<typeof tabsReducer>[1]) => { s = tabsReducer(s, a); return activeTab(s)!; };
      expect(apply({ type: "opened", tabId: 1, doc: base })).toMatchObject({ editRev: 0, lastEditAt: 0, dirty: false });
      const draft = { ...base, drafts: 1 };
      expect(apply({ type: "historyEdited", tabId: 1, doc: draft })).toMatchObject({ editRev: 0, dirty: false });
      const marked = { ...draft, keys: ["mark"], renderKeys: ["mark"], hasMarks: true, canUndo: true };
      expect(apply({ type: "edited", tabId: 1, doc: marked })).toMatchObject({ editRev: 1, lastEditAt: 100 });
      now.mockReturnValue(200);
      expect(apply({ type: "historyEdited", tabId: 1, doc: { ...draft, canRedo: true } })).toMatchObject({ editRev: 2, lastEditAt: 200, dirty: true });
      now.mockReturnValue(300);
      expect(apply({ type: "historyEdited", tabId: 1, doc: marked })).toMatchObject({ editRev: 3, lastEditAt: 300 });
      expect(apply({ type: "historyEdited", tabId: 1, doc: { ...marked, drafts: 2 } })).toMatchObject({ editRev: 3, lastEditAt: 300, dirty: true });
      now.mockReturnValue(400);
      const target = { tabId: 1, path: "b", fileName: "b" };
      expect(apply({ type: "savedStale", ...target })).toMatchObject({ editRev: 4, lastEditAt: 400, dirty: true });
      expect(apply({ type: "saved", saveOptionsVersion: 0, ...target, doc: marked })).toMatchObject({ editRev: 4, lastEditAt: 400, dirty: false });
      expect(apply({ type: "reloaded", tabId: 1, doc: base })).toMatchObject({ editRev: 4, dirty: false });
      expect(apply({ type: "opened", tabId: 1, doc: base })).toMatchObject({ editRev: 4, dirty: false });
    } finally { now.mockRestore(); }
  });
  it("marks page-info undo and redo as edits with pending redaction drafts", () => {
    let s = tabsReducer(s0, { type: "openStart", path: "a", fileName: "a" });
    const draft = { ...doc(7), drafts: 1 };
    const applied = { ...draft, renderKeys: ["k0:p1"], canUndo: true };
    s = tabsReducer(s, { type: "opened", tabId: 1, doc: draft });
    s = tabsReducer(s, { type: "edited", tabId: 1, doc: applied });
    s = tabsReducer(s, { type: "saved", saveOptionsVersion: 0, tabId: 1, path: "a", fileName: "a", doc: applied });
    const undone = { ...draft, canRedo: true };
    s = tabsReducer(s, { type: "historyEdited", tabId: 1, doc: undone });
    expect(activeTab(s)).toMatchObject({ editRev: 2, dirty: true });
    s = tabsReducer(s, { type: "saved", saveOptionsVersion: 0, tabId: 1, path: "a", fileName: "a", doc: undone });
    s = tabsReducer(s, { type: "historyEdited", tabId: 1, doc: { ...applied, renderKeys: ["k0:p3"] } });
    expect(activeTab(s)).toMatchObject({ editRev: 3, dirty: true });
  });
  it("first open creates tab 1 and activates it", () => {
    const s = tabsReducer(s0, { type: "openStart", path: "C:\\a.pdf", fileName: "a.pdf" });
    expect(s.tabs.map((t) => [t.id, t.kind, t.fileName, t.panel])).toEqual([[1, "loading", "a.pdf", "thumbs"]]);
    expect(s.activeId).toBe(1); expect(openTargetId(s0)).toBe(1);
  });
  it("two quick opens get distinct ids", () => {
    let s = tabsReducer(s0, { type: "openStart", path: "a", fileName: "a" });
    expect(openTargetId(s)).toBe(2);
    s = tabsReducer(s, { type: "openStart", path: "b", fileName: "b" });
    expect(s.tabs.map((t) => t.id)).toEqual([1, 2]); expect(s.activeId).toBe(2);
  });
  it("opening from the home tab reuses it", () => {
    let s = tabsReducer(s0, { type: "newHome" });
    expect(openTargetId(s)).toBe(1);
    s = tabsReducer(s, { type: "openStart", path: "a", fileName: "a" });
    expect(s.tabs).toHaveLength(1); expect(s.tabs[0].kind).toBe("loading");
  });
  it("opened applies resume zoom and position", () => {
    let s = tabsReducer(s0, { type: "openStart", path: "a", fileName: "a" });
    s = tabsReducer(s, { type: "opened", tabId: 1, doc: doc(7, { page: 37, zoom: 9, offsetFrac: 0.25, book: false }) });
    expect(activeTab(s)).toMatchObject({ kind: "doc", fileName: "d7.pdf", zoom: 4, pos: { page: 37, offsetFrac: 0.25 } });
  });
  it("book on remembers the zoom and bumps fitSpread; off restores it", () => {
    let s = tabsReducer(s0, { type: "openStart", path: "a", fileName: "a" });
    s = tabsReducer(s, { type: "opened", tabId: 1, doc: doc(7) });
    s = tabsReducer(s, { type: "zoom", tabId: 1, zoom: 1.5 });
    s = tabsReducer(s, { type: "book", tabId: 1, on: true });
    expect(activeTab(s)).toMatchObject({ book: true, preBookZoom: 1.5, fitSpread: 1 });
    s = tabsReducer(s, { type: "book", tabId: 1, on: true }); // ikinci açma sığdırmayı yeniden tetiklemez
    expect(activeTab(s)).toMatchObject({ book: true, preBookZoom: 1.5, fitSpread: 1 });
    s = tabsReducer(s, { type: "reloaded", tabId: 1, doc: doc(7) });
    s = tabsReducer(s, { type: "edited", tabId: 1, doc: doc(7) });
    expect(activeTab(s)).toMatchObject({ book: true, preBookZoom: 1.5 });
    s = tabsReducer(s, { type: "zoom", tabId: 1, zoom: 0.8 });
    s = tabsReducer(s, { type: "book", tabId: 1, on: false });
    expect(activeTab(s)).toMatchObject({ book: false, zoom: 1.5, preBookZoom: null });
  });
  it("refit marks only book tabs; fitDone consumes the mark and bumps fitSpread once", () => {
    let s = tabsReducer(s0, { type: "openStart", path: "a", fileName: "a" });
    s = tabsReducer(s, { type: "opened", tabId: 1, doc: doc(7) });
    s = tabsReducer(s, { type: "openStart", path: "b", fileName: "b" });
    s = tabsReducer(s, { type: "opened", tabId: 2, doc: doc(8) });
    s = tabsReducer(s, { type: "book", tabId: 2, on: true });
    s = tabsReducer(s, { type: "refit" });
    expect(s.tabs.map((t) => [t.fitSpread, t.needsFit])).toEqual([[0, false], [1, true]]);
    s = tabsReducer(s, { type: "fitDone", tabId: 2 });
    s = tabsReducer(s, { type: "fitDone", tabId: 2 });
    expect(s.tabs.map((t) => [t.fitSpread, t.needsFit])).toEqual([[0, false], [2, false]]);
  });
  it("opened from a saved book resume: book true, preBookZoom null; closing it gives zoom 1", () => {
    let s = tabsReducer(s0, { type: "openStart", path: "a", fileName: "a" });
    s = tabsReducer(s, { type: "opened", tabId: 1, doc: doc(7, { page: 3, zoom: 0.6, offsetFrac: 0, book: true }) });
    expect(activeTab(s)).toMatchObject({ book: true, preBookZoom: null, fitSpread: 0, zoom: 0.6 });
    s = tabsReducer(s, { type: "book", tabId: 1, on: false });
    expect(activeTab(s)).toMatchObject({ book: false, zoom: 1 });
  });
  it("opened for a doc already in another tab drops the new tab and activates the old", () => {
    let s = tabsReducer(s0, { type: "openStart", path: "a", fileName: "a" });
    s = tabsReducer(s, { type: "opened", tabId: 1, doc: doc(7) });
    s = tabsReducer(s, { type: "openStart", path: "A", fileName: "A" });
    s = tabsReducer(s, { type: "opened", tabId: 2, doc: doc(7) });
    expect(s.tabs.map((t) => t.id)).toEqual([1]); expect(s.activeId).toBe(1);
  });
  it("opened for a closed tab changes nothing", () => {
    let s = tabsReducer(s0, { type: "openStart", path: "a", fileName: "a" });
    s = tabsReducer(s, { type: "close", tabId: 1 });
    expect(tabsReducer(s, { type: "opened", tabId: 1, doc: doc(7) })).toEqual(s);
  });
  it("close activates the right neighbour, then the left, then home", () => {
    let s = s0; for (const p of ["a", "b", "c"]) s = tabsReducer(s, { type: "openStart", path: p, fileName: p });
    s = tabsReducer(s, { type: "activate", tabId: 2 });
    s = tabsReducer(s, { type: "close", tabId: 2 }); expect(s.activeId).toBe(3);
    s = tabsReducer(s, { type: "close", tabId: 3 }); expect(s.activeId).toBe(1);
    s = tabsReducer(s, { type: "close", tabId: 1 }); expect(s.activeId).toBeNull(); expect(s.tabs).toEqual([]);
  });
  it("unknown tab ids leave close and activate unchanged", () => {
    const s = tabsReducer(s0, { type: "openStart", path: "a", fileName: "a" });
    expect(tabsReducer(s, { type: "close", tabId: 99 })).toEqual(s);
    expect(tabsReducer(s, { type: "activate", tabId: 99 })).toEqual(s);
  });
  it("newHome reuses an existing home tab", () => {
    let s = tabsReducer(s0, { type: "openStart", path: "a", fileName: "a" });
    s = tabsReducer(s, { type: "newHome" }); s = tabsReducer(s, { type: "activate", tabId: 1 }); s = tabsReducer(s, { type: "newHome" });
    expect(s.tabs.map((t) => t.kind)).toEqual(["loading", "home"]); expect(s.activeId).toBe(2);
  });
  const three = () => { let s = s0; for (const n of ["a", "b", "c"]) s = tabsReducer(s, { type: "openStart", path: n, fileName: n }); return s; };
  it("move reorders and keeps the active tab", () => {
    const s = three();
    expect(tabsReducer(s, { type: "move", tabId: 1, to: 3 }).tabs.map((t) => t.id)).toEqual([2, 3, 1]);
    expect(tabsReducer(s, { type: "move", tabId: 3, to: 0 }).tabs.map((t) => t.id)).toEqual([3, 1, 2]);
    expect(tabsReducer(s, { type: "move", tabId: 1, to: 3 }).activeId).toBe(s.activeId);
  });
  it("move to the same place is a no-op", () => {
    const s = three();
    expect(tabsReducer(s, { type: "move", tabId: 2, to: 1 })).toBe(s);
    expect(tabsReducer(s, { type: "move", tabId: 2, to: 2 })).toBe(s);
  });
  it("cycle wraps in both directions", () => {
    let s = s0; for (const p of ["a", "b", "c"]) s = tabsReducer(s, { type: "openStart", path: p, fileName: p });
    expect(tabsReducer(s, { type: "cycle", dir: 1 }).activeId).toBe(1);
    expect(tabsReducer(tabsReducer(s, { type: "activate", tabId: 1 }), { type: "cycle", dir: -1 }).activeId).toBe(3);
  });
  it("needsPassword marks the tab and remembers a wrong attempt", () => {
    let s = tabsReducer(s0, { type: "openStart", path: "e", fileName: "e" });
    s = tabsReducer(s, { type: "needsPassword", tabId: 1, wrong: true });
    expect(activeTab(s)).toMatchObject({ kind: "password", wrongPassword: true });
  });
  it("zoom and panel are per tab", () => {
    let s = tabsReducer(tabsReducer(s0, { type: "openStart", path: "a", fileName: "a" }), { type: "openStart", path: "b", fileName: "b" });
    s = tabsReducer(s, { type: "zoom", tabId: 1, zoom: 1.5 }); s = tabsReducer(s, { type: "panel", tabId: 2, panel: "none" });
    expect(s.tabs.map((t) => [t.zoom, t.panel])).toEqual([[1.5, "thumbs"], [1, "none"]]);
  });
  it("search is per tab and starts closed", () => {
    let s = tabsReducer(tabsReducer(s0, { type: "openStart", path: "a", fileName: "a" }), { type: "openStart", path: "b", fileName: "b" });
    s = tabsReducer(s, { type: "search", tabId: 1, search: { open: true, query: "x" } });
    expect(s.tabs.map((t) => t.search)).toEqual([{ open: true, query: "x", current: 0 }, { open: false, query: "", current: 0 }]);
  });
  it("revertHome turns a loading tab back into a fresh home tab in place", () => {
    let s = tabsReducer(s0, { type: "newHome" });
    s = tabsReducer(s, { type: "openStart", path: "a", fileName: "a" });
    s = tabsReducer(s, { type: "revertHome", tabId: 1 });
    expect(s.tabs).toHaveLength(1);
    expect(activeTab(s)).toMatchObject({ id: 1, kind: "home", path: null, fileName: "", doc: null });
  });
  it("tabWithDoc finds by docId", () => {
    let s = tabsReducer(s0, { type: "openStart", path: "a", fileName: "a" });
    s = tabsReducer(s, { type: "opened", tabId: 1, doc: doc(7) });
    expect(tabWithDoc(s, 7)?.id).toBe(1); expect(tabWithDoc(s, 8)).toBeNull();
  });
  it("useTabs applies back-to-back dispatches synchronously", () => {
    const { result } = renderHook(() => useTabs());
    act(() => {
      result.current.dispatch({ type: "openStart", path: "a", fileName: "a" });
      result.current.dispatch({ type: "openStart", path: "b", fileName: "b" });
      expect(result.current.get().tabs.map((t) => t.id)).toEqual([1, 2]);
    });
    expect(result.current.state.tabs.map((t) => t.id)).toEqual([1, 2]);
  });

  describe("page edits", () => {
    const opened = () => {
      let s = tabsReducer(s0, { type: "openStart", path: "C:\a.pdf", fileName: "a.pdf" });
      return tabsReducer(s, { type: "opened", tabId: 1, doc: doc(7) });
    };
    it("edited marks dirty", () => {
      const s = tabsReducer(opened(), { type: "edited", tabId: 1, doc: { ...doc(7), canUndo: true } });
      expect(activeTab(s)).toMatchObject({ dirty: true, doc: { canUndo: true } });
    });
    it("saved clears dirty and records first save", () => {
      let s = tabsReducer(opened(), { type: "edited", tabId: 1, doc: doc(7) });
      expect(activeTab(s)?.firstSaveAsked).toBe(false);
      s = tabsReducer(s, { type: "saved", saveOptionsVersion: 0, tabId: 1, doc: doc(7), path: "C:\b.pdf", fileName: "b.pdf" });
      expect(activeTab(s)).toMatchObject({ dirty: false, firstSaveAsked: true, path: "C:\b.pdf", fileName: "b.pdf" });
      const t = tabsReducer(opened(), { type: "firstSaveAsked", tabId: 1 });
      expect(activeTab(t)?.firstSaveAsked).toBe(true);
    });
    it("newHome goes to idle home", () => {
      let s = tabsReducer(s0, { type: "newHome" });
      s = tabsReducer(s, { type: "openStart", path: "a", fileName: "a" });
      s = tabsReducer(s, { type: "opened", tabId: 1, doc: doc(7) });
      s = tabsReducer(s, { type: "newHome" }); // home tab id 2
      s = tabsReducer(s, { type: "activate", tabId: 1 });
      s = tabsReducer(s, { type: "newHome" });
      expect(s.tabs.map((t) => t.kind)).toEqual(["doc", "home"]);
      expect(s.activeId).toBe(2);
    });
    it("newHome opens a fresh home when the home tab has a tool open", () => {
      let s = tabsReducer(s0, { type: "newHome" });
      s = tabsReducer(s, { type: "homeTool", tabId: 1, tool: "merge" });
      s = tabsReducer(s, { type: "newHome" });
      expect(s.tabs.map((t) => [t.id, t.kind, t.homeTool])).toEqual([[1, "home", "merge"], [2, "home", null]]);
      expect(s.activeId).toBe(2);
    });
    it("opening a file never replaces a home tab that has a tool open", () => {
      let s = tabsReducer(s0, { type: "newHome" });
      s = tabsReducer(s, { type: "homeTool", tabId: 1, tool: "merge" });
      expect(openTargetId(s)).toBe(2);
      s = tabsReducer(s, { type: "openStart", path: "a", fileName: "a" });
      expect(s.tabs.map((t) => [t.id, t.kind, t.homeTool])).toEqual([[1, "home", "merge"], [2, "loading", null]]);
      expect(s.activeId).toBe(2);
      s = tabsReducer(s, { type: "homeTool", tabId: 1, tool: null });
      s = tabsReducer(s, { type: "activate", tabId: 1 });
      expect(openTargetId(s)).toBe(1); // araç kapanınca boş ana sayfa yine yeniden kullanılır
    });
    it("the soft limit is 30 tabs", () => { expect(TAB_SOFT_LIMIT).toBe(30); });
  });
});

it("reloaded clears dirty, external and nav", () => {
  let s = tabsReducer(initialTabs, { type: "openStart", path: "a", fileName: "a" });
  s = tabsReducer(s, { type: "opened", tabId: 1, doc: doc(1) });
  s = tabsReducer(s, { type: "edited", tabId: 1, doc: doc(1) });
  s = tabsReducer(s, { type: "external", tabId: 1, status: "changed" });
  s = tabsReducer(s, { type: "nav", tabId: 1, nav: { back: [{ page: 3, offsetFrac: 0 }], forward: [] } });
  s = tabsReducer(s, { type: "pos", tabId: 1, pos: { page: 9, offsetFrac: 0.5 } });
  s = tabsReducer(s, { type: "reloaded", tabId: 1, doc: doc(1) });
  expect(s.tabs[0]).toMatchObject({ dirty: false, external: null, nav: { back: [], forward: [] }, pos: { page: 1, offsetFrac: 0.5 } });
});
