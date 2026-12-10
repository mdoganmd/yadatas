import { readFileSync } from "node:fs";
import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DocInfo, PageBitmap } from "../api/core";
import { setLang } from "../i18n";
import { withEdit } from "./editEpoch";
import { THUMB_INFLIGHT } from "./queue";
import { layoutThumbs, thumbWidth } from "./thumbs";

const bitmap: PageBitmap = { width: 1, height: 1, downscaled: false, fontSubstituted: false, data: new ImageData(new Uint8ClampedArray(4), 1, 1) };
const renderPage = vi.fn(async (..._a: number[]) => bitmap);
const setGeneration = vi.fn(async () => {});
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  renderPage: (...a: number[]) => renderPage(...a),
  setGeneration: () => setGeneration(),
}));

import { Thumbnails } from "./Thumbnails";

const doc = (n: number): DocInfo => ({ docId: 1, pageCount: n, pages: Array.from({ length: n }, () => ({ widthPt: 595, heightPt: 842 })), fileName: "x.pdf", resume: null, keys: Array.from({ length: n }, (_, i) => `k${i}`), renderKeys: Array.from({ length: n }, (_, i) => `k${i}`), signed: false, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true } });
const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });

function mount(over: Partial<Parameters<typeof Thumbnails>[0]> = {}) {
  const props = { doc: doc(60), page: 1, hitPages: new Set<number>(), onGoToPage: vi.fn(), width: 116, onResize: vi.fn(), onResizeEnd: vi.fn(), ...over };
  const r = render(<Thumbnails {...props} />);
  return { ...r, props, onGoToPage: props.onGoToPage };
}

beforeEach(() => {
  setLang("tr");
  renderPage.mockClear();
  setGeneration.mockClear();
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(700);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});
afterEach(() => vi.restoreAllMocks());

