import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DocInfo, PageBitmap, QuadPt, TextLine } from "../api/core";
import { setLang } from "../i18n";
import { needsSettle } from "./editEpoch";
import { layoutPages, pageAt } from "./layout";

const bitmap: PageBitmap = { width: 1, height: 1, downscaled: false, fontSubstituted: false, data: new ImageData(new Uint8ClampedArray(4), 1, 1) };
const quad = (x: number, y: number): QuadPt => ({ ul: { x, y }, ur: { x: x + 10, y }, ll: { x, y: y + 10 }, lr: { x: x + 10, y: y + 10 } });
const line = (s: string, y: number): TextLine => ({ chars: [...s].map((c, k) => ({ c, quad: quad(100 + 10 * k, y) })) });
const textFor = (i: number) => [line(`p${i}ust`, 100), line(`p${i}alt`, 700)];
const pageText = vi.fn(async (_d: number, i: number) => textFor(i));
const applyMark = vi.fn(async (_d: number, _i: number, _op: unknown) => ({ info: doc(), marks: [], droppedHistory: false }));
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  renderPage: async () => bitmap,
  setGeneration: async () => {},
  reportFirstPaint: async () => {},
  pageLinks: async () => [],
  pageText: (d: number, i: number) => pageText(d, i),
  applyMark: (d: number, i: number, op: unknown) => applyMark(d, i, op),
}));
import { Viewer } from "./Viewer";

const N = 6, VIEW = 900;
const doc = (n = N): DocInfo => ({ docId: 1, pageCount: n, pages: Array.from({ length: n }, () => ({ widthPt: 595, heightPt: 842 })), fileName: "x.pdf", resume: null, keys: Array.from({ length: n }, (_, i) => `k${i}`), renderKeys: Array.from({ length: n }, (_, i) => `k${i}`), signed: false, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true } });
const boxes = layoutPages(doc(101).pages, 1, 1);
const K = boxes[0].width / 595;
const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });

let canvas: HTMLElement;
let frames: Map<number, FrameRequestCallback>, frameId = 0;
let now = 0;
const frame = (ms = 1000 / 60) => act(() => { now += ms; const due = [...frames.values()]; frames.clear(); due.forEach((f) => f(now)); });
const rect = (top: number, height: number, left = 0) => ({ top, bottom: top + height, height, left, right: left, width: 0 }) as DOMRect;
const LEFT = 16; // alan ölçülmediğinde sayfa kutusunun `.pages` içindeki sol kenarı
// Sayfa `page` içindeki pt noktasının, o anki kaydırmadaki imleç konumu.
const at = (page: number, x: number, y: number) => ({ clientX: LEFT + x * K, clientY: boxes[page].top + y * K - canvas.scrollTop });
const ev = (target: EventTarget, type: string, p: { clientX: number; clientY: number }) =>
  act(() => { target.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, ...p })); });
const scroll = (top: number) => act(() => { canvas.scrollTop = top; fireEvent.scroll(canvas); });
const writeText = vi.fn(async (_: string) => {});

async function mount(over: Record<string, unknown> = {}) {
  const props = { doc: doc(), zoom: 1, initialPos: null, onPosition: vi.fn(), onNotice: vi.fn(), notified: new Set<string>(), jumpTo: null, hits: [], currentHit: null, onLink: vi.fn(), onHoverLink: vi.fn(), onZoom: vi.fn(), onLiveZoom: vi.fn(), onMarkApplied: vi.fn(), ...over };
  const r = render(<Viewer {...props} />);
  canvas = r.container.firstElementChild as HTMLElement;
  await flush();
  return { ...r, props };
}
const pageEl = (i: number) => document.querySelector(`.page[data-page="${i}"]`);
/** Basılan noktadan (sayfa, pt) başlayıp kaydırarak hedefe sürükler. */
async function drag(a: [number, number, number], b: [number, number, number], scrollTo: number, release = true) {
  if (!pageEl(a[0])) await scroll(boxes[a[0]].top);
  await ev(pageEl(a[0])!, "pointerdown", at(...a));
  await flush();
  await scroll(scrollTo);
  await ev(window, "pointermove", at(...b));
  if (release) await ev(window, "pointerup", at(...b));
  await flush(); await frame(); await flush();
}
const copied = async () => { fireEvent.keyDown(document.body, { key: "c", ctrlKey: true }); await flush(); return writeText.mock.calls.at(-1)?.[0]; };

