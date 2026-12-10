import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DocInfo, MarkView, PageBitmap, PageLink, TextLine } from "../api/core";
import { setLang } from "../i18n";
import { initialMarkState, type MarkState } from "./marks";

const bitmap: PageBitmap = { width: 1, height: 1, downscaled: false, fontSubstituted: false, data: new ImageData(new Uint8ClampedArray(4), 1, 1) };
const LINKS: PageLink[] = [{ rect: { x: 100, y: 300, w: 100, h: 20 }, page: null, uri: "https://example.com/" }];
const q = (x: number, y: number) => ({ ul: { x, y }, ur: { x: x + 10, y }, ll: { x, y: y + 10 }, lr: { x: x + 10, y: y + 10 } });
const LINES: TextLine[] = [{ chars: [..."Merhaba dunya"].map((c, k) => ({ c, quad: q(100 + 10 * k, 100) })) }];
const doc = (): DocInfo => ({ docId: 1, pageCount: 1, pages: [{ widthPt: 595, heightPt: 842 }], fileName: "x.pdf", resume: null, keys: ["k0"], renderKeys: ["k0"], signed: false, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true } });
let dropped = false;
const applyMark = vi.fn(async (_d: number, _i: number, _op: unknown) => ({ info: doc(), marks: [] as MarkView[], droppedHistory: dropped }));
let inks: MarkView[] = [];
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  renderPage: async () => ({ ...bitmap }), // her çizimde yeni görüntü nesnesi
  setGeneration: async () => {},
  reportFirstPaint: async () => {},
  pageLinks: async () => LINKS,
  pageText: async () => LINES,
  pageMarks: async () => ({ marks: inks, skipped: false }),
  applyMark: (d: number, i: number, op: unknown) => applyMark(d, i, op),
}));
import { Viewer } from "../viewer/Viewer";
import { MarkToolbar } from "./MarkToolbar";

const K = Math.round(595 * 4 / 3) / 595;
const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });
const ev = (target: EventTarget, type: string, pt: { x: number; y: number }, o: { id?: number; buttons?: number; k?: number } = {}) =>
  act(() => {
    const e = new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, buttons: o.buttons ?? (type === "pointermove" ? 1 : 0), clientX: pt.x * (o.k ?? K), clientY: pt.y * (o.k ?? K) });
    Object.defineProperty(e, "pointerId", { value: o.id ?? 1 });
    target.dispatchEvent(e);
  });
function mount(mark: Partial<MarkState>, over: Record<string, unknown> = {}) {
  const props = { doc: doc(), zoom: 1, initialPos: null, onPosition: vi.fn(), onNotice: vi.fn(), notified: new Set<string>(), jumpTo: null, hits: [], currentHit: null, onLink: vi.fn(), onHoverLink: vi.fn(), onZoom: vi.fn(), onLiveZoom: vi.fn(), onMarkApplied: vi.fn(), mark: { ...initialMarkState, open: true, ...mark }, ...over };
  return { ...render(<Viewer {...props} />), props };
}
async function stroke(container: HTMLElement, pts: { x: number; y: number }[]) {
  await flush();
  const layer = container.querySelector(".marklayer")!;
  await ev(layer, "pointerdown", pts[0]);
  for (const p of pts.slice(1)) await ev(window, "pointermove", p);
  await ev(window, "pointerup", pts[pts.length - 1]);
  await flush();
}
type Sent = { kind: string; id?: number; mark: { kind: string; strokes: { x: number; y: number }[][]; color: number[]; width: number; highlighter: boolean } };
const sent = () => applyMark.mock.calls.map((c) => c[2] as Sent);

beforeEach(() => {
  setLang("tr"); applyMark.mockClear(); dropped = false; inks = [];
  window.matchMedia = ((s: string) => ({ matches: false, media: s, addEventListener() {}, removeEventListener() {} })) as unknown as typeof window.matchMedia;
  vi.spyOn(window, "requestAnimationFrame").mockImplementation(() => 0);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(900);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});