describe("Thumbnails", () => {
  it("mounts only visible thumbnails of a long document", () => {
    mount({ doc: doc(1000) });
    expect(screen.getAllByRole("button").length).toBeLessThanOrEqual(12);
  });
  it("makes no render requests until the main view has painted, then starts", async () => {
    const p = mount({ ready: false });
    await flush();
    expect(renderPage).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Sayfa 1" })).toBeInTheDocument();
    p.rerender(<Thumbnails {...p.props} ready />);
    await flush();
    expect(renderPage).toHaveBeenCalled();
  });
  it("marks the current page", () => {
    mount({ page: 2 });
    expect(screen.getByRole("button", { name: "Sayfa 2" })).toHaveAttribute("aria-current", "page");
  });
  it("click goes to that page; scrolling the panel does not", async () => {
    const p = mount();
    fireEvent.scroll(screen.getByRole("complementary"), { target: { scrollTop: 400 } });
    expect(p.onGoToPage).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Sayfa 3" }));
    expect(p.onGoToPage).toHaveBeenCalledWith(3);
  });
  it("thumbnails cannot be dragged", () => {
    mount();
    expect(screen.getByRole("button", { name: "Sayfa 1" })).toHaveAttribute("draggable", "false");
  });
  it("pages with matches carry a marker and say so", () => {
    mount({ hitPages: new Set([1]) });
    expect(screen.getByRole("button", { name: "Sayfa 2, eşleşme var" }).querySelector(".mk")).not.toBeNull();
    expect(screen.getByRole("button", { name: "Sayfa 1" }).querySelector(".mk")).toBeNull();
  });
  it("renders with the thumbnail generation and never bumps the generation", async () => {
    mount();
    await flush();
    expect(renderPage.mock.calls[0]).toEqual([1, 0, 72 / 595, Number.MAX_SAFE_INTEGER, false, true]);
    expect(setGeneration).not.toHaveBeenCalled();
  });
  it("redraws only the thumbnail whose render key changes", async () => {
    const { rerender, props } = mount({ doc: doc(2) });
    await flush();
    renderPage.mockClear();
    const updated = { ...props.doc, renderKeys: ["k0:p1", "k1"] };
    rerender(<Thumbnails {...props} doc={updated} />);
    await flush();
    expect(renderPage.mock.calls.map(([, index]) => index)).toEqual([0]);
  });
  it("brings the current thumbnail into view by scrolling the panel when the page changes", () => {
    const { rerender, props } = mount({ page: 1 });
    rerender(<Thumbnails {...props} page={40} />);
    const panel = screen.getByRole("complementary"), b = layoutThumbs(props.doc.pages)[39];
    expect(panel.scrollTop).toBeLessThanOrEqual(b.top);
    expect(panel.scrollTop + 700).toBeGreaterThanOrEqual(b.top + b.height);
    expect(screen.getByRole("button", { name: "Sayfa 40" })).toHaveAttribute("aria-current", "page");
  });
  it("bounds in-flight requests across effect restarts (fast scrolling)", async () => {
    let pending = 0, peak = 0;
    renderPage.mockImplementation(() => new Promise<PageBitmap>(() => { pending++; peak = Math.max(peak, pending); }));
    mount({ doc: doc(1000) });
    await flush();
    const panel = screen.getByRole("complementary");
    for (const top of [2000, 4000, 6000, 8000]) { fireEvent.scroll(panel, { target: { scrollTop: top } }); await flush(); }
    expect(peak).toBe(THUMB_INFLIGHT);
    expect(pending).toBe(THUMB_INFLIGHT);
    renderPage.mockImplementation(async () => bitmap);
  });
  it("a closed panel is hidden and requests nothing", async () => {
    const { container } = mount({ open: false });
    await flush();
    expect(renderPage).not.toHaveBeenCalled();
    expect(container.querySelector("aside")).toHaveAttribute("aria-hidden", "true");
  });

  it("a late thumbnail result after an edit is dropped and requested again", async () => {
    const late: Array<(b: PageBitmap) => void> = [];
    let holding = true;
    renderPage.mockImplementation((..._a: number[]) => (holding ? new Promise<PageBitmap>((res) => { late.push(res); }) : Promise.resolve(bitmap)));
    const d = doc(3);
    const { rerender, props } = mount({ doc: d });
    await flush();
    expect(renderPage).toHaveBeenCalled();
    await withEdit(1, async () => {});
    holding = false;
    await act(async () => late.forEach((r) => r(bitmap)));
    renderPage.mockClear();
    rerender(<Thumbnails {...props} doc={{ ...d }} />);
    await flush();
    expect(renderPage).toHaveBeenCalled(); // atılan sonuç önbelleğe girmediği için yeniden istendi
  });

  const edge = (c: HTMLElement) => c.querySelector(".te") as HTMLElement;
  const drag = (e: HTMLElement, from: number, to: number) => {
    e.setPointerCapture = vi.fn(); e.releasePointerCapture = vi.fn();
    fireEvent.pointerDown(e, { clientX: from, button: 0, pointerId: 1 });
    fireEvent.pointerMove(e, { clientX: to, pointerId: 1 });
  };
  it("dragging the edge widens up to 186 and not below 116", () => {
    const p = mount();
    const e = edge(p.container);
    drag(e, 500, 460); // sola 40 px: genişler
    expect(p.props.onResize).toHaveBeenLastCalledWith(156);
    fireEvent.pointerMove(e, { clientX: 100, pointerId: 1 });
    expect(p.props.onResize).toHaveBeenLastCalledWith(186);
    fireEvent.pointerMove(e, { clientX: 900, pointerId: 1 });
    expect(p.props.onResize).toHaveBeenLastCalledWith(116);
  });
  it("thumbnails grow with the panel in one column", () => {
    const { container } = mount({ width: 186 });
    const first = screen.getByRole("button", { name: "Sayfa 1" }).style.top;
    expect(first).toBe("12px");
    expect((container.querySelector(".mini") as HTMLElement).style.width).toBe("115px");
    expect(screen.getByRole("button", { name: "Sayfa 2" }).style.top).not.toBe(first);
  });
  it("double-click resets to default and saves null", () => {
    const p = mount({ width: 150 });
    fireEvent.doubleClick(edge(p.container));
    expect(p.props.onResizeEnd).toHaveBeenCalledWith(null);
  });
  it("width is saved on release only", () => {
    const p = mount();
    const e = edge(p.container);
    drag(e, 500, 450);
    expect(p.props.onResizeEnd).not.toHaveBeenCalled();
    fireEvent.pointerUp(e, { clientX: 450, pointerId: 1 });
    expect(p.props.onResizeEnd).toHaveBeenCalledWith(166);
  });
  it("edge hover shows the 2 px line and ew-resize cursor", () => {
    const p = mount();
    const e = edge(p.container);
    expect(e).not.toHaveClass("hov");
    fireEvent.pointerEnter(e);
    expect(e).toHaveClass("hov");
    fireEvent.pointerLeave(e);
    expect(e).not.toHaveClass("hov");
    const css = readFileSync("src/styles/base.css", "utf8");
    expect(css).toMatch(/\.te\{[^}]*cursor:ew-resize/);
    expect(css).toMatch(/\.te::before\{[^}]*width:var\(--thumbs-edge-line\)/);
  });
  it("a plain click on the edge saves nothing", () => {
    const p = mount({ width: 150 });
    const e = edge(p.container);
    drag(e, 500, 500);
    fireEvent.pointerUp(e, { clientX: 500, pointerId: 1 });
    expect(p.props.onResizeEnd).not.toHaveBeenCalled();
  });
  it("fractional pointer positions give whole-pixel widths", () => {
    const p = mount();
    drag(edge(p.container), 500.5, 460);
    expect(p.props.onResize).toHaveBeenLastCalledWith(157);
  });
  it("dragging does not re-render thumbnails per move; release refreshes once", async () => {
    const p = mount();
    await flush();
    renderPage.mockClear();
    const e = edge(p.container);
    drag(e, 500, 480);
    for (const x of [470, 460, 450]) { fireEvent.pointerMove(e, { clientX: x, pointerId: 1 }); p.rerender(<Thumbnails {...p.props} width={116 + 500 - x} />); }
    await flush();
    expect(renderPage).not.toHaveBeenCalled();
    fireEvent.pointerUp(e, { clientX: 450, pointerId: 1 });
    await flush();
    expect(renderPage).toHaveBeenCalled();
    expect(renderPage.mock.calls[0][2]).toBeCloseTo(thumbWidth(166) / 595, 6);
  });
});
