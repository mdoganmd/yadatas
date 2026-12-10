import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { CoreError, DEFAULT_SETTINGS, type ScanAddResult, type ScanQuad, type Settings } from "../api/core";
import { setLang, t } from "../i18n";

const Q: ScanQuad = [[100, 50], [340, 60], [360, 280], [80, 270]];
let nextId = 1;
const okAdd = (path: string, autoQuad: ScanQuad | null = Q): ScanAddResult => ({ path, ok: true, id: nextId++, quad: autoQuad ?? [[0, 0], [440, 0], [440, 330], [0, 330]], autoQuad, w: 440, h: 330 });
const scanAdd = vi.fn(async (paths: string[]) => paths.map((p) => okAdd(p)));
const bytes = () => new ArrayBuffer(8);
const scanSource = vi.fn(async (_id: number) => bytes());
const scanPreview = vi.fn(async (..._a: unknown[]) => bytes());
const scanThumb = vi.fn(async (..._a: unknown[]) => bytes());
type Build = { path: string } | { changed: number };
const scanBuild = vi.fn(async (..._a: unknown[]): Promise<Build> => ({ path: "D:\\Out\\Tarama.pdf" }));
const scanCancel = vi.fn(async (_job: number) => {});
const scanRelease = vi.fn(async (_ids: number[]) => {});
let progressCb: ((done: number, total: number) => void) | null = null;
const unlisten = vi.fn();
const onScanProgress = vi.fn(async (cb: (done: number, total: number) => void, _job: number) => { progressCb = cb; return unlisten; });
const dialogOpen = vi.fn();
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  scanAdd: (p: string[]) => scanAdd(p),
  scanSource: (id: number) => scanSource(id),
  scanPreview: (...a: unknown[]) => scanPreview(...a),
  scanThumb: (...a: unknown[]) => scanThumb(...a),
  scanBuild: (...a: unknown[]) => scanBuild(...a),
  scanCancel: (j: number) => scanCancel(j),
  scanRelease: (ids: number[]) => scanRelease(ids),
  onScanProgress: (cb: (done: number, total: number) => void, job: number) => onScanProgress(cb, job),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: (...a: unknown[]) => dialogOpen(...a) }));

import { ScanPanel } from "./ScanPanel";
import { DEFAULT_ADJUST } from "./scanState";
import { ScanSheet } from "./ScanSheet";

