import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DocInfo, PageBitmap, PageLink, QuadPt, TextLine } from "../api/core";
import { setLang } from "../i18n";
import { initialMarkState } from "./marks";

const bitmap: PageBitmap = { width: 1, height: 1, downscaled: false, fontSubstituted: false, data: new ImageData(new Uint8ClampedArray(4), 1, 1) };
const quad = (x: number, y: number): QuadPt => ({ ul: { x, y }, ur: { x: x + 10, y }, ll: { x, y: y + 10 }, lr: { x: x + 10, y: y + 10 } });
const line = (s: string, i: number): TextLine => ({ chars: [...s].map((c, k) => ({ c, quad: quad(100 + 10 * k, 100 + 20 * i) })) });
const LINES = [line("Merhaba dunya", 0), line("ikinci satir", 1)];
const LINKS: PageLink[] = [{ rect: { x: 100, y: 300, w: 100, h: 20 }, page: null, uri: "https://example.com/" }];
const pageText = vi.fn(async (_d: number, _i: number) => LINES);
const applyMark = vi.fn(async (_d: number, _i: number, _op: unknown) => ({ info: doc(), marks: [], droppedHistory: false }));
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  renderPage: async () => bitmap,
  setGeneration: async () => {},
  reportFirstPaint: async () => {},
  pageLinks: async () => LINKS,
  pageText: (d: number, i: number) => pageText(d, i),
  applyMark: (d: number, i: number, op: unknown) => applyMark(d, i, op),
}));
import { Viewer } from "../viewer/Viewer";

const doc = (): DocInfo => ({ docId: 1, pageCount: 1, pages: [{ widthPt: 595, heightPt: 842 }], fileName: "x.pdf", resume: null, keys: ["k0"], renderKeys: ["k0"], signed: false, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true } });
const K = Math.round(595 * 4 / 3) / 595; // pt -> px
const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });
const ev = (target: EventTarget, type: string, pt: { x: number; y: number }) =>
  act(() => { target.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, clientX: pt.x * K, clientY: pt.y * K })); });
// 1. satır "Merhaba dunya" (x 100..230, y 100..110), "dunya" 8. karakterden; 2. satır y 120..130.
const WORD = { x: 185, y: 105 }, END = { x: 155, y: 125 };

function mount(over: Record<string, unknown> = {}) {
  const props = { doc: doc(), zoom: 1, initialPos: null, onPosition: vi.fn(), onNotice: vi.fn(), notified: new Set<string>(), jumpTo: null, hits: [], currentHit: null, onLink: vi.fn(), onHoverLink: vi.fn(), onZoom: vi.fn(), onLiveZoom: vi.fn(), onMarkApplied: vi.fn(), ...over };
  const r = render(<Viewer {...props} />);
  return { ...r, props, rerender: (o: Record<string, unknown>) => r.rerender(<Viewer {...props} {...o} />) };
}
async function drag(container: HTMLElement) {
  await flush();
  const page = container.querySelector(".page")!;
  await ev(page, "pointerdown", WORD);
  await flush();
  await ev(window, "pointermove", END);
  await ev(window, "pointerup", END);
}

const writeText = vi.fn(async (_: string) => {});
beforeEach(() => {
  setLang("tr");
  pageText.mockClear(); applyMark.mockClear(); writeText.mockClear();
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  window.matchMedia = ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} })) as unknown as typeof window.matchMedia;
  vi.spyOn(window, "requestAnimationFrame").mockImplementation(() => 0);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(900);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  // Sayfa öğesinin dikdörtgeni 0'da: sayfa kutusu `.pages` içinde 16 px sağda olduğundan `.pages` o kadar solda durmalı.
  const native = HTMLElement.prototype.getBoundingClientRect;
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    return this.matches(".pages") ? ({ left: -16, top: 0 } as DOMRect) : native.call(this);
  });
});
afterEach(() => vi.restoreAllMocks());

