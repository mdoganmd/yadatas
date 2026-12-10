import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CoreError, type DocInfo, type MarkView, type PageBitmap, type SavedSignature } from "../api/core";
import { setLang } from "../i18n";
import { fitRect, initialMarkState, type MarkState } from "./marks";

const bitmap: PageBitmap = { width: 1, height: 1, downscaled: false, fontSubstituted: false, data: new ImageData(new Uint8ClampedArray(4), 1, 1) };
const doc = (): DocInfo => ({ docId: 1, pageCount: 1, pages: [{ widthPt: 595, heightPt: 842 }], fileName: "x.pdf", resume: null, keys: ["k0"], renderKeys: ["k0"], signed: false, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true } });
const applyMark = vi.fn(async (_d: number, _i: number, _op: unknown) => ({ info: doc(), marks: [] as MarkView[], droppedHistory: false }));
const addImage = vi.fn(), addImageBytes = vi.fn(), listSignatures = vi.fn(), saveSignature = vi.fn(), saveSignatureFromPath = vi.fn(), deleteSignature = vi.fn(), renameSignature = vi.fn(), imagePreview = vi.fn();
const dialogOpen = vi.fn();
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: (...a: unknown[]) => dialogOpen(...a) }));
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  renderPage: async () => ({ ...bitmap }),
  setGeneration: async () => {},
  reportFirstPaint: async () => {},
  pageLinks: async () => [],
  pageText: async () => [],
  pageMarks: async () => ({ marks: [], skipped: false }),
  applyMark: (d: number, i: number, op: unknown) => applyMark(d, i, op),
  addImage: (...a: unknown[]) => addImage(...a),
  addImageBytes: (...a: unknown[]) => addImageBytes(...a),
  listSignatures: () => listSignatures(),
  saveSignature: (...a: unknown[]) => saveSignature(...a),
  saveSignatureFromPath: (...a: unknown[]) => saveSignatureFromPath(...a),
  deleteSignature: (...a: unknown[]) => deleteSignature(...a),
  renameSignature: (...a: unknown[]) => renameSignature(...a),
  imagePreview: (...a: unknown[]) => imagePreview(...a),
}));
import { Viewer } from "../viewer/Viewer";

const K = Math.round(595 * 4 / 3) / 595;
const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });
const ev = (target: EventTarget, type: string, pt: { x: number; y: number }, buttons = 0) =>
  act(() => {
    const e = new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, buttons, clientX: pt.x * K, clientY: pt.y * K });
    Object.defineProperty(e, "pointerId", { value: 1 });
    target.dispatchEvent(e);
  });