const FIXED: Settings = { ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:\\Out" };
const onBusy = vi.fn(), onDirty = vi.fn(), onRequestClose = vi.fn(), onNotice = vi.fn(), onResult = vi.fn();
const addRef: { current: ((paths: string[]) => void) | null } = { current: null };
const el = (hidden = false, pending?: () => string[]) => <ScanSheet settings={FIXED} addRef={addRef} hidden={hidden} takePendingPaths={pending} onBusy={onBusy} onDirty={onDirty} onRequestClose={onRequestClose} onNotice={onNotice} onResult={onResult} />;
const show = (hidden = false, pending?: () => string[]) => render(el(hidden, pending));
const items = () => screen.queryAllByRole("listitem");
const add = async (paths: string[], total = items().length + paths.length) => {
  await act(async () => { addRef.current!(paths); });
  await waitFor(() => expect(items()).toHaveLength(total));
};
const photos = (n: number) => Array.from({ length: n }, (_, i) => `C:\\p\\${String.fromCharCode(97 + i)}.jpg`);
const handle = (n: number) => screen.getByRole("button", { name: `${t("scan.corners")} ${n}` });
const lastBuild = () => scanBuild.mock.calls[scanBuild.mock.calls.length - 1] as [{ id: number; quad: ScanQuad; adjust: Record<string, unknown> }[], string, string, number];
const run = () => userEvent.click(screen.getByRole("button", { name: t("scan.run") }));
const deferred = <T,>() => { let resolve!: (v: T) => void, reject!: (e: unknown) => void; const promise = new Promise<T>((a, b) => { resolve = a; reject = b; }); return { promise, resolve, reject }; };

let urls = 0;
let created: string[] = [];
const big = (path: string): ScanAddResult => ({ path, ok: true, id: nextId++, quad: Q.map(([x, y]) => [x * 10, y * 10]) as ScanQuad, autoQuad: null, w: 4400, h: 3300 }); // ölçek 0,1: ekran pikseli 10 görüntü pikseli
beforeEach(() => {
  setLang("tr"); nextId = 1; addRef.current = null; progressCb = null; urls = 0;
  for (const m of [scanAdd, scanSource, scanPreview, scanThumb, scanBuild, scanCancel, scanRelease, onScanProgress, dialogOpen, onBusy, onDirty, onRequestClose, onNotice, onResult]) m.mockClear();
  scanAdd.mockImplementation(async (paths: string[]) => paths.map((p) => okAdd(p)));
  scanBuild.mockImplementation(async () => ({ path: "D:\\Out\\Tarama.pdf" }));
  for (const m of [scanPreview, scanThumb, scanSource]) m.mockReset().mockImplementation(async () => bytes());
  created = []; unlisten.mockClear();
  URL.createObjectURL = vi.fn(() => { const u = `blob:t${++urls}`; created.push(u); return u; });
  URL.revokeObjectURL = vi.fn();
});

describe("ScanSheet — adding", () => {
  it("shows the empty drop area with a disabled create button", () => {
    show();
    expect(screen.getByText(t("scan.emptyTitle"))).toBeInTheDocument();
    expect(screen.getByText(t("scan.emptyHint"))).toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("scan.run") })).toBeDisabled();
  });

  it("choosing files through the picker adds them in order and selects the first", async () => {
    show();
    dialogOpen.mockResolvedValueOnce(photos(2));
    await userEvent.click(screen.getByRole("button", { name: new RegExp(t("scan.emptyTitle")) }));
    await waitFor(() => expect(items()).toHaveLength(2));
    expect(scanAdd).toHaveBeenCalledWith(photos(2));
    expect(items()[0]).toHaveAttribute("aria-current", "true");
    expect(screen.getByText(t("organize.pages", { count: 2 }))).toBeInTheDocument();
    expect(screen.getByText(t("organize.pages", { count: 2 }))).toHaveClass("org-sum-badge"); // yalnız rozet
    expect(screen.queryByText(new RegExp(t("rail.pageCounter", { current: 1, total: 2 })))).toBeNull();
    expect(onDirty).toHaveBeenLastCalledWith(true);
  });

  it("takes paths dropped before the lazy page was ready", async () => {
    show(false, () => photos(1));
    await waitFor(() => expect(items()).toHaveLength(1));
    expect(scanAdd).toHaveBeenCalledWith(photos(1));
  });

  it("the same photo added twice becomes two independent pages", async () => {
    show();
    await add(["C:\\p\\same.jpg", "C:\\p\\same.jpg"]);
    await userEvent.click(screen.getByRole("button", { name: t("scan.fullPhoto") })); // yalnız birinci sayfa
    await userEvent.click(screen.getByRole("radio", { name: t("print.mono") }));
    await run();
    await waitFor(() => expect(scanBuild).toHaveBeenCalled());
    const [pages] = lastBuild();
    expect(pages.map((p) => p.id)).toEqual([1, 2]);
    expect(pages[0].quad).toEqual([[0, 0], [440, 0], [440, 330], [0, 330]]);
    expect(pages[1].quad).toEqual(Q);
    expect(pages[0].adjust.color).toBe("bw");
    expect(pages[1].adjust.color).toBe("color");
  });

  it("reports each failure kind with the exact texts, extra kinds on second lines", async () => {
    // 7 yol: 4 + 3 parça; uyarı yine tek ve bütün bırakma için toplanır.
    scanAdd.mockResolvedValueOnce([
      { path: "C:\\p\\a.txt", ok: false, error: "unsupported" }, { path: "C:\\p\\b.heic", ok: false, error: "heicMissing" },
      { path: "C:\\p\\g.heic", ok: false, error: "hevcMissing" }, { path: "C:\\p\\c.jpg", ok: false, error: "fileTooLarge" },
    ]);
    scanAdd.mockResolvedValueOnce([
      { path: "C:\\p\\d.jpg", ok: false, error: "tooManyPixels" }, { path: "C:\\p\\e.jpg", ok: false, error: "unreadable" }, okAdd("C:\\p\\f.jpg"),
    ]);
    show();
    await add(photos(7), 1);
    expect(onNotice).toHaveBeenCalledTimes(1);
    expect(onNotice).toHaveBeenCalledWith(t("scan.unsupported"), { kind: "error", sub: [t("scan.heicMissing"), t("scan.hevcMissing"), "Dosya çok büyük (en fazla 50 MB).", t("scan.tooBig"), t("scan.unreadable", { name: "e.jpg" })] });
  });

  it("adds in chunks of 4 so pages appear progressively, in order, with one aggregated notice", async () => {
    const first = deferred<ScanAddResult[]>();
    scanAdd.mockImplementationOnce(() => first.promise);
    show();
    await act(async () => { addRef.current!(photos(9)); });
    expect(scanAdd).toHaveBeenCalledTimes(1);
    expect(scanAdd.mock.calls[0][0]).toHaveLength(4);
    await act(async () => { first.resolve(photos(9).slice(0, 4).map((p) => okAdd(p))); });
    await waitFor(() => expect(scanAdd).toHaveBeenCalledTimes(3));
    await waitFor(() => expect(items()).toHaveLength(9));
    expect(scanAdd.mock.calls.map((c) => c[0].length)).toEqual([4, 4, 1]);
    expect(items().map((i) => i.getAttribute("aria-label"))).toEqual(photos(9).map((p, i) => `${i + 1}. ${p.slice(-5)}`));
    expect(onNotice).not.toHaveBeenCalled();
  });

  it("when a later chunk throws, the notices of the earlier chunks are still reported, then the error", async () => {
    scanAdd.mockResolvedValueOnce([{ path: "C:\\p\\a.txt", ok: false, error: "unsupported" }, okAdd("C:\\p\\b.jpg"), okAdd("C:\\p\\c.jpg"), okAdd("C:\\p\\d.jpg")]);
    scanAdd.mockRejectedValueOnce(new Error("boom"));
    show();
    await act(async () => { addRef.current!(photos(6)); });
    await waitFor(() => expect(onNotice).toHaveBeenCalledTimes(2));
    expect(onNotice.mock.calls[0]).toEqual([t("scan.unsupported"), { kind: "error", sub: [] }]);
    expect(onNotice.mock.calls[1][0]).toBe(t("error.internal"));
    expect(items()).toHaveLength(3);
  });

  it("a sheet closed mid-add sends no further chunks and releases the finishing chunk", async () => {
    const first = deferred<ScanAddResult[]>();
    scanAdd.mockImplementationOnce(() => first.promise);
    const { unmount } = show();
    await act(async () => { addRef.current!(photos(9)); });
    unmount();
    await act(async () => { first.resolve(photos(9).slice(0, 4).map((p) => okAdd(p))); });
    await waitFor(() => expect(scanRelease).toHaveBeenCalledWith([1, 2, 3, 4]));
    expect(scanAdd).toHaveBeenCalledTimes(1);
  });

  it("says how many photos were unreadable when several were", async () => {
    scanAdd.mockResolvedValueOnce(["a", "b", "c"].map((n) => ({ path: `C:\\p\\${n}.jpg`, ok: false as const, error: "unreadable" as const })));
    show();
    await act(async () => { addRef.current!(["a", "b", "c"]); });
    await waitFor(() => expect(onNotice).toHaveBeenCalledWith("3 fotoğraf okunamadı, atlandı.", { kind: "error", sub: [] }));
    expect(items()).toHaveLength(0);
  });

  it("the 201st photo is refused with the limit notice and never sent", async () => {
    show();
    await add(photos(200).map((p, i) => `${p}${i}`), 200);
    onNotice.mockClear(); scanAdd.mockClear();
    await act(async () => { addRef.current!(["C:\\p\\extra.jpg"]); });
    await waitFor(() => expect(onNotice).toHaveBeenCalledWith(t("scan.limit"), { kind: "error", sub: [] }));
    expect(scanAdd).not.toHaveBeenCalled();
    expect(items()).toHaveLength(200);
  }, 30000);

  it("a core limit answer shows the same notice", async () => {
    scanAdd.mockResolvedValueOnce([{ path: "C:\\p\\a.jpg", ok: false, error: "limit" }]);
    show();
    await act(async () => { addRef.current!(photos(1)); });
    await waitFor(() => expect(onNotice).toHaveBeenCalledWith(t("scan.limit"), { kind: "error", sub: [] }));
  });

  it("a page without detected corners shows the no-edge note and disables automatic corners", async () => {
    scanAdd.mockResolvedValueOnce([okAdd("C:\\p\\a.jpg", null)]);
    show();
    await add(photos(1));
    expect(screen.getByText(t("scan.noEdge"))).toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("scan.autoCorners") })).toBeDisabled();
  });
});