describe("selection card", () => {
  it("is copy-only on a UDF document", async () => {
    const { container } = mount({ doc: { ...doc(), udf: { signed: false, signRead: true, signers: [], verifyCode: null, incomplete: false } } });
    await drag(container);
    expect(screen.getByRole("toolbar")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Vurgula" })).toBeNull();
  });
  it("card appears next to selection", async () => {
    const { container } = mount();
    await drag(container);
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(2);
    const card = screen.getByRole("toolbar");
    expect(card.closest(".page")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Vurgula" })).toBeTruthy();
    expect(screen.getByRole("radiogroup", { name: "Vurgu rengi" })).toBeTruthy();
  });

  it("Esc with the card's picker open closes only the picker, the selection stays", async () => {
    const { container } = mount();
    await drag(container);
    const plus = screen.getByRole("button", { name: "Başka renk" });
    plus.focus(); fireEvent.click(plus);
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(2);
    expect(plus).toHaveFocus();
  });

  it("Esc with focus on a toolbar button clears the selection", async () => {
    const bar = document.createElement("div");
    bar.className = "marktoolbar";
    const b = document.createElement("button");
    bar.append(b); document.body.append(bar);
    const { container } = mount();
    await drag(container);
    b.focus();
    fireEvent.keyDown(b, { key: "Escape" });
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(0);
    bar.remove();
  });

  it("a history-dropped result from the card also shows the notice once", async () => {
    applyMark.mockResolvedValueOnce({ info: doc(), marks: [], droppedHistory: true });
    const { container, props } = mount();
    await drag(container);
    fireEvent.click(screen.getByRole("button", { name: "Vurgula" }));
    await flush();
    expect(props.onNotice).toHaveBeenCalledWith("Eski geri alma adımları silindi");
  });

  it("Ctrl+C copies selected text", async () => {
    const { container, props } = mount();
    await drag(container);
    fireEvent.keyDown(window, { key: "c", ctrlKey: true });
    expect(writeText).toHaveBeenCalledWith("dunya\nikinci");
    await flush();
    expect(props.onNotice).toHaveBeenCalledWith("Kopyalandı", { kind: "ok" });
  });

  it("editLocked (OCR running): the card's mark button adds nothing", async () => {
    const { container } = mount({ editLocked: true });
    await drag(container);
    fireEvent.click(screen.getByRole("button", { name: "Vurgula" }));
    await flush();
    expect(applyMark).not.toHaveBeenCalled();
  });

  it("Vurgula sends TextMarkup Highlight with chosen colour", async () => {
    const { container, props } = mount();
    await drag(container);
    fireEvent.click(screen.getByRole("radio", { name: "Mavi" }));
    fireEvent.click(screen.getByRole("button", { name: "Vurgula" }));
    await flush();
    expect(applyMark).toHaveBeenCalledTimes(1);
    const [d, i, op] = applyMark.mock.calls[0] as [number, number, { kind: string; mark: { kind: string; markup: string; color: number[]; quads: unknown[] } }];
    expect([d, i, op.kind, op.mark.kind, op.mark.markup, op.mark.color]).toEqual([1, 0, "add", "textMarkup", "highlight", [77, 163, 255]]);
    expect(op.mark.quads).toHaveLength(2);
    expect(props.onMarkApplied).toHaveBeenCalled();
    expect(screen.queryByRole("toolbar")).toBeNull();
  });

  it("underline and strike kinds", async () => {
    const { container } = mount();
    await drag(container);
    fireEvent.click(screen.getByRole("button", { name: "Altını çiz" }));
    await flush();
    await drag(container);
    fireEvent.click(screen.getByRole("button", { name: "Üstünü çiz" }));
    await flush();
    expect(applyMark.mock.calls.map((c) => (c[2] as { mark: { markup: string } }).mark.markup)).toEqual(["underline", "strikeOut"]);
  });

  it("underline uses black when gray is chosen", async () => {
    const { container } = mount();
    await drag(container);
    fireEvent.click(screen.getByRole("radio", { name: "Gri" }));
    fireEvent.click(screen.getByRole("button", { name: "Altını çiz" }));
    await flush();
    expect((applyMark.mock.calls[0][2] as { mark: { color: number[] } }).mark.color).toEqual([29, 34, 44]);
  });

  it("Esc clears selection", async () => {
    const { container } = mount();
    await drag(container);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(0);
    expect(screen.queryByRole("toolbar")).toBeNull();
  });

  it("Ctrl+C copies NFC-normalised text", async () => {
    pageText.mockImplementationOnce(async () => [{ chars: [..."İş"].map((c, k) => ({ c, quad: quad(100 + 10 * k, 100) })) }]);
    const { container } = mount();
    await flush();
    const page = container.querySelector(".page")!;
    await ev(page, "pointerdown", { x: 101, y: 105 });
    await flush();
    await ev(window, "pointermove", { x: 139, y: 105 });
    await ev(window, "pointerup", { x: 139, y: 105 });
    fireEvent.keyDown(window, { key: "c", ctrlKey: true });
    expect(writeText).toHaveBeenCalledWith("İş");
  });

  it("Esc with a selection only clears it and does not reach later window listeners", async () => {
    const { container } = mount();
    await drag(container);
    const app = vi.fn();
    window.addEventListener("keydown", app); // App'in tam ekran/ayarlar dinleyicileri gibi
    fireEvent.keyDown(window, { key: "Escape" });
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(0);
    expect(app).not.toHaveBeenCalled();
    fireEvent.keyDown(window, { key: "Escape" }); // ikinci Esc üst dinleyiciye ulaşır
    expect(app).toHaveBeenCalledTimes(1);
    window.removeEventListener("keydown", app);
  });

  it("card appears when the drag ends before the page text arrives", async () => {
    let release!: (l: TextLine[]) => void;
    pageText.mockImplementationOnce(() => new Promise<TextLine[]>((r) => { release = r; }));
    const { container } = mount();
    await flush();
    const page = container.querySelector(".page")!;
    await ev(page, "pointerdown", WORD);
    await ev(window, "pointermove", END);
    await ev(window, "pointerup", END);
    expect(screen.queryByRole("toolbar")).toBeNull();
    await act(async () => { release(LINES); });
    expect(screen.getByRole("toolbar")).toBeTruthy();
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(2);
  });

  it("selection is dropped when the page list changes", async () => {
    const { container, rerender } = mount();
    await drag(container);
    rerender({ doc: { ...doc(), keys: ["other"], renderKeys: ["other"] } });
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(0);
  });

  it("failed highlight keeps the selection", async () => {
    applyMark.mockRejectedValueOnce(new Error("x"));
    const { container, props } = mount();
    await drag(container);
    fireEvent.click(screen.getByRole("button", { name: "Vurgula" }));
    await flush();
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(2);
    expect(props.onNotice).toHaveBeenCalled();
  });

  it("pointercancel ends the drag", async () => {
    const { container } = mount();
    await flush();
    const page = container.querySelector(".page")!;
    await ev(page, "pointerdown", WORD);
    await ev(window, "pointercancel", WORD);
    await ev(window, "pointermove", END);
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(0);
  });

  it("the plus button opens the colour picker; the chosen colour is sent and kept", async () => {
    const onCustomColor = vi.fn();
    const { container } = mount({ onCustomColor });
    await drag(container);
    expect(screen.getByRole("toolbar", { name: "Metin işlemleri" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Başka renk" }).getAttribute("aria-disabled")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Başka renk" }));
    expect(screen.getByRole("dialog", { name: "Renk seç" })).toBeTruthy();
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(2); // seçici açıkken seçim bırakılmaz
    fireEvent.change(screen.getByLabelText("Renk kodu"), { target: { value: "178556" } });
    fireEvent.click(screen.getByRole("button", { name: "Tamam" }));
    expect(onCustomColor).toHaveBeenCalledWith([23, 133, 86]);
  });

  it("a custom colour from the app is the 5th dot and is used for the highlight", async () => {
    const { container } = mount({ mark: { ...initialMarkState, custom: [23, 133, 86] } });
    await drag(container);
    fireEvent.click(screen.getByRole("radio", { name: "Özel renk" }));
    fireEvent.click(screen.getByRole("button", { name: "Vurgula" }));
    await flush();
    expect((applyMark.mock.calls[0][2] as { mark: { color: number[] } }).mark.color).toEqual([23, 133, 86]);
  });

  it("Esc and Ctrl+C are left alone while a sheet or dialog is open", async () => {
    const { container, rerender } = mount();
    await drag(container);
    rerender({ blocked: true });
    fireEvent.keyDown(window, { key: "c", ctrlKey: true });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(writeText).not.toHaveBeenCalled();
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(2);
  });

  it("Esc and Ctrl+C belong to a focused field outside the viewer (find bar, rename, menus)", async () => {
    const { container } = mount();
    await drag(container);
    const field = document.createElement("input");
    document.body.appendChild(field);
    field.focus();
    const app = vi.fn();
    window.addEventListener("keydown", app);
    fireEvent.keyDown(field, { key: "Escape" });
    fireEvent.keyDown(field, { key: "c", ctrlKey: true });
    expect(app).toHaveBeenCalledTimes(2); // üst dinleyiciye ulaştı
    expect(writeText).not.toHaveBeenCalled();
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(2); // seçim durur
    window.removeEventListener("keydown", app);
    field.remove();
  });

  it("a late page text does not revive a cancelled or superseded drag", async () => {
    let release!: (l: TextLine[]) => void;
    pageText.mockImplementationOnce(() => new Promise<TextLine[]>((r) => { release = r; }));
    const { container } = mount();
    await flush();
    const page = container.querySelector(".page")!;
    await ev(page, "pointerdown", WORD);
    await ev(window, "pointermove", END);
    await ev(window, "pointerup", END);
    fireEvent.keyDown(window, { key: "Escape" });
    await ev(page, "pointerdown", { x: 400, y: 600 }); // boş yerde yeni basış: eski sürükleme geçersiz
    await ev(window, "pointerup", { x: 400, y: 600 });
    await act(async () => { release(LINES); });
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(0);
  });

  it("new drags are ignored while a mark is being applied", async () => {
    let done!: () => void;
    applyMark.mockImplementationOnce(() => new Promise((r) => { done = () => r({ info: doc(), marks: [], droppedHistory: false }); }));
    const { container } = mount();
    await drag(container);
    fireEvent.click(screen.getByRole("button", { name: "Vurgula" }));
    const page = container.querySelector(".page")!;
    await ev(page, "pointerdown", { x: 400, y: 600 });
    await ev(window, "pointerup", { x: 400, y: 600 });
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(2); // boş tık seçimi bırakmadı
    await act(async () => { done(); });
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(0);
  });

  it("links still clickable when toolbar closed", async () => {
    const { container, props } = mount();
    await flush();
    const link = container.querySelector<HTMLButtonElement>(".link")!;
    await ev(link, "pointerdown", { x: 150, y: 310 });
    await ev(window, "pointerup", { x: 150, y: 310 });
    fireEvent.click(link);
    expect(props.onLink).toHaveBeenCalledTimes(1);
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(0);
  });
});