// Görsel sekmesi: 400x300 önizlemede (100,120)-(260,135) arası koyu mürekkep.
const inkPixels = () => {
  const d = new Uint8ClampedArray(400 * 300 * 4).fill(235);
  for (let y = 120; y < 135; y++) for (let x = 100; x < 260; x++) d.set([20, 30, 80, 255], (y * 400 + x) * 4);
  return d;
};
const ctx: Record<string, unknown> = { scale() {}, translate() {}, beginPath() {}, moveTo() {}, lineTo() {}, stroke() {}, putImageData() {}, fillRect() {}, drawImage() {}, getImageData: () => ({ data: inkPixels() }) };
const saved = (n: number): SavedSignature => ({ id: String(n), created: Date.UTC(2026, 10, 18), pngBase64: `S${n}`, name: null, defaultN: n });
let slot: HTMLElement;
const onToolDone = vi.fn(), onError = vi.fn(), onNotice = vi.fn();
function mount(mark: Partial<MarkState>, over: Record<string, unknown> = {}) {
  const props = { doc: doc(), zoom: 1, initialPos: null, onPosition: vi.fn(), onNotice, notified: new Set<string>(), jumpTo: null, hits: [], currentHit: null, onLink: vi.fn(), onHoverLink: vi.fn(), onZoom: vi.fn(), onLiveZoom: vi.fn(), onMarkApplied: vi.fn(), onToolDone, onError, mark: { ...initialMarkState, open: true, ...mark }, ...over };
  // İmza aracı açılışta değil, araç değişince açılır (yeniden bağlanışta pencere kendiliğinden açılmasın).
  const sig = props.mark.tool === "signature";
  const r = render(<Viewer {...props} mark={sig ? { ...props.mark, tool: "select" } : props.mark} />);
  if (sig) r.rerender(<Viewer {...props} />);
  return r;
}
async function draw(pts: { x: number; y: number }[] = [{ x: 10, y: 10 }, { x: 40, y: 30 }, { x: 80, y: 20 }]) {
  const pad = screen.getByRole("img", { name: "Buraya imzanızı çizin" });
  await ev(pad, "pointerdown", pts[0], 1);
  for (const p of pts.slice(1)) await ev(pad, "pointermove", p, 1);
  await ev(pad, "pointerup", pts[pts.length - 1]);
}
type Sent = { kind: string; mark: { kind: string; rect: { x: number; y: number; w: number; h: number }; image: number } };
const sentOps = () => applyMark.mock.calls.map((c) => c[2] as Sent);
const place = async () => { fireEvent.click(screen.getByRole("button", { name: "Yerleştir" })); await flush(); };
const clickPage = async (p: { x: number; y: number }) => { await ev(document.querySelector(".marklayer")!, "pointerdown", p); await flush(); };
const HINT = "Yerleştirmek için tıklayın · Esc ile vazgeçin";

beforeEach(() => {
  setLang("tr");
  for (const m of [applyMark, addImage, addImageBytes, listSignatures, saveSignature, saveSignatureFromPath, deleteSignature, renameSignature, imagePreview, dialogOpen, onToolDone, onError, onNotice]) m.mockClear();
  listSignatures.mockResolvedValue([]);
  renameSignature.mockResolvedValue(undefined);
  addImageBytes.mockResolvedValue({ imageId: 5, widthPt: 400, heightPt: 100 });
  saveSignature.mockResolvedValue("id1");
  deleteSignature.mockResolvedValue(undefined);
  slot = document.body.appendChild(document.createElement("div"));
  slot.className = "mark-stage";
  window.matchMedia = ((s: string) => ({ matches: false, media: s, addEventListener() {}, removeEventListener() {} })) as unknown as typeof window.matchMedia;
  vi.spyOn(window, "requestAnimationFrame").mockImplementation(() => 0);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(900);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(ctx as unknown as CanvasRenderingContext2D);
  vi.spyOn(HTMLCanvasElement.prototype, "toDataURL").mockReturnValue("data:image/png;base64,PNGDATA");
});
afterEach(() => { vi.restoreAllMocks(); slot.remove(); });