describe("ScanSheet — strip", () => {
  const order = () => items().map((i) => i.getAttribute("aria-label"));

  it("Ctrl+arrows reorder the focused page", async () => {
    show();
    await add(photos(3));
    fireEvent.keyDown(items()[0], { key: "ArrowDown", ctrlKey: true });
    expect(order()).toEqual(["1. b.jpg", "2. a.jpg", "3. c.jpg"]);
    fireEvent.keyDown(items()[2], { key: "Home", ctrlKey: true });
    expect(order()).toEqual(["1. c.jpg", "2. b.jpg", "3. a.jpg"]);
  });

  it("Delete removes the selected page without releasing its record, and undo brings it back", async () => {
    show();
    await add(photos(3));
    await userEvent.click(items()[1]);
    fireEvent.keyDown(document.body, { key: "Delete" });
    expect(order()).toEqual(["1. a.jpg", "2. c.jpg"]);
    expect(items()[1]).toHaveAttribute("aria-current", "true"); // sonraki seçilir
    expect(scanRelease).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: t("organize.undo") }));
    expect(order()).toEqual(["1. a.jpg", "2. b.jpg", "3. c.jpg"]);
  });

  it("the remove button takes the page out", async () => {
    show();
    await add(photos(2));
    await userEvent.click(screen.getByRole("button", { name: t("merge.remove", { name: "a.jpg" }) }));
    expect(order()).toEqual(["1. b.jpg"]);
    expect(scanRelease).not.toHaveBeenCalled();
  });

  it("closing releases every record ever added, including removed ones", async () => {
    const { unmount } = show();
    await add(photos(3));
    fireEvent.keyDown(document.body, { key: "Delete" });
    expect(scanRelease).not.toHaveBeenCalled();
    unmount();
    expect(scanRelease).toHaveBeenCalledTimes(1);
    expect([...scanRelease.mock.calls[0][0]].sort()).toEqual([1, 2, 3]);
  });

  it("thumbnails are requested for each page and revoke their addresses on unmount", async () => {
    const { unmount } = show();
    await add(photos(2));
    await waitFor(() => expect(scanThumb).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(document.querySelectorAll(".sc-thumb img")).toHaveLength(2));
    const urlsOnScreen = [...document.querySelectorAll<HTMLImageElement>(".sc-thumb img")].map((i) => i.getAttribute("src"));
    unmount();
    const revoked = (URL.revokeObjectURL as ReturnType<typeof vi.fn>).mock.calls.map((c) => c[0]);
    expect(urlsOnScreen).toHaveLength(2);
    expect(revoked).toEqual(expect.arrayContaining(urlsOnScreen));
    expect([...revoked].sort()).toEqual([...created].sort()); // oluşturulan her adres bırakılır
  });
});

