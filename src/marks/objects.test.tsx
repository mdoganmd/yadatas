import { readFileSync } from "node:fs";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ApplyMarkResult, DocInfo, MarkView, PageBitmap } from "../api/core";
import { setLang, t } from "../i18n";
import { initialMarkState, type MarkState } from "./marks";

const bitmap: PageBitmap = { width: 1, height: 1, downscaled: false, fontSubstituted: false, data: new ImageData(new Uint8ClampedArray(4), 1, 1) };
let rev = 0;
const doc = (): DocInfo => ({ docId: 1, pageCount: 1, pages: [{ widthPt: 595, heightPt: 842 }], fileName: "x.pdf", resume: null, keys: [`k${rev}`], renderKeys: [`k${rev}`], signed: false, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true } });
let list: MarkView[] = [];
let skipped = false;
let hiddenBehind = false;
const pageMarksFn = vi.fn(async (_d: number, _i: number) => ({ marks: list, skipped }));
const applyMark = vi.fn(async (_d: number, _i: number, op: { kind: string; id?: number; mark?: MarkView["mark"] }): Promise<ApplyMarkResult> => {
  if (op.kind === "update") list = list.map((m) => (m.id === op.id ? { ...m, mark: op.mark! } : m));
  else if (op.kind === "delete") list = list.filter((m) => m.id !== op.id);
  else if (op.kind === "add") list = [...list, { id: 100 + list.length, origin: { kind: "new" }, mark: op.mark! }];
  else if (op.kind === "lower") list = list.map((m) => (m.id === op.id ? { ...m, behind: true } : m));
  else if (op.kind === "raise") list = list.map((m) => (m.id === op.id ? { ...m, behind: false } : m));
  return { info: doc(), marks: list, droppedHistory: false, behindHidden: op.kind === "lower" && hiddenBehind };
});
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  renderPage: async () => ({ ...bitmap }),
  setGeneration: async () => {},
  reportFirstPaint: async () => {},
  pageLinks: async () => [],
  pageText: async () => [],
  pageMarks: (d: number, i: number) => pageMarksFn(d, i),
  applyMark: (d: number, i: number, op: never) => applyMark(d, i, op),
}));
import { needsSettle, settle } from "../viewer/editEpoch";
import { Viewer } from "../viewer/Viewer";
import { MarkToolbar } from "./MarkToolbar";

const K = Math.round(595 * 4 / 3) / 595;
const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });
const ev = (target: EventTarget, type: string, pt: { x: number; y: number }, buttons?: number) =>
  act(() => {
    const e = new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, buttons: buttons ?? (type === "pointermove" ? 1 : 0), clientX: pt.x * K, clientY: pt.y * K });
    Object.defineProperty(e, "pointerId", { value: 1 });
    target.dispatchEvent(e);
  });
const IMG: MarkView = { id: 5, origin: { kind: "new" }, mark: { kind: "image", rect: { x: 100, y: 100, w: 100, h: 50 }, image: 1 } };
const BOX: MarkView = { id: 6, origin: { kind: "new" }, mark: { kind: "textBox", rect: { x: 100, y: 300, w: 200, h: 30 }, text: "Merhaba", font: "calibri", size: 14, bold: false, italic: false, color: [29, 34, 44], bake: false } };
const INK: MarkView = { id: 7, origin: { kind: "new" }, mark: { kind: "ink", strokes: [[{ x: 300, y: 500 }, { x: 400, y: 500 }]], color: [77, 163, 255], width: 3, highlighter: false } };
const NOTE: MarkView = { id: 8, origin: { kind: "new" }, mark: { kind: "note", at: { x: 400, y: 100 }, text: "İlk satır\nİkinci", created: "D:20261118142000+03'00'" } };

function mount(mark: Partial<MarkState>, over: Record<string, unknown> = {}) {
  const s = { ...initialMarkState, open: true, ...mark };
  const props = { doc: doc(), zoom: 1, initialPos: null, onPosition: vi.fn(), onNotice: vi.fn(), notified: new Set<string>(), jumpTo: null, hits: [], currentHit: null, onLink: vi.fn(), onHoverLink: vi.fn(), onZoom: vi.fn(), onLiveZoom: vi.fn(), onMarkApplied: vi.fn(), mark: s, ...over };
  const ui = (p: typeof props) => <><Viewer {...p} />{p.mark.open && <MarkToolbar s={p.mark} onChange={() => {}} onClose={() => {}} />}</>;
  return { ...render(ui(props)), props };
}
const sent = () => applyMark.mock.calls.map((c) => c[2]);
const page = (c: HTMLElement) => c.querySelector(".page")!;
async function select(c: HTMLElement, pt: { x: number; y: number }) {
  await flush();
  await ev(page(c), "pointerdown", pt);
  await ev(window, "pointerup", pt);
  await flush();
}

beforeEach(() => {
  setLang("tr"); applyMark.mockClear(); pageMarksFn.mockClear(); list = [IMG, BOX, INK, NOTE]; skipped = false; rev = 0;
  window.matchMedia = ((s: string) => ({ matches: false, media: s, addEventListener() {}, removeEventListener() {} })) as unknown as typeof window.matchMedia;
  vi.spyOn(window, "requestAnimationFrame").mockImplementation(() => 0);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(900);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});
afterEach(() => vi.restoreAllMocks());