beforeEach(() => {
  setLang("tr");
  vi.clearAllMocks();
  pageText.mockImplementation(async (_d, i) => textFor(i));
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  window.matchMedia = ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} })) as unknown as typeof window.matchMedia;
  frames = new Map();
  vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => { frames.set(++frameId, cb); return frameId; });
  vi.spyOn(window, "cancelAnimationFrame").mockImplementation((id) => { frames.delete(id); });
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(VIEW);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    if (this.matches(".canvas")) return rect(0, VIEW);
    if (this.matches(".pages")) return rect(-canvas.scrollTop, 0);
    if (this.matches(".page")) return rect(Number.parseFloat(this.style.top) - canvas.scrollTop, 0, Number.parseFloat(this.style.left));
    return rect(0, 0);
  });
});
afterEach(() => vi.restoreAllMocks());

describe("selection across pages", () => {
  it("pageAt clamps gaps and margins to the nearest page", () => {
    const w = boxes[0].width + 32, gap = boxes[1].top - boxes[0].height;
    expect(pageAt(boxes, w, 1, 0, boxes[0].height + 1)).toBe(0);
    expect(pageAt(boxes, w, 1, 0, boxes[0].height + gap - 1)).toBe(1);
    expect(pageAt(boxes, w, 1, -500, -500)).toBe(0);
    expect(pageAt(boxes, w, 1, 0, 1e9)).toBe(boxes.length - 1);
  });

  it("downwards over three pages: copy order, one card on the release page, Escape clears all", async () => {
    await mount();
    await drag([0, 105, 705], [2, 165, 105], boxes[2].top - 50);
    expect(await copied()).toBe("p0alt\np1ust\np1alt\np2ust");
    expect(screen.getAllByRole("toolbar")).toHaveLength(1);
    expect(screen.getByRole("toolbar").closest(".page")).toBe(pageEl(2));
    expect(pageEl(1)!.querySelectorAll(".sel-rect")).toHaveLength(2);
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(document.querySelectorAll(".sel-rect")).toHaveLength(0);
    expect(screen.queryByRole("toolbar")).toBeNull();
  });

  it("upwards, with the start page unmounted and a page without text in the middle", async () => {
    pageText.mockImplementation(async (_d, i) => (i === 3 ? [] : textFor(i)));
    await mount();
    await scroll(boxes[5].top);
    await ev(pageEl(5)!, "pointerdown", at(5, 165, 105));
    await flush();
    await scroll(boxes[2].top + 500);
    expect(pageEl(5)).toBeNull();
    await ev(window, "pointermove", at(2, 105, 705));
    await ev(window, "pointerup", at(2, 105, 705));
    await flush();
    expect(await copied()).toBe("p2alt\np4ust\np4alt\np5ust");
  });

  it("wheel scrolling during a drag extends the selection, at most once per frame", async () => {
    await mount();
    await ev(pageEl(0)!, "pointerdown", at(0, 105, 705));
    await flush();
    const p = at(0, 165, 705);
    await ev(window, "pointermove", p);
    await scroll(boxes[1].top);
    await frame(); await flush(); await frame(); await flush();
    expect(pageEl(1)!.querySelectorAll(".sel-rect").length).toBeGreaterThan(0);
    await ev(window, "pointerup", p);
  });

  it("scrolls at the edges, stops on leaving the zone, on release and at the end", async () => {
    await mount();
    await ev(pageEl(0)!, "pointerdown", at(0, 105, 105));
    await flush();
    await ev(window, "pointermove", { clientX: 200, clientY: VIEW - 10 });
    await frame();
    const slow = canvas.scrollTop;
    expect(slow).toBeGreaterThan(0);
    await frame();
    expect(canvas.scrollTop).toBe(2 * slow);
    await ev(window, "pointermove", { clientX: 200, clientY: VIEW + 500 });
    const before = canvas.scrollTop;
    await frame();
    expect(canvas.scrollTop - before).toBe(40);
    await ev(window, "pointermove", { clientX: 200, clientY: 400 });
    const rest = canvas.scrollTop;
    await frame(); await frame();
    expect(canvas.scrollTop).toBe(rest);
    await ev(window, "pointermove", { clientX: 200, clientY: 0 });
    await frame();
    expect(canvas.scrollTop).toBeLessThan(rest);
    await ev(window, "pointerup", { clientX: 200, clientY: 0 });
    const released = canvas.scrollTop;
    await frame(); await frame();
    expect(canvas.scrollTop).toBe(released);
    // belge sonu: kaydırma değişmezse döngü biter
    Object.defineProperty(canvas, "scrollTop", { configurable: true, get: () => 300, set: () => {} });
    await ev(pageEl(0)!, "pointerdown", at(0, 105, 705));
    await ev(window, "pointermove", { clientX: 200, clientY: VIEW });
    await frame(); await frame(); await frame();
    expect(frames.size).toBe(0);
    await ev(window, "pointerup", { clientX: 200, clientY: VIEW });
  });

  it("highlights every page in page order", async () => {
    await mount();
    await drag([0, 105, 705], [2, 165, 105], boxes[2].top - 50);
    fireEvent.click(screen.getByRole("button", { name: "Vurgula" }));
    await flush();
    expect(applyMark.mock.calls.map((c) => c[1])).toEqual([0, 1, 2]);
    expect(document.querySelectorAll(".sel-rect")).toHaveLength(0);
  });

  it("a failure on the second page keeps the rest selected for a retry", async () => {
    applyMark.mockResolvedValueOnce({ info: doc(), marks: [], droppedHistory: false }).mockRejectedValueOnce(new Error("x"));
    const v = await mount();
    await drag([0, 105, 705], [2, 165, 105], boxes[2].top - 50);
    fireEvent.click(screen.getByRole("button", { name: "Vurgula" }));
    await flush();
    expect(applyMark).toHaveBeenCalledTimes(2);
    expect(v.props.onNotice).toHaveBeenCalled();
    expect(v.props.onMarkApplied).toHaveBeenCalledOnce();
    expect(await copied()).toBe("p1ust\np1alt\np2ust");
  });

  it("does not copy half a selection while a page's text is still loading", async () => {
    let done!: (l: TextLine[]) => void;
    pageText.mockImplementation(async (_d, i) => (i === 1 ? new Promise<TextLine[]>((r) => { done = r; }) : textFor(i)));
    await mount();
    await drag([0, 105, 705], [2, 165, 105], boxes[2].top - 50);
    expect(screen.queryByRole("toolbar")).toBeNull();
    expect(await copied()).toBeUndefined();
    await act(async () => { done(textFor(1)); });
    await flush();
    expect(screen.getByRole("toolbar")).toBeTruthy();
    expect(await copied()).toBe("p0alt\np1ust\np1alt\np2ust");
  });

  it("reads page texts a few at a time and paints once after the last one arrives", async () => {
    const waiting: (() => void)[] = [], order: number[] = [];
    let open = 0, most = 0;
    pageText.mockImplementation((_d, i) => new Promise<TextLine[]>((r) => {
      order.push(i); most = Math.max(most, ++open);
      waiting.push(() => { open--; r(textFor(i)); });
    }));
    await mount({ doc: doc(100) });
    await drag([0, 105, 105], [99, 165, 705], boxes[99].top);
    const step = async () => { await act(async () => { waiting.shift()!(); }); await flush(); };
    while (order.length < 100) await step();
    expect(most).toBe(3);
    expect(order.indexOf(99)).toBeLessThan(5); // imlecin altındaki sayfa başta okunur
    while (waiting.length > 1) await step();
    expect(document.querySelectorAll(".sel-rect")).toHaveLength(0); // bırakıldıktan sonra her gelişte yeniden çizim yok
    await step();
    expect(screen.getByRole("toolbar")).toBeTruthy();
  });

  it.each(["copy", "highlight"])("a page whose text cannot be read blocks %s with the error notice", async (what) => {
    pageText.mockImplementation(async (_d, i) => { if (i === 1) throw new Error("x"); return textFor(i); });
    const v = await mount();
    await drag([0, 105, 705], [2, 165, 105], boxes[2].top - 50);
    if (what === "copy") await copied();
    else { fireEvent.click(screen.getByRole("button", { name: "Vurgula" })); await flush(); }
    expect(writeText).not.toHaveBeenCalled();
    expect(applyMark).not.toHaveBeenCalled();
    expect(v.props.onNotice).toHaveBeenCalledExactlyOnceWith("Beklenmeyen bir hata oluştu.");
  });

  it("a plain press stays a press when the view scrolls under it, and its click is not swallowed", async () => {
    await mount();
    await ev(pageEl(0)!, "pointerdown", at(0, 105, 105));
    await flush();
    await scroll(200);
    await frame();
    await ev(window, "pointerup", at(0, 105, 105));
    const click = new MouseEvent("click", { bubbles: true, cancelable: true });
    act(() => { pageEl(0)!.dispatchEvent(click); });
    expect(click.defaultPrevented).toBe(false);
    expect(document.querySelectorAll(".sel-rect")).toHaveLength(0);
  });

  it("a press inside the edge zone does not scroll until the pointer has left the zone or the canvas", async () => {
    await mount();
    await scroll(400);
    const p = { clientX: 200, clientY: VIEW - 20 };
    await ev(pageEl(0)!, "pointerdown", p);
    await ev(window, "pointermove", { ...p, clientX: 230 });
    await frame(); await frame();
    expect(canvas.scrollTop).toBe(400);
    await ev(window, "pointermove", { ...p, clientY: VIEW + 5 });
    await frame();
    expect(canvas.scrollTop).toBeGreaterThan(400);
    await ev(window, "pointerup", p);
  });

  it.each([
    ["10 px above the bottom, dragged to the edge row", VIEW - 10, VIEW - 2, 0, 1],
    ["40 px above the bottom, moved 20 px down", VIEW - 40, VIEW - 20, 0, 1],
    ["sideways with 5 px of drift", VIEW - 20, VIEW - 15, 200, 0],
    ["near the top, moved up", 20, 6, 0, -1],
  ])("a drag starting inside the edge zone: %s", async (_n, y0, y1, dx, dir) => {
    await mount();
    await scroll(400);
    await ev(pageEl(0)!, "pointerdown", { clientX: 200, clientY: y0 });
    await ev(window, "pointermove", { clientX: 200 + dx, clientY: y1 });
    await frame(); await frame();
    expect(Math.sign(canvas.scrollTop - 400)).toBe(dir);
    await ev(window, "pointerup", { clientX: 200 + dx, clientY: y1 });
  });

  it("scrolls at the same speed at 60 and 144 Hz and clamps a long pause", async () => {
    await mount();
    const p = { clientX: 200, clientY: VIEW - 40 }; // kare başına 3 px (60 Hz)
    const start = async () => {
      await scroll(0);
      await ev(pageEl(0)!, "pointerdown", at(0, 105, 105));
      await ev(window, "pointermove", p);
    };
    const run = async (hz: number) => {
      await start();
      for (let n = 0; n < hz / 2; n++) await frame(1000 / hz);
      const top = canvas.scrollTop;
      await ev(window, "pointerup", p);
      return top;
    };
    const slow = await run(60);
    expect(Math.abs((await run(144)) - slow)).toBeLessThanOrEqual(4);
    await start();
    await frame();
    const before = canvas.scrollTop;
    await frame(5000);
    expect(canvas.scrollTop - before).toBe(9);
    await ev(window, "pointerup", p);
  });

  it.each([
    ["down, lower half of the gap", 0, 105, 1, -2, "p0ust\np0alt"],
    ["down, upper half of the gap", 0, 105, 0, 2, "p0ust\np0alt"],
    ["up, upper half of the gap", 1, 705, 0, 2, "p1ust\np1alt"],
    ["up, lower half of the gap", 1, 705, 1, -2, "p1ust\np1alt"],
  ] as const)("releasing in the gap selects one page only: %s", async (_n, anchor, y, gapPage, dy, text) => {
    await mount();
    await scroll(boxes[0].height - 500);
    const from = at(anchor, anchor ? 165 : 105, y);
    await ev(pageEl(anchor)!, "pointerdown", from);
    await flush();
    const edge = gapPage === 0 ? boxes[0].height : boxes[1].top;
    const to = { clientX: from.clientX, clientY: edge + dy - canvas.scrollTop };
    await ev(window, "pointermove", to);
    await ev(window, "pointerup", to);
    await flush();
    expect(await copied()).toBe(text);
  });

  it("a move without any button after a held press ends the drag (lost pointerup)", async () => {
    await mount();
    act(() => { pageEl(0)!.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0, buttons: 1, ...at(0, 105, 105) })); });
    await flush();
    act(() => { window.dispatchEvent(new MouseEvent("pointermove", { buttons: 1, ...at(0, 165, 105) })); });
    await ev(window, "pointermove", at(0, 165, 705)); // buttons 0
    expect(await copied()).toBe("p0ust");
    expect(screen.getByRole("toolbar")).toBeTruthy();
  });

  it("marking several pages stays one pending edit between pages", async () => {
    const seen: boolean[] = [];
    await mount({ onMarkApplied: () => seen.push(needsSettle(1)) });
    await drag([0, 105, 705], [2, 165, 105], boxes[2].top - 50);
    fireEvent.click(screen.getByRole("button", { name: "Vurgula" }));
    await flush();
    expect(seen).toEqual([true, true, true]);
    expect(needsSettle(1)).toBe(false);
  });

  it.each(["a page key changes", "the view unmounts"])("marking stops when %s", async (why) => {
    let done!: () => void;
    applyMark.mockImplementationOnce(() => new Promise((r) => { done = () => r({ info: doc(), marks: [], droppedHistory: false }); }));
    const v = await mount();
    await drag([0, 105, 705], [2, 165, 105], boxes[2].top - 50);
    fireEvent.click(screen.getByRole("button", { name: "Vurgula" }));
    if (why === "the view unmounts") v.unmount();
    else v.rerender(<Viewer {...v.props} doc={{ ...doc(), keys: ["k0", "yeni", "k2", "k3", "k4", "k5"] }} />);
    await act(async () => { done(); });
    await flush();
    expect(applyMark).toHaveBeenCalledOnce();
    expect(needsSettle(1)).toBe(false);
  });

  it.each([[100, 100], [101, 0]])("marking %i pages applies %i marks", async (pages, calls) => {
    const v = await mount({ doc: doc(pages) });
    await drag([0, 105, 105], [pages - 1, 165, 705], boxes[pages - 1].top);
    fireEvent.click(screen.getByRole("button", { name: "Vurgula" }));
    await act(async () => { await new Promise((r) => setTimeout(r, 50)); });
    expect(applyMark).toHaveBeenCalledTimes(calls);
    if (!calls) {
      expect(v.props.onNotice).toHaveBeenCalledWith("Bir seferde en fazla 100 sayfa işaretlenebilir.");
      expect(screen.getByRole("toolbar")).toBeTruthy(); // seçim kalır
    }
  });
});
