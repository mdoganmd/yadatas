import { Annotation } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { act, render, screen } from "@testing-library/react";
import { useReducer, useRef, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MdScreen } from "../api/core";
import { setLang, t } from "../i18n";
import { activeTab, initialTabs, tabsReducer, type TabsState } from "../tabs/tabs";
import { MdEditor, normalizeEol, type MdEditorApi, type MdHistory } from "./MdEditor";
import { forgetEditor } from "./editorMemo";
import { inMdEditor } from "./inMdEditor";

const api = vi.hoisted(() => ({ mdRender: vi.fn(), mdImage: vi.fn(), mdResolveLink: vi.fn(), openExternal: vi.fn() }));
vi.mock("../api/core", () => api);

const screenOf = (text: string): MdScreen => ({ html: `<p>${text}</p>`, headings: [], images: [], webImages: 0, failedImages: 0 });
const start = (text: string): TabsState => tabsReducer(tabsReducer(initialTabs, { type: "openStart", path: "D:\\n\\a.md", fileName: "a.md" }), { type: "mdOpened", tabId: 1, open: { path: "D:\\n\\a.md", fileName: "a.md", text, encoding: "utf8", lineEnding: "lf", stamp: { size: 1, mtimeMs: 1 } } });

/** Gerçek sekme durumuyla çalışan düzenleyici (App'in yaptığı gibi mdEdited gönderir). */
function Harness({ text, apiRef, onHist, onText, query, onFind }: { text: string; apiRef: { current: MdEditorApi | null }; onHist?(h: MdHistory): void; onText?(x: string, prev: string): void; query?: string; onFind?(r: { current: number; total: number }): void }) {
  const [s, dispatch] = useReducer(tabsReducer, text, start);
  const [shown, setShown] = useState(true); // okuma moduna geçiş: düzenleyici sökülür, geri gelir
  Object.assign(globalThis, { __toggle: () => setShown((x) => !x), __dispatch: dispatch });
  const tab = activeTab(s)!;
  const seen = useRef(tab);
  seen.current = tab;
  (globalThis as { __tab?: () => typeof tab }).__tab = () => seen.current;
  return !shown ? null : <MdEditor tab={tab} apiRef={apiRef} query={query} onFind={onFind} onHistoryChange={onHist} onChange={(x, prev) => { onText?.(x, prev); dispatch({ type: "mdEdited", tabId: 1, text: x }); }} onOpenLink={() => {}} />;
}
const tabNow = () => (globalThis as unknown as { __tab: () => ReturnType<typeof activeTab> }).__tab()!;
const cmView = () => EditorView.findFromDOM(document.querySelector<HTMLElement>(".cm-editor")!)!;
const type = (text: string, at?: number) => act(() => { const v = cmView(); v.dispatch({ changes: { from: at ?? v.state.doc.length, insert: text }, userEvent: "input.type" }); });

beforeEach(() => {
  forgetEditor(1);
  setLang("tr");
  vi.clearAllMocks();
  api.mdRender.mockImplementation(async (text: string) => screenOf(text));
  // jsdom'da CodeMirror'ın ölçümü için gereken yerleşim işlevleri
  const rect = { x: 0, y: 0, top: 0, left: 0, bottom: 0, right: 0, width: 0, height: 0, toJSON: () => ({}) };
  Range.prototype.getBoundingClientRect = () => rect as DOMRect;
  Range.prototype.getClientRects = () => ({ length: 0, item: () => null, [Symbol.iterator]: [][Symbol.iterator] }) as unknown as DOMRectList;
});
afterEach(() => vi.useRealTimers());

