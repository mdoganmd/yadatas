import { act, fireEvent, render, screen } from "@testing-library/react";
import { readFileSync } from "node:fs";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CoreError, type DocInfo, type PageBitmap, type PageLink, type SearchHit, type TextLine } from "../api/core";
import { setLang } from "../i18n";
import { initialMarkState } from "../marks/marks";
import { CACHE_BUDGET_BYTES, LruCache } from "./cache";
import { layoutBook, layoutPages, pageGapDevicePx, scrollTopFor, viewPosAt } from "./layout";

const queued: FrameRequestCallback[] = []; // gerçek rAF yerine: önceki testlerin bildirimi sonraki teste sızmasın
const calls: { index: number; scale: number; gen: number }[] = [];
const bitmap = (downscaled = false, fontSubstituted = false): PageBitmap => ({ width: 1, height: 1, downscaled, fontSubstituted, data: new ImageData(new Uint8ClampedArray(4), 1, 1) });
const okRender = async (_d: number, index: number, scale: number, gen: number) => {
  calls.push({ index, scale, gen });
  return bitmap();
};
const renderPage = vi.fn(okRender);
const reportFirstPaint = vi.fn(async () => {});
const setGeneration = vi.fn(async (_d: number, _g: number) => {});
const pageText = vi.fn(async (_d: number, _i: number, _read?: boolean): Promise<TextLine[]> => []);
const pickFile = vi.fn();
const addImage = vi.fn();
const applyMark = vi.fn();
let pageMarksStub: ((d: number, i: number) => Promise<unknown>) | null = null; // seçili nesne testi için
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: () => pickFile() }));
const LINKS: PageLink[] = [
  { rect: { x: 72, y: 100, w: 200, h: 20 }, page: null, uri: "https://example.com/" },
  { rect: { x: 72, y: 180, w: 200, h: 20 }, page: 1, uri: null },
];
const pageLinks = vi.fn(async (_d: number, index: number): Promise<PageLink[]> => (index === 0 ? LINKS : []));
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  renderPage: (...a: [number, number, number, number]) => renderPage(...a),
  setGeneration: (...a: [number, number]) => setGeneration(...a),
  reportFirstPaint: () => reportFirstPaint(),
  pageLinks: (d: number, i: number) => pageLinks(d, i),
  pageText: (d: number, i: number, read?: boolean) => pageText(d, i, read),
  addImage: (d: number, path: string) => addImage(d, path),
  applyMark: (d: number, i: number, op: unknown) => applyMark(d, i, op),
  pageMarks: (d: number, i: number) => (pageMarksStub ? pageMarksStub(d, i) : orig<typeof import("../api/core")>().then((m) => m.pageMarks(d, i))),
}));

import { withEdit } from "./editEpoch";
import { firstPaint } from "./firstPaint";
import { VIEW_INFLIGHT } from "./queue";
import { Viewer } from "./Viewer";

const VIEW_H = 900;
// matchMedia sahtesi: dpr sorgusunun change olayını elle tetikler.
const mqlFns = new Set<() => void>();
const mql = { fire: (_: string) => mqlFns.forEach((f) => f()) };
const realMatchMedia = window.matchMedia;
const doc = (n: number): DocInfo => ({ docId: 1, pageCount: n, pages: Array.from({ length: n }, () => ({ widthPt: 595, heightPt: 842 })), fileName: "x.pdf", resume: null, keys: Array.from({ length: n }, (_, i) => `k${i}`), renderKeys: Array.from({ length: n }, (_, i) => `k${i}`), signed: false, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true } });
const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });
// real integer layout at dpr 1 for the A4 test pages: w = round(793.33 z), h = ceil(842 w / 595), gap 16 × zoom
const pg = (z: number) => { const w = Math.round(595 * 4 / 3 * z), h = Math.ceil(842 * w / 595 - 0.001), g = Math.round(16 * z); return { w, h, g, top: (i: number) => i * (h + g) }; };
const scrollTo = (el: Element, top: number) => { (el as HTMLElement).scrollTop = top; fireEvent.scroll(el); };

const viewerProps = () => ({ doc: doc(1000), zoom: 1, initialPos: null, onPosition: vi.fn(), onNotice: vi.fn(), notified: new Set<string>(), jumpTo: null, hits: [] as SearchHit[], currentHit: null as number | null, onLink: vi.fn(), onHoverLink: vi.fn(), onZoom: vi.fn(), onLiveZoom: vi.fn() });
function mount(over: Partial<Parameters<typeof Viewer>[0]> = {}) {
  const props = { ...viewerProps(), ...over };
  const r = render(<Viewer {...props} />);
  return { ...r, props, box: r.container.firstElementChild as HTMLElement };
}

beforeEach(() => {
  setLang("tr");
  calls.length = 0;
  renderPage.mockReset();
  renderPage.mockImplementation(okRender);
  setGeneration.mockClear();
  pageLinks.mockReset();
  pageLinks.mockImplementation(async (_d, index) => index === 0 ? LINKS : []);
  reportFirstPaint.mockClear();
  firstPaint.reported = false;
  queued.length = 0;
  mqlFns.clear();
  window.matchMedia = ((q: string) => ({
    matches: false, media: q,
    addEventListener: (_: string, f: () => void) => mqlFns.add(f),
    removeEventListener: (_: string, f: () => void) => mqlFns.delete(f),
  })) as unknown as typeof window.matchMedia;
  vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => queued.push(cb));
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(VIEW_H);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});
afterEach(() => {
  vi.restoreAllMocks();
  window.matchMedia = realMatchMedia;
  Object.defineProperty(window, "devicePixelRatio", { value: 1, configurable: true });
});