afterEach(() => vi.restoreAllMocks());

describe("mark layer", () => {
  it("pen stroke draws live and sends one Ink on pointerup", async () => {
    const { container } = mount({ tool: "pen", penColor: 2, penWidth: 2 });
    await flush();
    const layer = container.querySelector(".marklayer")!, live = container.querySelector(".marklayer path:last-child")!;
    await ev(layer, "pointerdown", { x: 50, y: 50 });
    await ev(window, "pointermove", { x: 60, y: 70 });
    expect(live.getAttribute("d")).toMatch(/^M[\d.]+ [\d.]+L[\d.]+ [\d.]+$/); // canlı yol her harekette güncellenir
    expect(applyMark).not.toHaveBeenCalled();
    await ev(window, "pointermove", { x: 80, y: 90 });
    expect(live.getAttribute("d")).toMatch(/L.*L/);
    await ev(window, "pointerup", { x: 80, y: 90 });
    await flush();
    expect(applyMark).toHaveBeenCalledTimes(1);
    const op = sent()[0];
    expect([op.kind, op.mark.kind, op.mark.color, op.mark.width, op.mark.highlighter]).toEqual(["add", "ink", [255, 92, 108], 5, false]);
    expect(op.mark.strokes).toHaveLength(1);
    expect(op.mark.strokes[0].length).toBeGreaterThanOrEqual(3);
    expect(container.querySelectorAll(".marklayer path")).toHaveLength(2); // geçici yol yeni görüntü gelene kadar durur
  });

  it("highlighter uses grey/blue/red/yellow semi-transparent", async () => {
    const { container } = mount({ tool: "highlighter", hlColor: 0, hlWidth: 1 });
    await stroke(container, [{ x: 50, y: 50 }, { x: 150, y: 50 }]);
    expect(sent()[0].mark).toMatchObject({ highlighter: true, color: [160, 165, 175], width: 16 });
    const path = container.querySelectorAll<SVGPathElement>(".marklayer path")[0];
    expect(path.style.opacity).toBe("0.45");
    expect(path.style.mixBlendMode).toBe("multiply");
  });

  it("a click without movement sends a dot", async () => {
    const { container } = mount({ tool: "pen" });
    await stroke(container, [{ x: 50, y: 50 }]);
    expect(sent()[0].mark.strokes[0]).toHaveLength(2);
  });

  it("eraser deletes whole ink", async () => {
    inks = [
      { id: 7, origin: { kind: "new" }, mark: { kind: "ink", strokes: [[{ x: 0, y: 0 }, { x: 10, y: 0 }], [{ x: 200, y: 200 }, { x: 300, y: 200 }]], color: [0, 0, 0], width: 3, highlighter: false } },
      { id: 8, origin: { kind: "new" }, mark: { kind: "ink", strokes: [[{ x: 400, y: 400 }, { x: 410, y: 400 }]], color: [0, 0, 0], width: 3, highlighter: false } },
    ];
    const { container } = mount({ tool: "eraser" });
    await flush();
    await ev(container.querySelector(".marklayer")!, "pointerdown", { x: 250, y: 201 }); // ikinci çizgiye yakın
    await flush();
    expect(sent()).toEqual([{ kind: "delete", id: 7 }]);
    applyMark.mockClear();
    await ev(container.querySelector(".marklayer")!, "pointerdown", { x: 250, y: 260 }); // boş yer
    await flush();
    expect(applyMark).not.toHaveBeenCalled();
  });

  it("drawing tools do not select text or follow links", async () => {
    const { container, props } = mount({ tool: "pen" });
    await flush();
    const page = container.querySelector(".page")!;
    await ev(container.querySelector(".marklayer")!, "pointerdown", { x: 185, y: 105 });
    await ev(window, "pointermove", { x: 155, y: 125 });
    await ev(window, "pointerup", { x: 155, y: 125 });
    await flush();
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(0);
    fireEvent.doubleClick(page);
    await flush();
    expect(container.querySelectorAll(".sel-rect")).toHaveLength(0);
    fireEvent.click(container.querySelector(".link")!);
    expect(props.onLink).not.toHaveBeenCalled(); // çubuk açıkken bağlantı izlenmez
  });

  it("Select tool still selects text but does not follow links", async () => {
    const { container, props } = mount({ tool: "select" });
    await flush();
    expect(container.querySelector(".marklayer")).toBeNull();
    const page = container.querySelector(".page")!;
    await ev(page, "pointerdown", { x: 185, y: 105 });
    await flush();
    await ev(window, "pointermove", { x: 155, y: 125 });
    await ev(window, "pointerup", { x: 155, y: 125 });
    expect(container.querySelectorAll(".sel-rect").length).toBeGreaterThan(0);
    fireEvent.click(container.querySelector(".link")!);
    expect(props.onLink).not.toHaveBeenCalled();
  });

  it("links work with the toolbar closed", async () => {
    const { container, props } = mount({ open: false });
    await flush();
    fireEvent.click(container.querySelector(".link")!);
    expect(props.onLink).toHaveBeenCalled();
  });

  it("history dropped shows notice once", async () => {
    dropped = true;
    const { container, props } = mount({ tool: "pen" });
    await stroke(container, [{ x: 50, y: 50 }, { x: 80, y: 80 }]);
    await stroke(container, [{ x: 90, y: 90 }, { x: 120, y: 120 }]);
    expect(applyMark).toHaveBeenCalledTimes(2);
    expect(props.onNotice.mock.calls.filter((c) => c[0] === "Eski geri alma adımları silindi")).toHaveLength(1);
  });

  it("a failed stroke removes the temporary path and reports an error", async () => {
    applyMark.mockRejectedValueOnce(new Error("x"));
    const { container, props } = mount({ tool: "pen" });
    await stroke(container, [{ x: 50, y: 50 }, { x: 80, y: 80 }]);
    expect(container.querySelectorAll(".marklayer path")).toHaveLength(1);
    expect(props.onNotice).toHaveBeenCalled();
  });
});