describe("object editing", () => {
  it("click selects object only in Seç", async () => {
    const a = mount({ tool: "select" });
    await select(a.container, { x: 150, y: 120 });
    expect(a.container.querySelector(".obj-frame")).not.toBeNull();
    a.unmount();
    const b = mount({ tool: "select", open: false });
    await select(b.container, { x: 150, y: 120 });
    expect(b.container.querySelector(".obj-frame")).toBeNull(); // araç çubuğu kapalı: seçilmez
    b.unmount();
    const c = mount({ tool: "pen" });
    await select(c.container, { x: 150, y: 120 });
    expect(c.container.querySelector(".obj-frame")).toBeNull(); // çizim aracı: fare yalnız aracın
  });

  it("clicking empty space clears the selection; a thin ink is hit only near its line", async () => {
    const { container } = mount({ tool: "select" });
    await select(container, { x: 350, y: 501 });
    expect(container.querySelector(".obj-frame")).not.toBeNull();
    await select(container, { x: 350, y: 540 });
    expect(container.querySelector(".obj-frame")).toBeNull();
  });

  it("drag moves and sends Update", async () => {
    const { container } = mount({ tool: "select" });
    await flush();
    await ev(page(container), "pointerdown", { x: 150, y: 120 });
    await ev(window, "pointermove", { x: 180, y: 140 });
    await ev(window, "pointerup", { x: 180, y: 140 });
    await flush();
    expect(sent()).toEqual([{ kind: "update", id: 5, mark: { kind: "image", rect: { x: 130, y: 120, w: 100, h: 50 }, image: 1 } }]);
  });

  it("a click without movement sends nothing", async () => {
    const { container } = mount({ tool: "select" });
    await select(container, { x: 150, y: 120 });
    expect(applyMark).not.toHaveBeenCalled();
  });

  it("corner resize keeps image ratio", async () => {
    const { container } = mount({ tool: "select" });
    await select(container, { x: 150, y: 120 });
    const h = container.querySelector(".obj-handle[data-corner=br]")!;
    await ev(h, "pointerdown", { x: 200, y: 150 });
    await ev(window, "pointermove", { x: 300, y: 160 });
    await ev(window, "pointerup", { x: 300, y: 160 });
    await flush();
    expect(sent()).toEqual([{ kind: "update", id: 5, mark: { kind: "image", rect: { x: 100, y: 100, w: 200, h: 100 }, image: 1 } }]);
  });

  it("text box corners resize freely and anchor the opposite corner", async () => {
    const { container } = mount({ tool: "select" });
    await select(container, { x: 150, y: 310 });
    const h = container.querySelector(".obj-handle[data-corner=tl]")!;
    await ev(h, "pointerdown", { x: 100, y: 300 });
    await ev(window, "pointermove", { x: 80, y: 290 });
    await ev(window, "pointerup", { x: 80, y: 290 });
    await flush();
    expect(sent()[0]).toMatchObject({ kind: "update", id: 6, mark: { rect: { x: 80, y: 290, w: 220, h: 40 } } });
  });

  it("arrow keys nudge 1pt, shift 10pt", async () => {
    const { container } = mount({ tool: "select" });
    await select(container, { x: 150, y: 120 });
    fireEvent.keyDown(container.querySelector(".canvas")!, { key: "ArrowRight" });
    await flush();
    fireEvent.keyDown(container.querySelector(".canvas")!, { key: "ArrowDown", shiftKey: true });
    await flush();
    const rects = sent().map((o) => (o as { mark: { rect: { x: number; y: number } } }).mark.rect);
    expect(rects).toEqual([{ x: 101, y: 100, w: 100, h: 50 }, { x: 101, y: 110, w: 100, h: 50 }]);
  });

  it("arrow keys do nothing without a selection and do not act while typing", async () => {
    const { container } = mount({ tool: "select" });
    await flush();
    fireEvent.keyDown(container.querySelector(".canvas")!, { key: "ArrowRight" });
    await select(container, { x: 150, y: 120 });
    const input = document.createElement("input");
    document.body.appendChild(input);
    input.focus();
    fireEvent.keyDown(input, { key: "ArrowRight" });
    fireEvent.keyDown(input, { key: "Delete" });
    await flush();
    expect(applyMark).not.toHaveBeenCalled();
    input.remove();
  });

  it("Delete removes selected", async () => {
    const { container } = mount({ tool: "select" });
    await select(container, { x: 150, y: 120 });
    fireEvent.keyDown(container.querySelector(".canvas")!, { key: "Delete" });
    await flush();
    expect(sent()).toEqual([{ kind: "delete", id: 5 }]);
    expect(container.querySelector(".obj-frame")).toBeNull();
  });

  it("Esc clears the selection before anything else", async () => {
    const { container } = mount({ tool: "select" });
    await select(container, { x: 150, y: 120 });
    const e = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
    const later = vi.fn();
    window.addEventListener("keydown", later);
    act(() => { container.querySelector(".canvas")!.dispatchEvent(e); });
    window.removeEventListener("keydown", later);
    expect(container.querySelector(".obj-frame")).toBeNull();
    expect(later).not.toHaveBeenCalled(); // üst dinleyicilere (araç/çubuk) ulaşmaz
  });

  it("context row: front, back, delete buttons work", async () => {
    const { container } = mount({ tool: "select" });
    await select(container, { x: 150, y: 120 });
    const row = document.querySelector(".ctx-obj")!;
    expect(row).not.toBeNull();
    fireEvent.click(row.querySelector(`[aria-label="${t("mark.front")}"]`)!);
    await flush();
    fireEvent.click(row.querySelector(`[aria-label="${t("mark.back")}"]`)!);
    await flush();
    fireEvent.click(row.querySelector(`[aria-label="${t("mark.delete")}"]`)!);
    await flush();
    expect(sent()).toEqual([{ kind: "raise", id: 5 }, { kind: "lower", id: 5 }, { kind: "delete", id: 5 }]);
  });

  it("send backward at the bottom sets behind, bring forward clears it, hidden notice is shown", async () => {
    hiddenBehind = true;
    const { container, props } = mount({ tool: "select" });
    await select(container, { x: 150, y: 120 });
    const row = () => document.querySelector(".ctx-obj")!;
    const back = () => row().querySelector<HTMLButtonElement>(`[aria-label="${t("mark.back")}"]`)!;
    expect(back().disabled).toBe(false);
    fireEvent.click(back());
    await flush();
    expect(list[0].behind).toBe(true);
    expect(back().disabled).toBe(true);
    expect(props.onNotice).toHaveBeenCalledWith(t("mark.behindHidden"));
    fireEvent.click(row().querySelector(`[aria-label="${t("mark.front")}"]`)!);
    await flush();
    expect(list[0].behind).toBe(false);
    expect(back().disabled).toBe(false);
    hiddenBehind = false;
  });

  it("context row shows font controls for text box only", async () => {
    const { container } = mount({ tool: "select" });
    await select(container, { x: 150, y: 310 });
    const font = `[aria-label^="${t("mark.font")}"]`;
    expect(document.querySelector(`.ctx-obj ${font}`)).not.toBeNull();
    expect(document.querySelector(`.ctx-obj [aria-label="${t("mark.bold")}"]`)).not.toBeNull();
    await select(container, { x: 150, y: 120 }); // görsel
    expect(document.querySelector(`.ctx-obj ${font}`)).toBeNull();
    expect(document.querySelector(".ctx-obj")).not.toBeNull();
    await select(container, { x: 350, y: 500 }); // çizgi: renk var, yazı tipi yok
    expect(document.querySelector(`.ctx-obj ${font}`)).toBeNull();
    expect(document.querySelector(".ctx-obj .swatches")).not.toBeNull();
  });

  it("text box settings update the box", async () => {
    const { container } = mount({ tool: "select" });
    await select(container, { x: 150, y: 310 });
    fireEvent.click(document.querySelector(`.ctx-obj [aria-label="${t("mark.bold")}"]`)!);
    await flush();
    fireEvent.click(document.querySelector(`.ctx-obj [aria-label^="${t("mark.font")}"]`)!);
    fireEvent.click(document.querySelector("[role=option][data-font=timesNewRoman]")!);
    await flush();
    expect(sent().map((o) => (o as { mark: object }).mark)).toMatchObject([{ bold: true }, { font: "timesNewRoman", bold: true }]);
  });

  it("text box double-click edits and grows downward", async () => {
    const { container } = mount({ tool: "select" });
    await select(container, { x: 150, y: 310 });
    fireEvent.doubleClick(page(container), { clientX: 150 * K, clientY: 310 * K });
    await flush();
    const ta = container.querySelector<HTMLTextAreaElement>("textarea.tb-editor")!;
    expect(ta).not.toBeNull();
    expect(ta.value).toBe("Merhaba");
    expect(ta.style.top).toBe(`${Math.round(300 * K)}px`); // üst kenar sabit
    Object.defineProperty(ta, "scrollHeight", { configurable: true, value: 120 });
    fireEvent.change(ta, { target: { value: "Merhaba\nğüşıöç İ\nüç" } });
    expect(ta.style.height).toBe("120px"); // yazı uzadıkça aşağı büyür
    expect(ta.style.top).toBe(`${Math.round(300 * K)}px`);
    fireEvent.blur(ta);
    await flush();
    expect(sent()).toEqual([{ kind: "update", id: 6, mark: { ...BOX.mark, text: "Merhaba\nğüşıöç İ\nüç" } }]);
    expect(container.querySelector("textarea.tb-editor")).toBeNull();
  });

  it("Esc in the text box finishes editing without reaching the viewer", async () => {
    const { container } = mount({ tool: "select" });
    await select(container, { x: 150, y: 310 });
    fireEvent.doubleClick(page(container), { clientX: 150 * K, clientY: 310 * K });
    await flush();
    const ta = container.querySelector<HTMLTextAreaElement>("textarea.tb-editor")!;
    ta.focus();
    fireEvent.change(ta, { target: { value: "x" } });
    fireEvent.keyDown(ta, { key: "Escape" });
    await flush();
    expect(container.querySelector("textarea.tb-editor")).toBeNull();
    expect(sent()).toHaveLength(1);
  });

  it("clearing a text box deletes it", async () => {
    const { container } = mount({ tool: "select" });
    await select(container, { x: 150, y: 310 });
    fireEvent.doubleClick(page(container), { clientX: 150 * K, clientY: 310 * K });
    await flush();
    const ta = container.querySelector<HTMLTextAreaElement>("textarea.tb-editor")!;
    fireEvent.change(ta, { target: { value: "  " } });
    fireEvent.blur(ta);
    await flush();
    expect(sent()).toEqual([{ kind: "delete", id: 6 }]);
  });

  it("Text tool: click opens an empty editor and Add is sent only with text", async () => {
    const { container } = mount({ tool: "text" });
    await flush();
    await ev(container.querySelector(".marklayer")!, "pointerdown", { x: 50, y: 60 });
    await flush();
    const ta = container.querySelector<HTMLTextAreaElement>("textarea.tb-editor")!;
    expect(ta).not.toBeNull();
    expect(applyMark).not.toHaveBeenCalled();
    fireEvent.change(ta, { target: { value: "Çğİş" } });
    fireEvent.blur(ta);
    await flush();
    expect(sent()[0]).toMatchObject({ kind: "add", mark: { kind: "textBox", text: "Çğİş", font: "arial", rect: { x: 50, y: 60 } } });
  });

  it("settle() commits an open text box without blur (close/save paths)", async () => {
    const { container } = mount({ tool: "text" });
    await flush();
    await ev(container.querySelector(".marklayer")!, "pointerdown", { x: 50, y: 60 });
    await flush();
    fireEvent.change(container.querySelector<HTMLTextAreaElement>("textarea.tb-editor")!, { target: { value: "Kapanış" } });
    expect(applyMark).not.toHaveBeenCalled();
    await act(() => settle(1));
    expect(sent()[0]).toMatchObject({ kind: "add", mark: { kind: "textBox", text: "Kapanış" } });
  });

  async function startNewBox() {
    const { container } = mount({ tool: "text" });
    await flush();
    await ev(container.querySelector(".marklayer")!, "pointerdown", { x: 50, y: 60 });
    await flush();
    const editor = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Metin" });
    fireEvent.change(editor, { target: { value: "Yeni metin" } });
    const toolbar = screen.getByRole("toolbar", { name: t("mark.objectTools") });
    return { editor, toolbar, row: within(toolbar) };
  }

  it("styles a new box from the typing toolbar and commits a single Add", async () => {
    const { editor, toolbar, row } = await startNewBox();
    expect(toolbar.closest(".ann-stack")?.firstElementChild).toHaveClass("marktoolbar");
    expect(row.getByRole("button", { name: t("mark.front") })).toBeDisabled();
    expect(row.getByRole("button", { name: t("mark.back") })).toBeDisabled();
    const user = userEvent.setup();
    await user.click(row.getByRole("button", { name: "Yazı tipi: Arial" }));
    expect(row.getByRole("option", { name: "Arial" })).toHaveFocus();
    await user.click(row.getByRole("option", { name: "Calibri" }));
    expect(editor).toHaveFocus();
    await user.click(row.getByRole("button", { name: "Boyut: 14" }));
    await user.click(row.getByRole("option", { name: "24" }));
    await user.click(row.getByRole("button", { name: "Kalın" }));
    await user.click(row.getByRole("button", { name: "İtalik" }));
    await user.click(row.getByRole("radio", { name: t("color.blue") }));
    expect(editor).toHaveFocus();
    expect(editor).toHaveValue("Yeni metin");
    expect(editor.style.fontFamily).toContain("Calibri");
    expect(editor.style.fontSize).toBe(`${24 * K}px`);
    expect(editor.style.color).toBe("rgb(77, 163, 255)");
    expect(sent()).toEqual([]);
    fireEvent.keyDown(editor, { key: "Escape" });
    await flush();
    expect(sent()).toMatchObject([{ kind: "add", mark: { text: "Yeni metin", font: "calibri", size: 24, bold: true, italic: true, color: [77, 163, 255] } }]);
    expect(toolbar).not.toBeInTheDocument();
  });

  it("discards an unadded text box from its typing toolbar", async () => {
    const { editor, row } = await startNewBox();
    await userEvent.click(row.getByRole("button", { name: t("mark.delete") }));
    await act(() => settle(1));
    expect(editor).not.toBeInTheDocument();
    expect(sent()).toEqual([]);
  });

  it("formats an existing box through Update while preserving typed text", async () => {
    const { container } = mount({ tool: "select" });
    await select(container, { x: 150, y: 310 });
    fireEvent.doubleClick(page(container), { clientX: 150 * K, clientY: 310 * K });
    await flush();
    const editor = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Metin" });
    fireEvent.change(editor, { target: { value: "Değişen metin" } });
    const row = within(screen.getByRole("toolbar", { name: t("mark.objectTools") }));
    await userEvent.click(row.getByRole("button", { name: "Kalın" }));
    await flush();
    expect(sent()).toEqual([{ kind: "update", id: 6, mark: { ...BOX.mark, bold: true } }]);
    expect(editor).toHaveFocus();
    expect(editor).toHaveValue("Değişen metin");
    fireEvent.keyDown(editor, { key: "Escape" });
    await flush();
    expect(sent()).toHaveLength(2);
    expect(sent()[1]).toEqual({ kind: "update", id: 6, mark: { ...BOX.mark, bold: true, text: "Değişen metin" } });
  });

  it("commits text after two pending formatting updates across a page key change", async () => {
    const { container, props, rerender } = mount({ tool: "select" });
    await select(container, { x: 150, y: 310 });
    fireEvent.doubleClick(page(container), { clientX: 150 * K, clientY: 310 * K });
    await flush();
    const gates = [0, 1].map(() => {
      let resolve!: () => void;
      const promise = new Promise<void>((done) => { resolve = done; });
      return { promise, resolve };
    });
    for (const gate of gates) applyMark.mockImplementationOnce(async (_doc, _index, op) => {
      await gate.promise;
      list = list.map((m) => m.id === op.id ? { ...m, mark: op.mark! } : m);
      rev++;
      return { info: doc(), marks: list, droppedHistory: false };
    });
    const editor = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Metin" });
    fireEvent.change(editor, { target: { value: "Yeni" } });
    await userEvent.click(screen.getByRole("button", { name: "Kalın" }));
    await userEvent.click(screen.getByRole("button", { name: "İtalik" }));
    expect(sent()).toHaveLength(1);
    gates[0].resolve();
    await flush();
    expect(sent()).toHaveLength(2);
    expect(sent()[1]).toMatchObject({ kind: "update", id: 6, mark: { bold: true, italic: true } });
    rerender(<><Viewer {...props} doc={doc()} /><MarkToolbar s={props.mark} onChange={() => {}} onClose={() => {}} /></>);
    expect(editor).toHaveValue("Yeni");
    fireEvent.keyDown(editor, { key: "Escape" });
    expect(sent()).toHaveLength(2);
    gates[1].resolve();
    await act(() => settle(1));
    expect(sent()).toHaveLength(3);
    expect(sent()[2]).toEqual({ kind: "update", id: 6, mark: { ...BOX.mark, text: "Yeni", bold: true, italic: true } });
    expect(pageMarksFn).toHaveBeenCalledTimes(1);
  });

  it("queued (not yet started) operations also hold settle() back", async () => {
    list = [BOX];
    const { container } = mount({ tool: "select" });
    await select(container, { x: 150, y: 310 });
    let release!: () => void;
    const gate = new Promise<void>((r) => { release = r; });
    applyMark.mockImplementationOnce(async () => { await gate; return { info: doc(), marks: list, droppedHistory: false }; });
    fireEvent.keyDown(window, { key: "ArrowRight" });
    fireEvent.keyDown(window, { key: "ArrowRight" });
    await flush();
    expect(needsSettle(1)).toBe(true);
    let done = false;
    void settle(1).then(() => { done = true; });
    await flush();
    expect(done).toBe(false);
    release();
    await flush();
    await flush();
    expect(done).toBe(true);
    expect(applyMark).toHaveBeenCalledTimes(2);
  });

  it("settle() commits an open note card", async () => {
    list = [NOTE];
    const { container } = mount({ tool: "select", open: false });
    await flush();
    fireEvent.click(container.querySelector<HTMLElement>(".note-pin")!);
    await flush();
    fireEvent.change(container.querySelector<HTMLTextAreaElement>(".not-card textarea")!, { target: { value: "Yeni not" } });
    await act(() => settle(1));
    expect(sent()[0]).toMatchObject({ kind: "update", id: 8, mark: { kind: "note", text: "Yeni not" } });
  });

  it("note opens with toolbar closed", async () => {
    const { container } = mount({ tool: "select", open: false });
    await flush();
    const pin = container.querySelector<HTMLElement>(".note-pin")!;
    expect(pin).not.toBeNull();
    expect(container.querySelector(".not-card")).toBeNull();
    fireEvent.click(pin);
    await flush();
    const card = container.querySelector(".not-card")!;
    expect(card.querySelector("textarea")!.value).toBe("İlk satır\nİkinci");
    expect(card.textContent).toContain("18 Kasım 2026");
    expect(card.textContent).toContain("14:20");
  });

  it("note text is saved on Kapat and removed with Sil", async () => {
    const { container } = mount({ tool: "select", open: false });
    await flush();
    fireEvent.click(container.querySelector(".note-pin")!);
    await flush();
    fireEvent.change(container.querySelector(".not-card textarea")!, { target: { value: "yeni" } });
    fireEvent.click(container.querySelector(`.not-card [aria-label="${t("note.close")}"]`)!);
    await flush();
    expect(sent()).toEqual([{ kind: "update", id: 8, mark: { ...NOTE.mark, text: "yeni" } }]);
    expect(container.querySelector(".not-card")).toBeNull();
    fireEvent.click(container.querySelector(".note-pin")!);
    await flush();
    fireEvent.click(container.querySelector(`.not-card [aria-label="${t("note.delete")}"]`)!);
    await flush();
    expect(sent()[1]).toEqual({ kind: "delete", id: 8 });
  });

  it("in book mode a note opens read-only: no typing saved, no Sil", async () => {
    const { container } = mount({ tool: "select", open: false }, { book: true });
    await flush();
    fireEvent.click(container.querySelector(".note-pin")!);
    await flush();
    const area = container.querySelector<HTMLTextAreaElement>(".not-card textarea")!;
    expect(area.readOnly).toBe(true);
    expect(container.querySelector(`.not-card [aria-label="${t("note.delete")}"]`)).toBeNull();
    fireEvent.change(area, { target: { value: "" } });
    fireEvent.click(container.querySelector(`.not-card [aria-label="${t("note.close")}"]`)!);
    await flush();
    expect(container.querySelector(".not-card")).toBeNull();
    expect(sent()).toEqual([]);
  });

  it("closing an unchanged note sends nothing", async () => {
    const { container } = mount({ tool: "select", open: false });
    await flush();
    fireEvent.click(container.querySelector(".note-pin")!);
    await flush();
    fireEvent.click(container.querySelector(`.not-card [aria-label="${t("note.close")}"]`)!);
    await flush();
    expect(applyMark).not.toHaveBeenCalled();
  });

  it("an already empty file note is not deleted just by opening and closing it", async () => {
    list = [{ ...NOTE, origin: { kind: "file", obj: 12 }, mark: { ...NOTE.mark, text: "" } as MarkView["mark"] }];
    const { container } = mount({ tool: "select", open: false });
    await flush();
    fireEvent.click(container.querySelector(".note-pin")!);
    await flush();
    fireEvent.click(container.querySelector(`.not-card [aria-label="${t("note.close")}"]`)!);
    await flush();
    expect(applyMark).not.toHaveBeenCalled();
  });

  it("Note tool: click adds a note and opens its card; a click while a card is open only closes it", async () => {
    list = [];
    const { container } = mount({ tool: "note" });
    await flush();
    await ev(container.querySelector(".marklayer")!, "pointerdown", { x: 70, y: 80 });
    await flush();
    expect(sent()[0]).toMatchObject({ kind: "add", mark: { kind: "note", at: { x: 70, y: 80 }, text: "" } });
    expect(container.querySelector(".not-card")).not.toBeNull();
    await ev(container.querySelector(".marklayer")!, "pointerdown", { x: 300, y: 300 });
    await flush();
    expect(sent()[1]).toEqual({ kind: "delete", id: 100 }); // boş not kapanınca silinir
    expect(container.querySelector(".not-card")).toBeNull();
  });

  it("note badge is 24px at 100% and scales with zoom (min 12px), anchored at the note's top-left", async () => {
    const left = (c: HTMLElement) => parseFloat((c.querySelector(".note-wrap") as HTMLElement).style.left);
    const a = mount({ tool: "select", open: false }, { zoom: 1 });
    await flush();
    const pin1 = a.container.querySelector(".note-pin") as HTMLElement, k1 = parseFloat((page(a.container) as HTMLElement).style.width) / 595;
    expect(parseFloat(pin1.style.width)).toBeCloseTo(24, 1);
    expect(left(a.container)).toBeCloseTo(400 * k1, 1);
    a.unmount();
    const b = mount({ tool: "select", open: false }, { zoom: 2 });
    await flush();
    const pin2 = b.container.querySelector(".note-pin") as HTMLElement, k2 = parseFloat((page(b.container) as HTMLElement).style.width) / 595;
    expect(k2).toBeGreaterThan(k1);
    expect(parseFloat(pin2.style.width)).toBeCloseTo(48, 1);
    expect(pin2.style.height).toBe(pin2.style.width);
    expect(pin1.style.getPropertyValue("--pin-px")).toBe(`${parseFloat(pin1.style.width)}px`); // simge boyu rozetten türer (oran: --note-pin-ic-k)
    expect(pin2.style.getPropertyValue("--pin-px")).toBe(`${parseFloat(pin2.style.width)}px`);
    expect(left(b.container)).toBeCloseTo(400 * k2, 1);
    b.unmount();
    const c = mount({ tool: "select", open: false }, { zoom: 0.25 });
    await flush();
    expect(parseFloat((c.container.querySelector(".note-pin") as HTMLElement).style.width)).toBe(12); // alt sınır
    expect((c.container.querySelector(".note-pin") as HTMLElement).style.getPropertyValue("--pin-px")).toBe("12px");
  });

  it("pages that return after reorder + undo get their own marks again", async () => {
    const two = (keys: string[]): DocInfo => ({ ...doc(), pageCount: 2, pages: [{ widthPt: 595, heightPt: 842 }, { widthPt: 595, heightPt: 842 }], keys, renderKeys: keys });
    let per: MarkView[][] = [[NOTE], []];
    pageMarksFn.mockImplementation(async (_d, i) => ({ marks: per[i], skipped: false }));
    const { container, props, rerender } = mount({ tool: "select", open: false }, { doc: two(["a", "b"]) });
    const pins = () => container.querySelectorAll('[data-page="0"] .note-pin').length;
    await flush();
    expect(pins()).toBe(1);
    per = [[], [NOTE]];
    rerender(<Viewer {...props} doc={two(["b", "a"])} />);
    await flush();
    expect(pins()).toBe(0);
    per = [[NOTE], []];
    rerender(<Viewer {...props} doc={two(["a", "b"])} />);
    await flush();
    expect(pins()).toBe(1);
    pageMarksFn.mockImplementation(async () => ({ marks: list, skipped }));
  });

  it("typed note text survives unmount, a badge click and a blocking dialog", async () => {
    const open = async (c: HTMLElement, text: string) => {
      fireEvent.click(c.querySelector(".note-pin")!);
      await flush();
      fireEvent.change(c.querySelector(".not-card textarea")!, { target: { value: text } });
    };
    const a = mount({ tool: "select", open: false });
    await flush();
    await open(a.container, "badge");
    fireEvent.click(a.container.querySelector(".note-pin")!); // açık kartın rozetine basış
    await flush();
    expect(sent()).toEqual([{ kind: "update", id: 8, mark: { ...NOTE.mark, text: "badge" } }]);
    expect(a.container.querySelector(".not-card")).toBeNull();
    a.unmount();
    await flush();
    applyMark.mockClear();
    const b = mount({ tool: "select", open: false });
    await flush();
    await open(b.container, "blocked");
    b.rerender(<Viewer {...b.props} blocked />);
    await flush();
    expect(sent()).toEqual([{ kind: "update", id: 8, mark: { ...NOTE.mark, text: "blocked" } }]);
    b.unmount();
    await flush();
    applyMark.mockClear();
    const c = mount({ tool: "select", open: false });
    await flush();
    await open(c.container, "unmounted");
    c.unmount();
    await flush();
    expect(sent()).toEqual([{ kind: "update", id: 8, mark: { ...NOTE.mark, text: "unmounted" } }]);
  });

  it("closing the note card returns focus to its badge", async () => {
    const { container } = mount({ tool: "select", open: false });
    await flush();
    fireEvent.click(container.querySelector(".note-pin")!);
    await flush();
    fireEvent.click(container.querySelector(`.not-card [aria-label="${t("note.close")}"]`)!);
    await flush();
    expect(document.activeElement).toBe(container.querySelector(".note-pin"));
  });

  it("an object hanging past the page edge moves back inward freely", async () => {
    list = [{ id: 5, origin: { kind: "new" }, mark: { kind: "image", rect: { x: 550, y: 100, w: 100, h: 50 }, image: 1 } }];
    const { container } = mount({ tool: "select" });
    await select(container, { x: 560, y: 120 });
    fireEvent.keyDown(container.querySelector(".canvas")!, { key: "ArrowLeft" });
    await flush();
    expect(sent()).toEqual([{ kind: "update", id: 5, mark: { kind: "image", rect: { x: 549, y: 100, w: 100, h: 50 }, image: 1 } }]);
    fireEvent.keyDown(container.querySelector(".canvas")!, { key: "ArrowRight" }); // dışarı doğru kısıtlı
    await flush();
    expect(sent()).toHaveLength(1);
  });

  it("keys still work after clicking a context-row button; a repeated or second Delete sends one delete", async () => {
    const { container } = mount({ tool: "select" });
    await select(container, { x: 150, y: 120 });
    const row = document.querySelector(".ctx-obj")!;
    expect(row.getAttribute("aria-label")).toBe(t("mark.objectTools"));
    (row.querySelector(`[aria-label="${t("mark.front")}"]`) as HTMLElement).focus();
    fireEvent.keyDown(document.activeElement!, { key: "Delete", repeat: true });
    await flush();
    expect(sent().filter((o) => o.kind === "delete")).toHaveLength(0);
    fireEvent.keyDown(document.activeElement!, { key: "Delete" });
    fireEvent.keyDown(document.activeElement!, { key: "Delete" });
    await flush();
    expect(sent().filter((o) => o.kind === "delete")).toHaveLength(1);
  });

  it("foreign FreeText font replaced with notice (once per document)", async () => {
    list = [{ ...BOX, mark: { ...BOX.mark, fontReplaced: "Verdana" } as MarkView["mark"] }];
    const notified = new Set<string>();
    const { container, props } = mount({ tool: "select" }, { notified });
    await select(container, { x: 150, y: 310 });
    const calls = () => props.onNotice.mock.calls.filter((c: unknown[]) => c[0] === t("mark.fontReplaced", { font: "Calibri" }));
    expect(calls()).toHaveLength(0); // yalnız seçmek bildirmez
    fireEvent.doubleClick(page(container), { clientX: 150 * K, clientY: 310 * K });
    await flush();
    expect(calls()).toHaveLength(1);
    fireEvent.click(document.querySelector(`.ctx-obj [aria-label="${t("mark.bold")}"]`)!);
    await flush();
    expect(calls()).toHaveLength(1);
  });

  it.each([
    [90, 300, 300],
    [180, 300, 330],
    [270, 100, 330],
  ])("aligns the editor with a text box turned %i degrees", async (viewRotation, x, y) => {
    list = [{ ...BOX, viewRotation }] as MarkView[];
    const { container } = mount({ tool: "select" });
    await flush();
    fireEvent.doubleClick(page(container), { clientX: 150 * K, clientY: 310 * K });
    const editor = screen.getByRole("textbox", { name: t("mark.text") });
    expect(editor).toHaveStyle({
      transformOrigin: "top left", transform: "rotate(" + viewRotation + "deg)",
      left: Math.round(x * K) + "px", top: Math.round(y * K) + "px",
      width: (viewRotation === 180 ? Math.round(300 * K) - Math.round(100 * K) : Math.round(330 * K) - Math.round(300 * K)) + "px",
      height: (viewRotation === 180 ? Math.round(330 * K) - Math.round(300 * K) : Math.round(300 * K) - Math.round(100 * K)) + "px",
    });
  });

  it("does not warn about the former font when choosing a standard font", async () => {
    list = [{ ...BOX, mark: { ...BOX.mark, fontReplaced: "Verdana" } as MarkView["mark"] }];
    const { container, props } = mount({ tool: "select" });
    await select(container, { x: 150, y: 310 });
    fireEvent.click(screen.getByRole("button", { name: "Yazı tipi: Calibri" }));
    fireEvent.click(screen.getByRole("option", { name: "Arial" }));
    await flush();
    expect(sent()[0]).toMatchObject({ mark: { font: "arial" } });
    expect(props.onNotice).not.toHaveBeenCalledWith(t("mark.fontReplaced", { font: "Calibri" }));
  });

  it.each(["update", "add", "escape"] as const)("preserves the typed text across an external page key change (%s)", async (action) => {
    const { container, props, rerender } = mount({ tool: "select" });
    await flush();
    fireEvent.doubleClick(page(container), { clientX: 150 * K, clientY: 310 * K });
    fireEvent.change(screen.getByRole("textbox", { name: t("mark.text") }), { target: { value: "Yarım kalmasın" } });
    list = action === "update" ? [{ ...BOX, mark: { ...BOX.mark, size: 20 } as MarkView["mark"] }] : [];
    rev++;
    rerender(<Viewer {...props} doc={doc()} />);
    await flush();
    const editor = screen.getByRole<HTMLTextAreaElement>("textbox", { name: t("mark.text") });
    expect(editor.value).toBe("Yarım kalmasın");
    expect(sent()).toEqual([]);
    if (action === "escape") fireEvent.keyDown(editor, { key: "Escape" });
    else fireEvent.blur(editor);
    await flush();
    if (action === "escape") expect(sent()).toEqual([]);
    else expect(sent()).toEqual([expect.objectContaining({ kind: action, mark: expect.objectContaining({ text: "Yarım kalmasın", size: action === "update" ? 20 : 14 }) })]);
  });

  it("waits for the new annotation list if focus leaves during the read", async () => {
    const { container, props, rerender } = mount({ tool: "select" });
    await flush();
    fireEvent.doubleClick(page(container), { clientX: 150 * K, clientY: 310 * K });
    fireEvent.change(screen.getByRole("textbox", { name: t("mark.text") }), { target: { value: "Bekleyen metin" } });
    let finishRead!: (data: { marks: MarkView[]; skipped: boolean }) => void;
    pageMarksFn.mockReturnValueOnce(new Promise((resolve) => { finishRead = resolve; }));
    list = [{ ...BOX, mark: { ...BOX.mark, bold: true } as MarkView["mark"] }];
    rev++;
    rerender(<Viewer {...props} doc={doc()} />);
    await flush();
    fireEvent.blur(screen.getByRole("textbox", { name: t("mark.text") }));
    expect(sent()).toEqual([]);
    await act(async () => finishRead({ marks: list, skipped: false }));
    expect(sent()).toEqual([expect.objectContaining({ kind: "update", id: 6, mark: expect.objectContaining({ text: "Bekleyen metin", bold: true }) })]);
  });

  it.each([false, true])("lets Escape discard a draft after a failed annotation read (commit attempted: %s)", async (commit) => {
    const { container, props, rerender } = mount({ tool: "select" });
    await flush();
    fireEvent.doubleClick(page(container), { clientX: 150 * K, clientY: 310 * K });
    const input = () => screen.getByRole("textbox", { name: t("mark.text") });
    fireEvent.change(input(), { target: { value: "Bekleyen metin" } });
    pageMarksFn.mockRejectedValue(new Error());
    try {
      rev++;
      rerender(<Viewer {...props} doc={doc()} />);
      await flush();
      if (commit) {
        fireEvent.blur(input());
        await flush();
        expect(input()).toHaveValue("Bekleyen metin");
        await act(async () => expect(await settle(1)).toBe(false));
      }
      fireEvent.keyDown(input(), { key: "Escape" });
      await flush();
      expect(screen.queryByRole("textbox", { name: t("mark.text") })).toBeNull();
      expect(props.onNotice.mock.calls.filter(([message]) => message === t("error.internal"))).toHaveLength(commit ? 1 : 0);
      expect(sent()).toEqual([]);
      await act(async () => expect(await settle(1)).toBe(true));
    } finally {
      pageMarksFn.mockImplementation(async () => ({ marks: list, skipped }));
    }
  });

  it("opens the second box double-clicked while the first box is finishing", async () => {
    const second = { ...BOX, id: 9, mark: { ...BOX.mark, rect: { x: 100, y: 400, w: 200, h: 30 }, text: "İkinci kutu" } } as MarkView;
    list = [BOX, second];
    let finishWrite!: (result: ApplyMarkResult) => void;
    applyMark.mockReturnValueOnce(new Promise((resolve) => { finishWrite = resolve; }));
    const { container } = mount({ tool: "select" });
    await flush();
    const input = () => screen.getByRole("textbox", { name: t("mark.text") });
    fireEvent.doubleClick(page(container), { clientX: 150 * K, clientY: 310 * K });
    fireEvent.change(input(), { target: { value: "Birinci kutu" } });
    fireEvent.blur(input());
    await flush();
    fireEvent.doubleClick(page(container), { clientX: 150 * K, clientY: 410 * K });
    expect(input()).toHaveValue("Birinci kutu");
    await act(async () => finishWrite({ info: doc(), marks: list, droppedHistory: false }));
    expect(input()).toHaveValue("İkinci kutu");
    expect(applyMark).toHaveBeenCalledOnce();
  });

  it("retains the page rotation on a typed box restored after undo", async () => {
    list = [{ ...BOX, viewRotation: 90 }];
    const { container, props, rerender } = mount({ tool: "select" });
    await flush();
    fireEvent.doubleClick(page(container), { clientX: 150 * K, clientY: 310 * K });
    const input = () => screen.getByRole("textbox", { name: t("mark.text") });
    fireEvent.change(input(), { target: { value: "Geri alınan kutu" } });
    list = [];
    rev++;
    rerender(<Viewer {...props} doc={doc()} />);
    await flush();
    expect(input()).toHaveValue("Geri alınan kutu");
    expect(input()).toHaveStyle({ transform: "rotate(90deg)", transformOrigin: "top left" });
  });

  it("row edits apply to the current mark, not the one at click time", async () => {
    const { container } = mount({ tool: "select" });
    await select(container, { x: 150, y: 310 });
    fireEvent.click(document.querySelector(`.ctx-obj [aria-label="${t("mark.bold")}"]`)!);
    fireEvent.click(document.querySelector(`.ctx-obj [aria-label="${t("mark.italic")}"]`)!); // ilki dönmeden
    await flush();
    expect(sent()[1]).toMatchObject({ kind: "update", id: 6, mark: { bold: true, italic: true, text: "Merhaba" } });
    void container;
  });

  it("note card layout matches mockup sizes (236px, 22px buttons)", () => {
    const tokens = readFileSync("src/styles/tokens.css", "utf8"), base = readFileSync("src/styles/base.css", "utf8");
    expect(tokens).toMatch(/--note-card-w:\s*236px/);
    expect(tokens).toMatch(/--note-btn-h:\s*22px/);
    expect(tokens).toMatch(/--note-edit-h:\s*128px/);
    expect(tokens).toMatch(/--note-pin:\s*24px/);
    expect(tokens).toMatch(/--note-ink:\s*#966b24/);
    expect(tokens).toMatch(/--note-ink:\s*#cfa457/);
    expect(tokens).toContain("rgba(20,29,52,.94)");
    expect(base).toMatch(/\.not-card\{[^}]*width:var\(--note-card-w\)/);
    expect(base).toMatch(/\.not-btns \.btn\{[^}]*height:var\(--note-btn-h\)/);
  });

  it("warns about skipped annotations only when trying to change one", async () => {
    skipped = true;
    const { container, props } = mount({ tool: "select" });
    await flush();
    const calls = () => props.onNotice.mock.calls.filter((c: unknown[]) => c[0] === t("mark.annotSkipped"));
    expect(calls()).toHaveLength(0);
    await select(container, { x: 150, y: 310 });
    expect(calls()).toHaveLength(0);
    fireEvent.keyDown(container.querySelector(".canvas")!, { key: "ArrowRight" });
    await flush();
    expect(calls()).toHaveLength(1);
    fireEvent.keyDown(container.querySelector(".canvas")!, { key: "ArrowRight" });
    await flush();
    expect(calls()).toHaveLength(1);
  });
});
