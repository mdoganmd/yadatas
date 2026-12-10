import { act, render } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DocInfo, MarkView } from "../api/core";
import { setLang } from "../i18n";
import { initialMarkState } from "../marks/marks";
import { formatToday } from "./form";

const doc = (): DocInfo => ({ docId: 1, pageCount: 1, pages: [{ widthPt: 595, heightPt: 842 }], fileName: "x.pdf", resume: null, keys: ["k0"], renderKeys: ["k0"], signed: false, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true } });
const applyMark = vi.fn(async (_d: number, _i: number, _op: unknown) => ({ info: doc(), marks: list, droppedHistory: false }));
let list: MarkView[] = [];
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  renderPage: async () => ({ width: 1, height: 1, downscaled: false, fontSubstituted: false, data: new ImageData(new Uint8ClampedArray(4), 1, 1) }),
  setGeneration: async () => {}, reportFirstPaint: async () => {}, pageLinks: async () => [], pageText: async () => [],
  pageMarks: async () => ({ marks: list, skipped: false }),
  applyMark: (d: number, i: number, op: unknown) => applyMark(d, i, op),
}));
import { Viewer } from "../viewer/Viewer";
import { FormToolbar } from "./FormToolbar";

const K = Math.round(595 * 4 / 3) / 595;
const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });
const ev = (target: EventTarget, type: string, pt: { x: number; y: number }, pointerType = "mouse") =>
  act(() => {
    const e = new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, buttons: type === "pointermove" ? 1 : 0, clientX: pt.x * K, clientY: pt.y * K });
    Object.defineProperty(e, "pointerId", { value: 1 });
    Object.defineProperty(e, "pointerType", { value: pointerType });
    target.dispatchEvent(e);
  });
const baseProps = () => ({ doc: doc(), zoom: 1, initialPos: null, onPosition: vi.fn(), onNotice: vi.fn(), notified: new Set<string>(), jumpTo: null, hits: [], currentHit: null, onLink: vi.fn(), onHoverLink: vi.fn(), onZoom: vi.fn(), onLiveZoom: vi.fn(), onMarkApplied: vi.fn() });
const ui = (over: Record<string, unknown> = {}) => <><FormToolbar s={{ open: true, tool: "check" }} onChange={() => {}} onFlatten={() => {}} onClose={() => {}} /><Viewer {...{ ...baseProps(), mark: { ...initialMarkState, open: true, tool: "select" as const }, stampTool: "check" as const, ...over }} /></>;
const page = (c: HTMLElement) => c.querySelector(".page")!;
type Sent = { kind: string; id?: number; mark: { kind: string; strokes: { x: number; y: number }[][]; color: number[]; width: number; highlighter: boolean; stamp?: boolean; text?: string; font?: string; size?: number } };
const sent = () => applyMark.mock.calls.map((c) => c[2] as Sent);
const box = (strokes: { x: number; y: number }[][]) => { const p = strokes.flat(); return { x0: Math.min(...p.map((q) => q.x)), x1: Math.max(...p.map((q) => q.x)), y0: Math.min(...p.map((q) => q.y)), y1: Math.max(...p.map((q) => q.y)) }; };
const CHECK = { id: 3, origin: { kind: "new" }, behind: false, mark: { kind: "ink", strokes: [[{ x: 300, y: 300 }, { x: 310, y: 316 }, { x: 330, y: 296 }]], color: [0, 0, 0], width: 1.8, highlighter: false, stamp: true } } as MarkView;
const PEN = { id: 4, origin: { kind: "new" }, behind: false, mark: { kind: "ink", strokes: [[{ x: 300, y: 300 }, { x: 310, y: 316 }, { x: 330, y: 296 }]], color: [0, 0, 0], width: 3, highlighter: false, stamp: false } } as MarkView;

beforeEach(() => {
  setLang("tr"); applyMark.mockClear(); list = [];
  window.matchMedia = ((s: string) => ({ matches: false, media: s, addEventListener() {}, removeEventListener() {} })) as unknown as typeof window.matchMedia;
  vi.spyOn(window, "requestAnimationFrame").mockImplementation(() => 0);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(900);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); });