describe("mark layer edge cases", () => {
  it("pointercancel drops the stroke without sending", async () => {
    const { container } = mount({ tool: "pen" });
    await flush();
    await ev(container.querySelector(".marklayer")!, "pointerdown", { x: 50, y: 50 });
    await ev(window, "pointermove", { x: 80, y: 80 });
    await ev(window, "pointercancel", { x: 80, y: 80 });
    await ev(window, "pointermove", { x: 120, y: 120 });
    await flush();
    expect(applyMark).not.toHaveBeenCalled();
    expect(container.querySelector(".marklayer path:last-child")!.getAttribute("d")).toBe("");
  });

  it("a missed pointerup ends the stroke when a move arrives with no button down", async () => {
    const { container } = mount({ tool: "pen" });
    await flush();
    await ev(container.querySelector(".marklayer")!, "pointerdown", { x: 50, y: 50 });
    await ev(window, "pointermove", { x: 80, y: 80 });
    await ev(window, "pointermove", { x: 90, y: 90 }, { buttons: 0 });
    await flush();
    expect(applyMark).toHaveBeenCalledTimes(1);
    await ev(window, "pointermove", { x: 150, y: 150 });
    expect(applyMark).toHaveBeenCalledTimes(1);
  });

  it("captures the pointer and ignores a second pointer while a stroke is active", async () => {
    const cap = vi.fn();
    HTMLElement.prototype.setPointerCapture = cap;
    const { container } = mount({ tool: "pen" });
    await flush();
    const layer = container.querySelector(".marklayer")!;
    await ev(layer, "pointerdown", { x: 50, y: 50 }, { id: 1 });
    expect(cap).toHaveBeenCalledWith(1);
    await ev(layer, "pointerdown", { x: 300, y: 300 }, { id: 2 });
    await ev(window, "pointermove", { x: 400, y: 400 }, { id: 2 });
    await ev(window, "pointerup", { x: 400, y: 400 }, { id: 2 });
    expect(applyMark).not.toHaveBeenCalled();
    await ev(window, "pointermove", { x: 80, y: 80 }, { id: 1 });
    await ev(window, "pointerup", { x: 80, y: 80 }, { id: 1 });
    await flush();
    expect(applyMark).toHaveBeenCalledTimes(1);
    expect(sent()[0].mark.strokes[0].every((p) => p.x < 100)).toBe(true);
    delete (HTMLElement.prototype as { setPointerCapture?: unknown }).setPointerCapture;
  });

  it("the temporary path is removed when the new bitmap arrives", async () => {
    const { container, props, rerender } = mount({ tool: "pen" });
    await stroke(container, [{ x: 50, y: 50 }, { x: 80, y: 80 }]);
    expect(container.querySelectorAll(".marklayer path")).toHaveLength(2);
    rerender(<Viewer {...props} mark={{ ...initialMarkState, open: true, tool: "pen" }} doc={{ ...doc(), keys: ["k0b"], renderKeys: ["k0b"] }} />);
    await flush();
    expect(container.querySelectorAll(".marklayer path")).toHaveLength(1);
  });

  it("the eraser works on a landscape page and uses the highlighter width", async () => {
    const land = (): DocInfo => ({ ...doc(), pages: [{ widthPt: 842, heightPt: 595 }] });
    const k = Math.round(842 * 4 / 3) / 842;
    inks = [{ id: 9, origin: { kind: "new" }, mark: { kind: "ink", strokes: [[{ x: 600, y: 300 }, { x: 700, y: 300 }]], color: [255, 223, 56], width: 16, highlighter: true } }];
    const { container } = mount({ tool: "eraser" }, { doc: land() });
    await flush();
    const layer = container.querySelector(".marklayer")!;
    await ev(layer, "pointerdown", { x: 650, y: 315 }, { k }); // 15 pt: 16/2 + 4 payının dışında
    await flush();
    expect(applyMark).not.toHaveBeenCalled();
    await ev(layer, "pointerdown", { x: 650, y: 310 }, { k }); // 10 pt: içinde
    await flush();
    expect(sent()).toEqual([{ kind: "delete", id: 9 }]);
  });

  it("clicks during a delete in flight are ignored", async () => {
    inks = [{ id: 7, origin: { kind: "new" }, mark: { kind: "ink", strokes: [[{ x: 0, y: 0 }, { x: 10, y: 0 }]], color: [0, 0, 0], width: 3, highlighter: false } }];
    const { container } = mount({ tool: "eraser" });
    await flush();
    const layer = container.querySelector(".marklayer")!;
    let done!: () => void;
    applyMark.mockImplementationOnce(() => new Promise((r) => { done = () => r({ info: doc(), marks: [], droppedHistory: false }); }));
    await ev(layer, "pointerdown", { x: 5, y: 1 });
    await ev(layer, "pointerdown", { x: 5, y: 1 }); // ilk silme sürerken
    await flush();
    expect(applyMark).toHaveBeenCalledTimes(1);
    await act(async () => { done(); });
    await ev(layer, "pointerdown", { x: 5, y: 1 });
    await flush();
    expect(applyMark).toHaveBeenCalledTimes(2);
  });
});