describe("ScanSheet — corners", () => {
  const left = (n: number) => handle(n).style.left;
  const top = (n: number) => handle(n).style.top;

  it("handles are focusable buttons and arrows move 1 px, Shift+arrows 10 px (screen pixels)", async () => {
    show();
    await add(photos(1));
    expect(left(1)).toBe("100px");
    fireEvent.keyDown(handle(1), { key: "ArrowRight" });
    expect(left(1)).toBe("101px");
    fireEvent.keyDown(handle(1), { key: "ArrowDown", shiftKey: true });
    expect(top(1)).toBe("60px");
    fireEvent.keyDown(handle(1), { key: "ArrowLeft", shiftKey: true });
    expect(left(1)).toBe("91px");
  });

  it("repeated arrow presses form one history step", async () => {
    show();
    await add(photos(1));
    for (let i = 0; i < 5; i++) fireEvent.keyDown(handle(1), { key: "ArrowRight" });
    expect(left(1)).toBe("105px");
    await userEvent.click(screen.getByRole("button", { name: t("organize.undo") }));
    expect(left(1)).toBe("100px");
  });

  it("an arrow that would make the quad invalid does nothing", async () => {
    show();
    await add(photos(1));
    await userEvent.click(screen.getByRole("button", { name: t("scan.fullPhoto") }));
    const [x] = [left(1)];
    fireEvent.keyDown(handle(1), { key: "ArrowLeft" }); // sınırın dışına çıkamaz
    expect(left(1)).toBe(x);
  });

  it("dragging updates the outline live and commits on release", async () => {
    show();
    await add(photos(1));
    fireEvent.pointerDown(handle(1), { button: 0, pointerId: 1, clientX: 100, clientY: 50 });
    fireEvent.pointerMove(document, { pointerId: 1, clientX: 130, clientY: 80 });
    expect(left(1)).toBe("130px");
    expect(top(1)).toBe("80px");
    fireEvent.pointerUp(document, { pointerId: 1, clientX: 130, clientY: 80 });
    expect(left(1)).toBe("130px");
    await userEvent.click(screen.getByRole("button", { name: t("organize.undo") }));
    expect(left(1)).toBe("100px");
  });

  it("an invalid quad snaps back to the last valid position on release", async () => {
    show();
    await add(photos(1));
    fireEvent.pointerDown(handle(1), { button: 0, pointerId: 1, clientX: 100, clientY: 50 });
    fireEvent.pointerMove(document, { pointerId: 1, clientX: 400, clientY: 300 }); // sağ alt köşenin ötesi
    fireEvent.pointerUp(document, { pointerId: 1, clientX: 400, clientY: 300 });
    expect(left(1)).toBe("100px");
    expect(top(1)).toBe("50px");
    await run();
    await waitFor(() => expect(scanBuild).toHaveBeenCalled());
    expect(lastBuild()[0][0].quad).toEqual(Q);
  });

  it("shows a loupe inside the photo while a handle is dragged", async () => {
    show();
    await add(photos(1));
    await waitFor(() => expect(scanSource).toHaveBeenCalled());
    await waitFor(() => expect(document.querySelector(".sc-box img")).not.toBeNull());
    fireEvent.pointerDown(handle(2), { button: 0, pointerId: 1, clientX: 340, clientY: 60 });
    fireEvent.pointerMove(document, { pointerId: 1, clientX: 345, clientY: 65 });
    const loupe = document.querySelector<HTMLElement>(".sc-loupe")!;
    expect(loupe).not.toBeNull();
    expect(parseInt(loupe.style.left)).toBeGreaterThanOrEqual(0);
    expect(parseInt(loupe.style.top)).toBeGreaterThanOrEqual(0);
    expect(parseInt(loupe.style.left) + 92).toBeLessThanOrEqual(440);
    expect(parseInt(loupe.style.top) + 92).toBeLessThanOrEqual(330);
    fireEvent.pointerUp(document, { pointerId: 1 });
    expect(document.querySelector(".sc-loupe")).toBeNull();
  });

  it("Whole photo and Automatic corners set the quad", async () => {
    show();
    await add(photos(1));
    await userEvent.click(screen.getByRole("button", { name: t("scan.fullPhoto") }));
    expect([left(1), top(1), left(3), top(3)]).toEqual(["0px", "0px", "440px", "330px"]);
    await userEvent.click(screen.getByRole("button", { name: t("scan.autoCorners") }));
    expect(left(1)).toBe("100px");
  });
});

describe("ScanSheet — panel and preview", () => {
  it("rotation buttons turn by 90 degrees", async () => {
    show();
    await add(photos(1));
    await userEvent.click(screen.getByRole("button", { name: t("organize.rotateLeft") }));
    await run();
    await waitFor(() => expect(scanBuild).toHaveBeenCalled());
    expect(lastBuild()[0][0].adjust.rotation).toBe(270);
  });

  it("sliders show signed integer values", async () => {
    show();
    await add(photos(1));
    const slider = screen.getByRole("slider", { name: t("scan.brightness") });
    expect(slider).toHaveAttribute("min", "-50"); expect(slider).toHaveAttribute("max", "50");
    fireEvent.change(slider, { target: { value: "12" } });
    expect(screen.getByText("+12")).toBeInTheDocument();
    fireEvent.change(slider, { target: { value: "-7" } });
    expect(screen.getByText("-7")).toBeInTheDocument();
  });

  it("Apply to all copies colour, brightness, contrast and shadow but not rotation or size", async () => {
    show();
    await add(photos(2));
    await userEvent.click(screen.getByRole("radio", { name: t("color.gray") }));
    fireEvent.change(screen.getByRole("slider", { name: t("scan.contrast") }), { target: { value: "20" } });
    await userEvent.click(screen.getByRole("switch", { name: t("scan.shadow") }));
    await userEvent.click(screen.getByRole("radio", { name: t("scan.a4") }));
    await userEvent.click(screen.getByRole("button", { name: t("organize.rotateRight") }));
    await userEvent.click(screen.getByRole("button", { name: t("scan.applyAll") }));
    await run();
    await waitFor(() => expect(scanBuild).toHaveBeenCalled());
    const [, second] = lastBuild()[0];
    expect(second.adjust).toEqual({ rotation: 0, color: "gray", brightness: 0, contrast: 20, shadow: false, size: "own" });
  });

  it("an older preview answer never overwrites a newer one", async () => {
    const first = deferred<ArrayBuffer>(), second = deferred<ArrayBuffer>();
    scanPreview.mockReset().mockImplementationOnce(() => first.promise).mockImplementationOnce(() => second.promise);
    show();
    await add(photos(1));
    await userEvent.click(screen.getByRole("radio", { name: t("scan.result") }));
    await waitFor(() => expect(scanPreview).toHaveBeenCalledTimes(1));
    fireEvent.change(screen.getByRole("slider", { name: t("scan.brightness") }), { target: { value: "20" } });
    await waitFor(() => expect(scanPreview).toHaveBeenCalledTimes(2));
    expect(scanPreview.mock.calls[1][2]).toMatchObject({ brightness: 20 });
    await act(async () => { second.resolve(bytes()); });
    const shown = await waitFor(() => { const img = document.querySelector<HTMLImageElement>(".sc-box img"); expect(img).not.toBeNull(); return img!.getAttribute("src"); });
    await act(async () => { first.resolve(bytes()); });
    expect(document.querySelector<HTMLImageElement>(".sc-box img")!.getAttribute("src")).toBe(shown);
  });

  it("the preview is requested with the screen size times the pixel ratio and PNG for black and white", async () => {
    const w = vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(800);
    const h = vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(500);
    const dpr = vi.spyOn(window, "devicePixelRatio", "get").mockReturnValue(2);
    try { await previewCase(); } finally { w.mockRestore(); h.mockRestore(); dpr.mockRestore(); }
  });
  const previewCase = async () => {
    show();
    await add(photos(1));
    await userEvent.click(screen.getByRole("radio", { name: t("print.mono") }));
    await userEvent.click(screen.getByRole("radio", { name: t("scan.result") }));
    await waitFor(() => expect(scanPreview).toHaveBeenCalled());
    const call = scanPreview.mock.calls[0];
    expect(call[0]).toBe(1);
    expect(call[3]).toBe(1600); // sahne 800 × 500, piksel oranı 2'ye yuvarlanmış uzun kenar
    await waitFor(() => expect(document.querySelector(".sc-box img")).not.toBeNull());
    const blob = (URL.createObjectURL as ReturnType<typeof vi.fn>).mock.calls.at(-1)![0] as Blob;
    expect(blob.type).toBe("image/png");
  };
});