describe("Viewer", () => {
  it("asks for text read in the background, again only for pages it changed, and never for redaction", async () => {
    pageText.mockClear();
    let changed: import("../ocr/useReading").TextListener = () => {};
    const v = mount({ doc: doc(2), onReadText: (f) => { changed = f; return () => {}; } });
    await flush();
    const dbl = async (n: number) => { fireEvent.doubleClick(v.box.querySelectorAll(".page")[n]); await flush(); };
    await dbl(0); await dbl(1); await dbl(0);
    expect(pageText.mock.calls).toEqual([[1, 0, true], [1, 1, true]]);
    act(() => changed(1, [doc(2).keys[0]])); await dbl(0); await dbl(1);
    expect(pageText.mock.calls.length).toBe(3);
    act(() => changed(1, null)); await dbl(1);
    expect(pageText.mock.calls.length).toBe(4);
    pageText.mockClear();
    v.rerender(<Viewer {...v.props} draftOverlay={{ state: { open: true, tool: "text", fill: "white", findOpen: false }, drafts: [], locked: false, cancelRef: { current: null }, onSelect: () => {}, onOp: () => {} }} />); await flush();
    fireEvent.pointerDown(v.box.querySelector(".draft-layer")!, { button: 0, clientX: 10, clientY: 10 }); await flush();
    expect(pageText.mock.calls).toEqual([[1, 0, false]]);
  });

  it("fits pages beside the page info panel and restores the document zoom on close", async () => {
    const nativeRect = HTMLElement.prototype.getBoundingClientRect;
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      return this.matches(".area") ? { width: 500 } as DOMRect : nativeRect.call(this);
    });
    const v = mount({ doc: doc(2), fitWidth: true });
    await flush();
    const page = v.box.querySelector<HTMLElement>(".page")!;
    expect(v.box.querySelector<HTMLElement>(".pages")!.style.width).toBe("500px");
    expect(Number.parseFloat(page.style.width)).toBeLessThanOrEqual(500);
    expect(Number.parseFloat(page.style.width)).toBeGreaterThan(450);
    v.rerender(<Viewer {...v.props} fitWidth={false} />);
    await flush();
    expect(Number.parseFloat(page.style.width)).toBe(pg(1).w);
    expect(v.props.onZoom).not.toHaveBeenCalled();
  });

  it.each([
    ["mid document", 1000],
    ["top of the document", 0],
  ] as const)("restores the exact scroll position when the fit ends: %s", async (_n, start) => {
    const { v, fit, unfit } = await fitted(start);
    await fit(); await unfit();
    expect(v.box.scrollTop).toBe(start);
  });

  it("keeps the spot the user scrolled to while fitted", async () => {
    const { v, fit, unfit } = await fitted(1000);
    await fit();
    scrollTo(v.box, 3000);
    await unfit();
    expect(v.box.scrollTop).toBeGreaterThan(3000);
  });

  it("keeps the zoom the user chose while fitted", async () => {
    const { v, fit, unfit } = await fitted(1000);
    await fit();
    v.rerender(<Viewer {...v.props} fitWidth zoom={0.5} />); await flush();
    await unfit(0.5);
    expect(v.box.querySelector<HTMLElement>(".page")!.style.width).toBe(`${pg(0.5).w}px`);
    expect(v.box.scrollTop).not.toBe(1000);
  });

  async function fitted(start: number) {
    const nativeRect = HTMLElement.prototype.getBoundingClientRect;
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      return this.matches(".area") ? { width: 700 } as DOMRect : nativeRect.call(this);
    });
    const v = mount({ doc: doc(10) });
    await flush();
    scrollTo(v.box, start);
    const fit = async () => { v.rerender(<Viewer {...v.props} fitWidth />); await flush(); expect(Number.parseFloat(v.box.querySelector<HTMLElement>(".page")!.style.width)).toBeLessThan(pg(1).w); };
    const unfit = async (zoom = 1) => { v.rerender(<Viewer {...v.props} fitWidth={false} zoom={zoom} />); await flush(); };
    return { v, fit, unfit };
  }

  describe("floating toolbar space", () => {
    type Overrides = Partial<Parameters<typeof Viewer>[0]>;
    function withToolbar(visible: boolean, initial: Overrides = {}) {
      let bottom = 68.25;
      let stacked = false;
      const rect = (top: number, bottom: number) => ({ top, bottom, height: bottom - top }) as DOMRect;
      const nativeRect = HTMLElement.prototype.getBoundingClientRect;
      vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
        const offset = this.closest(".mark-low") ? 48 : 0;
        if (this.matches(".ann-stack")) return rect(30 + offset, bottom + offset);
        if (this.matches(".ann-bar")) return rect(30 + offset, Math.min(bottom, stacked ? 68.25 : bottom) + offset);
        if (this.matches(".ctx-obj")) return rect(74 + offset, bottom + offset);
        if (this.matches(".canvas")) return rect(10, 10 + VIEW_H);
        return nativeRect.call(this);
      });
      const changed = new Set<ResizeObserverCallback>();
      vi.stubGlobal("ResizeObserver", class {
        constructor(private readonly callback: ResizeObserverCallback) {}
        observe(e: Element) { if (e.matches(".ann-stack, .ann-bar, .ctx-obj")) changed.add(this.callback); }
        unobserve() {}
        disconnect() { changed.delete(this.callback); }
      });
      const props = { ...viewerProps(), ...initial, onPosition: vi.fn() };
      const ui = (shown: boolean, over: Overrides = {}, kind = "mark", low = false) => (
        <div className={low ? "stage mark-low" : "stage"}>
          <Viewer {...props} {...over} />
          {shown && <div className="mark-stage" key={kind}><div className="ann-stack"><div className="ann-bar" /><div className="ann-ctx-slot">{stacked && <div className="ctx-obj" />}</div></div></div>}
        </div>
      );
      const r = render(ui(visible));
      const box = r.container.querySelector<HTMLElement>(".canvas")!;
      return {
        props, box, space: () => Number.parseFloat(box.style.getPropertyValue("--toolbar-space")),
        show: async (shown: boolean, over?: Overrides, kind?: string, low?: boolean) => { r.rerender(ui(shown, over, kind, low)); await flush(); },
        stack: async () => { bottom = 118.25; stacked = true; r.rerender(ui(true)); await flush(); },
        resize: (next: number) => act(() => { bottom = next; changed.forEach((f) => f([], {} as ResizeObserver)); }),
      };
    }

    afterEach(() => vi.unstubAllGlobals());

    it("uses the inter-page gap without a toolbar as zoom changes", async () => {
      const dpr = 1.25;
      Object.defineProperty(window, "devicePixelRatio", { value: dpr, configurable: true });
      const v = withToolbar(false);
      expect(v.space()).toBe(pageGapDevicePx(1, dpr) / dpr);
      for (const zoom of [2, 1.1]) {
        await v.show(false, { zoom });
        expect(v.space()).toBe(pageGapDevicePx(zoom, dpr) / dpr);
      }
    });

    it("reserves the visible row bottom plus the page gap rounded up to a multiple of four", async () => {
      const v = withToolbar(false);
      expect(v.space()).toBe(16);
      await v.show(true);
      expect(v.space()).toBe(76);
      await v.stack();
      expect(v.space()).toBe(128);
      expect(v.box.scrollTop).toBe(0);
      v.resize(0);
      expect(v.space()).toBe(16);
      v.resize(118.25);
      expect(v.space()).toBe(128);
      await v.show(false);
      expect(v.space()).toBe(16);
      expect(v.box.scrollTop).toBe(0);
    });

    it("compensates an existing scroll position when the stack appears, grows or closes", async () => {
      const v = withToolbar(false);
      const top = pg(1).top(2);
      scrollTo(v.box, top + 16);
      await flush();
      const pos = v.props.onPosition.mock.calls.at(-1);
      await v.show(true);
      expect(v.box.scrollTop).toBe(top + 76);
      v.resize(118.25);
      expect(v.box.scrollTop).toBe(top + 128);
      await v.show(false);
      expect(v.box.scrollTop).toBe(top + 16);
      expect(v.props.onPosition.mock.calls.at(-1)).toEqual(pos);
    });

    it("does not write padding or scroll when switching to a bar of the same height", async () => {
      const v = withToolbar(true);
      scrollTo(v.box, 200);
      const padding = vi.spyOn(v.box.style, "setProperty");
      const scroll = vi.spyOn(v.box, "scrollTop", "set");
      await v.show(true, {}, "form");
      expect(v.space()).toBe(76);
      expect(v.box.scrollTop).toBe(200);
      expect(padding).not.toHaveBeenCalled();
      expect(scroll).not.toHaveBeenCalled();
    });

    it("moves the space and compensates scroll when mark-low lowers the rows", async () => {
      const v = withToolbar(true);
      await v.stack();
      scrollTo(v.box, 200);
      await v.show(true, {}, "mark", true);
      expect(v.space()).toBe(176);
      expect(v.box.scrollTop).toBe(248);
      await v.show(true);
      expect(v.space()).toBe(128);
      expect(v.box.scrollTop).toBe(200);
    });

    it.each([true, false])("keeps the top gap on jumps and centers search results (toolbar: %s)", async (shown) => {
      const v = withToolbar(shown);
      await v.show(shown, { jumpTo: { page: 2, offsetFrac: 0 } });
      expect(v.box.scrollTop).toBe(pg(1).top(1));
      await v.show(shown, { hits: [{ page: 1, rects: [{ x: 0, y: 100, w: 50, h: 10 }] }], currentHit: 0 });
      expect(v.box.scrollTop).toBeCloseTo((shown ? 76 : 16) + pg(1).top(1) + 105 * pg(1).w / 595 - VIEW_H / 2);
      await v.show(shown, { jumpTo: { page: 1, offsetFrac: 0 } });
      expect(v.box.scrollTop).toBe(0);
    });

    it.each([true, false])("restores and zooms around the same document position (toolbar: %s)", async (shown) => {
      const initialPos = { page: 2, offsetFrac: 0.5 };
      const v = withToolbar(shown, { initialPos });
      await flush();
      expect(v.box.scrollTop).toBe((shown ? 76 : 16) + pg(1).top(1) + pg(1).h / 2 - VIEW_H / 2);
      expect(v.props.onPosition).toHaveBeenLastCalledWith(initialPos);
      await v.show(shown, { zoom: 2 });
      expect(v.space()).toBe(shown ? 92 : 32);
      const scaledCenter = pg(1).h / 2 * (pg(2).w / pg(1).w);
      expect(v.box.scrollTop).toBeCloseTo((shown ? 92 : 32) + pg(2).top(1) + scaledCenter - VIEW_H / 2);
      expect(v.props.onPosition.mock.calls.at(-1)?.[0]).toEqual({ page: 2, offsetFrac: expect.closeTo(0.5, 3) });
    });

    it("keeps the keyboard zoom anchor when starting at scroll zero", async () => {
      const v = withToolbar(true);
      const center = VIEW_H / 2;
      const pageY = center - v.space();
      expect(v.box.scrollTop).toBe(0);
      await v.show(true, { zoom: 2 });
      const screenY = v.space() + pageY * pg(2).w / pg(1).w - v.box.scrollTop;
      expect(screenY).toBeCloseTo(center);
    });

    it("centres an inserted image in the visible part of the page below the toolbar", async () => {
      pickFile.mockResolvedValueOnce("image.png");
      addImage.mockResolvedValueOnce({ imageId: 7, widthPt: 40, heightPt: 20 });
      applyMark.mockResolvedValueOnce({ info: doc(1), marks: [], droppedHistory: false });
      const v = withToolbar(true, { doc: doc(1) });
      const y = (VIEW_H - v.space()) / 2 / (pg(1).w / 595) - 10;
      await v.show(true, { mark: { ...initialMarkState, open: true, tool: "image" } });
      expect(applyMark).toHaveBeenCalledWith(1, 0, { kind: "add", mark: { kind: "image", image: 7, rect: { x: 277.5, y: expect.closeTo(y, 4), w: 40, h: 20 } } });
    });

    it("editLocked (OCR running) blocks mark insertion and allows it again afterwards", async () => {
      pickFile.mockClear(); pickFile.mockResolvedValue("image.png");
      addImage.mockResolvedValue({ imageId: 7, widthPt: 40, heightPt: 20 });
      applyMark.mockClear(); applyMark.mockResolvedValue({ info: doc(1), marks: [], droppedHistory: false });
      const v = withToolbar(true, { doc: doc(1), editLocked: true });
      await v.show(true, { mark: { ...initialMarkState, open: true, tool: "image" }, editLocked: true });
      expect(applyMark).not.toHaveBeenCalled();
      expect(pickFile).not.toHaveBeenCalled(); // kilit dosya penceresinden önce denetlenir
      await v.show(true, { mark: { ...initialMarkState, open: true, tool: "select" }, editLocked: false });
      await v.show(true, { mark: { ...initialMarkState, open: true, tool: "image" }, editLocked: false });
      expect(applyMark).toHaveBeenCalledTimes(1);
    });
  });

  it("leaving the tab bumps the generation of the hidden document", async () => {
    const { unmount } = mount();
    await flush();
    const gen = setGeneration.mock.calls.at(-1)![1];
    setGeneration.mockClear();
    unmount();
    expect(setGeneration).toHaveBeenCalledWith(1, expect.any(Number));
    expect(setGeneration.mock.calls[0][1]).toBeGreaterThan(gen);
  });

  it("a marks revision in the page key redraws only that page and keeps links", async () => {
    const { props, rerender } = mount({ doc: { ...doc(2), keys: ["0:0:0", "0:1:0"], renderKeys: ["0:0:0", "0:1:0"] }, zoom: 0.5 });
    await flush();
    const first = calls.filter((c) => c.index === 1).length, links0 = pageLinks.mock.calls.length;
    expect(first).toBeGreaterThan(0);
    const before = calls.filter((c) => c.index === 0).length;
    rerender(<Viewer {...props} doc={{ ...props.doc, keys: ["0:0:0:m1", "0:1:0"], renderKeys: ["0:0:0:m1", "0:1:0"] }} />);
    await flush();
    expect(calls.filter((c) => c.index === 0).length).toBeGreaterThan(before);
    expect(calls.filter((c) => c.index === 1).length).toBe(first);
    expect(pageLinks.mock.calls.length).toBe(links0);
  });

  it("a page-info render key redraws only the changed page", async () => {
    const { props, rerender } = mount({ doc: doc(2), zoom: 0.5 });
    await flush();
    calls.length = 0;
    const updated = { ...props.doc, renderKeys: ["k0:p1", "k1"] };
    rerender(<Viewer {...props} doc={updated} />);
    await flush();
    expect(new Set(calls.map(({ index }) => index))).toEqual(new Set([0]));
  });

  it("only links of the current page are tabbable", async () => {
    pageLinks.mockImplementation(async () => LINKS);
    const { container, box } = mount({ doc: doc(5), zoom: 0.5 });
    await flush();
    const check = (current: number) => {
      const buttons = [...container.querySelectorAll<HTMLButtonElement>(".link")];
      expect(buttons.length).toBeGreaterThan(2);
      buttons.forEach((b) => expect(b.tabIndex).toBe(Number(b.closest(".page")!.getAttribute("data-page")) === current ? 0 : -1));
    };
    check(0);
    scrollTo(box, pg(0.5).top(2));
    await flush();
    check(2);
    pageLinks.mockImplementation(async (_d, index) => index === 0 ? LINKS : []);
  });

  it("zoom-out preview shows newly visible pages from cache instead of blank", async () => {
    const put = vi.fn();
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({ putImageData: put } as unknown as CanvasRenderingContext2D);
    const { box, container, props, rerender } = mount({ doc: doc(10) });
    await flush();
    scrollTo(box, pg(1).top(4));
    await flush();
    scrollTo(box, 0);
    await flush();
    put.mockClear();
    renderPage.mockImplementation(() => new Promise(() => {}));
    rerender(<Viewer {...props} zoom={0.1} />);
    await flush();
    const page = container.querySelector<HTMLCanvasElement>('[data-page="4"] canvas')!;
    expect(page).toBeTruthy();
    expect(put.mock.contexts).toContain(page.getContext("2d"));
    expect(put).toHaveBeenCalled();
    expect(page.width).toBe(1);
  });

  it("a live zoom-out mounts newly revealed cached pages before the zoom commits", async () => {
    vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({ putImageData: vi.fn() } as unknown as CanvasRenderingContext2D);
    const { box, container, props } = mount({ doc: doc(10) });
    await flush();
    scrollTo(box, pg(1).top(4)); await flush();
    scrollTo(box, 0); await flush();
    const before = renderPage.mock.calls.length;
    vi.useFakeTimers();
    try {
      act(() => { box.dispatchEvent(new WheelEvent("wheel", { ctrlKey: true, deltaY: 3000, clientY: 0, bubbles: true, cancelable: true })); });
      const cached = container.querySelector<HTMLCanvasElement>('[data-page="4"] canvas');
      expect(cached).toBeTruthy();
      expect(cached!.width).toBe(1);
      expect(container.querySelector('[data-page="2"]')).toBeTruthy(); // önbelleksiz sayfanın beyaz zemini de bağlı
      expect(props.onZoom).not.toHaveBeenCalled();
      expect(renderPage.mock.calls).toHaveLength(before);
    } finally { vi.useRealTimers(); }
  });
  it("mounts canvases only for visible pages and neighbours", async () => {
    const { container, box } = mount();
    await flush();
    expect(container.querySelectorAll("canvas").length).toBeLessThanOrEqual(4);
    scrollTo(box, 50_000);
    await flush();
    expect(container.querySelectorAll("canvas").length).toBeLessThanOrEqual(4);
    expect(container.querySelectorAll("canvas").length).toBeGreaterThan(0);
  });

  it("requests visible pages first, coarse before sharp", async () => {
    mount();
    await flush();
    expect(calls[0]).toMatchObject({ index: 0 });
    expect(calls[1]).toMatchObject({ index: 0 });
    expect(calls[0].scale).toBeCloseTo(calls[1].scale * 0.25);
    expect(calls[2]).toMatchObject({ index: 1 });
  });

  it("never has more than VIEW_INFLIGHT render calls pending at once", async () => {
    let pending = 0, peak = 0;
    renderPage.mockImplementation(() => new Promise<PageBitmap>(() => { pending++; peak = Math.max(peak, pending); }));
    mount();
    await flush();
    expect(peak).toBe(VIEW_INFLIGHT);
  });

  it("on zoom change keeps the displayed page and requests no coarse image for it", async () => {
    const { rerender, props } = mount();
    await flush();
    const sharp = calls[1].scale; // zoom 1: [kaba, net, ...]
    calls.length = 0;
    rerender(<Viewer {...props} zoom={2} />);
    await flush();
    const page0 = calls.filter((c) => c.index === 0).map((c) => c.scale);
    expect(page0).toHaveLength(1);
    expect(page0[0]).toBeCloseTo(sharp * 2);
  });

  it("pages that are not displayed yet still get coarse first after a zoom change", async () => {
    const { box, rerender, props } = mount({ zoom: 4 });
    await flush();
    scrollTo(box, 47_550); // sayfa 10 ortası; sayfa 0'ın tuvali gider
    await flush();
    calls.length = 0;
    rerender(<Viewer {...props} zoom={0.25} />); // uzaklaşınca görünen komşu sayfalar daha önce çizilmemiştir
    await flush();
    const first = calls.find((c) => c.index < 9 || c.index > 11)!;
    const same = calls.filter((c) => c.index === first.index);
    expect(same[0].scale).toBeCloseTo(same[1].scale * 0.25);
  });

  it("bumps generation on scroll and never exceeds the cache budget", async () => {
    const bigBitmap = (): PageBitmap => ({ width: 4000, height: 4000, downscaled: false, fontSubstituted: false, data: new ImageData(new Uint8ClampedArray(4), 1, 1) });
    renderPage.mockImplementation(async (_d, index, scale, gen) => { calls.push({ index, scale, gen }); return bigBitmap(); });
    let maxBytes = 0, sets = 0;
    const origSet = LruCache.prototype.set;
    vi.spyOn(LruCache.prototype, "set").mockImplementation(function (this: LruCache<unknown>, k, v, b) {
      origSet.call(this, k, v, b);
      sets++;
      maxBytes = Math.max(maxBytes, this.totalBytes);
    });
    const { box } = mount();
    await flush();
    for (let i = 1; i <= 200; i++) { scrollTo(box, i * 5000); await flush(); }
    const gens = setGeneration.mock.calls.map((c) => c[1]);
    expect(gens.length).toBeGreaterThanOrEqual(200);
    for (let i = 1; i < gens.length; i++) expect(gens[i]).toBeGreaterThan(gens[i - 1]);
    expect(renderPage.mock.calls.length).toBeLessThanOrEqual(200 * 6);
    expect(sets).toBeGreaterThan(0);
    expect(maxBytes).toBeGreaterThan(0);
    expect(maxBytes).toBeLessThanOrEqual(CACHE_BUDGET_BYTES);
  });

  it("reports the page under the viewport centre", async () => {
    const { box, props } = mount();
    await flush();
    const boxes = layoutPages(doc(1000).pages, 1, 1);
    scrollTo(box, boxes[9].top);
    await flush();
    expect(props.onPosition).toHaveBeenLastCalledWith(expect.objectContaining({ page: 10 }));
  });

  it("reports the position only when it changed", async () => {
    const { box, props } = mount();
    await flush();
    scrollTo(box, 0); await flush();
    const n = vi.mocked(props.onPosition).mock.calls.length;
    scrollTo(box, 0); await flush();
    expect(vi.mocked(props.onPosition).mock.calls.length).toBe(n);
  });

  it("applies initialPos once after measuring the viewport", async () => {
    const { box } = mount({ initialPos: { page: 50, offsetFrac: 0.5 } });
    await flush();
    expect(box.scrollTop).toBeCloseTo(scrollTopFor(layoutPages(doc(1000).pages, 1, 1), { page: 50, offsetFrac: 0.5 }, VIEW_H, pg(1).g), 0);
  });

  it("jumpTo scrolls the container to that page top", async () => {
    const { box, rerender, props } = mount();
    await flush();
    rerender(<Viewer {...props} jumpTo={{ page: 50, offsetFrac: 0 }} />);
    await flush();
    expect(box.scrollTop).toBeCloseTo(layoutPages(doc(1000).pages, 1, 1)[49].top, 0);
  });

  it("jumpTo with a fraction restores the position inside the page", async () => {
    const { box, rerender, props } = mount();
    await flush();
    rerender(<Viewer {...props} jumpTo={{ page: 50, offsetFrac: 0.5 }} />);
    await flush();
    expect(box.scrollTop).toBeCloseTo(scrollTopFor(layoutPages(doc(1000).pages, 1, 1), { page: 50, offsetFrac: 0.5 }, VIEW_H, pg(1).g), 0);
  });

  it("shows a notice when a page comes back downscaled", async () => {
    renderPage.mockImplementationOnce(async () => bitmap(true));
    const { props } = mount();
    await flush();
    expect(props.onNotice).toHaveBeenCalledWith("Bu sayfa çok büyük olduğu için düşük çözünürlükte gösteriliyor.");
  });

  it("shows a notice when a font was substituted", async () => {
    renderPage.mockImplementationOnce(async () => bitmap(false, true));
    const { props } = mount();
    await flush();
    expect(props.onNotice).toHaveBeenCalledWith("Bu belgedeki bazı yazı tipleri bilgisayarda bulunamadı; benzerleriyle gösteriliyor.");
  });

  it("shows the font notice once, even when the flag first arrives on a later render", async () => {
    renderPage.mockImplementationOnce(async () => bitmap(false, false));
    renderPage.mockImplementation(async () => bitmap(false, true));
    const { props } = mount();
    await flush();
    expect(renderPage.mock.calls.length).toBeGreaterThan(2);
    const fontNotices = (props.onNotice as ReturnType<typeof vi.fn>).mock.calls.filter(([m]: unknown[]) => String(m).startsWith("Bu belgedeki bazı yazı tipleri"));
    expect(fontNotices).toHaveLength(1);
  });

  it("shows the downscaled notice once per document, not on every render", async () => {
    renderPage.mockImplementation(async () => bitmap(true));
    const { props } = mount();
    await flush();
    expect(renderPage.mock.calls.length).toBeGreaterThan(2);
    const notices = (props.onNotice as ReturnType<typeof vi.fn>).mock.calls.filter(([m]: unknown[]) => String(m).startsWith("Bu sayfa çok büyük"));
    expect(notices).toHaveLength(1);
  });

  it("when one bitmap is both downscaled and font-substituted, only the font notice shows", async () => {
    renderPage.mockImplementation(async () => bitmap(true, true));
    const { props } = mount();
    await flush();
    expect(props.onNotice).toHaveBeenCalledTimes(1);
    expect(props.onNotice).toHaveBeenCalledWith("Bu belgedeki bazı yazı tipleri bilgisayarda bulunamadı; benzerleriyle gösteriliyor.");
  });

  it("still signals first paint when the first render fails", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    renderPage.mockImplementation(async () => { throw new CoreError("internal"); });
    const onFirstPaint = vi.fn();
    mount({ onFirstPaint });
    await flush();
    expect(onFirstPaint).toHaveBeenCalledTimes(1);
  });

  it("reports the first paint of the document once", async () => {
    const onFirstPaint = vi.fn();
    mount({ onFirstPaint });
    await flush();
    expect(onFirstPaint).toHaveBeenCalledTimes(1);
  });

  it("swallows cancelled renders", async () => {
    const err = vi.spyOn(console, "error").mockImplementation(() => {});
    renderPage.mockImplementation(async () => { throw new CoreError("cancelled"); });
    const { props } = mount();
    await flush();
    expect(renderPage).toHaveBeenCalled();
    expect(props.onNotice).not.toHaveBeenCalled();
    expect(err).not.toHaveBeenCalled();
  });

  it("ignores a late render that resolves after the document changed", async () => {
    let release!: (b: PageBitmap) => void;
    renderPage.mockImplementationOnce(() => new Promise<PageBitmap>((r) => { release = r; }));
    const stored: string[] = [];
    const origSet = LruCache.prototype.set;
    vi.spyOn(LruCache.prototype, "set").mockImplementation(function (this: LruCache<unknown>, k, v, b) {
      stored.push(k);
      origSet.call(this, k, v, b);
    });
    const { rerender, props } = mount();
    await flush();
    rerender(<Viewer {...props} doc={{ ...doc(5), docId: 2 }} />);
    await flush();
    const before = stored.length;
    await act(async () => { release(bitmap(true)); });
    expect(stored.length).toBe(before);
    expect(props.onNotice).not.toHaveBeenCalled();
  });

  it("ignores a late render error after the document changed", async () => {
    let fail!: (e: unknown) => void;
    renderPage.mockImplementationOnce(() => new Promise<PageBitmap>((_, rej) => { fail = rej; }));
    const { rerender, props } = mount();
    await flush();
    rerender(<Viewer {...props} doc={{ ...doc(5), docId: 2 }} />);
    await flush();
    await act(async () => { fail(new CoreError("internal")); });
    expect(props.onNotice).not.toHaveBeenCalled();
  });

  it("keeps a late render of a superseded pass in the cache for the same document", async () => {
    let release!: (b: PageBitmap) => void;
    renderPage.mockImplementationOnce(() => new Promise<PageBitmap>((r) => { release = r; }));
    const stored: string[] = [];
    const origSet = LruCache.prototype.set;
    vi.spyOn(LruCache.prototype, "set").mockImplementation(function (this: LruCache<unknown>, k, v, b) {
      stored.push(k);
      origSet.call(this, k, v, b);
    });
    const { box, props } = mount();
    await flush();
    scrollTo(box, 50_000); // yeni tur: ilk istek geçersiz kalır
    await flush();
    const before = stored.length;
    await act(async () => { release(bitmap(true)); });
    expect(stored.length).toBe(before + 1);
    expect(stored[before]).toMatch(/^1:k0:/);
    expect(props.onNotice).not.toHaveBeenCalled();
  });

  it("reports first paint once, only after the sharp image of page 0", async () => {
    let releaseSharp!: () => void;
    const sharpGate = new Promise<void>((r) => { releaseSharp = r; });
    const raf = () => act(async () => { queued.splice(0).forEach((cb) => cb(0)); });
    renderPage.mockImplementation(async (_d, index, scale, gen) => {
      calls.push({ index, scale, gen });
      if (index === 0 && scale >= 0.5) await sharpGate; // net; kaba olan (0.25) hemen döner
      return bitmap();
    });
    mount();
    await flush(); await raf();
    expect(reportFirstPaint).not.toHaveBeenCalled();
    releaseSharp();
    await flush(); await raf();
    expect(reportFirstPaint).toHaveBeenCalledTimes(1);
    await flush(); await raf();
    expect(reportFirstPaint).toHaveBeenCalledTimes(1);
  });

  it("an empty document shows nothing and requests nothing", async () => {
    const { container } = mount({ doc: doc(0) });
    await flush();
    expect(container.querySelectorAll("canvas").length).toBe(0);
    expect(renderPage).not.toHaveBeenCalled();
  });

  it("draws hits on mounted pages, the current one distinct", async () => {
    const { container } = mount({ hits: [{ page: 0, rects: [{ x: 72, y: 90, w: 50, h: 12 }] }, { page: 0, rects: [{ x: 72, y: 130, w: 30, h: 12 }] }], currentHit: 1 });
    await flush();
    const h = container.querySelectorAll('[data-page="0"] .hit');
    expect(h).toHaveLength(2); expect(h[1]).toHaveClass("cur"); expect(parseFloat((h[0] as HTMLElement).style.left)).toBeCloseTo(96, 1); // kutu 793 px (piksele oturmuş), 96 değil 95.96
    expect(h[0]).not.toHaveClass("cur");
  });
  it("centres pages of different sizes on one axis with whole-pixel positions", async () => {
    const wide = { ...doc(2), pages: [{ widthPt: 595, heightPt: 842 }, { widthPt: 1191, heightPt: 842 }] };
    const { container } = mount({ doc: wide }); await flush();
    const [a, b] = [...container.querySelectorAll<HTMLElement>(".page")];
    const mid = (p: HTMLElement) => parseFloat(p.style.left) + parseFloat(p.style.width) / 2;
    expect(Math.abs(mid(a) - mid(b))).toBeLessThanOrEqual(0.5);
    expect(Number.isInteger(parseFloat(a.style.left)) && Number.isInteger(parseFloat(a.style.width)) && Number.isInteger(parseFloat(a.style.height))).toBe(true);
    expect((container.querySelector(".pages") as HTMLElement).style.width).toBe("1620px"); // en geniş sayfa 1588 + 2 × 16
  });
  it("defines the highlight tokens: yellow current hit, grey others", () => {
    const css = readFileSync("src/styles/tokens.css", "utf8");
    expect(css).toMatch(/--hit:rgba\(255,205,40/); expect(css).toMatch(/--hit-other:/); expect(css).not.toMatch(/--hit-cur/);
  });
  it("scrolls the current hit to the middle of the view", async () => {
    const { box, rerender, props } = mount({ hits: [{ page: 499, rects: [{ x: 72, y: 421, w: 50, h: 0 }] }], currentHit: null });
    rerender(<Viewer {...props} hits={props.hits} currentHit={0} />); await flush();
    const b = layoutPages(doc(1000).pages, 1, 1)[499];
    expect(box.scrollTop).toBeCloseTo(pg(1).g + b.top + 421 * b.width / 595 - VIEW_H / 2, 0);
  });

  it("puts link targets over the page and reports hover and click", async () => {
    const { props } = mount({ doc: doc(3) }); await flush();
    const ext = screen.getByRole("button", { name: "https://example.com/" });
    expect(parseFloat(ext.style.left)).toBeCloseTo(96, 1); expect(parseFloat(ext.style.top)).toBeCloseTo(100 * 96 / 72, 0);
    await userEvent.hover(ext); expect(props.onHoverLink).toHaveBeenLastCalledWith("https://example.com/");
    await userEvent.unhover(ext); expect(props.onHoverLink).toHaveBeenLastCalledWith(null);
    await userEvent.click(screen.getByRole("button", { name: "Bağlantı: Sayfa 2" }));
    expect(props.onLink).toHaveBeenLastCalledWith(expect.objectContaining({ page: 1 }));
  });
  it("clears the hover text when the hovered link scrolls out of the mounted pages", async () => {
    const { box, props } = mount({ doc: doc(1000) }); await flush();
    await userEvent.hover(screen.getByRole("button", { name: "https://example.com/" }));
    scrollTo(box, 50_000); await flush();
    expect(props.onHoverLink).toHaveBeenLastCalledWith(null);
  });
  it("asks for each page's links once and keeps them", async () => {
    const { box } = mount({ doc: doc(3) }); await flush();
    scrollTo(box, 50); await flush();
    expect(pageLinks.mock.calls.filter((c) => c[1] === 0)).toHaveLength(1);
  });
  it("swallows a failed link request", async () => {
    pageLinks.mockRejectedValue(new CoreError("internal"));
    const { props } = mount({ doc: doc(3) }); await flush();
    expect(props.onNotice).not.toHaveBeenCalled();
  });
  it("re-reads devicePixelRatio when the monitor scale changes", async () => {
    mount(); await flush(); renderPage.mockClear();
    Object.defineProperty(window, "devicePixelRatio", { value: 1.5, configurable: true }); act(() => mql.fire("change"));
    await flush();
    expect(renderPage.mock.calls.some((c) => Math.abs(c[2] - layoutPages(doc(1000).pages, 1, 1.5)[0].scale) < 1e-6)).toBe(true);
  });
});