describe("check, cross and date stamps", () => {
  it("ghost follows pointer and click adds one Ink", async () => {
    const { container } = render(ui());
    await flush();
    expect(container.querySelector(".stamp-ghost")).toBeNull();
    await ev(page(container), "pointermove", { x: 200, y: 200 });
    const left = container.querySelector<HTMLElement>(".stamp-ghost")!.style.left;
    await ev(page(container), "pointermove", { x: 260, y: 200 });
    expect(container.querySelector<HTMLElement>(".stamp-ghost")!.style.left).not.toBe(left);
    expect(container.textContent).toContain("Yerleştirmek için tıklayın");
    await ev(page(container), "pointerdown", { x: 260, y: 200 });
    await ev(window, "pointerup", { x: 260, y: 200 });
    await flush();
    expect(sent()).toHaveLength(1);
    expect(sent()[0]).toMatchObject({ kind: "add", mark: { kind: "ink", color: [0, 0, 0], width: 1.8, highlighter: false } });
    expect(sent()[0].mark.strokes).toHaveLength(1);
    const b = box(sent()[0].mark.strokes);
    expect((b.x0 + b.x1) / 2).toBeGreaterThan(245); expect((b.x0 + b.x1) / 2).toBeLessThan(275);
    // araç açık kalır: ikinci tık ikinci işaret ekler
    await ev(page(container), "pointerdown", { x: 400, y: 400 });
    await ev(window, "pointerup", { x: 400, y: 400 });
    await flush();
    expect(sent()).toHaveLength(2);
  });

  it("Esc cancels placement: Esc key ends the stamp tool via onToolDone", async () => {
    const onToolDone = vi.fn();
    const { container } = render(ui({ onToolDone }));
    await flush();
    await ev(page(container), "pointermove", { x: 200, y: 200 });
    act(() => { window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true })); });
    expect(onToolDone).toHaveBeenCalledTimes(1);
  });

  it("placed check moves and resizes keeping ratio", async () => {
    list = [CHECK];
    const { container } = render(ui());
    await flush();
    await ev(page(container), "pointerdown", { x: 310, y: 316 });
    await ev(window, "pointermove", { x: 330, y: 326 });
    await ev(window, "pointerup", { x: 330, y: 326 });
    await flush();
    expect(sent()).toHaveLength(1);
    expect(sent()[0]).toMatchObject({ kind: "update", id: 3 });
    expect(sent()[0].mark.strokes[0][0]).toEqual({ x: 320, y: 310 });
    applyMark.mockClear();
    await ev(page(container), "pointerdown", { x: 310, y: 316 });
    await ev(window, "pointerup", { x: 310, y: 316 });
    const h = container.querySelector(".obj-handle[data-corner=br]")!;
    await ev(h, "pointerdown", { x: 330, y: 316 });
    await ev(window, "pointermove", { x: 350, y: 320 });
    await ev(window, "pointerup", { x: 350, y: 320 });
    await flush();
    const b = box(sent()[0].mark.strokes);
    expect(b.x1 - b.x0).toBeGreaterThan(40); // gerçekten büyüdü (30 pt idi)
    expect((b.x1 - b.x0) / (b.y1 - b.y0)).toBeCloseTo(30 / 20, 5);
    expect(sent()[0].mark.stamp).toBe(true);
  });

  it("date tool adds TextBox with today", async () => {
    vi.useFakeTimers({ toFake: ["Date"], now: new Date(2026, 10, 20, 12) }); // afterEach geri alır
    const { container } = render(ui({ stampTool: "date" }));
    await flush();
    await ev(page(container), "pointerdown", { x: 200, y: 200 });
    await ev(window, "pointerup", { x: 200, y: 200 });
    await flush();
    expect(sent()).toHaveLength(1);
    expect(sent()[0]).toMatchObject({ kind: "add", mark: { kind: "textBox", font: "arial", size: 11, color: [0, 0, 0] } });
    expect(sent()[0].mark.text).toBe(formatToday("tr", new Date(2026, 10, 20)));
  });

  it("a pen stroke can be selected and moved with Select", async () => {
    list = [CHECK];
    const { container } = render(ui({ stampTool: null }));
    await flush();
    await ev(page(container), "pointerdown", { x: 310, y: 316 });
    expect(container.querySelector(".obj-frame")).not.toBeNull();
    await ev(window, "pointermove", { x: 340, y: 316 });
    await ev(window, "pointerup", { x: 340, y: 316 });
    await flush();
    expect(sent()[0]).toMatchObject({ kind: "update", id: 3 });
  });
});