describe("toolbar controls", () => {
  it("Esc closes only the open + picker and returns focus to +", () => {
    const onClose = vi.fn();
    render(<MarkToolbar s={{ ...initialMarkState, open: true, tool: "pen" }} onChange={() => {}} onClose={onClose} />);
    const plus = screen.getByRole("button", { name: "Başka renk" });
    plus.focus(); fireEvent.click(plus);
    expect(screen.getByRole("dialog").contains(document.activeElement)).toBe(true);
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(plus).toHaveFocus();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("thickness list: focus enters, arrows move, Esc closes only the list", () => {
    render(<MarkToolbar s={{ ...initialMarkState, open: true, tool: "pen" }} onChange={() => {}} onClose={() => {}} />);
    const btn = screen.getByRole("button", { name: /Kalınlık/ });
    btn.focus(); fireEvent.click(btn);
    const opts = screen.getAllByRole("option");
    expect(opts[1]).toHaveFocus(); // seçili
    fireEvent.keyDown(opts[1], { key: "ArrowDown" });
    expect(opts[2]).toHaveFocus();
    fireEvent.keyDown(opts[2], { key: "ArrowDown" });
    expect(opts[0]).toHaveFocus();
    const seen = vi.fn();
    window.addEventListener("keydown", seen);
    fireEvent.keyDown(opts[0], { key: "Escape" });
    window.removeEventListener("keydown", seen);
    expect(seen).not.toHaveBeenCalled();
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(btn).toHaveFocus();
  });

  it("picker: arrow keys, hex paste with #, Enter applies, invalid hex disables OK", () => {
    let st: MarkState = { ...initialMarkState, open: true, tool: "pen" };
    render(<MarkToolbar s={st} onChange={(p) => { st = { ...st, ...p }; }} onClose={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Başka renk" }));
    const hue = screen.getByRole("slider", { name: "Renk tonu" });
    expect(hue).toHaveAttribute("aria-valuemax", "360");
    fireEvent.keyDown(hue, { key: "ArrowRight" });
    expect(Number(hue.getAttribute("aria-valuenow"))).toBeGreaterThan(0);
    const sv = screen.getByRole("slider", { name: "Doygunluk ve parlaklık alanı" });
    const before = sv.getAttribute("aria-valuetext");
    fireEvent.keyDown(sv, { key: "ArrowLeft" });
    expect(sv.getAttribute("aria-valuetext")).not.toBe(before);
    const hex = screen.getByLabelText("Renk kodu"), ok = screen.getByRole("button", { name: "Tamam" });
    fireEvent.change(hex, { target: { value: "#ff00" } });
    expect(ok).toBeDisabled();
    fireEvent.change(hex, { target: { value: "#ff0000" } });
    expect(hex).toHaveValue("ff0000");
    expect(ok).toBeEnabled();
    fireEvent.keyDown(hex, { key: "Enter" });
    expect(st.custom).toEqual([255, 0, 0]);
  });

  it("custom colour from the + picker becomes the 5th dot", () => {
    let st: MarkState = { ...initialMarkState, open: true, tool: "pen" };
    const view = () => <MarkToolbar s={st} onChange={(p) => { st = { ...st, ...p }; r.rerender(view()); }} onClose={() => {}} />;
    const r = render(view());
    expect(screen.getAllByRole("radio")).toHaveLength(4);
    fireEvent.click(screen.getByRole("button", { name: "Başka renk" }));
    fireEvent.change(screen.getByLabelText("Renk kodu"), { target: { value: "178556" } });
    fireEvent.click(screen.getByRole("button", { name: "Tamam" }));
    expect(st.custom).toEqual([23, 133, 86]);
    expect(st.penColor).toBe(4);
    expect(screen.getAllByRole("radio")).toHaveLength(5);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("thickness list changes the width step", () => {
    const onChange = vi.fn();
    render(<MarkToolbar s={{ ...initialMarkState, open: true, tool: "highlighter" }} onChange={onChange} onClose={() => {}} />);
    fireEvent.click(screen.getByRole("button", { name: "Kalınlık: Orta" }));
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Dar10 pt", "Orta16 pt", "Geniş24 pt"]);
    fireEvent.click(screen.getByRole("option", { name: /Geniş/ }));
    expect(onChange).toHaveBeenCalledWith({ hlWidth: 2 });
  });

  it("colour and thickness show only for pen and highlighter", () => {
    const { rerender } = render(<MarkToolbar s={{ ...initialMarkState, open: true, tool: "eraser" }} onChange={() => {}} onClose={() => {}} />);
    expect(screen.queryByRole("radiogroup")).toBeNull();
    rerender(<MarkToolbar s={{ ...initialMarkState, open: true, tool: "pen" }} onChange={() => {}} onClose={() => {}} />);
    expect(screen.getByRole("radiogroup")).toBeInTheDocument();
  });
});