describe("ScanSheet — building", () => {
  const photosAdded = async (n = 2) => { show(); await add(photos(n)); };

  it("is disabled without pages and rejects an invalid name", async () => {
    show();
    expect(screen.getByRole("button", { name: t("scan.run") })).toBeDisabled();
    await add(photos(1));
    expect(screen.getByRole("button", { name: t("scan.run") })).toBeEnabled();
    fireEvent.change(screen.getByRole("textbox", { name: t("props.name") }), { target: { value: "a/b" } });
    expect(screen.getByRole("button", { name: t("scan.run") })).toBeDisabled();
  });

  it("subscribes to progress before building, shows progress and reports the result", async () => {
    const build = deferred<Build>();
    scanBuild.mockImplementationOnce(() => build.promise);
    await photosAdded(3);
    await run();
    await waitFor(() => expect(scanBuild).toHaveBeenCalledTimes(1));
    expect(onScanProgress.mock.invocationCallOrder[0]).toBeLessThan(scanBuild.mock.invocationCallOrder[0]);
    const [pages, dir, stem, jobId] = lastBuild();
    expect(pages.map((p) => p.id)).toEqual([1, 2, 3]);
    expect([dir, stem]).toEqual(["D:\\Out", "Tarama"]);
    expect(onScanProgress.mock.calls[0][1]).toBe(jobId);
    expect(onBusy).toHaveBeenLastCalledWith(true);
    expect(screen.getByText(t("scan.progress", { k: 1, n: 3 }))).toBeInTheDocument(); // çalışılan sayfa: "Sayfa 1 / 3"
    act(() => progressCb!(2, 3));
    expect(screen.getByText(t("scan.progress", { k: 3, n: 3 }))).toBeInTheDocument();
    act(() => progressCb!(3, 3));
    expect(screen.getByText(t("scan.progress", { k: 3, n: 3 }))).toBeInTheDocument(); // n'yi aşmaz
    expect(screen.queryByRole("button", { name: t("scan.run") })).toBeNull();
    expect(document.querySelector(".sc-body")).toHaveAttribute("inert");
    expect(screen.getByRole("button", { name: t("organize.undo") })).toBeDisabled();
    await act(async () => build.resolve({ path: "D:\\Out\\Tarama.pdf" }));
    await waitFor(() => expect(onResult).toHaveBeenCalledTimes(1));
    expect(onResult).toHaveBeenCalledWith({ kind: "scan", dir: "D:\\Out", files: ["Tarama.pdf"], warnings: [] });
    expect(unlisten).toHaveBeenCalledTimes(1); // ilerleme aboneliği bırakılır
    expect(onBusy).toHaveBeenLastCalledWith(false);
    // Başarıdan sonra liste boşalır, ad varsayılana döner; Ctrl+Z sayfaları geri getirir.
    expect(items()).toHaveLength(0);
    expect(screen.getByText(t("scan.emptyTitle"))).toBeInTheDocument();
    expect(screen.getByRole("button", { name: new RegExp(t("scan.emptyTitle")) })).toHaveFocus();
    expect(screen.getByRole("textbox", { name: t("props.name") })).toHaveValue(t("scan.defaultName"));
    await userEvent.click(screen.getByRole("button", { name: t("organize.undo") }));
    expect(items()).toHaveLength(3);
  });

  it("a successful build returns the name field to the default", async () => {
    await photosAdded();
    fireEvent.change(screen.getByRole("textbox", { name: t("props.name") }), { target: { value: "Foo" } });
    await run();
    await waitFor(() => expect(onResult).toHaveBeenCalled());
    expect(screen.getByRole("textbox", { name: t("props.name") })).toHaveValue(t("scan.defaultName"));
  });

  it("after the post-build clear, undo still restores the pages and releases nothing", async () => {
    await photosAdded(2);
    await run();
    await waitFor(() => expect(items()).toHaveLength(0));
    await userEvent.click(screen.getByRole("button", { name: t("organize.undo") }));
    expect(items()).toHaveLength(2);
    expect(scanRelease).not.toHaveBeenCalled();
  });

  it("after undo of the post-build clear, a plain clear followed by an add keeps the records and the history", async () => {
    await photosAdded(2);
    await run();
    await waitFor(() => expect(items()).toHaveLength(0));
    await userEvent.click(screen.getByRole("button", { name: t("organize.undo") }));
    await userEvent.click(screen.getByRole("button", { name: t("scan.clearAll") }));
    await add(photos(1));
    expect(scanRelease).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: t("organize.undo") }));
    expect(items()).toHaveLength(0);
    expect(screen.getByRole("button", { name: t("organize.undo") })).toBeEnabled(); // eski geçmiş duruyor
  });

  it("adding photos after the post-build clear releases the old records and drops the history", async () => {
    await photosAdded(2); // kayıtlar 1, 2
    await run();
    await waitFor(() => expect(items()).toHaveLength(0));
    await add(photos(1)); // kayıt 3
    await waitFor(() => expect(scanRelease).toHaveBeenCalledWith([1, 2]));
    await userEvent.click(screen.getByRole("button", { name: t("organize.undo") })); // yalnız eklemeyi geri alır
    expect(items()).toHaveLength(0);
    expect(screen.getByRole("button", { name: t("organize.undo") })).toBeDisabled(); // eski sayfalar geri gelmez
  });

  it("the panel's Clear list button calls its handler", async () => {
    const onClear = vi.fn();
    render(<ScanPanel adjust={DEFAULT_ADJUST} onChange={vi.fn()} onSeal={vi.fn()} onApplyAll={vi.fn()} onClear={onClear} />);
    await userEvent.click(screen.getByRole("button", { name: t("scan.clearAll") }));
    expect(onClear).toHaveBeenCalledTimes(1);
  });

  it("Clear list empties the sheet, focuses the empty-state button and undo brings the pages back", async () => {
    await photosAdded();
    await userEvent.click(screen.getByRole("button", { name: t("scan.clearAll") }));
    expect(items()).toHaveLength(0);
    expect(screen.getByRole("button", { name: new RegExp(t("scan.emptyTitle")) })).toHaveFocus();
    expect(scanRelease).not.toHaveBeenCalled(); // düz temizleme kayıt bırakmaz
    await userEvent.click(screen.getByRole("button", { name: t("organize.undo") }));
    expect(items()).toHaveLength(2);
  });

  it("Cancel cancels the same job, stays silent and keeps the pages", async () => {
    const build = deferred<Build>();
    scanBuild.mockImplementationOnce(() => build.promise);
    await photosAdded();
    await run();
    await waitFor(() => expect(scanBuild).toHaveBeenCalled());
    await userEvent.click(screen.getByRole("button", { name: t("convert.cancel") }));
    expect(scanCancel).toHaveBeenCalledWith(lastBuild()[3]);
    await act(async () => build.reject(new CoreError("cancelled")));
    await waitFor(() => expect(onBusy).toHaveBeenLastCalledWith(false));
    expect(onNotice).not.toHaveBeenCalled();
    expect(onResult).not.toHaveBeenCalled();
    expect(items()).toHaveLength(2);
  });

  it("a changed photo marks its thumbnail, shows the notice and creates no result", async () => {
    scanBuild.mockResolvedValueOnce({ changed: 1 });
    await photosAdded();
    await run();
    await waitFor(() => expect(onNotice).toHaveBeenCalledWith(t("scan.changed", { name: "b.jpg" }), { kind: "error" }));
    expect(onResult).not.toHaveBeenCalled();
    expect(items()[1].querySelector(".sc-thumb")).toHaveClass("is-changed");
    expect(items()[0].querySelector(".sc-thumb")).not.toHaveClass("is-changed");
    expect(items()).toHaveLength(2); // liste korunur
  });

  it("other failures use the generic error notice", async () => {
    scanBuild.mockRejectedValueOnce(new CoreError("disk_full"));
    await photosAdded(1);
    await run();
    await waitFor(() => expect(onNotice).toHaveBeenCalledWith(t("error.disk_full"), { kind: "error" }));
  });

  it("uses the folder chosen with Change", async () => {
    await photosAdded(1);
    dialogOpen.mockResolvedValueOnce("E:\\Taramalar");
    await userEvent.click(screen.getByRole("button", { name: t("security.change") }));
    await waitFor(() => expect(screen.getByText("E:\\Taramalar")).toBeInTheDocument());
    await run();
    await waitFor(() => expect(scanBuild).toHaveBeenCalled());
    expect(lastBuild()[1]).toBe("E:\\Taramalar");
  });
});