describe("MdEditor", () => {
  it("pasted_crlf_and_cr_become_lf", () => {
    render(<Harness text="" apiRef={{ current: null }} />);
    const v = cmView();
    const filtered = v.state.facet(EditorView.clipboardInputFilter).reduce((s, f) => f(s, v.state), "a\r\nb\rc");
    expect(filtered).toBe("a\nb\nc");
    expect(normalizeEol("a\r\nb\rc")).toBe("a\nb\nc");
    type(filtered);
    expect(tabNow().md!.text).toBe("a\nb\nc"); // kayıtta \n → \r\n çevrilir; \r kalmadığı için \r\r\n çıkmaz
    expect(tabNow().md!.text).not.toContain("\r");
  });

  it("typing_updates_text_and_dirty", async () => {
    const ref = { current: null as MdEditorApi | null };
    render(<Harness text="abc" apiRef={ref} />);
    expect(tabNow().dirty).toBe(false); // düzenleme görünümünü açmak kirletmez
    type("d");
    expect(tabNow().md!.text).toBe("abcd");
    expect(tabNow().dirty).toBe(true);
    act(() => ref.current!.undo());
    expect(tabNow().dirty).toBe(false);
  });

  it("ctrl_s_works_inside_editor", () => {
    render(<Harness text="abc" apiRef={{ current: null }} />);
    const seen = vi.fn();
    window.addEventListener("keydown", seen);
    const ev = new KeyboardEvent("keydown", { key: "s", ctrlKey: true, bubbles: true, cancelable: true });
    document.querySelector(".cm-content")!.dispatchEvent(ev);
    window.removeEventListener("keydown", seen);
    expect(seen).toHaveBeenCalledTimes(1); // CodeMirror yutmaz: App'in dinleyicisine ulaşır
    expect(inMdEditor(ev.target)).toBe(true);
    expect(inMdEditor(document.body)).toBe(false);
  });

  it("history_change_reported", () => {
    const ref = { current: null as MdEditorApi | null }, onHist = vi.fn();
    render(<Harness text="abc" apiRef={ref} onHist={onHist} />);
    expect(ref.current!.canUndo()).toBe(false);
    type("x");
    expect(onHist).toHaveBeenLastCalledWith({ canUndo: true, canRedo: false });
    act(() => ref.current!.undo());
    expect(onHist).toHaveBeenLastCalledWith({ canUndo: false, canRedo: true });
    act(() => ref.current!.redo());
    expect(tabNow().md!.text).toBe("abcx");
    expect(onHist).toHaveBeenLastCalledWith({ canUndo: true, canRedo: false });
  });

  it("undo_redo_via_titlebar_api", () => {
    const ref = { current: null as MdEditorApi | null };
    render(<Harness text="" apiRef={ref} />);
    type("bir"); type(" iki");
    act(() => ref.current!.undo());
    expect(tabNow().md!.text).toBe("");
    act(() => ref.current!.redo());
    expect(tabNow().md!.text).toBe("bir iki");
  });

  it("preview_requests_do_not_pile_up", async () => {
    vi.useFakeTimers();
    render(<Harness text="" apiRef={{ current: null }} />);
    await act(async () => { await vi.advanceTimersByTimeAsync(200); });
    api.mdRender.mockClear();
    for (const c of "abcde") { type(c); await act(async () => { await vi.advanceTimersByTimeAsync(30); }); }
    await act(async () => { await vi.advanceTimersByTimeAsync(400); });
    expect(api.mdRender.mock.calls.length).toBeLessThanOrEqual(2);
    expect(api.mdRender).toHaveBeenLastCalledWith("abcde", "D:\\n\\a.md");
    expect(document.querySelector(".md-card")!.textContent).toBe("abcde");
  });

  it("find_selects_and_wraps", () => {
    const ref = { current: null as MdEditorApi | null };
    render(<Harness text="Ab ab AB" apiRef={ref} />);
    expect(ref.current!.find("ab", 1)).toEqual({ current: 1, total: 3 });
    expect(ref.current!.find("ab", 1)).toEqual({ current: 2, total: 3 });
    expect(ref.current!.find("ab", -1)).toEqual({ current: 1, total: 3 });
    expect(ref.current!.find("ab", -1)).toEqual({ current: 3, total: 3 });
    expect(ref.current!.find("yok", 1)).toEqual({ current: 0, total: 0 });
  });

  it("editor_find_selects_match", () => {
    const ref = { current: null as MdEditorApi | null };
    render(<Harness text="Isık ısık İSİK" apiRef={ref} />);
    expect(ref.current!.find("ISIK", 1)).toEqual({ current: 1, total: 3 }); // ı/İ/I/i aynı sayılır
    const sel = cmView().state.selection.main;
    expect([sel.from, sel.to]).toEqual([0, 4]);
    ref.current!.find("ISIK", 1);
    expect(cmView().state.selection.main.from).toBe(5);
    expect(document.querySelector(".cm-search")).toBeNull(); // CodeMirror'ın kendi paneli açılmaz
  });
  it("onchange_reports_previous_text", () => {
    const ref = { current: null as MdEditorApi | null };
    const calls: [string, string][] = [];
    render(<Harness text="ab" apiRef={ref} onText={(x, p) => calls.push([x, p])} />);
    type("c");
    expect(calls).toEqual([["abc", "ab"]]);
    act(() => { cmView().dispatch({ changes: { from: 0, insert: "z" }, annotations: [Annotation.define<boolean>().of(true)] }); });
    expect(calls).toHaveLength(2); // başka bir açıklama dış güncelleme sayılmaz
  });

  it("external_change_is_not_reported_and_typing_reports_exact_prev", () => {
    const ref = { current: null as MdEditorApi | null };
    const calls: [string, string][] = [];
    render(<Harness text="abc" apiRef={ref} onText={(x, p) => calls.push([x, p])} />);
    const g = globalThis as unknown as { __dispatch(a: unknown): void };
    act(() => g.__dispatch({ type: "mdReloaded", tabId: 1, open: { path: "D:\n\a.md", fileName: "a.md", text: "xyz", encoding: "utf8", lineEnding: "lf", stamp: { size: 1, mtimeMs: 2 } } }));
    expect(cmView().state.doc.toString()).toBe("xyz");
    expect(calls).toEqual([]); // dışarıdan gelen değişiklik bildirilmez
    type("!");
    expect(calls).toEqual([["xyz!", "xyz"]]); // prevText dış değişikliği içerir
  });
  it("edit_counter_refreshes_on_preview_timer", () => {
    vi.useFakeTimers();
    const ref = { current: null as MdEditorApi | null }, onFind = vi.fn();
    render(<Harness text="ab" apiRef={ref} query="ab" onFind={onFind} />);
    expect(onFind).toHaveBeenLastCalledWith({ current: 1, total: 1 });
    type(" ab");
    expect(onFind).toHaveBeenCalledTimes(1); // gecikmeden önce yenilenmez
    act(() => { vi.advanceTimersByTime(200); });
    expect(onFind).toHaveBeenLastCalledWith(expect.objectContaining({ total: 2 }));
    vi.useRealTimers();
  });

  it("edit_counter_survives_selection_only_update_within_delay", () => {
    vi.useFakeTimers();
    const ref = { current: null as MdEditorApi | null }, onFind = vi.fn();
    render(<Harness text="ab" apiRef={ref} query="ab" onFind={onFind} />);
    type(" ab");
    act(() => { vi.advanceTimersByTime(50); cmView().dispatch({ selection: { anchor: 0 } }); }); // ok tuşu: yalnız seçim değişir, zamanlayıcı yeniden kurulur
    act(() => { vi.advanceTimersByTime(200); });
    expect(onFind).toHaveBeenLastCalledWith(expect.objectContaining({ total: 2 }));
    vi.useRealTimers();
  });

  it("history_selection_survive_mode_switch", () => {
    const ref = { current: null as MdEditorApi | null }, onHist = vi.fn();
    render(<Harness text="abc" apiRef={ref} onHist={onHist} />);
    type("d");
    act(() => cmView().dispatch({ selection: { anchor: 1 } }));
    const g = globalThis as unknown as { __toggle(): void };
    act(() => g.__toggle()); // okuma modu: düzenleyici kalktı
    expect(document.querySelector(".cm-editor")).toBeNull();
    act(() => g.__toggle());
    expect(cmView().state.selection.main.head).toBe(1);
    expect(ref.current!.canUndo()).toBe(true);
    expect(onHist).toHaveBeenLastCalledWith({ canUndo: true, canRedo: false }); // geri yüklenince düğme açılır
    act(() => ref.current!.undo()); // Ctrl+Z yazılan metni geri alır
    expect(tabNow().md!.text).toBe("abc");
  });

  it("external_text_keeps_cursor_and_history", () => {
    const ref = { current: null as MdEditorApi | null };
    render(<Harness text={"abc\ndef"} apiRef={ref} />);
    act(() => cmView().dispatch({ selection: { anchor: 6 } }));
    type("!");
    expect(cmView().state.selection.main.head).toBe(6);
    const g = globalThis as unknown as { __dispatch(a: unknown): void };
    act(() => g.__dispatch({ type: "mdReloaded", tabId: 1, open: { path: "D:\\n\\a.md", fileName: "a.md", text: "abcX\ndef!", encoding: "utf8", lineEnding: "lf", stamp: { size: 1, mtimeMs: 2 } } }));
    expect(cmView().state.doc.toString()).toBe("abcX\ndef!");
    expect(cmView().state.selection.main.head).toBe(7); // imleç eklenen karakter kadar kaydı
    act(() => ref.current!.undo()); // yalnız kullanıcının yazdığı geri alınır; dışarıdan geleni geçmişe girmedi
    expect(cmView().state.doc.toString()).toBe("abcX\ndef");
    act(() => ref.current!.undo());
    expect(cmView().state.doc.toString()).toBe("abcX\ndef");
  });

  it("format_button_applies_to_selection", async () => {
    const ref = { current: null as MdEditorApi | null };
    render(<Harness text="abc" apiRef={ref} />);
    act(() => cmView().dispatch({ selection: { anchor: 0, head: 3 } }));
    act(() => screen.getByRole("button", { name: t("md.fmtBold") }).click());
    expect(tabNow().md!.text).toBe("**abc**");
  });
});