describe("Viewer zoom gestures", () => {
  const wheel = (el: Element, init: WheelEventInit) => { const ev = new WheelEvent("wheel", { bubbles: true, cancelable: true, ...init }); act(() => { el.dispatchEvent(ev); }); return ev; };
  const pagesEl = (c: HTMLElement) => c.querySelector(".zoomer") as HTMLElement;

  it("Ctrl+wheel previews with a transform and reports the live zoom without re-rendering pages", async () => {
    const { box, container, props } = mount();
    await flush();
    const gens = setGeneration.mock.calls.length, renders = renderPage.mock.calls.length;
    vi.useFakeTimers();
    try {
      const ev = wheel(box, { ctrlKey: true, deltaY: -100, clientX: 10, clientY: 300 });
      expect(ev.defaultPrevented).toBe(true);
      wheel(box, { ctrlKey: true, deltaY: -100, clientX: 10, clientY: 300 });
      const z = Math.exp(0.2);
      expect(props.onLiveZoom).toHaveBeenLastCalledWith(expect.closeTo(z, 5));
      expect(pagesEl(container).style.transform).toMatch(/^translate\(.*\) scale\(1\.22/);
      act(() => { vi.advanceTimersByTime(100); });
      expect(props.onZoom).not.toHaveBeenCalled();
      expect(setGeneration.mock.calls.length).toBe(gens);
      expect(renderPage.mock.calls.length).toBe(renders);
      act(() => { vi.advanceTimersByTime(200); });
      expect(props.onZoom).toHaveBeenCalledTimes(1);
      expect(props.onZoom).toHaveBeenCalledWith(expect.closeTo(z, 5));
      expect(props.onLiveZoom).toHaveBeenLastCalledWith(null);
      expect(pagesEl(container).style.transform).toBe("");
    } finally { vi.useRealTimers(); }
  });

  it("after the commit the pages render at the new scale and the anchor stays under the cursor", async () => {
    const { box, container, rerender, props } = mount();
    await flush();
    scrollTo(box, 5000);
    await flush();
    const z = Math.exp(0.5);
    vi.useFakeTimers();
    try {
      wheel(box, { ctrlKey: true, deltaY: -500, clientX: 0, clientY: 300 });
      act(() => { vi.advanceTimersByTime(300); });
    } finally { vi.useRealTimers(); }
    calls.length = 0;
    rerender(<Viewer {...props} zoom={z} />);
    await flush();
    const after = layoutPages(props.doc.pages, z, 1);
    const before = pg(1), next = pg(z);
    const anchorY = 5000 + 300 - before.g - before.top(4);
    expect(Math.abs(box.scrollTop - (next.g + next.top(4) + anchorY * next.w / before.w - 300))).toBeLessThan(1.5);
    expect(pagesEl(container).classList.contains("zflip")).toBe(false); // wheel commit never runs the FLIP
    expect(calls.some((c) => Math.abs(c.scale - after[calls[0].index].scale) < 1e-9)).toBe(true);
    expect(pagesEl(container).style.transform).toBe("");
  });

  const pageNode = (c: HTMLElement, i: number) => c.querySelector(`[data-page="${i}"]`);
  it("a page under the anchor keeps its canvas node across a wheel commit and makes no coarse request", async () => {
    const { box, container, rerender, props } = mount();
    await flush();
    scrollTo(box, 5000);
    await flush();
    const node = pageNode(container, 4);
    expect(node).not.toBeNull();
    const z = Math.exp(1.5);
    vi.useFakeTimers();
    try {
      wheel(box, { ctrlKey: true, deltaY: -1500, clientX: 0, clientY: 300 });
      act(() => { vi.advanceTimersByTime(300); });
    } finally { vi.useRealTimers(); }
    calls.length = 0;
    rerender(<Viewer {...props} zoom={z} />);
    await flush();
    expect(pageNode(container, 4)).toBe(node);
    const after = layoutPages(props.doc.pages, z, 1);
    expect(calls.some((c) => c.index === 4 && Math.abs(c.scale - after[4].scale * 0.25) < 1e-9)).toBe(false);
  });

  it("a page under the viewport centre keeps its canvas node across a key step", async () => {
    const { box, container, rerender, props } = mount();
    await flush();
    scrollTo(box, 5000);
    await flush();
    const node = pageNode(container, 4);
    expect(node).not.toBeNull();
    calls.length = 0;
    rerender(<Viewer {...props} zoom={4} />);
    await flush();
    expect(pageNode(container, 4)).toBe(node);
    const after = layoutPages(props.doc.pages, 4, 1);
    expect(calls.some((c) => c.index === 4 && Math.abs(c.scale - after[4].scale * 0.25) < 1e-9)).toBe(false);
  });

  it("after a commit the anchor page is the first sharp request (two pages visible, anchor is the lower one)", async () => {
    const { box, rerender, props } = mount();
    await flush();
    const p = pg(1);
    scrollTo(box, p.top(5) - 300); // viewport top in page 4, viewport centre in page 5
    await flush();
    calls.length = 0;
    rerender(<Viewer {...props} zoom={1.1} />);
    await flush();
    const after = layoutPages(props.doc.pages, 1.1, 1);
    const first = calls.find((c) => Math.abs(c.scale - after[c.index].scale) < 1e-9);
    expect(first?.index).toBe(5);
  });

  it("the anchor page is used once: a later scroll is not reordered", async () => {
    const { box, rerender, props } = mount({ zoom: 0.25 });
    await flush();
    scrollTo(box, pg(0.25).top(20) + 20); // several small pages visible; the centre page is not the first
    await flush();
    renderPage.mockImplementation(async (_d, index, scale, gen) => { calls.push({ index, scale, gen }); return new Promise<PageBitmap>(() => {}); });
    calls.length = 0;
    rerender(<Viewer {...props} zoom={0.3} />);
    await flush();
    const after = layoutPages(props.doc.pages, 0.3, 1);
    const isSharp = (c: { index: number; scale: number }) => Math.abs(c.scale - after[c.index].scale) < 1e-9;
    const anchor = calls.find(isSharp)!.index;
    const firstVisible = Math.min(...calls.map((c) => c.index));
    expect(anchor).toBeGreaterThan(firstVisible); // the commit put the anchor page first
    calls.length = 0;
    scrollTo(box, (box as HTMLElement).scrollTop + 150); // range.last grows, the effect runs again
    await flush();
    const sharp = calls.filter(isSharp);
    expect(sharp.length).toBeGreaterThan(0);
    expect(sharp[0].index).toBe(Math.min(...sharp.map((c) => c.index)));
  });

  it("wheel without Ctrl neither zooms nor is prevented", async () => {
    const { box, props } = mount();
    await flush();
    const ev = wheel(box, { deltaY: -100 });
    expect(ev.defaultPrevented).toBe(false);
    expect(props.onLiveZoom).not.toHaveBeenCalled();
    expect(props.onZoom).not.toHaveBeenCalled();
  });

  it("a zoom step keeps the viewport-centre document point and animates with a class", async () => {
    const { box, container, rerender, props } = mount();
    await flush();
    scrollTo(box, 5000);
    await flush();
    const b1 = layoutPages(props.doc.pages, 1, 1), b2 = layoutPages(props.doc.pages, 1.1, 1);
    rerender(<Viewer {...props} zoom={1.1} />);
    await flush();
    const pos = viewPosAt(b1, 5000 - pg(1).g, VIEW_H);
    expect(Math.abs(box.scrollTop - scrollTopFor(b2, pos, VIEW_H, pg(1.1).g))).toBeLessThan(1);
    expect(pagesEl(container).classList.contains("zflip")).toBe(true);
  });

  it("with reduced motion a zoom step is instant (no transition class, no transform)", async () => {
    const { container, rerender, props } = mount();
    await flush();
    window.matchMedia = ((q: string) => ({ matches: q.includes("reduce"), media: q, addEventListener: () => {}, removeEventListener: () => {} })) as unknown as typeof window.matchMedia;
    rerender(<Viewer {...props} zoom={1.1} />);
    await flush();
    expect(pagesEl(container).classList.contains("zflip")).toBe(false);
    expect(pagesEl(container).style.transform).toBe("");
  });

  it("keeps the horizontal anchor: cursor for the wheel, viewport centre for a step", async () => {
    const rectSpy = vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
      const left = this.classList.contains("area") ? 20 - (this.parentElement as HTMLElement).scrollLeft : 0, width = this.classList.contains("area") ? 800 : 840;
      return { left, right: left + width, top: 0, bottom: 0, width, height: 0, x: left, y: 0, toJSON() {} } as DOMRect;
    });
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(840);
    try {
      const { box, rerender, props } = mount({ zoom: 2 });
      await flush();
      box.scrollLeft = 300; fireEvent.scroll(box);
      // by hand: content 1587+64 wide, page centre 825.5; cursor 100 px in -> x = 300 + 100 - 20
      const off = 380 - 825.5;
      vi.useFakeTimers();
      try {
        wheel(box, { ctrlKey: true, deltaY: -405, clientX: 100, clientY: 300 });
        act(() => { vi.advanceTimersByTime(300); });
      } finally { vi.useRealTimers(); }
      const z = (vi.mocked(props.onZoom).mock.calls[0][0]);
      expect(z).toBeCloseTo(3, 1);
      rerender(<Viewer {...props} zoom={z} />);
      await flush();
      expect(Math.abs(box.scrollLeft - ((595 * 4 / 3 * z + 32 * z) / 2 + off * (z / 2) + 20 - 100))).toBeLessThan(3);
      const left1 = box.scrollLeft, x1 = left1 + 420 - 20; // step: centre (420) stays on the same document x
      rerender(<Viewer {...props} zoom={z * 1.1} />);
      await flush();
      const c1 = 595 * 4 / 3 * z + 32 * z, c2 = 595 * 4 / 3 * z * 1.1 + 32 * z * 1.1;
      expect(Math.abs(box.scrollLeft - (c2 / 2 + (x1 - c1 / 2) * 1.1 + 20 - 420))).toBeLessThan(3);
    } finally { rectSpy.mockRestore(); }
  });

  it("unmounting mid-gesture cancels the commit and clears the live zoom", async () => {
    const { box, unmount, props } = mount();
    await flush();
    vi.useFakeTimers();
    try {
      wheel(box, { ctrlKey: true, deltaY: -100, clientX: 10, clientY: 300 });
      unmount();
      expect(props.onLiveZoom).toHaveBeenLastCalledWith(null);
      act(() => { vi.advanceTimersByTime(1000); });
      expect(props.onZoom).not.toHaveBeenCalled();
    } finally { vi.useRealTimers(); }
  });

  it("a zoom step during a gesture commits the gesture first, then steps from it", async () => {
    const { box, rerender, props } = mount();
    await flush();
    scrollTo(box, 5000);
    await flush();
    const z1 = Math.exp(0.5), z2 = 1.7;
    vi.useFakeTimers();
    try {
      wheel(box, { ctrlKey: true, deltaY: -500, clientX: 0, clientY: 300 });
      rerender(<Viewer {...props} zoom={z2} />); // what App does: step taken from the live value
      expect(props.onLiveZoom).toHaveBeenLastCalledWith(null);
      act(() => { vi.advanceTimersByTime(500); });
      expect(props.onZoom).not.toHaveBeenCalled(); // idle timer was cleared
    } finally { vi.useRealTimers(); }
    await flush();
    const before = pg(1), preview = pg(z1), next = pg(z2);
    const cursorY = 5000 + 300 - before.g - before.top(4);
    const centreY = cursorY * preview.w / before.w + (VIEW_H / 2 - 300);
    expect(Math.abs(box.scrollTop - (next.g + next.top(4) + centreY * next.w / preview.w - VIEW_H / 2))).toBeLessThan(1.5);
  });

  it("clamps the zoom per event: a gesture past 4x then back needs no extra deltas", async () => {
    const { box, props } = mount();
    await flush();
    vi.useFakeTimers();
    try {
      for (let i = 0; i < 3; i++) wheel(box, { ctrlKey: true, deltaY: -500, clientX: 0, clientY: 300 });
      expect(props.onLiveZoom).toHaveBeenLastCalledWith(4);
      wheel(box, { ctrlKey: true, deltaY: 100, clientX: 0, clientY: 300 });
      expect(props.onLiveZoom).toHaveBeenLastCalledWith(expect.closeTo(4 * Math.exp(-0.1), 6));
    } finally { vi.useRealTimers(); }
  });

  it("a pinch (small fractional deltas) zooms faster than a mouse notch of the same size", async () => {
    const { box, props } = mount();
    await flush();
    vi.useFakeTimers();
    try {
      wheel(box, { ctrlKey: true, deltaY: -3.5, clientX: 0, clientY: 300 });
      expect(props.onLiveZoom).toHaveBeenLastCalledWith(expect.closeTo(Math.exp(0.035), 6));
    } finally { vi.useRealTimers(); }
  });

  it("a fractional ~66.67 delta (mouse notch at 150% scaling) zooms like a notch, not a pinch", async () => {
    const { box, props } = mount();
    await flush();
    vi.useFakeTimers();
    try {
      wheel(box, { ctrlKey: true, deltaY: -66.67, clientX: 0, clientY: 300 });
      expect(props.onLiveZoom).toHaveBeenLastCalledWith(expect.closeTo(Math.exp(0.06667), 5));
    } finally { vi.useRealTimers(); }
  });

  it("a wheel gesture start discards a stale pending anchor", async () => {
    const { box, rerender, props } = mount();
    await flush();
    scrollTo(box, 5000);
    await flush();
    vi.useFakeTimers();
    try {
      wheel(box, { ctrlKey: true, deltaY: -100, clientX: 0, clientY: 300 });
      act(() => { vi.advanceTimersByTime(300); }); // commit sets pendingAnchor; the parent never applies it (no rerender)
      scrollTo(box, 8000);
      wheel(box, { ctrlKey: true, deltaY: 0, clientX: 0, clientY: 100 });
      rerender(<Viewer {...props} zoom={1.5} />); // a step now must anchor on the centre, not on the stale cursor anchor
    } finally { vi.useRealTimers(); }
    await flush();
    const before = pg(1), next = pg(1.5);
    const anchorY = 8000 + VIEW_H / 2 - before.g - before.top(7);
    expect(Math.abs(box.scrollTop - (next.g + next.top(7) + anchorY * next.w / before.w - VIEW_H / 2))).toBeLessThan(1.5);
  });

  it("clears the FLIP leftovers when the transition ends, and by timeout if it never does", async () => {
    const { container, rerender, props } = mount();
    await flush();
    rerender(<Viewer {...props} zoom={1.1} />);
    await flush();
    const z = pagesEl(container);
    expect(z.classList.contains("zflip")).toBe(true);
    fireEvent.transitionEnd(z);
    expect(z.classList.contains("zflip")).toBe(false);
    expect(z.style.transform).toBe("");
    vi.useFakeTimers();
    try {
      rerender(<Viewer {...props} zoom={1.2} />);
      expect(z.classList.contains("zflip")).toBe(true);
      act(() => { vi.advanceTimersByTime(300); });
      expect(z.classList.contains("zflip")).toBe(false);
    } finally { vi.useRealTimers(); }
  });
});