describe("ScanSheet — closing", () => {
  it("dirty only while pages exist and changed since the last successful build", async () => {
    show();
    expect(onDirty).toHaveBeenLastCalledWith(false);
    await add(photos(1));
    expect(onDirty).toHaveBeenLastCalledWith(true);
    await run();
    await waitFor(() => expect(onResult).toHaveBeenCalled());
    expect(onDirty).toHaveBeenLastCalledWith(false); // başarıdan sonra liste boş
    await userEvent.click(screen.getByRole("button", { name: t("organize.undo") })); // sayfalar geri gelir, yeniden oluşturulmadı
    expect(onDirty).toHaveBeenLastCalledWith(true);
    fireEvent.change(screen.getByRole("slider", { name: t("scan.contrast") }), { target: { value: "5" } });
    expect(onDirty).toHaveBeenLastCalledWith(true);
  });

  it("a failed build leaves the draft dirty", async () => {
    scanBuild.mockRejectedValueOnce(new CoreError("disk_full"));
    show();
    await add(photos(1));
    await run();
    await waitFor(() => expect(onNotice).toHaveBeenCalled());
    expect(onDirty).toHaveBeenLastCalledWith(true);
  });

  it("the close button and Escape ask the app to close; nothing closes while building", async () => {
    show();
    await add(photos(1));
    await userEvent.click(screen.getByRole("button", { name: t("win.close") }));
    expect(onRequestClose).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onRequestClose).toHaveBeenCalledTimes(2);
    const build = deferred<Build>();
    scanBuild.mockImplementationOnce(() => build.promise);
    await run();
    await waitFor(() => expect(scanBuild).toHaveBeenCalled());
    expect(screen.getByRole("button", { name: t("win.close") })).toBeDisabled();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onRequestClose).toHaveBeenCalledTimes(2);
    await act(async () => build.resolve({ path: "x.pdf" }));
  });

  it("undo and redo with Ctrl+Z and Ctrl+Y", async () => {
    show();
    await add(photos(2));
    fireEvent.keyDown(document.body, { key: "z", ctrlKey: true });
    expect(items()).toHaveLength(0);
    fireEvent.keyDown(document.body, { key: "y", ctrlKey: true });
    expect(items()).toHaveLength(2);
  });

  it("a hidden sheet ignores keys and stops taking dropped paths", async () => {
    const { rerender } = show();
    await add(photos(1));
    rerender(el(true));
    expect(addRef.current).toBeNull();
    fireEvent.keyDown(document.body, { key: "Delete" });
    rerender(el(false));
    expect(items()).toHaveLength(1);
    expect(within(items()[0]).getByRole("button", { name: t("merge.remove", { name: "a.jpg" }) })).toBeInTheDocument();
  });
});