describe("signature dialog", () => {
  it("three tabs and keep checkbox unchecked by default", async () => {
    mount({ tool: "signature" });
    await flush();
    expect(screen.getAllByRole("tab").map((x) => x.textContent)).toEqual(["Çiz", "Görsel", "Saklananlar"]);
    expect(screen.getByRole("checkbox", { name: "İmzayı sakla" })).not.toBeChecked();
    expect(screen.getByRole("button", { name: "Kapat" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Yerleştir" })).toBeDisabled(); // çizim yok
  });

  it("drawn signature placed at click", async () => {
    mount({ tool: "signature" });
    await flush();
    await draw();
    await place();
    expect(addImageBytes).toHaveBeenCalledWith(1, "PNGDATA");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByText(HINT)).toBeInTheDocument();
    expect(applyMark).not.toHaveBeenCalled();
    await clickPage({ x: 300, y: 400 });
    const op = sentOps()[0];
    expect([op.kind, op.mark.kind, op.mark.image]).toEqual(["add", "signature", 5]);
    expect(op.mark.rect).toEqual({ x: 220, y: 380, w: 160, h: 40 }); // 400x100 -> en çok 160 pt geniş, tıklanan yer merkez
    expect(onToolDone).toHaveBeenCalledTimes(1);
    expect(saveSignature).not.toHaveBeenCalled();
  });

  it("ink colour blue applied to drawn signature", async () => {
    document.documentElement.style.setProperty("--sig-ink-black", "#1d222c");
    document.documentElement.style.setProperty("--sig-ink-blue", "#2a60e6");
    mount({ tool: "signature" });
    await flush();
    fireEvent.click(screen.getByRole("radio", { name: "Mavi" }));
    await draw();
    await place();
    expect(ctx.strokeStyle).toBe("rgb(42,96,230)");
  });

  it("saved list deletes", async () => {
    listSignatures.mockResolvedValue([saved(1), saved(2)]);
    mount({ tool: "signature" });
    await flush();
    fireEvent.click(screen.getByRole("tab", { name: "Saklananlar" }));
    const list = screen.getByRole("listbox", { name: "Saklananlar" });
    expect(within(list).getAllByRole("option")).toHaveLength(2);
    fireEvent.click(within(within(list).getAllByRole("option")[0]).getByRole("button", { name: "Sil" }));
    fireEvent.click(within(screen.getByText("İmza silinsin mi?").parentElement!).getByRole("button", { name: "Sil" }));
    await flush();
    expect(deleteSignature).toHaveBeenCalledWith("1");
    expect(within(list).getAllByRole("option")).toHaveLength(1);
  });

  const openSaved = async (list: SavedSignature[]) => {
    listSignatures.mockResolvedValue(list);
    mount({ tool: "signature" });
    await flush();
    fireEvent.click(screen.getByRole("tab", { name: "Saklananlar" }));
  };
  it("saved row shows the name first, then the date; pencil edits and Enter saves", async () => {
    await openSaved([saved(1), { ...saved(2), name: "Ayşe" }]);
    const rows = screen.getAllByRole("option");
    expect(rows[0].textContent).toMatch(/^İmza 1.*2026/);
    expect(rows[1].textContent).toMatch(/^Ayşe.*2026/);
    fireEvent.click(within(rows[0]).getByRole("button", { name: "Adı değiştir" }));
    const inp = screen.getByRole("textbox", { name: "İmza adı" });
    expect(inp).toHaveAttribute("maxlength", "40");
    fireEvent.change(inp, { target: { value: "  Resmi imza " } });
    fireEvent.keyDown(inp, { key: "Enter" });
    await flush();
    expect(renameSignature).toHaveBeenCalledWith("1", "Resmi imza");
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.getAllByRole("option")[0].textContent).toMatch(/^Resmi imza/);
  });
  it("Escape while renaming cancels without closing the dialog; empty name reverts; blur saves", async () => {
    await openSaved([saved(1)]);
    fireEvent.click(screen.getByRole("button", { name: "Adı değiştir" }));
    let inp = screen.getByRole("textbox", { name: "İmza adı" });
    fireEvent.change(inp, { target: { value: "Yeni" } });
    fireEvent.keyDown(inp, { key: "Escape" });
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    expect(renameSignature).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Adı değiştir" }));
    inp = screen.getByRole("textbox", { name: "İmza adı" });
    fireEvent.change(inp, { target: { value: "   " } });
    fireEvent.keyDown(inp, { key: "Enter" });
    expect(renameSignature).not.toHaveBeenCalled();
    expect(screen.getByText("İmza 1")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Adı değiştir" }));
    fireEvent.change(screen.getByRole("textbox", { name: "İmza adı" }), { target: { value: "Blur" } });
    fireEvent.blur(screen.getByRole("textbox", { name: "İmza adı" }));
    await flush();
    expect(renameSignature).toHaveBeenCalledWith("1", "Blur");
  });
  it("focus returns to the pencil after Enter and after Esc; control characters are stripped", async () => {
    await openSaved([saved(1)]);
    fireEvent.click(screen.getByRole("button", { name: "Adı değiştir" }));
    fireEvent.change(screen.getByRole("textbox", { name: "İmza adı" }), { target: { value: "A	B" } });
    fireEvent.keyDown(screen.getByRole("textbox", { name: "İmza adı" }), { key: "Enter" });
    await flush();
    expect(renameSignature).toHaveBeenCalledWith("1", "AB");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Adı değiştir" }));
    (document.activeElement as HTMLElement).blur();
    fireEvent.click(screen.getByRole("button", { name: "Adı değiştir" }));
    fireEvent.keyDown(screen.getByRole("textbox", { name: "İmza adı" }), { key: "Escape" });
    await flush();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Adı değiştir" }));
  });
  it("a broken entry can be renamed and keeps its warning", async () => {
    await openSaved([{ id: "9", created: 0, pngBase64: null, broken: true, name: null, defaultN: 1 }]);
    expect(screen.getByText("İmza açılamadı")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Adı değiştir" }));
    fireEvent.change(screen.getByRole("textbox", { name: "İmza adı" }), { target: { value: "Eski" } });
    fireEvent.keyDown(screen.getByRole("textbox", { name: "İmza adı" }), { key: "Enter" });
    await flush();
    expect(renameSignature).toHaveBeenCalledWith("9", "Eski");
    expect(screen.getByText("İmza açılamadı")).toBeInTheDocument();
  });

  it("delete asks first: Vazgeç keeps, Sil deletes", async () => {
    listSignatures.mockResolvedValue([saved(1)]);
    mount({ tool: "signature" });
    await flush();
    fireEvent.click(screen.getByRole("tab", { name: "Saklananlar" }));
    fireEvent.click(screen.getByRole("button", { name: "Sil" }));
    expect(screen.getByText("İmza silinsin mi?")).toBeInTheDocument();
    expect(deleteSignature).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Vazgeç" }));
    expect(screen.queryByText("İmza silinsin mi?")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Sil" }));
    const ask = screen.getByText("İmza silinsin mi?").parentElement!;
    fireEvent.click(within(ask).getByRole("button", { name: "Sil" }));
    await flush();
    expect(deleteSignature).toHaveBeenCalledWith("1");
    expect(screen.queryAllByRole("option")).toHaveLength(0);
  });

  it("a failed list read shows the generic error, not the empty text", async () => {
    listSignatures.mockRejectedValue(new Error("x"));
    mount({ tool: "signature" });
    await flush();
    fireEvent.click(screen.getByRole("tab", { name: "Saklananlar" }));
    expect(screen.queryByText(/Henüz saklanan imza yok/)).toBeNull();
    expect(screen.getByText("Beklenmeyen bir hata oluştu.")).toBeInTheDocument();
  });

  it("a saved signature is placed from the list without saving again", async () => {
    listSignatures.mockResolvedValue([saved(1)]);
    mount({ tool: "signature" });
    await flush();
    fireEvent.click(screen.getByRole("tab", { name: "Saklananlar" }));
    fireEvent.click(screen.getByRole("option"));
    await place();
    expect(addImageBytes).toHaveBeenCalledWith(1, "S1");
    await clickPage({ x: 300, y: 400 });
    expect(sentOps()).toHaveLength(1);
    expect(saveSignature).not.toHaveBeenCalled();
  });

  it("keep=true calls saveSignature", async () => {
    mount({ tool: "signature" });
    await flush();
    fireEvent.click(screen.getByRole("checkbox", { name: "İmzayı sakla" }));
    await draw();
    await place();
    await clickPage({ x: 300, y: 400 });
    expect(applyMark).toHaveBeenCalledTimes(1);
    expect(saveSignature).toHaveBeenCalledWith("PNGDATA");
    expect(onError).not.toHaveBeenCalled();
  });

  it("store failure still places and shows sticky error", async () => {
    saveSignature.mockRejectedValue(new CoreError("signature_store_failed"));
    mount({ tool: "signature" });
    await flush();
    fireEvent.click(screen.getByRole("checkbox", { name: "İmzayı sakla" }));
    await draw();
    await place();
    await clickPage({ x: 300, y: 400 });
    expect(applyMark).toHaveBeenCalledTimes(1);
    expect(onError).toHaveBeenCalledWith("İmza belgeye eklendi ama saklanamadı.");
    expect(onToolDone).toHaveBeenCalled();
  });

  it("keep is disabled with the limit text when 3 are saved", async () => {
    listSignatures.mockResolvedValue([saved(1), saved(2), saved(3)]);
    mount({ tool: "signature" });
    await flush();
    expect(screen.getByRole("checkbox", { name: "İmzayı sakla" })).toBeDisabled();
    expect(screen.getByText("En çok 3 imza saklanabilir; birini silin.")).toBeInTheDocument();
  });

  it("broken saved entry is listed and deletable", async () => {
    listSignatures.mockResolvedValue([{ id: "9", created: 0, pngBase64: null, broken: true, name: null, defaultN: 1 }]);
    mount({ tool: "signature" });
    await flush();
    fireEvent.click(screen.getByRole("tab", { name: "Saklananlar" }));
    expect(screen.getAllByRole("option")).toHaveLength(1);
    expect(screen.getByText("İmza açılamadı")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Sil" }));
    fireEvent.click(within(screen.getByText("İmza silinsin mi?").parentElement!).getByRole("button", { name: "Sil" }));
    await flush();
    expect(deleteSignature).toHaveBeenCalledWith("9");
    expect(screen.queryAllByRole("option")).toHaveLength(0);
  });

  // Dosya seçilir, önizleme "yüklenir" (jsdom görsel yüklemez): 400x300, mürekkep çerçeveye otomatik sığdırılır.
  async function chooseFile() {
    dialogOpen.mockResolvedValue("C:\imza.png");
    imagePreview.mockResolvedValue("PREV");
    addImage.mockResolvedValue({ imageId: 8, widthPt: 300, heightPt: 100 });
    saveSignatureFromPath.mockResolvedValue("id2");
    mount({ tool: "signature" });
    await flush();
    fireEvent.click(screen.getByRole("tab", { name: "Görsel" }));
    expect(screen.getByText("PNG veya JPG dosyası seçin")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Görsel seç" }));
    await flush();
    const img = document.querySelector<HTMLImageElement>(".sig-crop-stage img")!;
    Object.defineProperty(img, "naturalWidth", { value: 400 });
    Object.defineProperty(img, "naturalHeight", { value: 300 });
    fireEvent.load(img);
    await flush();
  }
  const cropArg = () => addImage.mock.calls[0][2] as { x: number; y: number; w: number; h: number } | undefined;

  it("image tab previews the chosen file, fits the ink and places the framed part from the path", async () => {
    await chooseFile();
    expect(dialogOpen.mock.calls[0][0].filters[0].extensions).toEqual(["png", "jpg", "jpeg"]);
    expect(imagePreview).toHaveBeenCalledWith("C:\imza.png");
    fireEvent.click(screen.getByRole("checkbox", { name: "İmzayı sakla" }));
    await place();
    const crop = cropArg()!;
    expect(addImage).toHaveBeenCalledWith(1, "C:\imza.png", crop);
    // çerçeve mürekkebi (0.25-0.65 x, 0.4-0.45 y) payıyla içerir ve tüm görsel değildir
    expect(crop.x).toBeLessThan(0.25);
    expect(crop.x + crop.w).toBeGreaterThan(0.65);
    expect(crop.y).toBeLessThan(0.4);
    expect(crop.y + crop.h).toBeGreaterThan(0.45);
    expect(crop.w).toBeLessThan(1);
    await clickPage({ x: 300, y: 400 });
    expect(sentOps()[0].mark).toMatchObject({ kind: "signature", image: 8 });
    expect(saveSignatureFromPath).toHaveBeenCalledWith("C:\imza.png", crop); // saklanan da kırpılmış
  });

  it("Sıfırla places the whole image", async () => {
    await chooseFile();
    fireEvent.click(screen.getByRole("button", { name: "Sıfırla" }));
    expect(screen.getByRole("button", { name: "Sıfırla" })).toBeDisabled();
    await place();
    expect(addImage).toHaveBeenCalledWith(1, "C:\imza.png", undefined);
  });

  const drag = () => {
    const stage = document.querySelector(".sig-crop-stage")!;
    const fire = (type: string, x: number) => { const e = new MouseEvent(type, { bubbles: true, button: 0, clientX: x, clientY: 100 }); Object.defineProperty(e, "pointerId", { value: 1 }); act(() => { stage.dispatchEvent(e); }); };
    fire("pointerdown", 100); fire("pointermove", 40); fire("pointerup", 40);
  };

  it("dragging moves the framed area", async () => {
    await chooseFile();
    drag();
    await place();
    expect(cropArg()!.x).toBeGreaterThan(0.25); // sola sürüklendi: görünen alan sağa kaydı, mürekkebin başı çerçevede değil
  });

  it("Otomatik frames the ink again after dragging", async () => {
    await chooseFile();
    drag();
    fireEvent.click(screen.getByRole("button", { name: "Otomatik" }));
    await place();
    expect(cropArg()!.x).toBeLessThan(0.25);
  });

  it("Escape closes the dialog", async () => {
    mount({ tool: "signature" });
    await flush();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(onToolDone).toHaveBeenCalledTimes(1);
  });

  it("unmounting with the dialog open ends the tool (no dialog on another document)", async () => {
    const { unmount } = mount({ tool: "signature" });
    await flush();
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    unmount();
    expect(onToolDone).toHaveBeenCalledTimes(1);
  });

  it("a Viewer that mounts with the signature tool already active does not open the dialog and ends the tool", async () => {
    const props = { doc: doc(), zoom: 1, initialPos: null, onPosition: vi.fn(), onNotice, notified: new Set<string>(), jumpTo: null, hits: [], currentHit: null, onLink: vi.fn(), onHoverLink: vi.fn(), onZoom: vi.fn(), onLiveZoom: vi.fn(), onMarkApplied: vi.fn(), onToolDone, onError, mark: { ...initialMarkState, open: true, tool: "signature" as const } };
    render(<Viewer {...props} />);
    await flush();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(onToolDone).toHaveBeenCalledTimes(1);
    expect(listSignatures).not.toHaveBeenCalled();
  });

  it("after Sil, focus moves to the next saved item", async () => {
    listSignatures.mockResolvedValue([saved(1), saved(2)]);
    mount({ tool: "signature" });
    await flush();
    fireEvent.click(screen.getByRole("tab", { name: "Saklananlar" }));
    fireEvent.click(within(screen.getAllByRole("option")[0]).getByRole("button", { name: "Sil" }));
    fireEvent.click(within(screen.getByText("İmza silinsin mi?").parentElement!).getByRole("button", { name: "Sil" }));
    await flush();
    expect(document.activeElement).toBe(within(screen.getByRole("option")).getByRole("button", { name: "Sil" }));
  });

  it("Escape in a text field does not cancel the trace", async () => {
    mount({ tool: "signature" });
    await flush();
    await draw();
    await place();
    const inp = document.body.appendChild(document.createElement("input"));
    fireEvent.keyDown(inp, { key: "Escape" });
    inp.remove();
    expect(onToolDone).not.toHaveBeenCalled();
    expect(screen.getByText(HINT)).toBeInTheDocument();
  });

  it("Escape cancels the following trace", async () => {
    mount({ tool: "signature" });
    await flush();
    await draw();
    await place();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByText(HINT)).toBeNull();
    expect(onToolDone).toHaveBeenCalledTimes(1);
    expect(applyMark).not.toHaveBeenCalled();
  });

  it("Escape on the trace calls onPlaceCancel instead of onToolDone when given", async () => {
    const onPlaceCancel = vi.fn();
    mount({ tool: "signature" }, { onPlaceCancel });
    await flush();
    await draw();
    await place();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByText(HINT)).toBeNull();
    expect(onPlaceCancel).toHaveBeenCalledTimes(1);
    expect(onToolDone).not.toHaveBeenCalled();
  });
});

describe("image tool", () => {
  it("too large image shows error and adds nothing", async () => {
    dialogOpen.mockResolvedValue("C:\\big.png");
    addImage.mockRejectedValue(new CoreError("image_too_large"));
    mount({ tool: "image" });
    await flush();
    expect(onError).toHaveBeenCalledWith("Görsel çok büyük (en çok 100 MB).");
    expect(applyMark).not.toHaveBeenCalled();
    expect(onToolDone).toHaveBeenCalledTimes(1);
  });

  it("an unreadable image shows its own error", async () => {
    dialogOpen.mockResolvedValue("C:\\x.png");
    addImage.mockRejectedValue(new CoreError("image_invalid"));
    mount({ tool: "image" });
    await flush();
    expect(onError).toHaveBeenCalledWith("Görsel açılamadı.");
  });

  it("a cancelled picker adds nothing and returns to Select", async () => {
    dialogOpen.mockResolvedValue(null);
    mount({ tool: "image" });
    await flush();
    expect(addImage).not.toHaveBeenCalled();
    expect(onToolDone).toHaveBeenCalledTimes(1);
  });

  it("image placed centred and fits page", async () => {
    dialogOpen.mockResolvedValue("C:\\foto.jpg");
    addImage.mockResolvedValue({ imageId: 7, widthPt: 2000, heightPt: 1000 });
    mount({ tool: "image" });
    await flush();
    const r = sentOps()[0].mark.rect;
    expect(sentOps()[0].mark).toMatchObject({ kind: "image", image: 7 });
    expect(r.x).toBe(0);
    expect(r.w).toBeCloseTo(595);
    expect(r.h).toBeCloseTo(297.5); // oran korunur
    expect(r.y).toBeGreaterThanOrEqual(0);
    expect(r.y + r.h).toBeLessThanOrEqual(842);
    expect(onToolDone).toHaveBeenCalledTimes(1);
  });
});

describe("fitRect", () => {
  it("fits the signature box 160 x 80 keeping the aspect", () => {
    expect(fitRect({ w: 400, h: 100 }, { widthPt: 595, heightPt: 842 }, { x: 300, y: 400 }, 160, 80)).toMatchObject({ w: 160, h: 40 });
    expect(fitRect({ w: 100, h: 200 }, { widthPt: 595, heightPt: 842 }, { x: 300, y: 400 }, 160, 80)).toMatchObject({ w: 40, h: 80 });
  });
  const page = { widthPt: 595, heightPt: 842 };
  it("never upscales and centres on the point", () => expect(fitRect({ w: 200, h: 100 }, page, { x: 300, y: 400 })).toEqual({ x: 200, y: 350, w: 200, h: 100 }));
  it("scales down to the page and stays inside it", () => {
    expect(fitRect({ w: 1190, h: 400 }, page, { x: 0, y: 0 })).toEqual({ x: 0, y: 0, w: 595, h: 200 });
    expect(fitRect({ w: 100, h: 100 }, page, { x: 590, y: 840 })).toEqual({ x: 495, y: 742, w: 100, h: 100 });
  });
});