describe("Viewer page keys", () => {
  const keyed = (keys: string[]): DocInfo => ({ ...doc(keys.length), keys, renderKeys: keys });

  it("reordered pages reuse cached bitmaps", async () => {
    const { rerender, props } = mount({ doc: keyed(["a", "b", "c"]) });
    await flush();
    expect(calls.length).toBeGreaterThan(0);
    calls.length = 0;
    rerender(<Viewer {...props} doc={keyed(["b", "a", "c"])} />);
    await flush();
    expect(calls).toEqual([]);
  });

  it("rotated key is re-rendered", async () => {
    const { rerender, props } = mount({ doc: keyed(["a", "b", "c"]) });
    await flush();
    calls.length = 0;
    rerender(<Viewer {...props} doc={keyed(["a-r90", "b", "c"])} />);
    await flush();
    expect(new Set(calls.map((c) => c.index))).toEqual(new Set([0]));
  });

  it("an edit bumps the generation and a late result for the old content is not cached", async () => {
    const late: Array<(b: PageBitmap) => void> = [];
    let holding = true;
    renderPage.mockImplementation((_d, index, scale, gen) => {
      calls.push({ index, scale, gen });
      if (holding && index === 0) return new Promise<PageBitmap>((res) => { late.push(res); });
      return Promise.resolve(bitmap());
    });
    const { rerender, props } = mount({ doc: keyed(["a", "b", "c"]) });
    await flush();
    const gens = setGeneration.mock.calls.map((c) => c[1]);
    rerender(<Viewer {...props} doc={keyed(["x", "b", "c"])} />);
    await flush();
    const after = setGeneration.mock.calls.map((c) => c[1]);
    expect(after.length).toBeGreaterThan(gens.length);
    expect(Math.min(...after.slice(gens.length))).toBeGreaterThan(Math.max(...gens));
    holding = false;
    await act(async () => late.forEach((r) => r(bitmap()))); // eski içeriğin geç gelen görüntüleri
    calls.length = 0;
    rerender(<Viewer {...props} doc={keyed(["a", "b", "c"])} />);
    await flush();
    expect(calls.some((c) => c.index === 0)).toBe(true); // eski anahtarın görüntüsü kabul edilmemişti
  });

  it("a render resolving after the edit response but before the rerender is not cached", async () => {
    const late: Array<(b: PageBitmap) => void> = [];
    let holding = true;
    renderPage.mockImplementation((_d, index, scale, gen) => {
      calls.push({ index, scale, gen });
      if (holding && index === 0) return new Promise<PageBitmap>((res) => { late.push(res); });
      return Promise.resolve(bitmap());
    });
    const d = keyed(["a", "b", "c"]);
    const { rerender, props } = mount({ doc: d });
    await flush();
    await withEdit(1, async () => {}); // düzenleme cevabı geldi, Viewer henüz yeni belgeyi almadı
    holding = false;
    await act(async () => late.forEach((r) => r(bitmap())));
    calls.length = 0;
    rerender(<Viewer {...props} doc={{ ...d }} />);
    await flush();
    expect(calls.some((c) => c.index === 0)).toBe(true);
  });

  it("a links result arriving after an edit started is not stored", async () => {
    let release: (l: PageLink[]) => void = () => {};
    pageLinks.mockReset(); // önceki testlerden kalan tek seferlik uygulamalar karışmasın
    pageLinks.mockImplementation(async (_d, index) => (index === 0 ? LINKS : []));
    pageLinks.mockImplementationOnce(() => new Promise<PageLink[]>((res) => { release = res; }));
    const d = keyed(["a", "b", "c"]);
    const { rerender, props } = mount({ doc: d });
    await flush();
    await withEdit(1, async () => {});
    await act(async () => release(LINKS));
    expect(screen.queryByRole("button", { name: "https://example.com/" })).toBeNull();
    rerender(<Viewer {...props} doc={{ ...d }} />);
    await flush();
    expect(pageLinks.mock.calls.filter((c) => c[1] === 0).length).toBe(2); // yeniden istendi
    expect(screen.getByRole("button", { name: "https://example.com/" })).toBeInTheDocument();
  });

  describe("book mode", () => {
    const lefts = (box: HTMLElement) => [...box.querySelectorAll<HTMLElement>(".page")].map((p) => ({ i: Number(p.dataset.page), left: parseFloat(p.style.left), w: parseFloat(p.style.width), top: parseFloat(p.style.top) })).sort((a, b) => a.i - b.i);
    const withArea = (w: number) => {
      const nativeRect = HTMLElement.prototype.getBoundingClientRect;
      vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
        return this.matches(".area") ? { width: w } as DOMRect : nativeRect.call(this);
      });
    };

    it("puts the cover on the right of the axis and pairs 2-3 (or 1-2 without cover alone)", async () => {
      withArea(2000);
      const v = mount({ doc: doc(5), zoom: 0.25, book: true, coverAlone: true });
      await flush();
      const cw = parseFloat(v.box.querySelector<HTMLElement>(".pages")!.style.width), mid = cw / 2;
      let p = lefts(v.box);
      expect(p[0].left).toBe(Math.round(mid)); // kapak eksenin sağında başlar
      expect(p[1].left + p[1].w).toBe(p[2].left); expect(p[2].left).toBe(Math.round(mid));
      v.rerender(<Viewer {...v.props} book coverAlone={false} />);
      await flush();
      p = lefts(v.box);
      expect(p[0].left + p[0].w).toBe(p[1].left); expect(p[1].left).toBe(Math.round(mid));
    });

    it("keeps the page when switching mode, cover option and back", async () => {
      const v = mount({ doc: doc(300) });
      await flush();
      scrollTo(v.box, layoutPages(doc(300).pages, 1, 1)[99].top);
      await flush();
      const last = () => vi.mocked(v.props.onPosition).mock.calls.at(-1)![0].page;
      expect(last()).toBe(100);
      v.rerender(<Viewer {...v.props} book coverAlone />); await flush();
      expect(last()).toBe(100); // 100. sayfa [100,101] satırının ilki
      v.rerender(<Viewer {...v.props} book={false} coverAlone />); await flush();
      expect(last()).toBe(100);
      v.rerender(<Viewer {...v.props} book coverAlone />); await flush();
      v.rerender(<Viewer {...v.props} book coverAlone={false} />); await flush();
      expect(last()).toBe(99); // kapaksız eşleme: 100. sayfa [99,100] satırının ikincisi, satırın ilk sayfası bildirilir
      v.rerender(<Viewer {...v.props} book={false} coverAlone={false} />); await flush();
      expect(last()).toBe(99);
    });

    it("keeps the page when book and zoom change in the same commit", async () => {
      const v = mount({ doc: doc(300), zoom: 0.5, book: true });
      await flush();
      scrollTo(v.box, layoutBook(doc(300).pages, 0.5, 1, true)[99].rowTop);
      await flush();
      expect(vi.mocked(v.props.onPosition).mock.calls.at(-1)![0].page).toBe(100);
      v.rerender(<Viewer {...v.props} book={false} zoom={1} />);
      await flush();
      expect(vi.mocked(v.props.onPosition).mock.calls.at(-1)![0].page).toBe(100);
    });

    it("fitSpread with an unchanged zoom only aligns the row; it bails out without a window height", async () => {
      withArea(1200);
      const v = mount({ doc: doc(5), book: true, fitSpread: 1 });
      await flush();
      v.rerender(<Viewer {...v.props} book fitSpread={2} />);
      await flush();
      const z = vi.mocked(v.props.onZoom).mock.calls[0][0] as number;
      v.rerender(<Viewer {...v.props} book fitSpread={2} zoom={z} />);
      await flush();
      const bx = layoutBook(doc(5).pages, z, 1, true);
      scrollTo(v.box, bx[1].rowTop + 30);
      await flush();
      v.rerender(<Viewer {...v.props} book fitSpread={3} zoom={z} />);
      await flush();
      expect(v.props.onZoom).toHaveBeenCalledTimes(1);
      expect(v.box.scrollTop).toBe(bx[1].rowTop);
    });

    it("a fit request that arrives while the area is unmeasured is applied once it is measured", async () => {
      let width = 0;
      const nativeRect = HTMLElement.prototype.getBoundingClientRect;
      vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
        return this.matches(".area") ? { width } as DOMRect : nativeRect.call(this);
      });
      const cbs: (() => void)[] = [];
      vi.stubGlobal("ResizeObserver", class { constructor(cb: () => void) { cbs.push(cb); } observe() {} unobserve() {} disconnect() {} });
      try {
        const v = mount({ doc: doc(5), book: true, fitSpread: 1 });
        await flush();
        v.rerender(<Viewer {...v.props} book fitSpread={2} />);
        await flush();
        expect(v.props.onZoom).not.toHaveBeenCalled();
        width = 1200;
        act(() => { cbs.forEach((f) => f()); });
        await flush();
        expect(v.props.onZoom).toHaveBeenCalledTimes(1);
      } finally { vi.unstubAllGlobals(); }
    });

    it("a fit keeps following the area while it settles (narrow to wide), and never refits after the window", async () => {
      let width = 500;
      const nativeRect = HTMLElement.prototype.getBoundingClientRect;
      vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
        return this.matches(".area") ? { width } as DOMRect : nativeRect.call(this);
      });
      const cbs: (() => void)[] = [];
      vi.stubGlobal("ResizeObserver", class { constructor(cb: () => void) { cbs.push(cb); } observe() {} unobserve() {} disconnect() {} });
      const now = vi.spyOn(performance, "now");
      try {
        now.mockReturnValue(1000);
        const v = mount({ doc: doc(5), book: true, fitSpread: 1 });
        await flush();
        v.rerender(<Viewer {...v.props} book fitSpread={2} />);
        await flush();
        const zooms = () => vi.mocked(v.props.onZoom).mock.calls.map((c) => c[0] as number);
        expect(zooms()).toHaveLength(1);
        width = 1200; now.mockReturnValue(1300); // pencere içinde: alan genişledi
        act(() => { cbs.forEach((f) => f()); }); await flush();
        expect(zooms()).toHaveLength(2);
        expect(zooms()[1]).toBeGreaterThan(zooms()[0]);
        width = 700; now.mockReturnValue(2000); // pencere dışında
        act(() => { cbs.forEach((f) => f()); }); await flush();
        expect(zooms()).toHaveLength(2);
      } finally { vi.unstubAllGlobals(); now.mockRestore(); }
    });

    it("every page of the current row is the current page (links tabbable on the right page)", async () => {
      pageLinks.mockImplementation(async (_d, index) => (index === 2 ? LINKS : []));
      const v = mount({ doc: doc(5), zoom: 0.25, book: true });
      await flush();
      expect(v.box.querySelector(".page[data-page=\"2\"] button.link")).toHaveProperty("tabIndex", 0);
    });

    it("keyboard ignores keys while focus is in a panel outside the canvas and rail", async () => {
      withArea(2000);
      mount({ doc: doc(12), book: true });
      await flush();
      const panel = document.body.appendChild(document.createElement("div"));
      panel.tabIndex = 0; panel.focus();
      const e = new KeyboardEvent("keydown", { key: "PageDown", bubbles: true, cancelable: true });
      act(() => { window.dispatchEvent(e); });
      expect(e.defaultPrevented).toBe(false);
      panel.remove();
    });

    it("fitSpread: not on mount; once on change; the row then fits the window", async () => {
      withArea(1200);
      const v = mount({ doc: doc(5), book: true, fitSpread: 1 });
      await flush();
      scrollTo(v.box, layoutBook(doc(5).pages, 1, 1, true)[1].rowTop);
      await flush();
      expect(v.props.onZoom).not.toHaveBeenCalled();
      v.rerender(<Viewer {...v.props} book fitSpread={2} />);
      await flush();
      expect(v.props.onZoom).toHaveBeenCalledTimes(1);
      const z = vi.mocked(v.props.onZoom).mock.calls[0][0] as number;
      v.rerender(<Viewer {...v.props} book fitSpread={2} zoom={z} />);
      await flush();
      expect(parseFloat(v.box.querySelector<HTMLElement>(".pages")!.style.width)).toBe(1200); // yatay taşma yok
      const row = layoutBook(doc(5).pages, z, 1, true)[1]; // bulunulan satır [2,3]
      expect(row.rowH + pageGapDevicePx(z, 1)).toBeLessThanOrEqual(VIEW_H);
      expect(v.box.scrollTop).toBe(row.rowTop); // satırın üstü pencerenin üstüne hizalanır
    });

    it("keyboard moves row by row only in book mode and respects modifiers, focus and blocked", async () => {
      withArea(2000);
      const v = mount({ doc: doc(12), book: true, coverAlone: true });
      await flush();
      const bx = layoutBook(doc(12).pages, 1, 1, true); // [[0],[1,2],[3,4],...]
      const press = (key: string, init: KeyboardEventInit = {}, target: EventTarget = window) => { const e = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init }); act(() => { target.dispatchEvent(e); }); return e; };
      expect(press("PageDown").defaultPrevented).toBe(true);
      expect(v.box.scrollTop).toBe(bx[1].rowTop);
      press("PageDown"); expect(v.box.scrollTop).toBe(bx[3].rowTop);
      press("PageUp"); expect(v.box.scrollTop).toBe(bx[1].rowTop);
      press("End"); expect(v.box.scrollTop).toBe(bx[11].rowTop);
      press("Home"); expect(v.box.scrollTop).toBe(0);
      press("ArrowRight"); expect(v.box.scrollTop).toBe(bx[1].rowTop);
      press("ArrowLeft"); expect(v.box.scrollTop).toBe(0);
      const top = v.box.scrollTop;
      for (const init of [{ shiftKey: true }, { altKey: true }, { ctrlKey: true }, { metaKey: true }]) expect(press("PageDown", init).defaultPrevented).toBe(false);
      const input = document.body.appendChild(document.createElement("input")), menu = document.body.appendChild(document.createElement("div"));
      menu.setAttribute("role", "menu");
      expect(press("PageDown", {}, input).defaultPrevented).toBe(false);
      expect(press("PageDown", {}, menu).defaultPrevented).toBe(false);
      expect(v.box.scrollTop).toBe(top);
      input.remove(); menu.remove();
      v.rerender(<Viewer {...v.props} book blocked />);
      expect(press("PageDown").defaultPrevented).toBe(false);
    });

    it("arrow keys are left to horizontal scrolling when the content overflows", async () => {
      withArea(300);
      mount({ doc: doc(6), book: true });
      await flush();
      const e = new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true });
      act(() => { window.dispatchEvent(e); });
      expect(e.defaultPrevented).toBe(false);
    });

    it("the selection card has only Copy in book mode and marking does nothing", async () => {
      applyMark.mockClear();
      Object.defineProperty(navigator, "clipboard", { value: { writeText: vi.fn(async () => {}) }, configurable: true });
      const q = (x: number, y: number) => ({ ul: { x, y }, ur: { x: x + 10, y }, ll: { x, y: y + 10 }, lr: { x: x + 10, y: y + 10 } });
      pageText.mockImplementation(async () => [{ chars: [..."Merhaba dunya"].map((c, k) => ({ c, quad: q(100 + 10 * k, 100) })) }]);
      const v = mount({ doc: doc(2), book: true });
      await flush();
      const page = v.box.querySelector(".page")!, K = Math.round(595 * 4 / 3) / 595;
      const ev = (t: EventTarget, type: string, x: number) => act(() => { t.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, clientX: x * K, clientY: 105 * K })); });
      await ev(page, "pointerdown", 100); await flush();
      await ev(window, "pointermove", 200); await ev(window, "pointerup", 200);
      expect(screen.getByRole("button", { name: "Kopyala" })).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Kopyala" }));
      for (const n of ["Vurgula", "Altını çiz", "Üstünü çiz"]) expect(screen.queryByRole("button", { name: n })).toBeNull();
      expect(screen.queryByRole("radiogroup")).toBeNull();
      expect(applyMark).not.toHaveBeenCalled();
      pageText.mockReset(); pageText.mockImplementation(async () => []);
    });

    it("keeps page 3 when the document shrinks from 5 to 4 pages in book mode", async () => {
      withArea(2000);
      const v = mount({ doc: doc(5), zoom: 1, book: true, coverAlone: false });
      await flush();
      scrollTo(v.box, layoutBook(doc(5).pages, 1, 1, false)[2].rowTop);
      await flush();
      expect(vi.mocked(v.props.onPosition).mock.calls.at(-1)![0].page).toBe(3);
      v.rerender(<Viewer {...v.props} doc={doc(4)} book coverAlone={false} />);
      await flush();
      expect(vi.mocked(v.props.onPosition).mock.calls.at(-1)![0].page).toBe(3);
    });

    it("recomputes the layout when the page count shrinks in book mode", async () => {
      const v = mount({ doc: doc(5), zoom: 0.25, book: true });
      await flush();
      scrollTo(v.box, layoutBook(doc(5).pages, 0.25, 1, true)[3].top);
      await flush();
      v.rerender(<Viewer {...v.props} doc={doc(3)} book />);
      await flush();
      expect(v.box.querySelectorAll(".page").length).toBeGreaterThan(0);
      expect(vi.mocked(v.props.onPosition).mock.calls.at(-1)![0].page).toBeLessThanOrEqual(3); // bulunulan sayfa yeni sayıya sığar
    });
    describe("gap, centring and page keys", () => {
      const setDpr = (value: number) => Object.defineProperty(window, "devicePixelRatio", { value, configurable: true });
      const press = (key: string, init: KeyboardEventInit = {}, target: EventTarget = window) => { const e = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init }); act(() => { target.dispatchEvent(e); }); return e; };
      const pagesW = (box: HTMLElement) => parseFloat(box.querySelector<HTMLElement>(".pages")!.style.width);

      it("fit counts the gap: no horizontal overflow for pair, cover and lone last page (dpr 1, 1.25, 1.5)", async () => {
        let areaWidth = 1200;
        const nativeRect = HTMLElement.prototype.getBoundingClientRect;
        vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
          return this.matches(".area") ? { width: areaWidth } as DOMRect : nativeRect.call(this);
        });
        for (const dpr of [1, 1.25, 1.5]) for (const w of [1000, 1111, 1200, 1337, 1500]) for (const row of [0, 1, 3]) { // [[0],[1,2],[3]]
          setDpr(dpr); areaWidth = w;
          const v = mount({ doc: doc(4), book: true, bookGap: true, fitSpread: 1 });
          await flush();
          scrollTo(v.box, layoutBook(doc(4).pages, 1, dpr, true, true)[row].rowTop);
          await flush();
          v.rerender(<Viewer {...v.props} book bookGap fitSpread={2} />);
          await flush();
          const z = vi.mocked(v.props.onZoom).mock.calls[0][0] as number;
          v.rerender(<Viewer {...v.props} book bookGap fitSpread={2} zoom={z} />);
          await flush();
          expect(pagesW(v.box), `dpr ${dpr} area ${w} row ${row}`).toBe(w);
          v.unmount();
        }
      });

      it("gap reaches the live layouts: after a Ctrl+wheel the page does not jump on commit", async () => {
        const nativeRect = HTMLElement.prototype.getBoundingClientRect;
        vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
          return this.matches(".area") ? { left: 0, width: 1700 } as DOMRect : nativeRect.call(this);
        });
        const v = mount({ doc: doc(5), zoom: 1, book: true, bookGap: true });
        await flush();
        const left = () => parseFloat(v.box.querySelector<HTMLElement>('.page[data-page="1"]')!.style.left);
        const before = left();
        act(() => { v.box.dispatchEvent(new WheelEvent("wheel", { ctrlKey: true, deltaY: -100, clientX: 40, clientY: 100, bubbles: true, cancelable: true })); });
        const tf = /translate\(([-\d.e]+)px, ([-\d.e]+)px\) scale\(([-\d.e]+)\)/.exec(v.box.querySelector<HTMLElement>(".zoomer")!.style.transform)!;
        const [tx, s] = [Number(tf[1]), Number(tf[3])], pre = before * s + tx - v.box.scrollLeft;
        const z = vi.mocked(v.props.onLiveZoom).mock.calls.at(-1)![0] as number;
        await act(async () => { await new Promise((r) => setTimeout(r, 250)); });
        v.rerender(<Viewer {...v.props} zoom={z} book bookGap />);
        await flush();
        expect(Math.abs(pre - (left() - v.box.scrollLeft))).toBeLessThanOrEqual(1);
      });

      it("centerTick centres horizontally on the device grid, keeps scrollTop and does nothing on mount", async () => {
        withArea(2000);
        setDpr(1.25);
        const sw = vi.spyOn(Element.prototype, "scrollWidth", "get").mockReturnValue(2001);
        const cw = vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(500);
        const v = mount({ doc: doc(12), centerTick: 5 });
        await flush();
        expect(v.box.scrollLeft).toBe(750.5); // mount'ta sayaç işlemez: değer yalnız ilk-taşma efektinin (yuvarlamasız) ortalamasıdır
        v.box.scrollLeft = 10; fireEvent.scroll(v.box);
        scrollTo(v.box, 700);
        v.rerender(<Viewer {...v.props} centerTick={5} />);
        await flush();
        expect(v.box.scrollLeft).toBe(10);
        v.rerender(<Viewer {...v.props} centerTick={6} />);
        await flush();
        expect(v.box.scrollLeft).toBe(Math.round(750.5 * 1.25) / 1.25);
        expect(v.box.scrollTop).toBe(700);
        sw.mockRestore(); cw.mockRestore();
      });

      it("onCanCenter follows overflow, is false while unmeasured and on unmount", async () => {
        const unmeasured = mount({ doc: doc(3), zoom: 1, onCanCenter: vi.fn() });
        await flush();
        expect(unmeasured.props.onCanCenter).not.toHaveBeenCalledWith(true);
        unmeasured.unmount();
        withArea(1000);
        const onCanCenter = vi.fn();
        const v = mount({ doc: doc(3), zoom: 0.5, onCanCenter });
        await flush();
        expect(onCanCenter).toHaveBeenLastCalledWith(false);
        v.rerender(<Viewer {...v.props} zoom={2} />); await flush();
        expect(onCanCenter).toHaveBeenLastCalledWith(true);
        v.rerender(<Viewer {...v.props} zoom={0.5} />); await flush();
        expect(onCanCenter).toHaveBeenLastCalledWith(false);
        v.rerender(<Viewer {...v.props} zoom={2} />); await flush();
        v.unmount();
        expect(onCanCenter).toHaveBeenLastCalledWith(false);
      });

      it("single column: Page keys go from the viewport top; Home and End jump to the ends", async () => {
        withArea(2000);
        const v = mount({ doc: doc(12), zoom: 1 });
        await flush();
        const bx = layoutPages(doc(12).pages, 1, 1);
        expect(press("PageDown").defaultPrevented).toBe(true);
        expect(v.box.scrollTop).toBe(bx[1].rowTop);
        press("PageDown"); expect(v.box.scrollTop).toBe(bx[2].rowTop);
        scrollTo(v.box, bx[4].rowTop + 100);
        press("PageUp"); expect(v.box.scrollTop).toBe(bx[4].rowTop);
        press("PageUp"); expect(v.box.scrollTop).toBe(bx[3].rowTop);
        press("End"); expect(v.box.scrollTop).toBe(bx[11].rowTop);
        press("Home"); expect(v.box.scrollTop).toBe(0);
      });

      it("single column: PageUp at the top does not scroll down when several pages are on screen", async () => {
        withArea(2000);
        const v = mount({ doc: doc(12), zoom: 0.1 });
        await flush();
        press("PageUp");
        expect(v.box.scrollTop).toBe(0);
      });

      it("single column: arrows page only while the content fits; modifiers, inputs, blocked and handled events are ignored", async () => {
        withArea(2000);
        const v = mount({ doc: doc(12), zoom: 1 });
        await flush();
        const bx = layoutPages(doc(12).pages, 1, 1);
        expect(press("ArrowRight").defaultPrevented).toBe(true);
        expect(v.box.scrollTop).toBe(bx[1].rowTop);
        press("ArrowLeft"); expect(v.box.scrollTop).toBe(0);
        for (const init of [{ shiftKey: true }, { altKey: true }, { ctrlKey: true }, { metaKey: true }]) expect(press("PageDown", init).defaultPrevented).toBe(false);
        const input = document.body.appendChild(document.createElement("input"));
        expect(press("PageDown", {}, input).defaultPrevented).toBe(false);
        input.remove();
        const handled = new KeyboardEvent("keydown", { key: "PageDown", bubbles: true, cancelable: true });
        handled.preventDefault();
        act(() => { window.dispatchEvent(handled); });
        expect(v.box.scrollTop).toBe(0);
        v.rerender(<Viewer {...v.props} blocked />);
        expect(press("PageDown").defaultPrevented).toBe(false);
        v.rerender(<Viewer {...v.props} />);
        const navBtn = document.body.appendChild(document.createElement("button")), other = document.body.appendChild(document.createElement("button"));
        navBtn.setAttribute("data-nav-keys", ""); // başlık çubuğu düğmeleri: odak oradayken de sayfa tuşları çalışır
        navBtn.focus();
        expect(press("PageDown", {}, navBtn).defaultPrevented).toBe(true);
        other.focus();
        expect(press("PageDown", {}, other).defaultPrevented).toBe(false);
        navBtn.remove(); other.remove();
        v.unmount();
        withArea(300); // taşma varken ok tuşları yana kaydırmaya kalır
        mount({ doc: doc(12), zoom: 1 });
        await flush();
        expect(press("ArrowRight").defaultPrevented).toBe(false);
      });

      it("arrows stay out of the way of drawing, drafts, text edit, form fields, stamps and a text selection; they work when the mark bar is closed", async () => {
        withArea(2000);
        const pen = { ...initialMarkState, tool: "pen" as const };
        const v = mount({ doc: doc(12), zoom: 1, mark: { ...pen, open: true } });
        await flush();
        expect(press("ArrowRight").defaultPrevented).toBe(false); // çizim sürüyor
        const closed = { ...v.props, mark: { ...pen, open: false } };
        v.rerender(<Viewer {...closed} />);
        expect(press("ArrowRight").defaultPrevented).toBe(true); // çubuk kapalı, araç "pen" kalmış
        press("ArrowLeft");
        for (const over of [{ editText: true }, { fieldMode: true }, { stampTool: "check" as const }, { draftOverlay: { state: {}, drafts: [], locked: false, cancelRef: { current: null }, onSelect: vi.fn(), onOp: vi.fn() } as never }]) {
          v.rerender(<Viewer {...closed} {...over} />);
          await flush();
          expect(press("ArrowRight").defaultPrevented, JSON.stringify(Object.keys(over))).toBe(false);
        }
        v.rerender(<Viewer {...closed} />);
        await flush();
        const q = (x: number, y: number) => ({ ul: { x, y }, ur: { x: x + 10, y }, ll: { x, y: y + 10 }, lr: { x: x + 10, y: y + 10 } });
        pageText.mockImplementation(async () => [{ chars: [..."Merhaba dunya"].map((c, k) => ({ c, quad: q(100 + 10 * k, 100) })) }]);
        const page = v.box.querySelector(".page")!, K = Math.round(595 * 4 / 3) / 595;
        const ev = (t: EventTarget, type: string, x: number) => act(() => { t.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, clientX: x * K, clientY: 105 * K })); });
        await ev(page, "pointerdown", 100); await flush();
        await ev(window, "pointermove", 200); await ev(window, "pointerup", 200);
        expect(screen.getByRole("button", { name: "Kopyala" })).toBeInTheDocument();
        expect(press("ArrowRight").defaultPrevented).toBe(false); // metin seçili
        pageText.mockReset(); pageText.mockImplementation(async () => []);
      });

      it("arrows do nothing while an object is selected", async () => {
        withArea(2000);
        pageMarksStub = async () => ({ marks: [{ id: 5, origin: { kind: "new" }, mark: { kind: "image", image: 7, rect: { x: 100, y: 100, w: 100, h: 50 } } }], skipped: false });
        try {
          const v = mount({ doc: doc(12), zoom: 1, mark: { ...initialMarkState, open: true, tool: "select" } });
          await flush();
          const page = v.box.querySelector(".page")!, K = Math.round(595 * 4 / 3) / 595;
          await act(async () => { page.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, cancelable: true, button: 0, clientX: 120 * K, clientY: 120 * K })); });
          await act(async () => { window.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, button: 0 })); });
          await flush();
          expect(document.querySelector(".objui"), "nesne seçilmiş olmalı").not.toBeNull();
          press("ArrowRight");
          // Not: nesnenin kendi tuş işleyicisi oku zaten tüketir; arrowsOff'taki hasSelection koruması ek güvence
          expect(v.box.scrollTop).toBe(0);
        } finally { pageMarksStub = null; }
      });

      it("book mode shares the arrow guards", async () => {
        withArea(2000);
        const v = mount({ doc: doc(12), book: true, stampTool: "check" });
        await flush();
        expect(press("ArrowRight").defaultPrevented).toBe(false);
        v.rerender(<Viewer {...v.props} book stampTool={null} />);
        expect(press("ArrowRight").defaultPrevented).toBe(true);
      });
    });
  });
});