describe("stamp round 2", () => {
  const drag = async (container: HTMLElement, from: { x: number; y: number }, to: { x: number; y: number }, grab?: Element) => {
    await ev(grab ?? page(container), "pointerdown", from);
    await ev(window, "pointermove", to);
    await ev(window, "pointerup", to);
    await flush();
  };
  const resizeDims = async (m: MarkView) => {
    list = [m];
    const { container } = render(ui({ stampTool: null }));
    await flush();
    await ev(page(container), "pointerdown", { x: 310, y: 316 });
    await ev(window, "pointerup", { x: 310, y: 316 });
    await drag(container, { x: 330, y: 316 }, { x: 350, y: 320 }, container.querySelector(".obj-handle[data-corner=br]")!);
    const b = box(sent()[0].mark.strokes);
    return (b.x1 - b.x0) / (b.y1 - b.y0);
  };

  it("a pen stroke resizes freely while a stamp keeps its ratio", async () => {
    expect(await resizeDims(PEN)).not.toBeCloseTo(1.5, 1);
    applyMark.mockClear(); document.body.innerHTML = "";
    expect(await resizeDims(CHECK)).toBeCloseTo(1.5, 5);
  });

  it("ghost shows exactly where the mark lands near page edges", async () => {
    const { container } = render(ui());
    await flush();
    await ev(page(container), "pointermove", { x: 3, y: 3 });
    const g = container.querySelector<HTMLElement>(".stamp-ghost")!;
    expect(parseFloat(g.style.left)).toBe(0); expect(parseFloat(g.style.top)).toBe(0);
    await ev(page(container), "pointerdown", { x: 3, y: 3 });
    await ev(window, "pointerup", { x: 3, y: 3 });
    await flush();
    const b = box(sent()[0].mark.strokes);
    expect(b.x0).toBeGreaterThanOrEqual(0); expect(b.x0).toBeLessThan(6); // kutu (0,0)'dan başlar; ✓ kutunun içinde
  });

  it("date ghost and box share the same left edge", async () => {
    const { container } = render(ui({ stampTool: "date" }));
    await flush();
    await ev(page(container), "pointermove", { x: 200, y: 200 });
    const left = parseFloat(container.querySelector<HTMLElement>(".stamp-ghost.date")!.style.left) / K;
    await ev(page(container), "pointerdown", { x: 200, y: 200 });
    await ev(window, "pointerup", { x: 200, y: 200 });
    await flush();
    expect((sent()[0].mark as unknown as { rect: { x: number } }).rect.x).toBeCloseTo(left, 1);
  });

  it("no placement or ghost during live Ctrl+wheel zoom", async () => {
    const { container } = render(ui());
    await flush();
    await ev(page(container), "pointermove", { x: 200, y: 200 });
    expect(container.querySelector(".stamp-ghost")).not.toBeNull();
    act(() => { container.querySelector(".canvas")!.dispatchEvent(new WheelEvent("wheel", { ctrlKey: true, deltaY: -100, bubbles: true, cancelable: true })); });
    await ev(page(container), "pointermove", { x: 220, y: 200 });
    expect(container.querySelector(".stamp-ghost")).toBeNull();
    await ev(page(container), "pointerdown", { x: 220, y: 200 });
    await ev(window, "pointerup", { x: 220, y: 200 });
    await flush();
    expect(applyMark).not.toHaveBeenCalled();
  });

  it("no placement while a save is running", async () => {
    const { container } = render(ui({ fieldsLocked: true }));
    await flush();
    await ev(page(container), "pointermove", { x: 200, y: 200 });
    expect(container.querySelector(".stamp-ghost")).toBeNull();
    await ev(page(container), "pointerdown", { x: 200, y: 200 });
    await ev(window, "pointerup", { x: 200, y: 200 });
    await flush();
    expect(applyMark).not.toHaveBeenCalled();
  });

  it("the placement hint stacks above a visible notice and the ghost colour is a token", () => {
    const css = readFileSync("src/styles/base.css", "utf8"), tokens = readFileSync("src/styles/tokens.css", "utf8");
    expect(css).toMatch(/\.app:has\(\.nb:not\(\[hidden\]\)\) \.sig-stage-pill\{bottom:calc\(var\(--sp-4\) \+ var\(--nb-h\)/);
    expect(css).toMatch(/\.stamp-ghost\.date\{[^}]*color:var\(--stamp-ink\)/);
    expect(tokens).toMatch(/--stamp-ink:/);
  });

  it("ratio-locked resize cannot push a stamp past the page edge", async () => {
    list = [{ ...CHECK, mark: { ...CHECK.mark, strokes: [[{ x: 300, y: 2 }, { x: 310, y: 22 }, { x: 320, y: 8 }]] } } as MarkView];
    const { container } = render(ui({ stampTool: null }));
    await flush();
    await ev(page(container), "pointerdown", { x: 310, y: 22 });
    await ev(window, "pointerup", { x: 310, y: 22 });
    await drag(container, { x: 320, y: 2 }, { x: 340, y: 2 }, container.querySelector(".obj-handle[data-corner=tr]")!);
    const b = box(sent()[0].mark.strokes);
    expect(b.y0).toBeGreaterThanOrEqual(-1e-6);
    expect(b.x1 - b.x0).toBeGreaterThan(20); // yine de büyüdü
  });

  it("touch scroll does not place; a still tap does", async () => {
    const { container } = render(ui());
    await flush();
    await ev(page(container), "pointerdown", { x: 200, y: 200 }, "touch");
    await ev(window, "pointerup", { x: 200, y: 260 }, "touch");
    await flush();
    expect(applyMark).not.toHaveBeenCalled();
    await ev(page(container), "pointerdown", { x: 200, y: 200 }, "touch");
    act(() => { const c = new MouseEvent("pointercancel"); Object.defineProperty(c, "pointerId", { value: 1 }); window.dispatchEvent(c); });
    await ev(window, "pointerup", { x: 200, y: 200 }, "touch");
    await flush();
    expect(applyMark).not.toHaveBeenCalled();
    await ev(page(container), "pointerdown", { x: 200, y: 200 }, "touch");
    await ev(window, "pointerup", { x: 201, y: 200 }, "touch");
    await flush();
    expect(sent()).toHaveLength(1);
  });

  it("ghost hides when live zoom or a save starts while the pointer is still", async () => {
    const { container, rerender } = render(ui());
    await flush();
    await ev(page(container), "pointermove", { x: 200, y: 200 });
    expect(container.querySelector(".stamp-ghost")).not.toBeNull();
    rerender(ui({ fieldsLocked: true }));
    expect(container.querySelector(".stamp-ghost")).toBeNull();
    rerender(ui());
    expect(container.querySelector(".stamp-ghost")).not.toBeNull();
    act(() => { container.querySelector(".canvas")!.dispatchEvent(new WheelEvent("wheel", { ctrlKey: true, deltaY: -100, bubbles: true, cancelable: true })); });
    expect(container.querySelector(".stamp-ghost")).toBeNull();
  });

  it("Esc with focus in a menu leaves the stamp tool alone", async () => {
    const onToolDone = vi.fn();
    const { container } = render(ui({ onToolDone }));
    await flush();
    const menu = document.createElement("button");
    document.body.appendChild(menu); menu.focus();
    act(() => { menu.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true })); });
    expect(onToolDone).not.toHaveBeenCalled();
    menu.remove();
    void container;
  });
});