describe("ScanSheet — fix round", () => {
  const left = (n: number) => handle(n).style.left;
  const builtQuad = async (index = 0) => { await run(); await waitFor(() => expect(scanBuild).toHaveBeenCalled()); return lastBuild()[0][index].quad; };

  it("queued adds cannot pass the 200 photo limit", async () => {
    show();
    await act(async () => { addRef.current!(photos(150).map((p, i) => `${p}${i}`)); addRef.current!(photos(100).map((p, i) => `${p}x${i}`)); });
    await waitFor(() => expect(items()).toHaveLength(200), { timeout: 20000 });
    const sent = scanAdd.mock.calls.map((c) => c[0].length);
    expect([sent.reduce((a, b) => a + b, 0), Math.max(...sent)]).toEqual([200, 4]); // yalnız 200 yol gider, parçalar en çok 4
    expect(onNotice).toHaveBeenCalledWith(t("scan.limit"), { kind: "error", sub: [] });
  }, 40000);

  it("Ctrl+Z, Ctrl+Y and Delete still work while a slider or radio has focus, but not in the name field", async () => {
    show();
    await add(photos(2));
    const slider = screen.getByRole("slider", { name: t("scan.brightness") });
    fireEvent.change(slider, { target: { value: "20" } });
    slider.focus();
    fireEvent.keyDown(slider, { key: "z", ctrlKey: true });
    expect(screen.queryByText("+20")).toBeNull();
    fireEvent.keyDown(slider, { key: "y", ctrlKey: true });
    expect(screen.getByText("+20")).toBeInTheDocument();
    const radio = screen.getByRole("radio", { name: t("scan.a4") });
    fireEvent.keyDown(radio, { key: "Delete" });
    expect(items()).toHaveLength(1);
    const name = screen.getByRole("textbox", { name: t("props.name") });
    fireEvent.keyDown(name, { key: "Delete" });
    expect(items()).toHaveLength(1);
  });

  it("Delete on a focused corner handle does not remove the page", async () => {
    show();
    await add(photos(2));
    const h = handle(1);
    h.focus();
    fireEvent.keyDown(h, { key: "Delete" });
    expect(items()).toHaveLength(2);
  });

  it("keys do nothing while a modal card is open", async () => {
    const { rerender } = render(<ScanSheet settings={FIXED} addRef={addRef} hidden={false} modalOpen onBusy={onBusy} onDirty={onDirty} onRequestClose={onRequestClose} onNotice={onNotice} onResult={onResult} />);
    await add(photos(2));
    fireEvent.keyDown(document.body, { key: "Delete" });
    expect(items()).toHaveLength(2);
    fireEvent.keyDown(document.body, { key: "z", ctrlKey: true });
    expect(items()).toHaveLength(2);
    rerender(el());
    fireEvent.keyDown(document.body, { key: "Delete" });
    expect(items()).toHaveLength(1);
  });

  it("a quad that does not change adds no history step", async () => {
    scanAdd.mockResolvedValueOnce([okAdd("C:\\p\\a.jpg", null)]); // köşeler zaten tüm fotoğraf
    show();
    await add(photos(1));
    await userEvent.click(screen.getByRole("button", { name: t("scan.fullPhoto") }));
    await userEvent.click(screen.getByRole("button", { name: t("organize.undo") })); // tek adım: ekleme geri alınır
    expect(items()).toHaveLength(0);
  });

  describe("screen to image pixel mapping (4400 × 3300 photo shown in a 440 × 330 box)", () => {
    const open10 = async () => { scanAdd.mockResolvedValueOnce([big("C:\\p\\big.jpg")]); show(); await add(photos(1)); };
    it("ArrowRight moves 10 image px, Shift+ArrowRight 100", async () => {
      await open10();
      expect(left(1)).toBe("100px");
      fireEvent.keyDown(handle(1), { key: "ArrowRight" });
      expect(left(1)).toBe("101px");
      fireEvent.keyDown(handle(1), { key: "ArrowRight", shiftKey: true });
      expect(left(1)).toBe("111px");
      expect((await builtQuad())[0]).toEqual([1110, 500]);
    });
    it("a drag maps screen coordinates to image coordinates", async () => {
      await open10();
      fireEvent.pointerDown(handle(1), { button: 0, pointerId: 1, clientX: 100, clientY: 50 });
      fireEvent.pointerMove(document, { pointerId: 1, clientX: 130, clientY: 80 });
      fireEvent.pointerUp(document, { pointerId: 1 });
      expect((await builtQuad())[0]).toEqual([1300, 800]);
    });
  });

  it("an older slider drag and a newer one are separate history steps (sealed on pointer down)", async () => {
    show();
    await add(photos(1));
    const slider = screen.getByRole("slider", { name: t("scan.brightness") });
    fireEvent.change(slider, { target: { value: "5" } });
    fireEvent.pointerDown(slider);
    fireEvent.change(slider, { target: { value: "10" } });
    await userEvent.click(screen.getByRole("button", { name: t("organize.undo") }));
    expect(screen.getByText("+5")).toBeInTheDocument();
  });

  it("the preview of the previous page is not kept after switching pages, and a failed preview leaves nothing", async () => {
    show();
    await add(photos(2));
    await userEvent.click(screen.getByRole("radio", { name: t("scan.result") }));
    await waitFor(() => expect(document.querySelector(".sc-box img")).not.toBeNull());
    scanPreview.mockRejectedValue(new Error("x"));
    await userEvent.click(items()[1]);
    await waitFor(() => expect(scanPreview).toHaveBeenCalledTimes(2));
    expect(document.querySelector(".sc-box img")).toBeNull();
  });

  it("selecting another page while in Result loads that page's preview", async () => {
    show();
    await add(photos(2));
    await userEvent.click(screen.getByRole("radio", { name: t("scan.result") }));
    await waitFor(() => expect(document.querySelector(".sc-box img")).not.toBeNull());
    scanPreview.mockClear();
    await userEvent.click(items()[1]);
    await waitFor(() => expect(scanPreview).toHaveBeenCalledTimes(1));
    expect(scanPreview.mock.calls[0][0]).toBe(2);
    await waitFor(() => expect(document.querySelector(".sc-box img")).not.toBeNull());
  });

  it("a preview image stays hidden until its size is known", async () => {
    show();
    await add(photos(1));
    await userEvent.click(screen.getByRole("radio", { name: t("scan.result") }));
    await waitFor(() => expect(document.querySelector(".sc-box img")).not.toBeNull());
    expect((document.querySelector(".sc-box img") as HTMLElement).style.visibility).toBe("hidden"); // jsdom yüklemez: ölçü yok
  });

  it("a drag is dropped when the quad changes under it: a later pointer up commits nothing stale", async () => {
    show();
    await add(photos(1));
    fireEvent.pointerDown(handle(1), { button: 0, pointerId: 1, clientX: 100, clientY: 50 });
    fireEvent.pointerMove(document, { pointerId: 1, clientX: 130, clientY: 80 });
    fireEvent.click(screen.getByRole("button", { name: t("scan.fullPhoto") })); // fare basılı değilken dışarıdan değişim
    fireEvent.pointerUp(document, { pointerId: 1, clientX: 130, clientY: 80 });
    expect(left(1)).toBe("0px");
  });

  it("Escape in the middle of a drag only cancels the drag", async () => {
    show();
    await add(photos(1));
    fireEvent.pointerDown(handle(1), { button: 0, pointerId: 1, clientX: 100, clientY: 50 });
    fireEvent.pointerMove(document, { pointerId: 1, clientX: 130, clientY: 80 });
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.pointerUp(document, { pointerId: 1 });
    expect(left(1)).toBe("100px");
    expect(onRequestClose).not.toHaveBeenCalled();
  });

  it("the working copy is fetched once per page, not on every view switch, and a failure shows the generic error", async () => {
    show();
    await add(photos(1));
    await waitFor(() => expect(scanSource).toHaveBeenCalledTimes(1));
    await userEvent.click(screen.getByRole("radio", { name: t("scan.result") }));
    await userEvent.click(screen.getByRole("radio", { name: t("scan.corners") }));
    expect(scanSource).toHaveBeenCalledTimes(1);
    scanSource.mockRejectedValueOnce(new Error("x"));
    await add(photos(1), 2);
    await userEvent.click(items()[1]);
    await waitFor(() => expect(onNotice).toHaveBeenCalledWith(t("error.internal"), { kind: "error" }));
  });

  it("a loupe stays inside the photo box and takes its size from the tokens", async () => {
    const root = document.documentElement.style;
    for (const [k, v] of Object.entries({ "--sc-loupe": "92px", "--sc-loupe-gap": "18px", "--sc-loupe-edge": "6px", "--sc-loupe-zoom": "2", "--sc-loupe-bw": "3px" })) root.setProperty(k, v);
    show();
    await add(photos(1));
    await waitFor(() => expect(document.querySelector(".sc-box img")).not.toBeNull());
    fireEvent.pointerDown(handle(3), { button: 0, pointerId: 1, clientX: 360, clientY: 280 });
    fireEvent.pointerMove(document, { pointerId: 1, clientX: 362, clientY: 282 });
    const l = document.querySelector<HTMLElement>(".sc-loupe")!;
    expect(parseInt(l.style.left) + 92).toBeLessThanOrEqual(440);
    expect(parseInt(l.style.top) + 92).toBeLessThanOrEqual(330);
    expect(l.style.backgroundSize).toBe("880px 660px");
    fireEvent.pointerUp(document, { pointerId: 1 });
    for (const k of ["--sc-loupe", "--sc-loupe-gap", "--sc-loupe-edge", "--sc-loupe-zoom", "--sc-loupe-bw"]) root.removeProperty(k);
  });

  it("an older thumbnail answer never replaces a newer one", async () => {
    const first = deferred<ArrayBuffer>();
    scanThumb.mockReset().mockImplementationOnce(() => first.promise).mockImplementation(async () => bytes());
    show();
    await add(photos(1));
    await waitFor(() => expect(scanThumb).toHaveBeenCalledTimes(1));
    fireEvent.change(screen.getByRole("slider", { name: t("scan.brightness") }), { target: { value: "20" } });
    await new Promise((r) => setTimeout(r, 400)); // yeni istek ilkinin ardında sıra bekler
    const before = created.length;
    await act(async () => { first.resolve(bytes()); });
    await waitFor(() => expect(scanThumb).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(document.querySelector(".sc-thumb img")).not.toBeNull());
    expect(scanThumb.mock.calls[1][2]).toMatchObject({ brightness: 20 });
    expect(created.length - before).toBe(1); // eski yanıttan adres üretilmedi
    expect(document.querySelector(".sc-thumb img")!.getAttribute("src")).toBe(created[created.length - 1]);
  });

  it("an add that finishes after the sheet closed is released too", async () => {
    const add1 = deferred<ScanAddResult[]>();
    scanAdd.mockImplementationOnce(() => add1.promise);
    const { unmount } = show();
    await act(async () => { addRef.current!(photos(1)); });
    unmount();
    await act(async () => { add1.resolve([okAdd("C:\\p\\a.jpg")]); });
    await waitFor(() => expect(scanRelease).toHaveBeenCalledWith([1]));
  });
});
