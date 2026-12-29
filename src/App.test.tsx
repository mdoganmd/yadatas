import { readFileSync } from "node:fs";
import { EditorView } from "@codemirror/view";
import { act, fireEvent, render as renderView, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { CoreError, DEFAULT_SETTINGS, type DocInfo, type DraftOp, type DraftResult, type DraftView, type EraseResult, type SaveResult, type PageLink, type SearchHit, type RecentDoc, type Settings, type StartupResult } from "./api/core";
import { setLang, t } from "./i18n";
import { Icon } from "./icons/Icon";
import { applyLightSurface, syncWindowBackdrop } from "./settings/theme";
import { layoutPages, pageGapDevicePx, scrollTopFor } from "./viewer/layout";
import { registerFlush, SETTLE_LIMIT_MS, trackEdit } from "./viewer/editEpoch";
import { CACHE_BUDGET_BYTES, LruCache } from "./viewer/cache";

let onOpenPath: () => void = () => {};
const windowEvents = new Map<string, (event: { payload: unknown }) => void>();
let windowLabel = "main";
const listenWindow = vi.fn(async (name: string, cb: (event: { payload: unknown }) => void) => {
  windowEvents.set(name, cb);
  if (name === "open-path") onOpenPath = () => cb({ payload: null });
  return () => { if (windowEvents.get(name) === cb) windowEvents.delete(name); };
});
const emitWindow = (name: string, payload?: unknown) => act(async () => { windowEvents.get(name)?.({ payload }); });
let dropHandler: (e: { payload: { type: string; paths: string[] } }) => void = () => {};
let resolveBig: () => void = () => {};
const mk = (docId: number, fileName: string, pageCount = 3): DocInfo => ({
  docId, pageCount, pages: Array.from({ length: pageCount }, () => ({ widthPt: 595, heightPt: 842 })), fileName, resume: null, keys: Array.from({ length: pageCount }, (_, i) => `k${i}`), renderKeys: Array.from({ length: pageCount }, (_, i) => `k${i}`), signed: false, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true },
});
let gateDoc1: Promise<void> | null = null; // doc 1 çizimini bekletir
const downAfterFirst = new Set<number>(); // bu belgelerin ilk çizimi yazı tipi bayraklı, sonrakiler küçültülmüş gelir
const screenRenderCount = new Map<number, number>();
let screenBitmapSize = { width: 1, height: 1 };
const draft = { page: 0, id: 7, fill: "white", rect: { x: 20, y: 30, w: 60, h: 25 } } satisfies DraftView;
const readDrafts = vi.fn<(_id: number) => Promise<DraftView[]>>();
const findText = vi.fn<typeof import("./api/core").findText>();
const applyDraft = vi.fn<(_id: number, _op: DraftOp) => Promise<DraftResult>>();
const erase = vi.fn<(_id: number) => Promise<EraseResult>>();
const fontDocs = new Set<number>(); // bu belgelerin görüntüleri yazı tipi değiştirildi bayrağıyla gelir
const slow: Array<() => void> = [];
let rejectSlow: () => void = () => {};
const docs: Record<string, DocInfo> = {};
const table: Record<string, () => Promise<DocInfo>> = {
  "a.pdf": async () => docs.a,
  "b.pdf": async () => docs.b,
  "A.pdf": async () => docs.a, // Rust tekilleştirmesinin taklidi: aynı belge
  "big.pdf": () => new Promise((res) => { resolveBig = () => res(mk(9, "big.pdf")); }),
  "s.pdf": () => new Promise((res) => { slow.push(() => res(docs.a)); }),
  "slowbad.pdf": () => new Promise((_res, rej) => { rejectSlow = () => rej(new CoreError("corrupt")); }),
  "bad.pdf": async () => { throw new CoreError("corrupt"); },
  "locked.pdf": async () => { throw new CoreError("locked"); },
  "other-window.pdf": async () => { throw new CoreError("open_in_other_window"); },
  "d.udf": async () => docs.u,
  "zero.pdf": async () => docs.zero,
  "r.pdf": async () => docs.r,
  "long.pdf": async () => docs.long,
};
const gates: Record<string, () => Promise<void>> = {};
const mdOpenImpl = async (p: string) => ({ path: p, fileName: p.split(/[\\/]/).pop()!, text: "# merhaba", encoding: "utf8" as const, lineEnding: "lf" as const, stamp: { size: 9, mtimeMs: 1 } });
const mdOpenMock = vi.fn(mdOpenImpl);
const openDocumentMock = async (p: string, pw?: string): Promise<DocInfo> => {
  if (/^enc\d*\.pdf$/.test(p)) {
    if (!pw) throw new CoreError("needs_password");
    if (pw && gates[pw]) await gates[pw]();
    if (pw === "test123") return mk(4, p);
    if (pw === "corrupt") throw new CoreError("corrupt");
    if (pw === "other") throw new CoreError("open_in_other_window");
    throw new CoreError("wrong_password");
  }
  if (/^m\d+\.pdf$/.test(p)) return mk(100 + Number(p.slice(1, -4)), p);
  return table[p]();
};
const takeStartupDocument = vi.fn(async (): Promise<StartupResult | null> => null);
const takePendingPaths = vi.fn(async (): Promise<string[]> => []);
const closeDocument = vi.fn(async (_id: number) => {});
const recoveryDiscardOpen = vi.fn(async () => {});
const recoveryList = vi.fn<() => Promise<import("./api/core").RecoveryItemDto[]>>();
const recoveryOpen = vi.fn<(id: string, password?: string) => Promise<import("./api/core").RecoveryOpenDto>>();
const recoveryDelete = vi.fn<(id: string) => Promise<void>>();
const recoveryWrite = vi.fn<typeof import("./api/core").recoveryWrite>();
const listSignatures = vi.fn(async () => []);
const updatePosition = vi.fn(async (..._a: (number | boolean)[]) => {});
let storedSettings: Settings;
const updateTakeNotes = vi.fn(async (): Promise<string | null> => null);
const updateNotesShown = vi.fn(async () => {});
const updateSettings = vi.fn(async (patch: Partial<Settings>) => {
  storedSettings = { ...storedSettings, ...patch };
  return storedSettings;
});
function render(ui: React.ReactElement<{ initialSettings?: Settings }>) {
  storedSettings = ui.props.initialSettings ?? DEFAULT_SETTINGS;
  return renderView(ui);
}
const getSettings = vi.fn<() => Promise<Settings>>();
const newWindow = vi.fn<() => Promise<void>>();
const windowClosing = vi.fn<() => Promise<void>>();
const windowOpen = vi.fn<() => Promise<void>>();
const setWindowBackdrop = vi.fn<typeof import("./api/core").setWindowBackdrop>();
const searchPages = vi.fn(async (..._a: unknown[]): Promise<SearchHit[]> => []);
const readingFocus = vi.fn(async (_docId: number | null, _index: number) => {});
const hasScannedPagesMock = vi.fn<typeof import("./api/core").hasScannedPages>();
const runOcrMock = vi.fn<typeof import("./api/core").runOcr>();
const cancelOcrMock = vi.fn<typeof import("./api/core").cancelOcr>();
const LINKS: PageLink[] = [
  { rect: { x: 72, y: 100, w: 200, h: 20 }, page: null, uri: "https://example.com/" },
  { rect: { x: 72, y: 180, w: 200, h: 20 }, page: 1, uri: null },
];
const pageLinks = vi.fn(async (_d: number, i: number): Promise<PageLink[]> => (i === 0 ? LINKS : []));
const openExternal = vi.fn(async (_u: string) => {});
const getPageInfo = vi.fn<typeof import("./api/core").getPageInfo>();
const clearPageInfoPreview = vi.fn<typeof import("./api/core").clearPageInfoPreview>();
const previewPageInfo = vi.fn<typeof import("./api/core").previewPageInfo>();
const undoPages = vi.fn(async (_id: number): Promise<DocInfo | null> => null);
const docPropsMock = vi.fn(async () => ({ fileName: "a.pdf", path: "D:\\x\\a.pdf", folder: "D:\\x", fileSize: 1024, title: "Başlık A", author: null, subject: null, keywords: null, creator: null, producer: null, created: null, modified: null, pdfVersion: "1.7", encrypted: false, signed: false, canPrint: true, canCopy: true, canAnnotate: true, canModify: true, canFillForms: true }));
const editLinesMock = vi.fn<typeof import("./api/core").editLines>();
const editLineMock = vi.fn<typeof import("./api/core").editLine>();
const applyMarkMock = vi.fn(async (_d: number, _i: number, _op: unknown): Promise<import("./api/core").ApplyMarkResult> => ({ info: { ...docs.a, canUndo: true, keys: ["k0m", "k1", "k2"], renderKeys: ["k0m", "k1", "k2"] }, marks: [], droppedHistory: false }));
const redoPages = vi.fn(async (_id: number): Promise<DocInfo | null> => null);
const saveDocument = vi.fn<typeof import("./api/core").saveDocument>();
const fileStatus = vi.fn(async (_id: number): Promise<"same" | "changed" | "missing"> => "same");
const reloadDocument = vi.fn(async (_id: number): Promise<DocInfo> => docs.a);
let finishPrint: (r: import("./api/core").PrintResult) => void;
let finishCancel: () => void;
const cancelPrintMock = vi.fn(() => new Promise<void>((r) => { finishCancel = r; }));
const printMock = vi.fn(() => new Promise<import("./api/core").PrintResult>((r) => { finishPrint = r; }));
const listPrinters = vi.fn(async () => ({ printers: ["PDF"], default: "PDF" }));
const toolsModule = vi.hoisted(() => ({ loaded: false }));
vi.mock("./shell/ToolsMenu", async (orig) => {
  toolsModule.loaded = true;
  return orig<typeof import("./shell/ToolsMenu")>();
});
const splitPdf = vi.fn<typeof import("./api/core").splitPdf>();
const mergePdfs = vi.fn<typeof import("./api/core").mergePdfs>();
const batchOfficeMock = vi.fn<typeof import("./api/core").batchOfficePdf>();
const extractPages = vi.fn<typeof import("./api/core").extractPages>();
const listRecent = vi.fn(async (): Promise<RecentDoc[]> => []);
let scanNextId = 1;
const scanQuad: import("./api/core").ScanQuad = [[100, 50], [340, 60], [360, 280], [80, 270]];
const scanAddMock = vi.fn(async (paths: string[]): Promise<import("./api/core").ScanAddResult[]> => paths.map((path) => /\.(jpe?g|png|heic)$/i.test(path)
  ? { path, ok: true, id: scanNextId++, quad: scanQuad, autoQuad: scanQuad, w: 440, h: 330 } : { path, ok: false, error: "unsupported" }));
const scanReleaseMock = vi.fn(async (_ids: number[]) => {});
const scanBuildMock = vi.fn<typeof import("./api/core").scanBuild>();
vi.mock("./api/core", async (orig) => ({
  ...(await orig<typeof import("./api/core")>()),
  batchOfficePdf: (...a: Parameters<typeof batchOfficeMock>) => batchOfficeMock(...a),
  updateTakeNotes: () => updateTakeNotes(),
  updateNotesShown: () => updateNotesShown(),
  onBatchOfficeProgress: async () => () => {},
  officeApps: async () => ({ word: true, excel: true, powerpoint: true }),
  scanAdd: (paths: string[]) => scanAddMock(paths),
  scanSource: async () => new ArrayBuffer(8),
  scanThumb: async () => new ArrayBuffer(8),
  scanPreview: async () => new ArrayBuffer(8),
  scanRelease: (ids: number[]) => scanReleaseMock(ids),
  scanBuild: (...a: Parameters<typeof scanBuildMock>) => scanBuildMock(...a),
  onScanProgress: async () => () => {},
  listPrinters: () => listPrinters(),
  printerCaps: async () => ({ color: true, duplex: true, papers: [{ id: 9, name: "A4", widthMm: 210, heightMm: 297 }], current: { color: "color", duplex: "simplex", paper: 9 } }),
  printerPaper: async () => ({ widthPt: 595, heightPt: 842, printable: { x: 0, y: 0, w: 595, h: 842 } }),
  onPrintProgress: async () => () => {},
  printDocument: () => printMock(), cancelPrint: () => cancelPrintMock(),
  openDocument: (p: string, pw?: string) => openDocumentMock(p, pw),
  mdOpen: (p: string) => mdOpenMock(p),
  mdRender: async (text: string) => ({ html: `<p>${text}</p>`, headings: [], images: [], webImages: 0, failedImages: 0 }),
  fileStatus: (id: number) => fileStatus(id),
  reloadDocument: (id: number) => reloadDocument(id),
  closeDocument: (id: number) => closeDocument(id),
  recoveryDiscardOpen: () => recoveryDiscardOpen(),
  recoveryList: () => recoveryList(),
  recoveryOpen: (id: string, pw?: string) => recoveryOpen(id, pw),
  recoveryDelete: (id: string) => recoveryDelete(id),
  recoveryWrite: (...args: Parameters<typeof recoveryWrite>) => recoveryWrite(...args),
  listSignatures: () => listSignatures(),
  openWorkspace: async () => ({ ...mk(50, "w.pdf", 2) }),
  probeImages: async (paths: string[]) => paths.map((path) => path.endsWith(".jpg")
    ? { path, kind: "jpeg", width: 4, height: 3, frames: 1, bytes: 1024 }
    : { path, code: "image_unsupported" }),
  addSource: async () => ({ source: 1, pages: [{ widthPt: 595, heightPt: 842 }], fileName: "y.pdf" }),
  takeStartupDocument: () => takeStartupDocument(),
  takePendingPaths: () => takePendingPaths(),
  updatePosition: (...a: (number | boolean)[]) => updatePosition(...a),
  updateSettings: (patch: Partial<Settings>) => updateSettings(patch),
  getSettings: () => getSettings(),
  newWindow: () => newWindow(),
  windowClosing: () => windowClosing(),
  windowOpen: () => windowOpen(),
  onUpdateClose: async (cb: (id: number) => void) => { updateCloseHandler = cb; return () => {}; },
  updateCloseBegin: (id: number) => updateCloseBegin(id),
  windowBusy: (busy: boolean) => windowBusy(busy),
  updateCloseRefused: () => updateCloseRefused(),
  setWindowBackdrop: (...args: Parameters<typeof setWindowBackdrop>) => setWindowBackdrop(...args),
  clearHistory: async () => {},
  mergePdfs: (...a: Parameters<typeof mergePdfs>) => mergePdfs(...a),
  splitPdf: (...a: Parameters<typeof splitPdf>) => splitPdf(...a),
  extractPages: (...a: Parameters<typeof extractPages>) => extractPages(...a),
  listRecent: () => listRecent(),
  searchPages: (...a: unknown[]) => searchPages(...a),
  readingFocus: (docId: number | null, index: number) => readingFocus(docId, index),
  hasScannedPages: (...a: Parameters<typeof hasScannedPagesMock>) => hasScannedPagesMock(...a),
  runOcr: (...a: Parameters<typeof runOcrMock>) => runOcrMock(...a),
  cancelOcr: (...a: Parameters<typeof cancelOcrMock>) => cancelOcrMock(...a),
  pageLinks: (d: number, i: number) => pageLinks(d, i),
  openExternal: (u: string) => openExternal(u),
  getPageInfo: (id: number) => getPageInfo(id),
  clearPageInfoPreview: (...args: Parameters<typeof clearPageInfoPreview>) => clearPageInfoPreview(...args),
  previewPageInfo: (...args: Parameters<typeof previewPageInfo>) => previewPageInfo(...args),
  undoPages: (id: number) => undoPages(id),
  drafts: (id: number) => readDrafts(id),
  findText: (...args: Parameters<typeof findText>) => findText(...args),
  applyDraft: (id: number, op: DraftOp) => applyDraft(id, op),
  erase: (...args: Parameters<typeof erase>) => erase(...args),
  editLines: (...args: Parameters<typeof editLinesMock>) => editLinesMock(...args),
  editLine: (...args: Parameters<typeof editLineMock>) => editLineMock(...args),
  applyMark: (d: number, i: number, op: unknown) => applyMarkMock(d, i, op),
  pageMarks: async () => ({ marks: [], skipped: false }),
  saveDocument: (...args: Parameters<typeof saveDocument>) => saveDocument(...args),
  redoPages: (id: number) => redoPages(id),
  setGeneration: async () => {},
  documentProperties: () => docPropsMock(),
  documentFonts: async () => [],
  renderRef: () => new Promise(() => {}),
  renderPage: async (d: number, _index: number, _scale: number, _generation: number, screen = false) => {
    const k = screenRenderCount.get(d) ?? 0;
    if (screen) screenRenderCount.set(d, k + 1);
    if (d === 1 && gateDoc1) await gateDoc1;
    const later = downAfterFirst.has(d) && k > 0;
    return { ...screenBitmapSize, downscaled: later, fontSubstituted: later ? false : fontDocs.has(d), data: new ImageData(new Uint8ClampedArray(4), 1, 1) };
  },
  reportFirstPaint: async () => {},
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () => ({
    label: windowLabel,
    listen: listenWindow,
  }),
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: async (cb: typeof dropHandler) => { dropHandler = cb; return () => {}; } }),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(), save: vi.fn(async () => null) }));
let closeHandler: (e: { preventDefault(): void }) => void = () => {};
let updateCloseHandler: (id: number) => void = () => {};
const updateCloseBegin = vi.fn(async (_id: number) => true);
const windowBusy = vi.fn(async (_busy: boolean) => {});
const updateCloseRefused = vi.fn(async () => {});
const destroyWindow = vi.fn();
const closeWindow = vi.fn();
const setFullscreen = vi.fn(async (_b: boolean) => {});
const isFullscreen = vi.fn(async () => false);
let resizeHandler: () => void = () => {};
const offResize = vi.fn();
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ setFullscreen, isFullscreen, onResized: async (cb: () => void) => { resizeHandler = cb; return offResize; }, onCloseRequested: async (cb: typeof closeHandler) => { closeHandler = cb; return () => {}; }, destroy: () => destroyWindow(), minimize: () => {}, toggleMaximize: () => {}, close: () => closeWindow() }),
}));

// Tembel yüklenen pencereler önceden içe aktarılır: ilk açılışın derleme maliyeti testin içinde ödenmesin.
beforeAll(async () => { await Promise.all([import("./organize/OrganizeSheet"), import("./tools/MergeSheet"), import("./tools/SplitSheet"), import("./scan/ScanSheet")]); }, 60000);

import App, { POSITION_SAVE_MS, FILE_CHECK_MS } from "./App";
import { READ_NOTE_MS } from "./ocr/useOcr";
import { open as pickDialog, save as pickSave } from "@tauri-apps/plugin-dialog";
import { NOTICE_MS } from "./shell/NoticeBar";
import { SEARCH_DEBOUNCE_MS } from "./search/search";

const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });
const noticeBar = () => within(document.querySelector<HTMLElement>(".nb-wrap")!);
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
}
const open = async (name: string) => {
  takePendingPaths.mockResolvedValueOnce([`${name}.pdf`]);
  await act(async () => onOpenPath());
  await flush();
};

beforeEach(() => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  setFullscreen.mockReset(); setFullscreen.mockResolvedValue(); isFullscreen.mockReset(); isFullscreen.mockResolvedValue(false); offResize.mockClear();
  docs.a = mk(1, "a.pdf"); docs.b = mk(2, "b.pdf"); docs.zero = mk(7, "zero.pdf", 0); docs.long = mk(8, "long.pdf", 1000);
  docs.u = { ...mk(20, "d.udf"), udf: { signed: true, signRead: true, signers: [{ name: "Ayşe Örnek", issuer: "Örnek Sertifika", signedAt: null }], verifyCode: "AB12CD34", incomplete: false } };
  docs.r = { ...docs.a, docId: 5, fileName: "r.pdf", resume: { page: 2, zoom: 1.5, offsetFrac: 0.5, book: false } };
  fontDocs.clear(); downAfterFirst.clear(); screenRenderCount.clear(); gateDoc1 = null;
  screenBitmapSize = { width: 1, height: 1 };
  fileStatus.mockReset(); fileStatus.mockResolvedValue("same");
  reloadDocument.mockReset(); reloadDocument.mockImplementation(async () => docs.a);
  closeDocument.mockClear(); listSignatures.mockClear();
  updatePosition.mockClear();
  updateSettings.mockClear();
  getSettings.mockReset(); getSettings.mockRejectedValue(new CoreError("internal"));
  newWindow.mockReset(); newWindow.mockResolvedValue();
  windowClosing.mockReset(); windowClosing.mockResolvedValue();
  windowOpen.mockReset(); windowOpen.mockResolvedValue();
  windowLabel = "main"; windowEvents.clear(); listenWindow.mockClear();
  listRecent.mockReset();
  listRecent.mockResolvedValue([]);
  takeStartupDocument.mockReset();
  takeStartupDocument.mockResolvedValue(null);
  takePendingPaths.mockReset();
  takePendingPaths.mockResolvedValue([]);
  openExternal.mockClear();
  undoPages.mockReset(); undoPages.mockResolvedValue(null); applyMarkMock.mockClear(); docPropsMock.mockClear();
  redoPages.mockReset(); redoPages.mockResolvedValue(null);
  readDrafts.mockReset(); readDrafts.mockResolvedValue([]);
  findText.mockReset();
  applyDraft.mockReset(); erase.mockReset();
  mergePdfs.mockReset(); mergePdfs.mockResolvedValue({ fileName: "m.pdf", warnings: [] });
  splitPdf.mockReset(); extractPages.mockReset();
  saveDocument.mockReset(); saveDocument.mockImplementation(async (id) => ({ doc: { ...docs.a, docId: id }, historyCleared: false, warnings: [], redactionVerified: false }));
  destroyWindow.mockClear(); closeWindow.mockClear(); recoveryDiscardOpen.mockReset().mockResolvedValue(undefined);
  cancelPrintMock.mockClear();
  recoveryWrite.mockReset().mockResolvedValue("written");
  recoveryList.mockReset().mockResolvedValue([]);
  recoveryOpen.mockReset();
  recoveryDelete.mockReset().mockResolvedValue(undefined);
  vi.mocked(pickSave).mockReset().mockResolvedValue(null);
  vi.mocked(pickDialog).mockReset();
  searchPages.mockReset();
  searchPages.mockResolvedValue([]);
  hasScannedPagesMock.mockReset().mockResolvedValue(false);
  readingFocus.mockClear();
  runOcrMock.mockReset(); cancelOcrMock.mockReset().mockResolvedValue(undefined);
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(900);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); setLang("tr"); delete document.documentElement.dataset.theme; });

it("opens batch compression from the tool before Converter", async () => {
  render(<App initialSettings={DEFAULT_SETTINGS} />);
  const converter = await screen.findByRole("button", { name: "Dönüştür" });
  const compress = screen.getByRole("button", { name: "Sıkıştır" });
  expect(compress.nextElementSibling).toBe(converter);
  fireEvent.click(compress);
  expect(await screen.findByRole("dialog", { name: "Toplu sıkıştır" })).toBeVisible();
});

describe("startup recovery", () => {
  const original = "D:\\Belgeler\\Projeler\\r.pdf";
  const editedAt = new Date(2026, 10, 27, 14, 32).getTime();
  const row = { kind: "pdf" as const, id: "r", fileName: "r.pdf", folder: "D:\\Belgeler\\Projeler", original, editedAt, encrypted: false, broken: false };
  const other = { ...row, id: "other", fileName: "other.pdf" };
  const title = "Kaydedilmemiş belgeler bulundu";
  const card = () => screen.findByRole("alertdialog", { name: title });
  const clickIn = async (name: string) => fireEvent.click(within(await card()).getByRole("button", { name }));
  const tick = () => act(async () => { await vi.advanceTimersByTimeAsync(50); });
  const start = (...rows: typeof row[]) => {
    recoveryList.mockResolvedValue(rows);
    render(<App initialSettings={DEFAULT_SETTINGS} />);
  };
  const recover = (external: "same" | "missing" | "changed" = "same") => {
    recoveryOpen.mockResolvedValue({ doc: docs.r, path: original, external, resumePage: 3 });
    return clickIn("Kurtar: r.pdf");
  };

  it("lists copies after the first paint with recovery off and focuses the first Recover action", async () => {
    start(row, { ...other, encrypted: true });
    expect(recoveryList).not.toHaveBeenCalled();
    const dialog = await card();
    expect(within(dialog).getAllByText(row.folder.slice(3))).toHaveLength(2);
    expect(within(dialog).getByText("Şifreli")).toBeInTheDocument();
    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Kurtar: r.pdf" })).toHaveFocus());
  });

  it("lists an unknown broken copy with only Delete", async () => {
    start({ ...row, broken: true, fileName: "", folder: "", original: "" });
    const dialog = await card();
    expect(within(dialog).getByText("Adı bilinmeyen belge")).toBeInTheDocument();
    expect(within(dialog).getByText("Açılamadı")).toBeInTheDocument();
    expect(within(dialog).queryByRole("button", { name: /^Kurtar/ })).toBeNull();
    await clickIn("Sil: Adı bilinmeyen belge");
    await waitFor(() => expect(screen.queryByRole("alertdialog", { name: title })).toBeNull());
    expect(recoveryDelete).toHaveBeenCalledWith(row.id);
  });

  it("lists broken copies last in stable order and names each row action", async () => {
    start({ ...row, id: "unknown", fileName: "", broken: true }, other,
      { ...row, id: "damaged", fileName: "hasar.pdf", broken: true }, row);
    const items = within(await card()).getAllByRole("listitem");
    const actions = [
      ["Sil: other.pdf", "Kurtar: other.pdf"],
      ["Sil: r.pdf", "Kurtar: r.pdf"],
      ["Sil: Adı bilinmeyen belge"],
      ["Sil: hasar.pdf"],
    ];
    expect(items).toHaveLength(actions.length);
    items.forEach((item, index) => {
      const buttons = within(item).getAllByRole("button");
      expect(buttons).toHaveLength(actions[index].length);
      buttons.forEach((button, action) => expect(button).toHaveAccessibleName(actions[index][action]));
    });
  });

  it("keeps a row on delete failure and reports the generic error", async () => {
    recoveryDelete.mockRejectedValueOnce(new CoreError("locked"));
    start(row);
    await clickIn("Sil: r.pdf");
    expect(await screen.findByText(t("error.internal"))).toBeInTheDocument();
    expect(within(await card()).getByText(row.fileName)).toBeInTheDocument();
  });

  it.each(["corrupt", "not_found", "recovery_already_open"] as const)("handles %s during the full open", async (code) => {
    recoveryOpen.mockRejectedValueOnce(new CoreError(code));
    start(row);
    await clickIn("Kurtar: r.pdf");
    await flush();
    if (code === "not_found") expect(screen.queryByRole("alertdialog", { name: title })).toBeNull();
    else if (code === "corrupt") {
      expect(within(await card()).getByText("Açılamadı")).toBeInTheDocument();
      expect(within(await card()).queryByRole("button", { name: /^Kurtar/ })).toBeNull();
    } else {
      expect(await screen.findByText("Bu belge zaten açık")).toBeInTheDocument();
      expect(within(await card()).getByRole("button", { name: "Kurtar: r.pdf" })).toBeInTheDocument();
    }
    expect(recoveryDelete).not.toHaveBeenCalled();
  });

  it.each(["loading", "password"])("keeps the copy if a %s tab already owns the path, ignoring case", async (kind) => {
    const path = kind === "loading" ? "big.pdf" : "enc.pdf";
    const list = deferred<typeof row[]>();
    recoveryList.mockReturnValue(list.promise);
    render(<App initialSettings={DEFAULT_SETTINGS} />);
    await flush(); await open(path.slice(0, -4));
    await act(async () => list.resolve([{ ...row, original: path.toUpperCase() }]));
    await clickIn("Kurtar: r.pdf");
    expect(await screen.findByText("Bu belge zaten açık")).toBeInTheDocument();
    expect(recoveryOpen).not.toHaveBeenCalled();
    expect(recoveryDelete).not.toHaveBeenCalled();
    if (kind === "loading") await act(async () => resolveBig());
  });

  const showSamePath = async (prepare?: () => Promise<void>, encrypted = false) => {
    const list = deferred<typeof row[]>();
    const copy = { ...row, original: "A.PDF", encrypted };
    recoveryList.mockReturnValue(list.promise);
    render(<App initialSettings={DEFAULT_SETTINGS} />);
    await flush(); await open("a");
    const slot = screen.getByRole("tab", { name: "a.pdf" }).closest<HTMLElement>("[data-tab]")!;
    await prepare?.();
    await act(async () => list.resolve([copy]));
    return { slot, copy };
  };

  it("replaces the clean same-path tab in place after the core close finishes", async () => {
    const { slot, copy } = await showSamePath(() => open("b"));
    const closing = deferred<void>();
    closeDocument.mockReturnValueOnce(closing.promise);
    recoveryOpen.mockResolvedValue({ doc: docs.r, path: copy.original, external: "missing", resumePage: 3 });
    await clickIn("Kurtar: r.pdf");
    await waitFor(() => expect(closeDocument).toHaveBeenCalledExactlyOnceWith(docs.a.docId));
    expect(recoveryOpen).not.toHaveBeenCalled();
    await act(async () => closing.resolve());
    expect(recoveryOpen).toHaveBeenCalledExactlyOnceWith(row.id, undefined);
    const recovered = screen.getByRole("tab", { name: "r.pdf" });
    expect(recovered.closest("[data-tab]")).toBe(slot);
    expect(screen.getAllByRole("tab")).toEqual([recovered, screen.getByRole("tab", { name: "b.pdf" })]);
    expect(recovered).toHaveAttribute("aria-selected", "true");
    expect(within(slot).getByLabelText(t("tabs.unsaved"))).toBeInTheDocument();
    expect(screen.getByText(t("recovery.originalMissing"))).toBeInTheDocument();
    expect(screen.queryByRole("alertdialog", { name: title })).toBeNull();
    expect(recoveryDelete).not.toHaveBeenCalled();
  });

  it.each(["dirty", "held draft", "refused settle"])("keeps the copy and preserves a same-path tab with %s", async (kind) => {
    docs.a = { ...docs.a, canUndo: kind === "dirty", drafts: kind === "held draft" ? 1 : 0 };
    undoPages.mockResolvedValue({ ...docs.a, canUndo: false, canRedo: true });
    const refuse = vi.fn(async () => false);
    let off: (() => void) | undefined;
    try {
      const { slot } = await showSamePath(async () => {
        if (kind === "dirty") {
          await userEvent.keyboard("{Control>}z{/Control}"); await flush();
          expect(undoPages).toHaveBeenCalledOnce();
          expect(screen.getByLabelText(t("tabs.unsaved"))).toBeInTheDocument();
        } else if (kind === "refused settle") off = registerFlush(docs.a.docId, refuse);
      });
      await clickIn("Kurtar: r.pdf");
      expect(await screen.findByText(t("recovery.alreadyOpen"))).toBeInTheDocument();
      if (kind === "refused settle") expect(refuse).toHaveBeenCalledOnce();
      expect(within(slot).getByRole("tab", { name: "a.pdf" })).toBeInTheDocument();
      expect(within(await card()).getByRole("button", { name: "Kurtar: r.pdf" })).toBeInTheDocument();
      expect(closeDocument).not.toHaveBeenCalled();
      expect(recoveryOpen).not.toHaveBeenCalled();
    } finally { off?.(); }
  });

  it.each(["retry", "cancel", "corrupt"])("reuses the clean tab for encrypted recovery and handles %s", async (outcome) => {
    const { slot, copy } = await showSamePath(undefined, true);
    await clickIn("Kurtar: r.pdf");
    const input = await screen.findByLabelText(t("password.label"));
    expect(slot).toContainElement(screen.getByRole("tab", { selected: true }));
    expect(closeDocument).toHaveBeenCalledExactlyOnceWith(docs.a.docId);
    expect(recoveryOpen).not.toHaveBeenCalled();
    if (outcome === "cancel") {
      fireEvent.click(screen.getByRole("button", { name: t("common.cancel") }));
      expect(within(await card()).getByRole("button", { name: "Kurtar: r.pdf" })).toBeInTheDocument();
      expect(slot).not.toBeInTheDocument();
      expect(recoveryOpen).not.toHaveBeenCalled();
      return;
    }
    const submit = (password: string) => {
      fireEvent.change(input, { target: { value: password } });
      fireEvent.submit(input.closest("form")!);
    };
    if (outcome === "corrupt") {
      recoveryOpen.mockRejectedValueOnce(new CoreError("corrupt"));
      submit("correct");
      expect(await screen.findByText(t("recovery.broken"))).toBeInTheDocument();
      expect(slot).toContainElement(screen.getByRole("tab", { name: "a.pdf", selected: true }));
      return;
    }
    recoveryOpen.mockRejectedValueOnce(new CoreError("wrong_password"));
    submit("wrong");
    expect(await screen.findByText(t("error.wrong_password"))).toBeInTheDocument();
    recoveryOpen.mockResolvedValueOnce({ doc: docs.r, path: copy.original, external: "same", resumePage: 3 });
    submit("correct");
    expect(slot).toContainElement(await screen.findByRole("tab", { name: "r.pdf", selected: true }));
    expect(recoveryOpen.mock.calls).toEqual([[row.id, "wrong"], [row.id, "correct"]]);
    expect(screen.queryByRole("alertdialog", { name: title })).toBeNull();
  });

  it("reopens the original in the same tab when the recovery copy is corrupt", async () => {
    const { slot } = await showSamePath(() => open("b"));
    const originalDocId = docs.a.docId;
    docs.a = { ...docs.a, docId: 10, resume: { page: 2, zoom: 1, offsetFrac: 0, book: false } };
    recoveryOpen.mockRejectedValueOnce(new CoreError("corrupt"));
    await clickIn("Kurtar: r.pdf");
    expect(await screen.findByText(t("recovery.broken"))).toBeInTheDocument();
    expect(slot).toContainElement(screen.getByRole("tab", { name: "a.pdf", selected: true }));
    expect(within(slot).queryByLabelText(t("tabs.unsaved"))).toBeNull();
    expect(closeDocument).toHaveBeenCalledExactlyOnceWith(originalDocId);
    await waitFor(() => expect(screenRenderCount.get(docs.a.docId)).toBeGreaterThan(0));
    expect(within(await card()).queryByRole("button", { name: "Kurtar: r.pdf" })).toBeNull();
  });

  it("drain_keeps_paths_while_blocked by recovery", async () => {
    start(row); await card();
    const drained = takePendingPaths.mock.calls.length;
    takePendingPaths.mockResolvedValueOnce(["b.pdf"]);
    await act(async () => {
      onOpenPath();
      dropHandler({ payload: { type: "drop", paths: ["a.pdf"] } });
      fireEvent.keyDown(window, { key: "o", ctrlKey: true });
      fireEvent.keyDown(window, { key: "n", ctrlKey: true });
    });
    expect(takePendingPaths).toHaveBeenCalledTimes(drained);
    expect(screen.queryByRole("tab", { name: /[ab]\.pdf/ })).toBeNull();
    expect(pickDialog).not.toHaveBeenCalled();
    expect(newWindow).not.toHaveBeenCalled();
    await clickIn("Sonra karar ver");
    expect(await screen.findByRole("tab", { name: /a\.pdf/ })).toBeInTheDocument();
    expect(await screen.findByRole("tab", { name: /b\.pdf/ })).toBeInTheDocument();
    expect(recoveryDelete).not.toHaveBeenCalled();
  });

  it("opens a dirty tab at the recovery page and uses the original path for Save As", async () => {
    start(row);
    await recover();
    expect(await screen.findByRole("tab", { name: /r\.pdf/ })).toBeInTheDocument();
    expect(screen.queryByRole("alertdialog", { name: title })).toBeNull();
    await waitFor(() => expect(document.querySelector(".pg-cur")).toHaveTextContent(/^3$/));
    fireEvent.keyDown(window, { key: "w", ctrlKey: true });
    expect(await screen.findByText(t("save.closeTabBody"))).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: t("save.cancel") }));
    vi.mocked(pickSave).mockResolvedValueOnce(null);
    fireEvent.keyDown(window, { key: "S", ctrlKey: true, shiftKey: true });
    await waitFor(() => expect(pickSave).toHaveBeenCalledWith(expect.objectContaining({ defaultPath: original })));
  });

  it.each(["correct", "wrong then correct", "cancel"])("returns remaining rows after encrypted recovery: %s", async (attempt) => {
    start({ ...row, encrypted: true }, other);
    await clickIn("Kurtar: r.pdf");
    const input = await screen.findByLabelText(t("password.label"));
    expect(screen.queryByRole("alertdialog", { name: title })).toBeNull();
    if (attempt === "cancel") {
      fireEvent.click(screen.getByRole("button", { name: t("common.cancel") }));
      expect(within(await card()).getByText(row.fileName)).toBeInTheDocument();
      expect(recoveryOpen).not.toHaveBeenCalled();
      expect(recoveryDelete).not.toHaveBeenCalled();
    } else {
      const submit = (pass: string) => { fireEvent.change(input, { target: { value: pass } }); fireEvent.submit(input.closest("form")!); };
      if (attempt === "wrong then correct") {
        recoveryOpen.mockRejectedValueOnce(new CoreError("wrong_password"));
        submit("wrong");
        expect(await screen.findByText(t("error.wrong_password"))).toBeInTheDocument();
        expect(recoveryOpen).toHaveBeenCalledWith(row.id, "wrong");
      }
      recoveryOpen.mockResolvedValueOnce({ doc: docs.r, path: original, external: "same", resumePage: 3 });
      submit("correct");
      expect(within(await card()).queryByText(row.fileName)).toBeNull();
      expect(recoveryOpen).toHaveBeenLastCalledWith(row.id, "correct");
    }
    expect(within(await card()).getByText(other.fileName)).toBeInTheDocument();
  });

  it.each(["changed", "missing"] as const)("saves a recovered copy via Save As when the original is %s", async (external) => {
    start(row);
    await recover(external);
    const current = await screen.findByRole("tab", { name: /r\.pdf/ });
    expect(current).toHaveAttribute("aria-selected", "true");
    expect(screen.getByText(external === "changed" ? t("external.changed") : "Asıl dosya bulunamıyor; değişiklikleri Farklı kaydet ile saklayın.")).toBeInTheDocument();
    const to = external === "missing" ? original : "D:\\elsewhere.pdf";
    vi.mocked(pickSave).mockResolvedValueOnce(to);
    fireEvent.keyDown(window, { key: "s", ctrlKey: true });
    await waitFor(() => expect(saveDocument).toHaveBeenCalledWith(docs.r.docId, to, false));
    await tick();
    expect(recoveryDelete).not.toHaveBeenCalled(); // Kopyayı başarılı kayıt komutu temizler.
    expect(screen.queryByText(t("external.changed"))).toBeNull();
    expect(screen.queryByText(/Asıl dosya bulunamıyor/)).toBeNull();
  });

  it("falls back to Save As if the original changes during the write", async () => {
    start(row);
    await recover();
    await screen.findByRole("tab", { name: /r\.pdf/ });
    saveDocument.mockRejectedValueOnce(new CoreError("source_changed"));
    vi.mocked(pickSave).mockResolvedValueOnce("D:\\fallback.pdf");
    fireEvent.keyDown(window, { key: "s", ctrlKey: true });
    fireEvent.click(await screen.findByRole("button", { name: t("save.overwrite") }));
    await waitFor(() => expect(saveDocument).toHaveBeenLastCalledWith(docs.r.docId, "D:\\fallback.pdf", false));
    expect(saveDocument).toHaveBeenNthCalledWith(1, docs.r.docId, undefined, false);
  });

  it("asks before reloading and preserves recovered edits on Cancel", async () => {
    start(row);
    await recover("changed");
    await screen.findByRole("tab", { name: /r\.pdf/ });
    fireEvent.click(screen.getByRole("button", { name: "Yeniden yükle" }));
    const ask = await screen.findByRole("alertdialog", { name: "Kurtarılan değişiklikler kaybolacak. Yeniden yüklensin mi?" });
    fireEvent.click(within(ask).getByRole("button", { name: "Vazgeç" }));
    expect(reloadDocument).not.toHaveBeenCalled();
    fireEvent.keyDown(window, { key: "w", ctrlKey: true });
    expect(await screen.findByText(t("save.closeTabBody"))).toBeInTheDocument();
  });

  it("reloads only after confirmation and clears the recovered warning", async () => {
    start(row);
    await recover("changed");
    const button = await screen.findByRole("button", { name: "Yeniden yükle" });
    reloadDocument.mockResolvedValueOnce(docs.r);
    fireEvent.click(button);
    const ask = await screen.findByRole("alertdialog", { name: "Kurtarılan değişiklikler kaybolacak. Yeniden yüklensin mi?" });
    expect(reloadDocument).not.toHaveBeenCalled();
    fireEvent.click(within(ask).getByRole("button", { name: "Yeniden yükle" }));
    await waitFor(() => expect(screen.queryByText(t("external.changed"))).toBeNull());
    expect(reloadDocument).toHaveBeenCalledWith(docs.r.docId);
    expect(screen.getByRole("button", { name: t("file.save") })).toHaveAttribute("aria-disabled", "true");
  });

  it("holds paths returned by an in-flight drain until the recovery card closes", async () => {
    const paths = deferred<string[]>();
    takePendingPaths.mockReturnValueOnce(paths.promise);
    start(row);
    await card();
    await act(async () => paths.resolve(["a.pdf"]));
    expect(screen.queryByRole("tab", { name: /a\.pdf/ })).toBeNull();
    await clickIn("Sonra karar ver");
    expect(await screen.findByRole("tab", { name: /a\.pdf/ })).toBeInTheDocument();
  });

  it("select_path_activates_tab leaves recovery open and the new window row unavailable", async () => {
    const list = deferred<typeof row[]>();
    recoveryList.mockReturnValue(list.promise);
    render(<App initialSettings={DEFAULT_SETTINGS} />);
    await flush(); await open("a"); await open("b");
    fireEvent.click(document.querySelector<HTMLButtonElement>(".tlist")!);
    expect(screen.getByRole("menuitem", { name: "Yeni pencere" })).toBeInTheDocument();
    await act(async () => list.resolve([row]));
    await card();
    await emitWindow("select-path", { docId: docs.a.docId });
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("b.pdf");
    expect(document.querySelector(".tl [role=menuitem]")).toBeNull();
    expect(newWindow).not.toHaveBeenCalled();
  });

  it("cleans up a bound copy on Discard All with automatic recovery off", async () => {
    start(row);
    await recover();
    await screen.findByRole("tab", { name: /r\.pdf/ });
    await act(async () => closeHandler({ preventDefault() {} }));
    const discard = await screen.findByRole("button", { name: t("save.discardAll") });
    await act(async () => { fireEvent.click(discard); });
    await waitFor(() => expect(destroyWindow).toHaveBeenCalledOnce());
    expect(recoveryDiscardOpen).toHaveBeenCalledBefore(destroyWindow);
  });

  it("gives the close confirmation focus while recovery rows remain and restores the card on Cancel", async () => {
    start(row, other);
    await recover();
    await screen.findByRole("tab", { name: /r\.pdf/ });
    await act(async () => closeHandler({ preventDefault() {} }));
    const cancel = await screen.findByRole("button", { name: t("save.cancel") });
    expect(screen.queryByRole("alertdialog", { name: title })).toBeNull();
    await act(async () => { fireEvent.click(cancel); });
    expect(within(await card()).getByText(other.fileName)).toBeInTheDocument();
  });
});

it("tools menu code is not loaded until the menu opens", async () => {
  render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
  expect(toolsModule.loaded).toBe(false);
  await userEvent.click(screen.getByRole("button", { name: t("rail.tools") }));
  expect(await screen.findByRole("menu")).toBeInTheDocument();
  expect(toolsModule.loaded).toBe(true);
});

describe("Metni düzenle", () => {
  const rect = { x: 10, y: 20, w: 40, h: 10 };
  const changed = () => ({ ...docs.a, canUndo: true, hasMarks: true, keys: ["corrected", "k1", "k2"], renderKeys: ["corrected", "k1", "k2"] });

  const refuseCorrection = async () => {
    editLinesMock.mockResolvedValue({ scanned: false, lines: [{
      rect, baseline: 28, text: "Ada", size: 12, color: [0, 0, 0],
      bold: false, italic: false, font: "Helvetica", nearest: "arial", status: "editable",
    }] });
    editLineMock.mockReset().mockRejectedValueOnce(new CoreError("edit_refused", undefined, undefined, undefined, "noRoom"));
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, pinnedTools: ["editText"] }} />);
    await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "Metni düzenle" }));
    const layer = await waitFor(() => {
      const ready = document.querySelector('.edit-text-layer[data-ready="0"]');
      expect(ready).toBeInTheDocument();
      return ready!;
    });
    const k = Number.parseFloat(layer.closest<HTMLElement>(".page")!.style.width) / docs.a.pages[0].widthPt;
    fireEvent.click(layer, { clientX: 20 * k, clientY: 24 * k });
    const editor = screen.getByRole("textbox", { name: "Metin" });
    fireEvent.change(editor, { target: { value: "Ada Yılmaz" } });
    fireEvent.keyDown(editor, { key: "Escape" });
    await flush();
    return editor;
  };

  it.each(["tab", "app"] as const)("asks before closing the %s with a refused correction draft", async (target) => {
    await refuseCorrection();
    const requestClose = () => {
      if (target === "app") act(() => closeHandler({ preventDefault() {} }));
      else fireEvent.click(screen.getByRole("button", { name: "Sekmeyi kapat" }));
    };
    requestClose();
    let dialog = await screen.findByRole("alertdialog");
    const save = target === "app" ? "Tümünü kaydet" : "Kaydet";
    expect(within(dialog).getByRole("button", { name: save })).toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole("button", { name: "Vazgeç" }));
    expect(screen.getByRole("textbox", { name: "Metin" })).toHaveValue("Ada Yılmaz");
    expect(closeDocument).not.toHaveBeenCalled();
    expect(destroyWindow).not.toHaveBeenCalled();

    requestClose();
    dialog = await screen.findByRole("alertdialog");
    await userEvent.click(within(dialog).getByRole("button", {
      name: target === "app" ? "Kaydetmeden kapat" : "Kaydetme",
    }));
    if (target === "app") await waitFor(() => expect(destroyWindow).toHaveBeenCalledOnce());
    else await waitFor(() => expect(closeDocument).toHaveBeenCalledExactlyOnceWith(1));
    expect(editLineMock).toHaveBeenCalledOnce();
  });

  it("keeps the tab and refused correction draft when Save is chosen on close", async () => {
    const editor = await refuseCorrection();
    fireEvent.click(screen.getByRole("button", { name: "Sekmeyi kapat" }));
    const dialog = await screen.findByRole("alertdialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Kaydet" }));
    await userEvent.click(await screen.findByRole("button", { name: "Üzerine yaz" }));
    await flush();

    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getByRole("tab", { name: /a\.pdf/ })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Metin" })).toBe(editor);
    expect(editor).toHaveValue("Ada Yılmaz");
    expect(saveDocument).not.toHaveBeenCalled();
    expect(closeDocument).not.toHaveBeenCalled();
    expect(editLineMock).toHaveBeenCalledOnce();
  });

  it.each(["Escape", "close button"])("closes the pinned tool with %s and returns focus", async (method) => {
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, pinnedTools: ["editText"] }} />);
    await flush(); await open("a");
    const button = screen.getByRole("button", { name: "Metni düzenle" });
    await userEvent.click(button);
    expect(button).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("toolbar", { name: "Metni düzenle" })).toHaveTextContent("Düzenlemek için bir satıra tıklayın");
    if (method === "Escape") await userEvent.keyboard("{Escape}");
    else await userEvent.click(screen.getByRole("button", { name: "Kapat (Esc)" }));
    expect(button).toHaveAttribute("aria-pressed", "false");
    expect(button).toHaveFocus();
    expect(screen.queryByRole("toolbar", { name: "Metni düzenle" })).toBeNull();
  });

  it("Esc with focus on the title-bar Search button closes the edit-text mode", async () => {
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, pinnedTools: ["editText"] }} />);
    await flush(); await open("a");
    const button = screen.getByRole("button", { name: "Metni düzenle" });
    await userEvent.click(button);
    const search = screen.getByRole("button", { name: "Belgede ara" });
    search.focus();
    fireEvent.keyDown(search, { key: "Escape" }); await flush();
    expect(button).toHaveAttribute("aria-pressed", "false");
  });

  it("highlights the status pill without an empty-hit notice and restarts the pulse", async () => {
    editLinesMock.mockResolvedValue({ scanned: false, lines: [] });
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, pinnedTools: ["editText"] }} />);
    await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "Metni düzenle" }));
    await waitFor(() => expect(document.querySelector('.edit-text-layer[data-ready="0"]')).not.toBeNull());
    const layer = document.querySelector('.edit-text-layer[data-ready="0"]')!;
    const pill = screen.getByRole("toolbar", { name: "Metni düzenle" });
    const status = within(pill).getByRole("status");
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(status).toBeEmptyDOMElement();
    vi.useFakeTimers();
    fireEvent.click(layer);
    const pulse = pill.querySelector(".edit-status-pulse");
    const announcement = within(status).getByText("Düzenlemek için bir satıra tıklayın");
    expect(pill).toHaveClass("is-highlighted");
    expect(pulse).toBeInTheDocument();
    expect(screen.queryByText("Burada düzenlenecek metin yok.")).toBeNull();
    act(() => vi.advanceTimersByTime(400));
    fireEvent.click(layer);
    expect(pill.querySelector(".edit-status-pulse")).not.toBe(pulse);
    expect(within(pill).getByRole("status")).toBe(status);
    expect(announcement).not.toBeInTheDocument();
    expect(within(status).getByText("Düzenlemek için bir satıra tıklayın")).toBeInTheDocument();
    act(() => vi.advanceTimersByTime(200));
    expect(pill.querySelector(".edit-status-pulse")).toBeInTheDocument();
    act(() => vi.advanceTimersByTime(400));
    expect(pill.querySelector(".edit-status-pulse")).toBeNull();
    expect(pill).not.toHaveClass("is-highlighted");
    expect(status).toBeEmptyDOMElement();
  });

  async function correctLine() {
    editLinesMock.mockResolvedValue({ scanned: false, lines: [{
      rect, baseline: 28, text: "Ada", size: 12, color: [0, 0, 0],
      bold: false, italic: false, font: "Helvetica", nearest: "arial", status: "editable",
    }] });
    editLineMock.mockReset();
    editLineMock.mockResolvedValue({ info: changed(), marks: [], droppedHistory: false });
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, pinnedTools: ["redact", "editText"] }} />);
    await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "Metni düzenle" }));
    const layer = await waitFor(() => {
      const ready = document.querySelector('.edit-text-layer[data-ready="0"]');
      expect(ready).not.toBeNull();
      return ready!;
    });
    const page = layer.closest<HTMLElement>(".page")!;
    const k = Number.parseFloat(page.style.width) / docs.a.pages[0].widthPt;
    fireEvent.click(layer, { clientX: 20 * k, clientY: 24 * k });
    const editor = screen.getByRole("textbox", { name: "Metin" });
    expect(screen.queryByRole("toolbar", { name: "Metni düzenle" })).toBeNull();
    expect(screen.getByRole("toolbar", { name: t("mark.objectTools") })).toBeInTheDocument();
    fireEvent.change(editor, { target: { value: "Ada Yılmaz" } });
    fireEvent.keyDown(editor, { key: "Escape" });
    await flush();
    expect(editLineMock).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("toolbar", { name: "Metni düzenle" })).toBeInTheDocument();
  }

  it.each(["continue", "reopen tool", "switch page", "close window"] as const)("handles the next correction after the page layer changes (%s)", async (action) => {
    const first = { rect, baseline: 28, text: "Ada", size: 12, color: [0, 0, 0] as [number, number, number],
      bold: false, italic: false, font: "Helvetica", nearest: "arial" as const, status: "editable" as const };
    const second = { ...first, rect: { ...rect, y: 65 }, baseline: 73, text: "İkinci" };
    editLinesMock.mockResolvedValue({ scanned: false, lines: [first, second] });
    const write = deferred<import("./api/core").ApplyMarkResult>();
    editLineMock.mockReset().mockReturnValueOnce(write.promise);
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, pinnedTools: ["editText"] }} />);
    await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "Metni düzenle" }));
    const layer = await waitFor(() => {
      const ready = document.querySelector('.edit-text-layer[data-ready="0"]');
      expect(ready).not.toBeNull();
      return ready!;
    });
    const k = Number.parseFloat(layer.closest<HTMLElement>(".page")!.style.width) / docs.a.pages[0].widthPt;
    fireEvent.click(layer, { clientX: 20 * k, clientY: 24 * k });
    fireEvent.change(screen.getByRole("textbox", { name: "Metin" }), { target: { value: "Yeni" } });
    fireEvent.mouseDown(layer, { clientX: 20 * k, clientY: 69 * k });
    fireEvent.click(layer, { clientX: 20 * k, clientY: 69 * k });
    expect(editLineMock).toHaveBeenCalledOnce();
    if (action === "reopen tool") {
      await userEvent.click(screen.getByRole("button", { name: "Metni düzenle" }));
      await userEvent.click(screen.getByRole("button", { name: "Metni düzenle" }));
    } else if (action === "switch page") {
      const canvas = document.querySelector(".canvas")!;
      const height = Number.parseFloat(layer.closest<HTMLElement>(".page")!.style.height);
      fireEvent.scroll(canvas, { target: { scrollTop: height + 32 } });
      await flush();
      fireEvent.scroll(canvas, { target: { scrollTop: 0 } });
      await flush();
    } else if (action === "close window") {
      act(() => closeHandler({ preventDefault: vi.fn() }));
    }
    await act(async () => write.resolve({ info: changed(), marks: [], droppedHistory: false }));
    if (action === "close window") {
      const dialog = await screen.findByRole("alertdialog");
      await userEvent.click(within(dialog).getByRole("button", { name: "Vazgeç" }));
    }
    if (action !== "continue") {
      await waitFor(() => expect(document.querySelector('.edit-text-layer[data-ready="0"]')).toBeInTheDocument());
      expect(screen.queryByRole("textbox", { name: "Metin" })).toBeNull();
    } else {
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Metin" })).toHaveValue("İkinci"));
    }
    expect(layer).not.toBeInTheDocument();
  });

  it("uses one document undo action for the correction", async () => {
    undoPages.mockResolvedValueOnce(docs.a);
    await correctLine();
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    expect(undoPages).toHaveBeenCalledExactlyOnceWith(1);
  });

  it("saves a correction without opening the permanent-redaction card", async () => {
    await correctLine();
    await userEvent.keyboard("{Control>}s{/Control}"); await flush();
    await userEvent.click(await screen.findByRole("button", { name: "Üzerine yaz" }));
    await flush();
    expect(document.querySelector(".redact-confirm")).toBeNull();
    expect(saveDocument).toHaveBeenCalledExactlyOnceWith(1, undefined, false);
  });
});

describe("redaction mode", () => {
  const toolsButton = () => screen.getByRole("button", { name: "Tüm araçlar" });
  const railButton = () => screen.queryByRole("button", { name: "Kalıcı sil" });
  const toolbar = () => screen.queryByRole("toolbar", { name: "Kalıcı sil araçları" });
  const menuItem = async () => {
    await userEvent.click(toolsButton());
    return screen.findByRole("menuitem", { name: "Kalıcı sil" });
  };
  const enter = async () => { await userEvent.click(await menuItem()); await flush(); };
  const start = async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
  };
  const expireNotice = () => act(async () => { await vi.advanceTimersByTimeAsync(NOTICE_MS + 100); });
  const startWithDraft = async () => {
    docs.a = { ...docs.a, drafts: 1, canUndo: true };
    readDrafts.mockResolvedValue([draft]);
    await start(); await enter();
  };
  const draftButton = () => screen.queryByRole("button", { name: "Silme taslağı" });
  const confirmTitle = "Silmeler dosyaya kaydedilecek";
  const confirmCard = () => screen.findByRole("alertdialog", { name: confirmTitle });
  const correctionCard = () => screen.findByRole("alertdialog", { name: "Uyarı" });
  const pressApply = async () => { await userEvent.click(within(toolbar()!).getByRole("button", { name: /^Uygula/ })); await flush(); };
  const prepareErase = (info = { ...docs.a, drafts: 0, redacted: 3, redactedObjects: 2, canUndo: true, keys: ["e0", "k1", "k2"], renderKeys: ["e0", "k1", "k2"] }) => {
    erase.mockResolvedValueOnce({ info, drafts: [], droppedHistory: false });
    return info;
  };
  const acceptApply = async () => userEvent.click(within(await confirmCard()).getByRole("button", { name: "Kaydet" }));
  const overwrite = async () => {
    const question = await screen.findByRole("alertdialog", { name: "a.pdf kaydedilsin mi?" });
    await userEvent.click(within(question).getByRole("button", { name: "Üzerine yaz" }));
    await flush();
  };

  it("apply opens confirm card with counts", async () => {
    docs.a = { ...docs.a, redacted: 3, redactedObjects: 2 };
    await start(); await enter(); await pressApply();
    const card = within(await confirmCard());
    expect(card.getByText("3 yer kalıcı olarak silinecek; bu işlem geri alınamaz.")).toBeInTheDocument();
    expect(card.getByText("Ayrıca 2 not veya form alanı silinecek")).toBeInTheDocument();
    expect(card.getByRole("button", { name: "Kaydet" })).toHaveClass("primary");
    expect(card.getByRole("button", { name: "Vazgeç" })).toHaveFocus();
    expect(erase).not.toHaveBeenCalled();
    expect(saveDocument).not.toHaveBeenCalled();
  });

  it("a reissued close reopens the window when an apply card blocks closing", async () => {
    const write = deferred<SaveResult>();
    saveDocument.mockReturnValueOnce(write.promise);
    vi.mocked(pickSave).mockResolvedValueOnce("copy.pdf");
    docs.b = { ...docs.b, redacted: 2 };
    await start();
    fireEvent.click(screen.getByRole("button", { name: t("file.saveAs") }));
    await flush();
    expect(saveDocument).toHaveBeenCalledOnce();
    await open("b"); await enter();
    act(() => closeHandler({ preventDefault() {} }));
    expect(windowClosing).toHaveBeenCalledOnce();
    expect(closeWindow).not.toHaveBeenCalled();
    await pressApply();
    expect(await confirmCard()).toBeInTheDocument();
    await act(async () => write.resolve({ doc: docs.a, historyCleared: false, warnings: [], redactionVerified: false }));
    expect(closeWindow).toHaveBeenCalledOnce();
    act(() => closeHandler({ preventDefault() {} })); await flush();
    expect(windowOpen).toHaveBeenCalledOnce();
    expect(destroyWindow).not.toHaveBeenCalled();
    expect(await confirmCard()).toBeInTheDocument();
  });

  it("apply with drafts erases first then opens card with counts including them", async () => {
    docs.a = { ...docs.a, redacted: 2, redactedObjects: 1 };
    await startWithDraft();
    const result = deferred<EraseResult>();
    const info = { ...docs.a, drafts: 0, redacted: 3, redactedObjects: 2 };
    erase.mockReturnValueOnce(result.promise);
    await pressApply();
    expect(erase).toHaveBeenCalledExactlyOnceWith(1);
    expect(screen.queryByRole("alertdialog")).toBeNull();
    await act(async () => result.resolve({ info, drafts: [], droppedHistory: false }));
    const card = within(await confirmCard());
    expect(card.getByText(/^3 yer/)).toBeInTheDocument();
    expect(card.getByText(/^Ayrıca 2/)).toBeInTheDocument();
    expect(screen.getByLabelText(t("tabs.unsaved"))).toBeInTheDocument();
    expect(saveDocument).not.toHaveBeenCalled();
  });

  it("apply erase failure shows page number and opens no card", async () => {
    await startWithDraft();
    erase.mockRejectedValueOnce(new CoreError("redact_failed", undefined, 3));
    await pressApply();
    expect(screen.getByText("3. sayfada silme yapılamadı; belge değiştirilmedi.")).toBeInTheDocument();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(draftButton()).toBeInTheDocument();
    expect(screen.queryByLabelText(t("tabs.unsaved"))).toBeNull();
    expect(saveDocument).not.toHaveBeenCalled();
  });

  it("cancel after apply-erase keeps the erase and it can be undone", async () => {
    await startWithDraft();
    prepareErase();
    undoPages.mockResolvedValueOnce({ ...docs.a, canRedo: true });
    await pressApply();
    await userEvent.click(within(await confirmCard()).getByRole("button", { name: "Vazgeç" }));
    expect(draftButton()).toBeNull();
    expect(screen.getByLabelText(t("tabs.unsaved"))).toBeInTheDocument();
    expect(saveDocument).not.toHaveBeenCalled();
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    expect(undoPages).toHaveBeenCalledExactlyOnceWith(1);
    expect(draftButton()).toBeInTheDocument();
  });

  it("Escape closes the Apply card and leaves the redaction toolbar open", async () => {
    await startWithDraft(); prepareErase(); await pressApply();
    await confirmCard();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("alertdialog", { name: confirmTitle })).toBeNull();
    expect(toolbar()).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Uygula · 3" })).toBeEnabled();
    expect(saveDocument).not.toHaveBeenCalled();
  });

  it("ignores dropped and second-instance files while the Apply card is open", async () => {
    await startWithDraft(); prepareErase(); await pressApply();
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["b.pdf"] } })); await flush();
    expect(screen.getAllByRole("tab")).toHaveLength(1);
    await open("b");
    expect(screen.getAllByRole("tab")).toHaveLength(1);
    expect(await confirmCard()).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    await open("b");
    expect(screen.getByRole("tab", { name: "b.pdf" })).toBeInTheDocument();
  });

  it.each(["card", "signed prompt", "overwrite prompt"])("blocks reload during the Apply %s after an external change", async (phase) => {
    docs.a = { ...docs.a, signed: phase === "signed prompt" };
    await startWithDraft(); prepareErase(); await pressApply();
    if (phase !== "card") await acceptApply();
    const dialog = phase === "card" ? await confirmCard() : await screen.findByRole("alertdialog", {
      name: phase === "signed prompt" ? t("save.signedTitle") : "a.pdf kaydedilsin mi?",
    });

    reloadDocument.mockResolvedValue(mk(1, "a.pdf"));
    fileStatus.mockResolvedValue("changed");
    await act(async () => { await vi.advanceTimersByTimeAsync(FILE_CHECK_MS); });
    expect(screen.getByText(t("external.changedDirty"))).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Yeniden yükle" })).toBeNull();
    await userEvent.click(within(dialog).getByRole("button", { name: phase === "overwrite prompt" ? "Üzerine yaz" : "Kaydet" }));
    if (phase === "signed prompt") await overwrite();

    expect(reloadDocument).not.toHaveBeenCalled();
    expect(saveDocument).not.toHaveBeenCalled();
    expect(screen.getByLabelText(t("tabs.unsaved"))).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Uygula · 3" })).toBeEnabled();
  });

  it.each([true, false])("cancelling the save prompt releases the Apply lock (signed: %s)", async (signed) => {
    docs.a = { ...docs.a, signed };
    await startWithDraft(); prepareErase(); await pressApply(); await acceptApply();
    const question = await screen.findByRole("alertdialog", { name: signed ? t("save.signedTitle") : "a.pdf kaydedilsin mi?" });
    await userEvent.click(within(question).getByRole("button", { name: "Vazgeç" })); await flush();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getByLabelText(t("tabs.unsaved"))).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Uygula · 3" })).toBeEnabled();
    expect(document.querySelector(".draft-layer")).not.toHaveClass("locked");
    expect(saveDocument).not.toHaveBeenCalled();

    // Sil requires a draft. Undo the erase to restore it and check the control.
    undoPages.mockResolvedValueOnce({ ...docs.a, canRedo: true });
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    expect(screen.getByRole("button", { name: "Sil" })).toBeEnabled();
  });

  it("passes an unchecked metadata option from the Apply card to saveDocument", async () => {
    await startWithDraft(); prepareErase(); await pressApply();
    await userEvent.click(within(await confirmCard()).getByRole("checkbox", { name: "Belge bilgilerini de temizle" }));
    await acceptApply(); await overwrite();
    expect(saveDocument).toHaveBeenCalledExactlyOnceWith(1, undefined, false);
  });

  it("first save asks overwrite or save-as", async () => {
    const { save } = await import("@tauri-apps/plugin-dialog");
    vi.mocked(save).mockResolvedValueOnce("copy.pdf");
    await startWithDraft(); prepareErase(); await pressApply(); await acceptApply();
    const question = within(await screen.findByRole("alertdialog", { name: "a.pdf kaydedilsin mi?" }));
    expect(question.getByRole("button", { name: "Üzerine yaz" })).toBeInTheDocument();
    expect(saveDocument).not.toHaveBeenCalled();
    await userEvent.click(question.getByRole("button", { name: "Farklı kaydet" })); await flush();
    expect(saveDocument).toHaveBeenCalledExactlyOnceWith(1, "copy.pdf", true);
  });

  it("signed doc asks before redaction save", async () => {
    docs.a = { ...docs.a, signed: true };
    await startWithDraft(); prepareErase(); await pressApply(); await acceptApply();
    const signature = await screen.findByRole("alertdialog", { name: t("save.signedTitle") });
    expect(saveDocument).not.toHaveBeenCalled();
    await userEvent.click(within(signature).getByRole("button", { name: "Kaydet" }));
    await overwrite();
    expect(saveDocument).toHaveBeenCalledExactlyOnceWith(1, undefined, true);
  });

  it("verified notice after save, undo disabled", async () => {
    await startWithDraft(); prepareErase();
    saveDocument.mockResolvedValueOnce({ doc: { ...docs.a, drafts: 0, canUndo: false }, historyCleared: true, warnings: [], redactionVerified: true });
    await pressApply(); await acceptApply(); await overwrite();
    const notice = noticeBar().getByRole("status");
    expect(within(notice).getByText("Seçilen içerik başarıyla silindi")).toBeInTheDocument();
    expect(notice.querySelector(".nb-ring .ic path")).toHaveAttribute("d", "M5 12.5l4.5 4.5L19 7");
    expect(screen.getByRole("button", { name: t("edit.undo") })).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("button", { name: "Sil" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Uygula" })).toBeDisabled();
    expect(screen.queryByLabelText(t("tabs.unsaved"))).toBeNull();
  });

  it("verified save with a warning uses the info notice", async () => {
    await startWithDraft(); prepareErase();
    saveDocument.mockResolvedValueOnce({ doc: docs.a, historyCleared: true, warnings: ["tags_removed"], redactionVerified: true });
    await pressApply(); await acceptApply(); await overwrite();
    const notice = noticeBar().getByRole("status");
    expect(notice).toHaveTextContent(`${t("redact.verified")} · ${t("notice.tags_removed")}`);
    expect(notice).not.toHaveClass("ok");
    expect(notice.querySelector('.nb-ring .ic path[d="M5 12.5l4.5 4.5L19 7"]')).toBeNull();
  });

  const eraseThenKey = async (keys: string) => {
    await startWithDraft(); prepareErase();
    await userEvent.click(screen.getByRole("button", { name: "Sil" })); await flush();
    await userEvent.keyboard(keys);
  };
  const verified = () => saveDocument.mockResolvedValueOnce({ doc: { ...docs.a, drafts: 0, canUndo: false }, historyCleared: true, warnings: [], redactionVerified: true });

  it("Ctrl+S on a doc with unsaved erasures opens the card; card Kaydet verifies and cleans metadata", async () => {
    verified();
    await eraseThenKey("{Control>}s{/Control}");
    expect(within(await confirmCard()).getByRole("checkbox", { name: "Belge bilgilerini de temizle" })).toBeChecked();
    expect(saveDocument).not.toHaveBeenCalled();
    await acceptApply(); await overwrite();
    expect(saveDocument).toHaveBeenCalledExactlyOnceWith(1, undefined, true);
    expect(screen.getByText("Seçilen içerik başarıyla silindi")).toBeInTheDocument();
  });

  it("Kaydet during a card-started save opens no second card and writes nothing extra", async () => {
    let done!: (r: Awaited<ReturnType<typeof saveDocument>>) => void;
    saveDocument.mockReturnValueOnce(new Promise((r) => { done = r; }));
    await eraseThenKey("{Control>}s{/Control}");
    await acceptApply(); await overwrite();
    expect(saveDocument).toHaveBeenCalledOnce();
    await userEvent.click(screen.getByRole("button", { name: t("file.save") })); await flush(); await flush(); await flush();
    expect(screen.queryByRole("alertdialog", { name: confirmTitle })).toBeNull();
    expect(saveDocument).toHaveBeenCalledOnce();
    await act(async () => { done({ doc: { ...docs.a, drafts: 0, canUndo: false }, historyCleared: true, warnings: [], redactionVerified: true }); }); await flush();
    expect(saveDocument).toHaveBeenCalledOnce();
  });

  it("two quick Kaydet clicks open one card; the second request is refused", async () => {
    verified();
    await startWithDraft(); prepareErase();
    await userEvent.click(screen.getByRole("button", { name: "Sil" })); await flush();
    const save = screen.getByRole("button", { name: t("file.save") });
    fireEvent.click(save); fireEvent.click(save); await flush(); await flush();
    expect(await screen.findAllByRole("alertdialog", { name: confirmTitle })).toHaveLength(1);
    await acceptApply(); await overwrite();
    expect(saveDocument).toHaveBeenCalledExactlyOnceWith(1, undefined, true);
  });

  it("Ctrl+S card with the metadata box unticked saves with cleanMetadata false", async () => {
    await eraseThenKey("{Control>}s{/Control}");
    await userEvent.click(within(await confirmCard()).getByRole("checkbox", { name: "Belge bilgilerini de temizle" }));
    await acceptApply(); await overwrite();
    expect(saveDocument).toHaveBeenCalledExactlyOnceWith(1, undefined, false);
  });

  it("title bar Kaydet opens the same card", async () => {
    await startWithDraft(); prepareErase();
    await userEvent.click(screen.getByRole("button", { name: "Sil" })); await flush();
    await userEvent.click(screen.getByRole("button", { name: t("file.save") }));
    expect(await confirmCard()).toBeInTheDocument();
    expect(saveDocument).not.toHaveBeenCalled();
  });

  it("Ctrl+Shift+S opens the card, then the file dialog, and saves there with the metadata choice", async () => {
    const { save } = await import("@tauri-apps/plugin-dialog");
    vi.mocked(save).mockClear();
    vi.mocked(save).mockResolvedValueOnce("copy.pdf");
    await eraseThenKey("{Control>}{Shift>}s{/Shift}{/Control}");
    expect(vi.mocked(save)).not.toHaveBeenCalled();
    await acceptApply(); await flush();
    expect(saveDocument).toHaveBeenCalledExactlyOnceWith(1, "copy.pdf", true);
  });

  it("Vazgeç on the Ctrl+S card saves nothing and leaves the tab dirty", async () => {
    await eraseThenKey("{Control>}s{/Control}");
    await userEvent.click(within(await confirmCard()).getByRole("button", { name: "Vazgeç" })); await flush();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(saveDocument).not.toHaveBeenCalled();
    expect(screen.getByLabelText(t("tabs.unsaved"))).toBeInTheDocument();
    expect(document.querySelector(".draft-layer")).not.toHaveClass("locked");
  });

  it("Ctrl+Shift+S with pending drafts and earlier erasures erases the drafts first, then opens the card with all counts", async () => {
    docs.a = { ...docs.a, redacted: 2, redactedObjects: 1 };
    await startWithDraft();
    erase.mockResolvedValueOnce({ info: { ...docs.a, drafts: 0, redacted: 3, redactedObjects: 2 }, drafts: [], droppedHistory: false });
    await userEvent.keyboard("{Control>}{Shift>}s{/Shift}{/Control}"); await flush();
    expect(erase).toHaveBeenCalledExactlyOnceWith(1);
    expect(within(await confirmCard()).getByText(/^3 yer/)).toBeInTheDocument();
    expect(saveDocument).not.toHaveBeenCalled();
  });

  it("Ctrl+Shift+S with pending drafts: a failed erase shows the error and opens no card", async () => {
    docs.a = { ...docs.a, redacted: 2 };
    await startWithDraft();
    erase.mockRejectedValueOnce(new CoreError("redact_failed", undefined, 3));
    await userEvent.keyboard("{Control>}{Shift>}s{/Shift}{/Control}"); await flush();
    expect(screen.getByText("3. sayfada silme yapılamadı; belge değiştirilmedi.")).toBeInTheDocument();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(saveDocument).not.toHaveBeenCalled();
  });

  it.each(["file.saveAs", "file.save"] as const)("title-bar %s waits for a draft edit before erasing and opening the card", async (action) => {
    docs.a = { ...docs.a, redacted: 2, redactedObjects: 1 };
    await startWithDraft();
    const edit = deferred<DraftResult>();
    applyDraft.mockReturnValueOnce(edit.promise);
    await userEvent.click(draftButton()!);
    await userEvent.click(screen.getByRole("radio", { name: "Siyah dolgu" }));
    expect(applyDraft).toHaveBeenCalledOnce();
    erase.mockResolvedValueOnce({ info: { ...docs.a, drafts: 0, redacted: 3, redactedObjects: 2 }, drafts: [], droppedHistory: false });
    await userEvent.click(screen.getByRole("button", { name: t(action) })); await flush();
    expect(erase).not.toHaveBeenCalled();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    await act(async () => { edit.resolve({ info: { ...docs.a }, drafts: [{ ...draft, fill: "black" }] }); });
    await flush();
    expect(erase).toHaveBeenCalledExactlyOnceWith(1);
    expect(within(await confirmCard()).getByText(/^3 yer/)).toBeInTheDocument();
    expect(saveDocument).not.toHaveBeenCalled();
  });

  it.each(["file.saveAs", "file.save"] as const)("title-bar %s waits for the first Sil before deciding to open the card", async (action) => {
    const { save } = await import("@tauri-apps/plugin-dialog");
    vi.mocked(save).mockClear();
    await startWithDraft();
    const running = deferred<EraseResult>();
    erase.mockReturnValueOnce(running.promise);
    await userEvent.click(screen.getByRole("button", { name: "Sil" }));
    expect(erase).toHaveBeenCalledExactlyOnceWith(1);
    await userEvent.click(screen.getByRole("button", { name: t(action) })); await flush();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(save).not.toHaveBeenCalled();
    await act(async () => { running.resolve({ info: { ...docs.a, drafts: 0, redacted: 1 }, drafts: [], droppedHistory: false }); });
    await flush();
    expect(within(await confirmCard()).getByText(/^1 yer/)).toBeInTheDocument();
    expect(saveDocument).not.toHaveBeenCalled();
    expect(save).not.toHaveBeenCalled();
  });

  it("Ctrl+S while the card is open focuses Vazgeç instead of doing nothing", async () => {
    await eraseThenKey("{Control>}s{/Control}");
    const card = within(await confirmCard());
    card.getByRole("checkbox", { name: "Belge bilgilerini de temizle" }).focus();
    await userEvent.keyboard("{Control>}s{/Control}");
    expect(card.getByRole("button", { name: "Vazgeç" })).toHaveFocus();
    expect(saveDocument).not.toHaveBeenCalled();
  });

  it("Ctrl+W then Kaydet on a doc with unsaved erasures opens the card; Vazgeç keeps the tab", async () => {
    await eraseThenKey("{Control>}w{/Control}");
    await userEvent.click(within(await screen.findByRole("alertdialog", { name: "a.pdf kaydedilsin mi?" })).getByRole("button", { name: "Kaydet" }));
    await userEvent.click(within(await confirmCard()).getByRole("button", { name: "Vazgeç" })); await flush();
    expect(screen.getByRole("tab", { name: "a.pdf" })).toBeInTheDocument();
    expect(saveDocument).not.toHaveBeenCalled();
  });

  it.each(["Sil", "Uygula · 1"])("%s shows the unsupported-content text with the page", async (button) => {
    await startWithDraft();
    erase.mockRejectedValueOnce(new CoreError("redact_unsupported_content", undefined, 3));
    await userEvent.click(screen.getByRole("button", { name: button })); await flush();
    expect(screen.getByRole("alert")).toHaveTextContent("Bu sayfanın içeriği güvenle silinemiyor (sayfa 3); hiçbir şey değişmedi.");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(draftButton()).toBeInTheDocument();
    expect(saveDocument).not.toHaveBeenCalled();
  });

  it.each(["Sil", "Uygula · 1"])("%s asks before erasing a pending correction and cancellation keeps the draft", async (button) => {
    await startWithDraft();
    erase.mockRejectedValueOnce(new CoreError("correction_pending"));
    await userEvent.click(screen.getByRole("button", { name: button }));
    const card = within(await correctionCard());
    expect(card.getByRole("button", { name: "Vazgeç" })).toHaveFocus();
    expect(erase).toHaveBeenCalledExactlyOnceWith(1);
    await userEvent.click(card.getByRole("button", { name: "Vazgeç" })); await flush();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(draftButton()).toBeInTheDocument();
    expect(erase).toHaveBeenCalledExactlyOnceWith(1);
    expect(saveDocument).not.toHaveBeenCalled();
  });

  it.each(["Sil", "Uygula · 1", "Farklı kaydet"])("%s retries erase once after confirmation", async (button) => {
    if (button === "Farklı kaydet") docs.a = { ...docs.a, redacted: 2 };
    await startWithDraft();
    erase.mockRejectedValueOnce(new CoreError("correction_pending"));
    prepareErase();
    await userEvent.click(screen.getByRole("button", { name: button }));
    const accept = within(await correctionCard()).getByRole("button", { name: "Sil" });
    expect(accept).toHaveClass("dng");
    expect(erase).toHaveBeenCalledExactlyOnceWith(1);
    fireEvent.click(accept); fireEvent.click(accept); await flush();
    expect(erase.mock.calls).toEqual([[1], [1, true]]);
    expect(draftButton()).toBeNull();
    if (button !== "Sil") expect(await confirmCard()).toBeInTheDocument();
    expect(saveDocument).not.toHaveBeenCalled();
  });

  it.each([
    ["noText", "Bu alanda silinecek metin yok."],
    ["imageText", "Bu alandaki yazı bir görüntü; yalnız metin silinemez. Beyaz ya da siyah dolgu seçin."],
    ["clipText", "Bu alandaki metin bir görselin biçimini oluşturuyor; yalnız metin silinemez."],
    ["unreachableText", "Bu alandaki metin silinemeyen bir katmanda."],
    ["partialLetter", "İşaret bir harfin yalnız bir kısmını kaplıyor olabilir. Alanı, harfi tümüyle içine alacak biçimde genişletip yeniden deneyin."],
  ] as const)("shows the %s refusal and highlights the offending draft", async (reason, message) => {
    const refused = { ...draft, id: draft.id + 1, fill: "textOnly" } satisfies DraftView;
    docs.a = { ...docs.a, drafts: 2 };
    readDrafts.mockResolvedValue([draft, refused]);
    erase.mockRejectedValueOnce(new CoreError("redact_refused", undefined, undefined, refused.id, reason));
    await start(); await enter();
    await userEvent.click(screen.getByRole("button", { name: "Sil" })); await flush();
    expect(screen.getByRole("alert")).toHaveTextContent(message);
    expect(screen.getByRole("button", { name: "Silme taslağı", pressed: true })).toHaveAttribute("data-draft-id", String(refused.id));
    expect(screen.getAllByRole("button", { name: "Silme taslağı" })).toHaveLength(2);
    expect(screen.queryByLabelText(t("tabs.unsaved"))).toBeNull();
    expect(saveDocument).not.toHaveBeenCalled();
  });

  it("jumps to a refused draft on a different page", async () => {
    const refused = { ...draft, page: 2, id: draft.id + 1 };
    docs.a = { ...docs.a, drafts: 2 };
    readDrafts.mockResolvedValue([draft, refused]);
    erase.mockRejectedValueOnce(new CoreError("redact_refused", undefined, undefined, refused.id, "noText"));
    await start(); await enter();
    await userEvent.click(screen.getByRole("button", { name: "Sil" }));
    const canvas = document.querySelector<HTMLElement>(".canvas")!;
    const expected = scrollTopFor(layoutPages(docs.a.pages, 1, 1), { page: 3, offsetFrac: (refused.rect.y + refused.rect.h / 2) / 842 }, 900, pageGapDevicePx(1, 1));
    await waitFor(() => expect(canvas.scrollTop).toBeCloseTo(expected, 0));
    expect(screen.getByRole("button", { name: "Silme taslağı", pressed: true })).toHaveAttribute("data-draft-id", String(refused.id));
  });

  it.each([
    ["redact_verify_failed", "Silinen içerik dosyada hâlâ bulunuyor; kayıt yapılmadı."],
    ["redact_unsupported_image", "Dosyadaki bir görselin biçimi doğrulanamıyor; kayıt yapılmadı."],
  ] as const)("%s shows sticky error and keeps dirty", async (code, message) => {
    await startWithDraft();
    const info = prepareErase();
    saveDocument.mockRejectedValueOnce(new CoreError(code, info));
    await pressApply(); await acceptApply(); await overwrite();
    expect(screen.getByRole("alert")).toHaveTextContent(message);
    await act(async () => { await vi.advanceTimersByTimeAsync(NOTICE_MS * 2); });
    expect(screen.getByRole("alert")).toHaveTextContent(message);
    expect(screen.getByLabelText(t("tabs.unsaved"))).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Uygula · 3" })).toBeEnabled();
  });

  it("card and layer locked while saving", async () => {
    await startWithDraft(); prepareErase();
    const pending = deferred<SaveResult>();
    saveDocument.mockReturnValueOnce(pending.promise);
    await pressApply();
    expect(await confirmCard()).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Uygula · 3" })).toBeDisabled();
    expect(document.querySelector(".draft-layer")).toHaveClass("locked");
    await userEvent.keyboard("{Control>}s{/Control}");
    expect(saveDocument).not.toHaveBeenCalled();
    await acceptApply(); await overwrite();
    expect(saveDocument).toHaveBeenCalledOnce();
    expect(screen.queryByRole("alertdialog", { name: confirmTitle })).toBeNull();
    expect(screen.getByRole("button", { name: "Uygula · 3" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Sil" })).toBeDisabled();
    expect(document.querySelector(".draft-layer")).toHaveClass("locked");
    docs.b = { ...docs.b, redacted: 1 };
    await open("b");
    await pressApply();
    const secondCard = within(await confirmCard());
    expect(secondCard.getByText(/^1 yer/)).toBeInTheDocument();
    await userEvent.click(secondCard.getByRole("button", { name: "Vazgeç" }));
    await userEvent.click(screen.getByRole("tab", { name: "a.pdf" }));
    expect(document.querySelector(".draft-layer")).toHaveClass("locked");
    await act(async () => pending.resolve({ doc: { ...docs.a, drafts: 0, canUndo: false }, historyCleared: true, warnings: [], redactionVerified: true }));
    expect(document.querySelector(".draft-layer")).not.toHaveClass("locked");
  });

  it("starts with white fill on first entry", async () => {
    await start(); await enter();
    expect(screen.getByRole("radio", { name: "Beyaz dolgu" })).toBeChecked();
  });

  it("keeps the redaction toolbar space when the search card opens", async () => {
    const nativeRect = HTMLElement.prototype.getBoundingClientRect;
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this.matches(".canvas")) return new DOMRect(0, 10, 1200, 900);
      if (this.matches(".ann-bar")) return new DOMRect(0, 30, 300, 44);
      if (this.matches(".ann-stack")) return new DOMRect(0, 30, 300, this.querySelector(".redact-find") ? 440 : 44);
      return nativeRect.call(this);
    });
    const resize = new Set<() => void>();
    vi.stubGlobal("ResizeObserver", class {
      observe() {}
      unobserve() {}
      disconnect() {}
      constructor(callback: () => void) { resize.add(callback); }
    });
    try {
      await start(); await enter();
      const canvas = document.querySelector<HTMLElement>(".canvas")!;
      expect(canvas.style.getPropertyValue("--toolbar-space")).toBe("80px");
      await userEvent.click(within(toolbar()!).getByRole("button", { name: "Ara" }));
      expect(screen.getByRole("textbox", { name: t("redact.findField") })).toBeVisible();
      act(() => resize.forEach((callback) => callback()));
      expect(canvas.style.getPropertyValue("--toolbar-space")).toBe("80px");
      expect(canvas.scrollTop).toBe(0);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it.each([
    { canvasHeight: 900, cardBottom: 300, targetY: 600 },
    { canvasHeight: 762, cardBottom: 493, targetY: 628 },
    { canvasHeight: 762, cardBottom: 700, targetY: 381 },
  ])("a redaction result scrolls to y=$targetY with card bottom $cardBottom on a $canvasHeight px canvas", async ({ canvasHeight, cardBottom, targetY }) => {
    const rect = { x: 50, y: 600, w: 40, h: 20 };
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(canvasHeight);
    docs.a = { ...docs.a, keys: ["0:0:0", "0:1:0", "0:2:0"], renderKeys: ["0:0:0", "0:1:0", "0:2:0"] };
    findText.mockResolvedValue({ hits: [{ page: 1, text: "Ad", rects: [rect] }], noTextPages: [], failedPages: [], hiddenHits: 0, truncated: false });
    await start(); await enter();
    await userEvent.click(within(toolbar()!).getByRole("button", { name: "Ara" }));
    const field = screen.getByRole("textbox", { name: t("redact.findField") });
    fireEvent.change(field, { target: { value: "Ad" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(250); });
    const canvas = document.querySelector(".canvas") as HTMLElement;
    vi.spyOn(canvas, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 48, 1200, canvasHeight));
    const card = field.closest(".redact-find")!;
    vi.spyOn(card, "getBoundingClientRect").mockReturnValue(new DOMRect(350, 100, 440, cardBottom - 52));
    expect(canvas.scrollTop).toBe(0);
    await userEvent.click(screen.getByRole("button", { name: "Ad Sayfa 2" }));
    const boxes = layoutPages(docs.a.pages, 1, 1);
    expect(canvas.scrollTop).toBeCloseTo(pageGapDevicePx(1, 1) + boxes[1].top + boxes[1].height * (610 / 842) - targetY, 0);
    expect(applyDraft).not.toHaveBeenCalled();
  });

  it.each([false, true])("new Find drafts use the toolbar fill (selected draft: %s)", async (selected) => {
    const rect = { x: 50, y: 60, w: 40, h: 20 };
    const original = { ...draft, fill: "black" as const };
    docs.a = { ...docs.a, keys: ["0:0:0", "0:1:0", "0:2:0"], renderKeys: ["0:0:0", "0:1:0", "0:2:0"], drafts: selected ? 1 : 0 };
    readDrafts.mockResolvedValue(selected ? [original] : []);
    findText.mockResolvedValue({ hits: [{ page: 0, text: "Ad", rects: [rect] }], noTextPages: [], failedPages: [], hiddenHits: 0, truncated: false });
    const edit = deferred<DraftResult>();
    applyDraft.mockReturnValueOnce(edit.promise);
    await start(); await enter();
    if (selected) await userEvent.click(draftButton()!);
    else await userEvent.click(screen.getByRole("radio", { name: "Siyah dolgu" }));
    expect(screen.getByRole("radio", { name: "Siyah dolgu" })).toBeChecked();
    await userEvent.click(within(toolbar()!).getByRole("button", { name: "Ara" }));
    fireEvent.change(screen.getByRole("textbox", { name: t("redact.findField") }), { target: { value: "Ad" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(250); });
    const checkbox = screen.getByRole("checkbox", { name: "Ad Sayfa 1" });
    checkbox.focus();
    await userEvent.keyboard(" ");
    expect(applyDraft).toHaveBeenCalledExactlyOnceWith(1, { add: [{ page: 0, rect, fill: "black" }] });
    expect(checkbox).toHaveAttribute("aria-disabled", "true");
    expect(checkbox).toHaveFocus();
    await userEvent.keyboard(" ");
    expect(applyDraft).toHaveBeenCalledOnce();
    await act(async () => { edit.resolve({ info: { ...docs.a, drafts: docs.a.drafts + 1 }, drafts: [
      ...(selected ? [original] : []), { id: 8, page: 0, rect, fill: "black" },
    ] }); });
    expect(checkbox).toBeChecked();
    expect(checkbox).toHaveFocus();
  });

  it("keeps black fill and resets the tool when closed and reopened", async () => {
    await start(); await enter();
    await userEvent.click(screen.getByRole("radio", { name: "Siyah dolgu" }));
    await userEvent.click(screen.getByRole("button", { name: "Metin seç" }));
    await userEvent.click(screen.getByRole("button", { name: t("redact.close") }));
    expect(toolbar()).toBeNull();
    await enter();
    expect(screen.getByRole("radio", { name: "Siyah dolgu" })).toBeChecked();
    expect(screen.getByRole("button", { name: "Metin seç" })).toHaveAttribute("aria-pressed", "false");
  });

  it("keeps black fill after the last document is closed", async () => {
    await start(); await enter();
    await userEvent.click(screen.getByRole("radio", { name: "Siyah dolgu" }));
    await userEvent.click(screen.getByRole("button", { name: t("tabs.close") }));
    expect(toolbar()).toBeNull();
    await open("b");
    await enter();
    expect(screen.getByRole("radio", { name: "Siyah dolgu" })).toBeChecked();
  });

  it("reopening the mode reuses the draft list and recoloring refreshes it", async () => {
    await startWithDraft();
    await userEvent.keyboard("{Escape}"); await enter();
    expect(readDrafts).toHaveBeenCalledExactlyOnceWith(1);
    await userEvent.click(draftButton()!);
    const recolored = { ...draft, fill: "black" } satisfies DraftView;
    applyDraft.mockResolvedValue({ info: { ...docs.a }, drafts: [recolored] });
    await userEvent.click(screen.getByRole("radio", { name: "Siyah dolgu" })); await flush();
    expect(applyDraft).toHaveBeenCalledExactlyOnceWith(1, { update: recolored });
    expect(draftButton()).toHaveClass("black");
    expect(draftButton()).toHaveAttribute("aria-pressed", "true");
    expect(screen.queryAllByLabelText(t("tabs.unsaved"))).toHaveLength(0);
  });

  it("recolors every unselected draft in one edit before Sil", async () => {
    docs.a = { ...docs.a, drafts: 2, canUndo: true };
    let pending: DraftView[] = [draft, { ...draft, id: 8, rect: { ...draft.rect, y: 70 } }];
    readDrafts.mockResolvedValue(pending);
    applyDraft.mockImplementation(async (_, op) => {
      if ("updateFill" in op) pending = pending.map((item) => ({ ...item, fill: op.updateFill }));
      return { info: docs.a, drafts: pending };
    });
    erase.mockImplementation(async () => {
      expect(pending.map((item) => item.fill)).toEqual(["black", "black"]);
      return { info: { ...docs.a, drafts: 0, redacted: 2 }, drafts: [], droppedHistory: false };
    });
    await start(); await enter();
    await userEvent.click(screen.getByRole("radio", { name: "Siyah dolgu" })); await flush();
    expect(applyDraft).toHaveBeenCalledExactlyOnceWith(1, { updateFill: "black" });
    expect(screen.getAllByRole("button", { name: "Silme taslağı" }).map((item) => item.classList.contains("black"))).toEqual([true, true]);
    const black = screen.getByRole("radio", { name: "Siyah dolgu" });
    expect(black).toHaveAttribute("aria-checked", "true");
    await userEvent.click(black); await flush();
    expect(applyDraft).toHaveBeenCalledTimes(2);
    await userEvent.click(screen.getByRole("button", { name: "Sil" })); await flush();
    expect(erase).toHaveBeenCalledExactlyOnceWith(1);
    expect(screen.getByRole("button", { name: "Uygula · 2" })).toBeEnabled();
  });

  it("keeps the previous toolbar fill until recoloring succeeds", async () => {
    docs.a = { ...docs.a, drafts: 1 };
    readDrafts.mockResolvedValue([draft]);
    let fail!: (error: Error) => void;
    applyDraft.mockReturnValueOnce(new Promise((_resolve, reject) => { fail = reject; }));
    await start(); await enter();
    const white = screen.getByRole("radio", { name: "Beyaz dolgu" });
    await userEvent.click(screen.getByRole("radio", { name: "Siyah dolgu" }));
    const checkedWhilePending = white.getAttribute("aria-checked");
    await act(async () => fail(new Error("edit failed")));
    expect(screen.getByRole("alert")).toHaveTextContent(t("error.internal"));
    expect(checkedWhilePending).toBe("true");
    expect(white).toHaveAttribute("aria-checked", "true");
  });

  it("Delete removes selected draft", async () => {
    await startWithDraft();
    applyDraft.mockResolvedValue({ info: { ...docs.a, drafts: 0 }, drafts: [] });
    await userEvent.click(draftButton()!);
    const layer = draftButton()!.closest(".draft-layer");
    await userEvent.keyboard("{Delete}"); await flush();
    expect(applyDraft).toHaveBeenCalledExactlyOnceWith(1, { delete: [draft.id] });
    expect(draftButton()).toBeNull();
    expect(layer).toHaveFocus();
    expect(screen.getByRole("button", { name: "Sil" })).toBeDisabled();
    expect(screen.queryAllByLabelText(t("tabs.unsaved"))).toHaveLength(0);
  });

  it("Esc order: drawing, selection, find card, mode", async () => {
    await startWithDraft();
    await userEvent.click(draftButton()!);
    const layer = draftButton()!.closest(".draft-layer")!;
    fireEvent.pointerDown(draftButton()!, { pointerId: 1, button: 0, clientX: 25, clientY: 35 });
    fireEvent.pointerMove(layer, { pointerId: 1, clientX: 35, clientY: 45 });
    await userEvent.keyboard("{Escape}");
    fireEvent.pointerUp(layer, { pointerId: 1, clientX: 35, clientY: 45 });
    expect(applyDraft).not.toHaveBeenCalled();
    expect(draftButton()).toHaveAttribute("aria-pressed", "true");
    const find = screen.getByRole("button", { name: "Ara" });
    await userEvent.click(find);
    await userEvent.keyboard("{Escape}");
    expect(draftButton()).toHaveAttribute("aria-pressed", "false");
    expect(find).toHaveAttribute("aria-expanded", "true");
    await userEvent.keyboard("{Escape}");
    expect(find).toHaveAttribute("aria-expanded", "false");
    expect(toolbar()).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    expect(toolbar()).toBeNull();
    expect(draftButton()).toBeNull();
  });

  it("erase calls erase and refreshes drafts and pages", async () => {
    await startWithDraft();
    erase.mockResolvedValue({ info: { ...docs.a, drafts: 0, keys: ["e0", "k1", "k2"], renderKeys: ["e0", "k1", "k2"] }, drafts: [], droppedHistory: true });
    const before = screenRenderCount.get(1)!;
    const pageBefore = draftButton()!.closest(".page");
    await userEvent.click(screen.getByRole("button", { name: "Sil" })); await flush();
    expect(readDrafts).toHaveBeenCalledExactlyOnceWith(1);
    expect(erase).toHaveBeenCalledExactlyOnceWith(1);
    expect(draftButton()).toBeNull();
    expect(pageBefore).not.toBeInTheDocument();
    expect(screenRenderCount.get(1)).toBeGreaterThan(before);
    expect(screen.getAllByLabelText(t("tabs.unsaved")).length).toBeGreaterThan(0);
    expect(screen.getByText(t("mark.historyDropped"))).toBeInTheDocument();
  });

  it("erase failure shows page number", async () => {
    await startWithDraft();
    erase.mockRejectedValue(new CoreError("redact_failed", undefined, 3));
    await userEvent.click(screen.getByRole("button", { name: "Sil" })); await flush();
    expect(screen.getByText("3. sayfada silme yapılamadı; belge değiştirilmedi.")).toBeInTheDocument();
    expect(draftButton()).toBeInTheDocument();
    expect(screen.queryAllByLabelText(t("tabs.unsaved"))).toHaveLength(0);
  });

  it("undo after erase refreshes drafts", async () => {
    await startWithDraft();
    erase.mockResolvedValue({ info: { ...docs.a, drafts: 0, redacted: 1, keys: ["e0", "k1", "k2"], renderKeys: ["e0", "k1", "k2"] }, drafts: [], droppedHistory: false });
    undoPages.mockResolvedValue({ ...docs.a, canRedo: true });
    redoPages.mockResolvedValue({ ...docs.a, drafts: 0, redacted: 1, keys: ["e0", "k1", "k2"], renderKeys: ["e0", "k1", "k2"] });
    await userEvent.click(screen.getByRole("button", { name: "Sil" })); await flush();
    expect(draftButton()).toBeNull();
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    expect(readDrafts).toHaveBeenCalledTimes(2);
    expect(draftButton()).toBeInTheDocument();
    readDrafts.mockResolvedValue([]);
    await userEvent.keyboard("{Control>}y{/Control}"); await flush();
    expect(readDrafts).toHaveBeenCalledTimes(3);
    expect(draftButton()).toBeNull();
  });

  it("Delete with focus on the title-bar Search button deletes the selected draft", async () => {
    await startWithDraft();
    applyDraft.mockResolvedValue({ info: { ...docs.a, drafts: 0 }, drafts: [] });
    await userEvent.click(draftButton()!);
    const search = screen.getByRole("button", { name: "Belgede ara" });
    search.focus();
    fireEvent.keyDown(search, { key: "Delete" }); await flush();
    expect(applyDraft).toHaveBeenCalledExactlyOnceWith(1, { delete: [draft.id] });
  });

  it("locks the layer during draft edits and Sil, and preserves draft keyboard focus on lock", async () => {
    await startWithDraft();
    await userEvent.click(draftButton()!);
    const layer = draftButton()!.closest(".draft-layer")!;
    const edit = deferred<DraftResult>();
    applyDraft.mockReturnValueOnce(edit.promise);
    await userEvent.keyboard("{Delete}");
    expect(layer).toHaveClass("locked");
    expect(layer).toHaveFocus();
    const sil = screen.getByRole("button", { name: "Sil" });
    expect(sil).toBeDisabled();
    await act(async () => { edit.resolve({ info: { ...docs.a }, drafts: [draft] }); });
    expect(layer).not.toHaveClass("locked");

    const erased = deferred<EraseResult>();
    erase.mockReturnValueOnce(erased.promise);
    await userEvent.click(sil);
    expect(erase).toHaveBeenCalledOnce();
    expect(layer).toHaveClass("locked");
    await act(async () => { erased.resolve({ info: { ...docs.a, drafts: 0 }, drafts: [], droppedHistory: false }); });
    expect(layer).not.toHaveClass("locked");
  });

  it("queues rapid history requests and keeps the previous drafts visible until the read finishes", async () => {
    await startWithDraft();
    await userEvent.click(draftButton()!);
    const first = deferred<DocInfo>();
    const firstRead = deferred<DraftView[]>();
    undoPages.mockReturnValueOnce(first.promise)
      .mockResolvedValueOnce({ ...docs.a, canUndo: false, canRedo: true, drafts: 0 });
    readDrafts.mockReturnValueOnce(firstRead.promise).mockResolvedValueOnce([]).mockResolvedValueOnce([draft]);
    redoPages.mockResolvedValueOnce({ ...docs.a, canRedo: true });

    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    expect(undoPages).toHaveBeenCalledOnce();
    expect(draftButton()!.closest(".draft-layer")).toHaveClass("locked");
    expect(draftButton()!.closest(".draft-layer")).toHaveFocus();
    await userEvent.click(screen.getByRole("button", { name: "Geri al" }));
    await userEvent.keyboard("{Control>}y{/Control}"); await flush();
    expect(undoPages).toHaveBeenCalledOnce();
    expect(redoPages).not.toHaveBeenCalled();

    await act(async () => { first.resolve({ ...docs.a, canRedo: true }); });
    expect(readDrafts).toHaveBeenCalledTimes(2);
    expect(draftButton()).toHaveAttribute("aria-pressed", "true");
    expect(undoPages).toHaveBeenCalledOnce();
    await act(async () => { firstRead.resolve([draft]); }); await flush();
    expect(undoPages.mock.calls).toEqual([[1], [1]]);
    expect(redoPages).toHaveBeenCalledExactlyOnceWith(1);
    expect(draftButton()!.closest(".draft-layer")).not.toHaveClass("locked");
  });

  it("tools menu has Kalıcı sil and it can be pinned", async () => {
    await start();
    expect(railButton()).toBeNull();
    const item = await menuItem();
    const pin = within(item.parentElement!).getByRole("menuitemcheckbox");
    await userEvent.click(pin);
    expect(pin).toHaveAttribute("aria-checked", "true");
    await userEvent.keyboard("{Escape}");
    await userEvent.click(railButton()!);
    expect(toolbar()).toBeInTheDocument();
  });

  it("redact mode excludes annotate and form modes", async () => {
    await start();
    const annotate = screen.getByRole("button", { name: t("mark.open") });
    const form = screen.getByRole("button", { name: t("form.open") });
    for (const button of [annotate, form]) {
      await userEvent.click(button);
      expect(button).toHaveAttribute("aria-pressed", "true");
      await enter();
      expect(toolbar()).toBeInTheDocument();
      expect(button).toHaveAttribute("aria-pressed", "false");
      await userEvent.click(screen.getByRole("radio", { name: "Siyah dolgu" }));
      await userEvent.click(button);
      expect(toolbar()).toBeNull();
      expect(button).toHaveAttribute("aria-pressed", "true");
      await enter();
      expect(screen.getByRole("radio", { name: "Siyah dolgu" })).toBeChecked();
      await userEvent.keyboard("{Escape}");
    }
  });

  it("intro notice once per document", async () => {
    const intro = "İşaretlediğiniz yerler Sil'e basınca ekrandan, Uygula ile dosyadan silinir.";
    await start(); await enter();
    expect(screen.getByText(intro)).toBeInTheDocument();
    await expireNotice();
    await userEvent.keyboard("{Escape}"); await enter();
    expect(screen.queryByText(intro)).toBeNull();
    await open("b");
    expect(screen.getByText(intro)).toBeInTheDocument();
  });

  it("no-permission notice but mode works", async () => {
    docPropsMock.mockResolvedValueOnce({ ...await docPropsMock(), canModify: false });
    docs.a = { ...docs.a, drafts: 1 };
    await start(); await enter();
    expect(screen.getByText(t("redact.intro"))).toBeInTheDocument();
    await expireNotice();
    expect(screen.getByText("Bu belgede düzenleme izni yok · yine de silebilirsiniz")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Sil" })).toBeEnabled();
    await userEvent.click(screen.getByRole("button", { name: "Metin seç" }));
    expect(screen.getByRole("button", { name: "Metin seç" })).toHaveAttribute("aria-pressed", "true");
    await expireNotice();
    await userEvent.keyboard("{Escape}"); await enter();
    expect(screen.queryByText("Bu belgede düzenleme izni yok · yine de silebilirsiniz")).toBeNull();
    expect(docPropsMock).toHaveBeenCalledTimes(2); // ilk sahte sonuç kurulumu ve ilk mod açılışı
  });

  it("a file-change warning interrupts redaction notices and the queue resumes afterwards", async () => {
    await start(); await enter();
    expect(screen.getByText(t("redact.intro"))).toBeInTheDocument();
    fileStatus.mockResolvedValue("missing");
    await act(async () => { await vi.advanceTimersByTimeAsync(FILE_CHECK_MS); });
    expect(screen.getByText(t("external.missing"))).toBeInTheDocument();
    expect(screen.queryByText(t("redact.intro"))).toBeNull();
    fileStatus.mockResolvedValue("same");
    await act(async () => { await vi.advanceTimersByTimeAsync(FILE_CHECK_MS); });
    expect(screen.queryByText(t("external.missing"))).toBeNull();
    expect(screen.getByText(t("redact.intro"))).toBeInTheDocument();
  });

  it("erase and apply disabled while saving", async () => {
    docs.a = { ...docs.a, drafts: 2, redacted: 1 };
    readDrafts.mockResolvedValue([draft]);
    await start(); await enter();
    expect(screen.getByRole("button", { name: "Sil" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Uygula · 3" })).toBeEnabled();
    await userEvent.click(draftButton()!);
    const { save } = await import("@tauri-apps/plugin-dialog");
    vi.mocked(save).mockResolvedValueOnce("copy.pdf");
    let done!: (r: Awaited<ReturnType<typeof saveDocument>>) => void;
    saveDocument.mockReturnValueOnce(new Promise((r) => { done = r; }));
    // Bekleyen taslaklar kart açılmadan önce silinir; taslak katmanı kilit denetimi için görünür kalsın diye sonuç taslağı yine döner.
    erase.mockResolvedValueOnce({ info: { ...docs.a, drafts: 0, redacted: 3, redactedObjects: 2, canUndo: true }, drafts: [draft], droppedHistory: false });
    await userEvent.click(screen.getByRole("button", { name: t("file.saveAs") })); await flush();
    await acceptApply(); await flush(); // silme kaydedilmemiş: Farklı kaydet önce kartı açar
    expect(saveDocument).toHaveBeenCalledOnce();
    expect(screen.getByRole("button", { name: "Sil" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Uygula · 3" })).toBeDisabled();
    const layer = draftButton()!.closest(".draft-layer") as HTMLElement;
    expect(layer).toHaveClass("locked");
    act(() => { layer.focus(); });
    await userEvent.keyboard("{Delete}");
    expect(applyDraft).not.toHaveBeenCalled();
    const refresh = deferred<DraftView[]>();
    readDrafts.mockReturnValueOnce(refresh.promise);
    await act(async () => { done({ doc: { ...docs.a }, historyCleared: false, warnings: [], redactionVerified: false }); });
    expect(readDrafts).toHaveBeenCalledTimes(2);
    expect(draftButton()).toHaveAttribute("aria-pressed", "true");
    expect(layer).not.toHaveClass("locked");
    await act(async () => { refresh.resolve([draft]); });
    expect(screen.getByRole("button", { name: "Sil" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Uygula · 3" })).toBeEnabled();
    vi.mocked(save).mockClear();
  });

  it("Esc closes find card then mode and returns focus", async () => {
    await start(); await enter();
    const find = screen.getByRole("button", { name: "Ara" });
    await userEvent.click(find);
    expect(find).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("textbox", { name: t("redact.findField") })).toHaveFocus();
    await userEvent.keyboard("{Escape}");
    expect(find).toHaveAttribute("aria-expanded", "false");
    expect(find).toHaveFocus();
    expect(toolbar()).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    expect(toolbar()).toBeNull();
    expect(toolsButton()).toHaveFocus();

    const item = await menuItem();
    await userEvent.click(within(item.parentElement!).getByRole("menuitemcheckbox"));
    await userEvent.keyboard("{Escape}");
    await userEvent.click(railButton()!);
    await userEvent.keyboard("{Escape}");
    expect(toolbar()).toBeNull();
    expect(railButton()).toHaveFocus();
  });

  it.each([0, 1])("draft-only undo and redo keep a clean tab clean (%s drafts after undo)", async (draftCount) => {
    docs.a = { ...docs.a, drafts: 1, canUndo: true };
    undoPages.mockResolvedValue({ ...docs.a, drafts: draftCount, canUndo: false, canRedo: true });
    redoPages.mockResolvedValue(docs.a);
    await start();
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    expect(undoPages).toHaveBeenCalledWith(1);
    expect(screen.queryAllByLabelText(t("tabs.unsaved"))).toHaveLength(0);
    await userEvent.keyboard("{Control>}y{/Control}"); await flush();
    expect(redoPages).toHaveBeenCalledWith(1);
    expect(screen.queryAllByLabelText(t("tabs.unsaved"))).toHaveLength(0);
  });

  it("undo marks the tab dirty when page content changes with drafts present", async () => {
    docs.a = { ...docs.a, drafts: 1, canUndo: true };
    undoPages.mockResolvedValue({ ...docs.a, keys: ["new", "k1", "k2"], renderKeys: ["new", "k1", "k2"], canUndo: false, canRedo: true });
    await start();
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    expect(screen.getByLabelText(t("tabs.unsaved"))).toBeInTheDocument();
  });
});

describe("App tabs", () => {
  it("switching A → B → C → A paints A from cache without requesting its pages again", async () => {
    const putImageData = vi.fn();
    vi.mocked(HTMLCanvasElement.prototype.getContext).mockImplementation(function (this: HTMLCanvasElement) {
      return this.closest(".page") ? { putImageData } as unknown as CanvasRenderingContext2D : null;
    });
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b"); await open("r");
    const before = screenRenderCount.get(1)!;
    expect(before).toBeGreaterThan(0);
    putImageData.mockClear();
    await userEvent.click(screen.getByRole("tab", { name: "a.pdf" })); await flush();
    expect(putImageData).toHaveBeenCalled();
    expect(screenRenderCount.get(1)).toBe(before);
  });

  it("switching A → B → C → D → A renders A again", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b"); await open("r"); await open("m1");
    const before = screenRenderCount.get(1)!;
    expect(before).toBeGreaterThan(0);
    await userEvent.click(screen.getByRole("tab", { name: "a.pdf" })); await flush();
    expect(screenRenderCount.get(1)).toBeGreaterThan(before);
  });

  it("three recently active documents share the 256 MiB bitmap budget", async () => {
    screenBitmapSize = { width: 8192, height: 4608 }; // 144 MiB per bitmap, without allocating the pixel buffer
    const set = vi.spyOn(LruCache.prototype, "set");
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b"); await open("r");
    expect(set.mock.calls.map(([key]) => key.split(":")[0])).toEqual(expect.arrayContaining(["1", "2", "5"]));
    const caches = new Set(set.mock.contexts.filter((cache) => cache instanceof LruCache));
    const total = [...caches].reduce((bytes, cache) => bytes + cache.totalBytes, 0);
    expect(total).toBeGreaterThan(0);
    expect(total).toBeLessThanOrEqual(CACHE_BUDGET_BYTES);
  });

  it("closing an inactive tab drops its cache even if its document id is reused", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b");
    const before = screenRenderCount.get(1)!;
    const tab = screen.getByRole("tab", { name: "a.pdf" }).closest(".tab") as HTMLElement;
    await userEvent.click(within(tab).getByRole("button", { name: "Sekmeyi kapat" })); await flush();
    expect(closeDocument).toHaveBeenCalledExactlyOnceWith(1);
    await open("a");
    expect(screenRenderCount.get(1)).toBeGreaterThan(before);
  });

  it("each opened file gets its own tab, the newest active", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b");
    expect(screen.getAllByRole("tab").map((x) => [x.textContent, x.getAttribute("aria-selected")])).toEqual([["a.pdf", "false"], ["b.pdf", "true"]]);
  });
  it("Ctrl+W closes the active tab and its document, then the neighbour is active", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b");
    await userEvent.keyboard("{Control>}w{/Control}");
    expect(closeDocument).toHaveBeenCalledWith(2);
    expect(screen.getAllByRole("tab").map((x) => x.textContent)).toEqual(["a.pdf"]);
  });
  it("app shortcuts do not run behind the signature dialog, even when focus is on the body", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b");
    await userEvent.click(screen.getByRole("button", { name: "İşaretle" }));
    await userEvent.click(screen.getByRole("button", { name: "İmza" }));
    expect(await screen.findByRole("dialog", { name: "İmza" })).toBeInTheDocument();
    (document.activeElement as HTMLElement | null)?.blur();
    await userEvent.keyboard("{Control>}w{/Control}");
    expect(closeDocument).not.toHaveBeenCalled();
  });
  it("switching tabs with the signature dialog open ends the tool: no dialog, no second list read", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b");
    await userEvent.click(screen.getByRole("button", { name: "İşaretle" }));
    await userEvent.click(screen.getByRole("button", { name: "İmza" }));
    expect(await screen.findByRole("dialog", { name: "İmza" })).toBeInTheDocument();
    const before = listSignatures.mock.calls.length;
    await userEvent.click(screen.getByRole("tab", { name: "a.pdf" }));
    await flush();
    expect(screen.queryByRole("dialog", { name: "İmza" })).toBeNull();
    expect(listSignatures.mock.calls.length).toBe(before);
  });
  it("opening the same file again activates the existing tab", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b"); await open("A");
    expect(screen.getAllByRole("tab")).toHaveLength(2);
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("a.pdf");
    expect(closeDocument).not.toHaveBeenCalled();
  });
  it("closing a loading tab closes the late document", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("big");
    await userEvent.click(screen.getByRole("button", { name: "Sekmeyi kapat" }));
    await act(async () => resolveBig()); await flush();
    expect(closeDocument).toHaveBeenCalledWith(9);
    expect(screen.queryAllByRole("tab")).toHaveLength(0);
  });
  it("closing one of two loading tabs of the same file keeps the shared document", async () => {
    slow.length = 0;
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("s"); await open("s");
    await userEvent.click(screen.getAllByRole("button", { name: "Sekmeyi kapat" })[0]);
    await act(async () => { slow.forEach((r) => r()); }); await flush();
    expect(closeDocument).not.toHaveBeenCalled();
    expect(screen.getAllByRole("tab")).toHaveLength(1);
    expect(document.querySelector('[data-page="0"]')).not.toBeNull();
  });
  it("a failed open does not steal focus from a tab the user switched to", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b"); await open("slowbad");
    await userEvent.click(screen.getByText("a.pdf"));
    await act(async () => rejectSlow()); await flush();
    expect(screen.getAllByRole("tab").map((x) => x.textContent)).toEqual(["a.pdf", "b.pdf"]);
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("a.pdf");
  });
  it("closing the last tab shows the home view", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "Sekmeyi kapat" }));
    expect(screen.getByText(t("viewer.dropHint"))).toBeInTheDocument();
  });
  it("a failed open keeps the current document and shows an error notice that stays until closed", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("bad");
    expect(screen.getAllByRole("tab").map((x) => x.textContent)).toEqual(["a.pdf"]);
    expect(screen.getByRole("alert")).toHaveTextContent(t("error.corrupt"));
    await act(async () => { vi.advanceTimersByTime(NOTICE_MS * 3); });
    expect(screen.getByRole("alert")).toHaveTextContent(t("error.corrupt"));
    await userEvent.click(within(screen.getByRole("alert")).getByRole("button", { name: t("notice.close") }));
    expect(screen.queryByRole("alert")).toBeNull();
  });
  it("open_in_other_window_silent for a single file", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("other-window");
    expect(screen.getAllByRole("tab").map((x) => x.textContent)).toEqual(["a.pdf"]);
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("a.pdf");
    expect(screen.queryByRole("alert")).toBeNull();
  });
  it("opening a locked file says it is locked, not that saving failed", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("locked");
    expect(screen.getByRole("alert")).toHaveTextContent(t("error.open_locked"));
    expect(screen.getByRole("alert")).not.toHaveTextContent(t("error.locked"));
  });
  it("a failed open from the first of two tabs keeps the first active", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b");
    await userEvent.click(screen.getByText("a.pdf"));
    await open("bad");
    expect(screen.getAllByRole("tab").map((x) => x.textContent)).toEqual(["a.pdf", "b.pdf"]);
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("a.pdf");
  });
  it("a failed open from a home tab keeps the home tab", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.keyboard("{Control>}t{/Control}");
    await open("bad");
    expect(screen.getAllByRole("tab")).toHaveLength(2);
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent(t("tabs.homeTitle"));
    expect(screen.getByRole("alert")).toHaveTextContent(t("error.corrupt"));
  });
  it("Ctrl+Shift+PageDown moves the active tab right; at the end nothing changes", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b"); await open("m1");
    const names = () => screen.getAllByRole("tab").map((x) => x.textContent);
    await userEvent.click(screen.getByText("a.pdf"));
    await userEvent.keyboard("{Control>}{Shift>}{PageDown}{/Shift}{/Control}");
    expect(names()).toEqual(["b.pdf", "a.pdf", "m1.pdf"]);
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("a.pdf");
    await userEvent.keyboard("{Control>}{Shift>}{PageDown}{/Shift}{/Control}");
    await userEvent.keyboard("{Control>}{Shift>}{PageDown}{/Shift}{/Control}");
    expect(names()).toEqual(["b.pdf", "m1.pdf", "a.pdf"]);
    await userEvent.keyboard("{Control>}{Shift>}{PageUp}{/Shift}{/Control}");
    expect(names()).toEqual(["b.pdf", "a.pdf", "m1.pdf"]);
    await userEvent.keyboard("{Control>}{Shift>}{PageUp}{/Shift}{/Control}");
    await userEvent.keyboard("{Control>}{Shift>}{PageUp}{/Shift}{/Control}"); // ilk sekmede etkisiz
    expect(names()).toEqual(["a.pdf", "b.pdf", "m1.pdf"]);
  });
  it("a newer notice replaces the shown one", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("bad");
    expect(screen.getByRole("alert")).toHaveTextContent(t("error.corrupt"));
    await open("locked");
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    expect(screen.getByRole("alert")).toHaveTextContent(t("error.open_locked"));
  });
  it("late notice from a document that is no longer active is dropped", async () => {
    fontDocs.add(1);
    let release = () => {}; gateDoc1 = new Promise<void>((r) => { release = r; });
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await open("b"); await flush();
    await act(async () => { release(); }); await flush();
    expect(noticeBar().queryByRole("status")).toBeNull();
  });
  it("font and downscale notices: the later one is shown", async () => {
    fontDocs.add(1); downAfterFirst.add(1);
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await flush();
    await act(async () => { vi.advanceTimersByTime(1); }); await flush();
    expect(noticeBar().getAllByRole("status")).toHaveLength(1);
    expect(noticeBar().getByRole("status")).toHaveTextContent(t("notice.downscaled"));
  });
  it("a failed file's notice survives the next dropped file opening", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["bad.pdf", "a.pdf"] } })); await flush();
    expect(screen.getAllByRole("tab").map((x) => x.textContent)).toEqual(["a.pdf"]);
    expect(screen.getByRole("alert")).toHaveTextContent(t("notice.openFailed", { count: 1, names: "bad.pdf" }));
  });
  it("a document's font notice is shown once, not again when returning to its tab", async () => {
    fontDocs.add(1);
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await flush();
    expect(noticeBar().getByRole("status")).toHaveTextContent(t("notice.fontSubstituted"));
    await open("b"); await flush();
    await userEvent.click(screen.getByText("a.pdf")); await flush();
    expect(noticeBar().queryByRole("status")).toBeNull();
  });
  it("a notice from the previous document does not linger over a newly opened one", async () => {
    fontDocs.add(1);
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await flush();
    expect(noticeBar().getByRole("status")).toHaveTextContent(t("notice.fontSubstituted"));
    await open("b"); await flush();
    expect(noticeBar().queryByRole("status")).toBeNull();
  });
  it("switching tabs flushes a pending position save", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b");
    await userEvent.keyboard("{Control>}+{/Control}");
    updatePosition.mockClear();
    await userEvent.click(screen.getByText("a.pdf"));
    expect(updatePosition).toHaveBeenCalledWith(2, expect.any(Number), 1.1, expect.any(Number), false);
  });
  it("switching tabs clears the notice at once", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b"); await open("bad");
    expect(screen.getByRole("alert")).toHaveTextContent(t("error.corrupt"));
    await userEvent.click(screen.getByText("a.pdf"));
    expect(screen.queryByRole("alert")).toBeNull();
  });
  it("Ctrl+* zooms in", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.keyboard("{Control>}*{/Control}");
    expect(screen.getByLabelText("Yakınlaştırma yüzdesi")).toHaveValue("110%");
  });
  it.each(["+", "=", "-", "0", "*"])("Ctrl+%s is default-prevented with and without a document tab", async (key) => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    const press = () => { const ev = new KeyboardEvent("keydown", { key, ctrlKey: true, cancelable: true, bubbles: true }); act(() => { window.dispatchEvent(ev); }); return ev.defaultPrevented; };
    expect(press()).toBe(true);
    await open("a");
    expect(press()).toBe(true);
    const shifted = new KeyboardEvent("keydown", { key, ctrlKey: true, shiftKey: true, cancelable: true, bubbles: true });
    act(() => { window.dispatchEvent(shifted); });
    expect(shifted.defaultPrevented).toBe(true);
  });
  it("Ctrl+Shift+- (key \"_\", keyCode 189) is default-prevented and does not change the zoom", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    const ev = new KeyboardEvent("keydown", { key: "_", keyCode: 189, ctrlKey: true, shiftKey: true, cancelable: true, bubbles: true });
    act(() => { window.dispatchEvent(ev); });
    expect(ev.defaultPrevented).toBe(true);
    expect(screen.getByLabelText("Yakınlaştırma yüzdesi")).toHaveValue("100%");
  });
  it("window-level Ctrl+wheel outside the canvas is prevented and does not zoom; plain wheel is not prevented", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    const send = (init: WheelEventInit) => { const ev = new WheelEvent("wheel", { bubbles: true, cancelable: true, ...init }); act(() => { document.body.dispatchEvent(ev); }); return ev; };
    expect(send({ ctrlKey: true, deltaY: -100 }).defaultPrevented).toBe(true);
    await act(async () => { vi.advanceTimersByTime(300); });
    expect(screen.getByLabelText("Yakınlaştırma yüzdesi")).toHaveValue("100%");
    expect(send({ deltaY: -100 }).defaultPrevented).toBe(false);
  });
  it("zoom is remembered per tab", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.keyboard("{Control>}+{/Control}{Control>}+{/Control}");
    await open("b"); expect(screen.getByLabelText("Yakınlaştırma yüzdesi")).toHaveValue("100%");
    await userEvent.click(screen.getByText("a.pdf")); expect(screen.getByLabelText("Yakınlaştırma yüzdesi")).toHaveValue("120%");
  });
  it("Ctrl+wheel updates the percentage live, Ctrl+0 resets it", async () => {
    const { container } = render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    const canvas = container.querySelector(".canvas") as HTMLElement;
    act(() => { canvas.dispatchEvent(new WheelEvent("wheel", { ctrlKey: true, deltaY: -100, bubbles: true, cancelable: true })); });
    expect(screen.getByLabelText("Yakınlaştırma yüzdesi")).toHaveValue("111%");
    await act(async () => { vi.advanceTimersByTime(300); });
    expect(screen.getByLabelText("Yakınlaştırma yüzdesi")).toHaveValue("111%");
    await userEvent.keyboard("{Control>}0{/Control}");
    expect(screen.getByLabelText("Yakınlaştırma yüzdesi")).toHaveValue("100%");
  });
  it.each([["Ctrl+0", "0", "100%"], ["Ctrl+=", "=", "100%"]])("%s during a gesture that dips below the committed zoom commits the gesture, then steps; no stale commit later", async (_n, key, want) => {
    const { container } = render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    const canvas = container.querySelector(".canvas") as HTMLElement, pct = () => screen.getByLabelText("Yakınlaştırma yüzdesi");
    act(() => { canvas.dispatchEvent(new WheelEvent("wheel", { ctrlKey: true, deltaY: 100, bubbles: true, cancelable: true })); }); // live 90%
    expect(pct()).toHaveValue("90%");
    await userEvent.keyboard(`{Control>}${key}{/Control}`);
    expect(pct()).toHaveValue(want);
    await act(async () => { vi.advanceTimersByTime(500); });
    expect(pct()).toHaveValue(want);
  });
  it("resume restores zoom and scroll position", async () => {
    const { container } = render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("r");
    expect(screen.getByLabelText("Yakınlaştırma yüzdesi")).toHaveValue("150%");
    const boxes = layoutPages(docs.r.pages, 1.5, 1);
    expect((container.querySelector(".canvas") as HTMLElement).scrollTop).toBeCloseTo(scrollTopFor(boxes, { page: 2, offsetFrac: 0.5 }, 900, pageGapDevicePx(1.5, 1)), 0);
  });
  it("saves the position after a quiet period", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await act(async () => { vi.advanceTimersByTime(POSITION_SAVE_MS); });
    expect(updatePosition).toHaveBeenLastCalledWith(1, 1, 1, expect.any(Number), false);
  });
  it("a zero-page document shows 0 / 0 and saves nothing", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("zero");
    expect(screen.getByRole("button", { name: "Sayfa 0 / 0" })).toBeDisabled();
    await act(async () => { vi.advanceTimersByTime(POSITION_SAVE_MS); });
    expect(updatePosition).not.toHaveBeenCalled();
  });
  it("Ctrl+Tab cycles tabs", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b");
    await userEvent.keyboard("{Control>}{Tab}{/Control}");
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("a.pdf");
  });
  it("Ctrl+Tab does not cycle tabs while typing in a text field", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b");
    const field = document.body.appendChild(document.createElement("textarea"));
    fireEvent.keyDown(field, { key: "Tab", ctrlKey: true });
    field.remove();
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("b.pdf");
  });
  it("Ctrl+Tab is field order only while the form bar is shown; with it hidden the tabs cycle", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b");
    await userEvent.click(screen.getByRole("button", { name: "Form doldur" }));
    await userEvent.keyboard("{Control>}{Tab}{/Control}");
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("b.pdf"); // çubuk görünür: sekme değişmez
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" })); // ayarlar açılınca form çubuğu gizlenir
    await userEvent.keyboard("{Control>}{Tab}{/Control}");
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("a.pdf");
  });
  it("Ctrl+Shift+Tab goes to the previous tab", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b");
    await userEvent.keyboard("{Control>}{Shift>}{Tab}{/Shift}{/Control}");
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("a.pdf");
  });
  it("Ctrl+W on the last tab shows the home view", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.keyboard("{Control>}w{/Control}");
    expect(screen.queryAllByRole("tab")).toHaveLength(0); expect(screen.getByText(t("viewer.dropHint"))).toBeInTheDocument();
  });
  it("Ctrl+plus changes zoom only on a document tab", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.keyboard("{Control>}t{/Control}{Control>}+{/Control}");
    expect(screen.getByLabelText("Yakınlaştırma yüzdesi")).toHaveValue("100%");
    await userEvent.click(screen.getByText("a.pdf"));
    await userEvent.keyboard("{Control>}+{/Control}");
    expect(screen.getByLabelText("Yakınlaştırma yüzdesi")).toHaveValue("110%");
  });
  it("letter shortcuts also work with Caps Lock on", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    fireEvent.keyDown(window, { key: "T", ctrlKey: true });
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent(t("tabs.homeTitle"));
    fireEvent.keyDown(window, { key: "W", ctrlKey: true });
    expect(screen.getAllByRole("tab")).toHaveLength(1);
  });
  it("Ctrl+T opens a home tab", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.keyboard("{Control>}t{/Control}");
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent(t("tabs.homeTitle"));
  });
  it("dropping files opens every PDF in its own tab and ignores others", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["a.pdf", "notlar.txt", "b.pdf"] } })); await flush();
    expect(screen.getAllByRole("tab")).toHaveLength(2);
  });
  it("dropping only non-PDF files shows a notice", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["notlar.txt"] } }));
    expect(noticeBar().getByRole("status")).toHaveTextContent(t("notice.notOpenable"));
  });
  it("opens a path that arrived before the listener was registered", async () => {
    takePendingPaths.mockResolvedValueOnce(["a.pdf"]);
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    expect(screen.getByRole("tab")).toHaveTextContent("a.pdf");
  });
  it("opens the startup document in a tab", async () => {
    takeStartupDocument.mockResolvedValueOnce({ path: "C:\\x\\a.pdf", fileName: "a.pdf", doc: docs.a, error: null });
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    expect(screen.getByRole("tab")).toHaveTextContent("a.pdf");
  });
  it("shows a startup open error as a quiet notice", async () => {
    takeStartupDocument.mockResolvedValueOnce({ path: "c.pdf", fileName: "c.pdf", doc: null, error: "corrupt" });
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    expect(screen.getByRole("alert")).toHaveTextContent(t("error.corrupt"));
    expect(screen.queryAllByRole("tab")).toHaveLength(0);
  });
  it("the gear opens settings, Escape closes them", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    expect(screen.getByRole("complementary", { name: "Ayarlar" })).toBeInTheDocument();
    await userEvent.keyboard("{Escape}"); expect(screen.queryByRole("complementary", { name: "Ayarlar" })).toBeNull();
  });
  it("a pointer down outside Settings closes the panel before the click", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    fireEvent.pointerDown(screen.getByRole("button", { name: "Tüm sekmeler" }));
    expect(screen.queryByRole("complementary", { name: "Ayarlar" })).toBeNull();
  });
  it("an inside click keeps Settings open and the gear closes it once", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    const gear = screen.getByRole("button", { name: "Ayarlar" });
    await userEvent.click(gear);
    await userEvent.click(screen.getByRole("radio", { name: "Koyu" }));
    expect(screen.getByRole("complementary", { name: "Ayarlar" })).toBeInTheDocument();
    await userEvent.click(gear);
    expect(screen.queryByRole("complementary", { name: "Ayarlar" })).toBeNull();
  });
  it("a modal card protects Settings from outside pointer downs", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    fireEvent.keyDown(window, { key: "p", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: "Yazdır" });
    fireEvent.pointerDown(dialog);
    expect(screen.getByRole("complementary", { name: "Ayarlar" })).toBeInTheDocument();
  });
  it("Ctrl+F opens the find box focused; Escape closes it and clears marks", async () => {
    searchPages.mockResolvedValue([{ page: 0, rects: [{ x: 72, y: 90, w: 50, h: 12 }] }]);
    const { container } = render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.keyboard("{Control>}f{/Control}");
    const box = screen.getByRole("searchbox", { name: "Belgede ara" }); expect(box).toHaveFocus();
    await userEvent.type(box, "Ahmet"); await act(async () => { vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS); }); await flush();
    expect(screen.getByText("1 / 1", { selector: ".cnt" })).toBeInTheDocument(); expect(container.querySelector(".hit")).not.toBeNull();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("searchbox", { name: "Belgede ara" })).toBeNull(); expect(container.querySelector(".hit")).toBeNull();
  });
  it("the current hit is the first one on or after the open page; the view never visits an earlier hit", async () => {
    docs.r = { ...mk(5, "r.pdf", 100), resume: { page: 50, zoom: 1, offsetFrac: 0.5, book: false } };
    let release: () => void = () => {};
    const gate = new Promise<void>((r) => { release = r; });
    searchPages.mockImplementation(async (...a: unknown[]) => {
      const from = a[2] as number;
      if (from === 0) return [{ page: 3, rects: [{ x: 72, y: 90, w: 50, h: 12 }] }];
      await gate;
      return from === 40 ? [{ page: 45, rects: [{ x: 72, y: 90, w: 50, h: 12 }] }, { page: 55, rects: [{ x: 72, y: 90, w: 50, h: 12 }] }] : [];
    });
    const { container } = render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("r");
    const canvas = container.querySelector(".canvas") as HTMLElement; const before = canvas.scrollTop;
    expect(before).toBeGreaterThan(10_000);
    await userEvent.keyboard("{Control>}f{/Control}");
    await userEvent.type(screen.getByRole("searchbox", { name: "Belgede ara" }), "x");
    await act(async () => { vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS); }); await flush();
    expect(canvas.scrollTop).toBe(before); expect(container.querySelector(".hit.cur")).toBeNull();
    release(); await flush(); await flush();
    expect(screen.getByText("3 / 3", { selector: ".cnt" })).toBeInTheDocument();
    expect(canvas.scrollTop).toBeGreaterThan(before);
  });
  it("next pressed before seeding wins: the view goes there and the later seed does not override it", async () => {
    docs.r = { ...mk(5, "r.pdf", 100), resume: { page: 50, zoom: 1, offsetFrac: 0.5, book: false } };
    let release: () => void = () => {};
    const gate = new Promise<void>((r) => { release = r; });
    const rect = { x: 72, y: 90, w: 50, h: 12 };
    searchPages.mockImplementation(async (...a: unknown[]) => {
      const from = a[2] as number;
      if (from === 0) return [{ page: 3, rects: [rect] }, { page: 10, rects: [rect] }];
      await gate;
      return from === 40 ? [{ page: 55, rects: [rect] }] : [];
    });
    const { container } = render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("r");
    const canvas = container.querySelector(".canvas") as HTMLElement; const before = canvas.scrollTop;
    await userEvent.keyboard("{Control>}f{/Control}");
    await userEvent.type(screen.getByRole("searchbox", { name: "Belgede ara" }), "x");
    await act(async () => { vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS); }); await flush();
    await userEvent.click(screen.getByRole("button", { name: "Sonraki sonuç" })); await flush();
    const at = canvas.scrollTop;
    expect(at).toBeLessThan(before); expect(screen.getByText("2 / 2", { selector: ".cnt" })).toBeInTheDocument();
    release(); await flush(); await flush();
    expect(screen.getByText("2 / 3", { selector: ".cnt" })).toBeInTheDocument(); expect(canvas.scrollTop).toBe(at);
  });
  it("Ctrl+F on a non-document tab is swallowed and opens nothing", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    const ev = new KeyboardEvent("keydown", { key: "f", ctrlKey: true, cancelable: true, bubbles: true });
    window.dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(true); expect(screen.queryByRole("searchbox")).toBeNull();
  });
  it("closing settings returns focus to the gear (Escape and the close button)", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    const gear = screen.getByRole("button", { name: "Ayarlar" });
    await userEvent.click(gear); await userEvent.keyboard("{Escape}"); expect(gear).toHaveFocus();
    await userEvent.click(gear);
    await userEvent.click(within(screen.getByRole("complementary", { name: "Ayarlar" })).getByRole("button", { name: "Kapat" })); expect(gear).toHaveFocus();
  });
  it("clearing the history from settings empties the visible home list", async () => {
    listRecent.mockResolvedValue([{ path: "a.pdf", fileName: "a.pdf", folder: "D:\\x", page: 3 }]);
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    expect(screen.getAllByText("a.pdf").length).toBeGreaterThan(0);
    listRecent.mockResolvedValue([]);
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    await userEvent.click(screen.getByRole("button", { name: "Temizle" })); await userEvent.click(screen.getByRole("button", { name: "Sil" })); await flush();
    expect(screen.queryByText("a.pdf")).toBeNull();
  });
  it("Escape in the find box closes only the find box, settings stay open", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    await userEvent.keyboard("{Control>}f{/Control}");
    expect(screen.getByRole("searchbox", { name: "Belgede ara" })).toHaveFocus();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("searchbox", { name: "Belgede ara" })).toBeNull();
    expect(screen.getByRole("complementary", { name: "Ayarlar" })).toBeInTheDocument();
  });
  it("switching to English relabels the UI live and saves", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    await userEvent.click(screen.getByRole("radio", { name: "English" }));
    expect(screen.getByRole("button", { name: "Open file" })).toBeInTheDocument(); // ray
    expect(screen.getByRole("button", { name: "Choose file" })).toBeInTheDocument(); // ana sayfa
    expect(updateSettings).toHaveBeenLastCalledWith({ lang: "en" });
  });
  it("settings_patch_only_changed and applies the light surface only in light theme", async () => {
    const root = document.documentElement;
    const initialSettings = { ...DEFAULT_SETTINGS, theme: "light", lightSurface: "a" } as const;
    try {
      render(<App initialSettings={initialSettings} />); await flush();
      expect(root).toHaveAttribute("data-light-surface", "a");
      await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
      const surface = within(screen.getByRole("radiogroup", { name: "Açık tema zemini" }));
      const theme = within(screen.getByRole("radiogroup", { name: "Tema" }));
      expect(surface.getByRole("radio", { name: "Sıcak kırık beyaz" })).toHaveAttribute("aria-checked", "true");

      await userEvent.click(surface.getByRole("radio", { name: "Serin gri-mavi" }));
      expect(updateSettings).toHaveBeenLastCalledWith({ lightSurface: "c" });
      expect(root).not.toHaveAttribute("data-light-surface");

      await userEvent.click(theme.getByRole("radio", { name: "Koyu" }));
      expect(root).not.toHaveAttribute("data-light-surface");
      expect(updateSettings).toHaveBeenLastCalledWith({ theme: "dark" });
      await userEvent.click(theme.getByRole("radio", { name: "Açık" }));
      expect(root).not.toHaveAttribute("data-light-surface");
      await userEvent.click(surface.getByRole("radio", { name: "Sıcak kırık beyaz" }));
      expect(updateSettings).toHaveBeenLastCalledWith({ lightSurface: "a" });
      expect(root).toHaveAttribute("data-light-surface", "a");
    } finally {
      applyLightSurface("c");
    }
  });
  it("saves the requested backdrop and paints the effective one", async () => {
    const root = document.documentElement;
    setWindowBackdrop.mockResolvedValueOnce("acrylic").mockResolvedValueOnce("opaque");
    try {
      render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
      await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
      const backdrop = within(screen.getByRole("radiogroup", { name: "Pencere zemini" }));
      await userEvent.click(backdrop.getByRole("radio", { name: "Acrylic" }));
      await flush();
      expect(updateSettings).toHaveBeenLastCalledWith({ backdrop: "acrylic" });
      expect(setWindowBackdrop).toHaveBeenLastCalledWith("acrylic", "light");
      expect(root.dataset.backdrop).toBe("acrylic");

      await userEvent.click(backdrop.getByRole("radio", { name: "Opak" }));
      await flush();
      expect(updateSettings).toHaveBeenLastCalledWith({ backdrop: "opaque" });
      expect(setWindowBackdrop).toHaveBeenLastCalledWith("opaque", "light");
      expect(root.dataset.backdrop).toBe("opaque");
    } finally {
      setWindowBackdrop.mockResolvedValueOnce("opaque");
      await syncWindowBackdrop("opaque");
      delete root.dataset.backdrop;
      setWindowBackdrop.mockReset();
    }
  });
  it("the home tab title follows the language", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await userEvent.keyboard("{Control>}t{/Control}");
    expect(screen.getByRole("tab", { name: /Yeni sekme/ })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    await userEvent.click(screen.getByRole("radio", { name: "English" }));
    expect(screen.getByRole("tab", { name: /New tab/ })).toBeInTheDocument();
  });
  it("choosing Koyu sets the dark theme", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" })); await userEvent.click(screen.getByRole("radio", { name: "Koyu" }));
    expect(document.documentElement.dataset.theme).toBe("dark");
  });
  it("an explicit theme is not overridden by later OS theme changes", async () => {
    const fns = new Set<() => void>(); const mm = { matches: false, addEventListener: (_: string, f: () => void) => fns.add(f), removeEventListener: (_: string, f: () => void) => fns.delete(f) };
    const realMM = window.matchMedia; window.matchMedia = (() => mm) as unknown as typeof window.matchMedia;
    try {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" })); await userEvent.click(screen.getByRole("radio", { name: "Koyu" }));
    mm.matches = false; fns.forEach((f) => f());
    expect(document.documentElement.dataset.theme).toBe("dark"); expect(fns.size).toBe(0);
    } finally { window.matchMedia = realMM; }
  });
});

describe("App home", () => {
  it("home lists recent documents and opens one", async () => {
    listRecent.mockResolvedValue([{ path: "a.pdf", fileName: "a.pdf", folder: "D:\\x", page: 3 }]);
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await userEvent.click(screen.getByText("a.pdf")); await flush();
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("a.pdf");
  });
  it("history off: home does not ask for recent documents", async () => {
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, rememberHistory: false }} />); await flush();
    expect(listRecent).not.toHaveBeenCalled(); expect(screen.queryByText("Son belgeler")).toBeNull();
  });
});

describe("multi-window", () => {
  const mount = async () => { render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); };
  const ctrlN = (target: Window | HTMLElement = window) => fireEvent.keyDown(target, { key: "n", ctrlKey: true });
  const selectA = () => emitWindow("select-path", { docId: docs.a.docId });

  it("ctrl_n_opens_window even inside a text field", async () => {
    await mount();
    ctrlN();
    await open("a");
    fireEvent.keyDown(window, { key: "f", ctrlKey: true });
    ctrlN(screen.getByRole("searchbox", { name: t("rail.search") }));
    expect(newWindow).toHaveBeenCalledTimes(2);
  });

  it("menu_row_opens_window by keyboard", async () => {
    await mount(); await open("a");
    document.querySelector<HTMLButtonElement>(".tlist")!.focus();
    await userEvent.keyboard("{Enter}");
    const menu = screen.getByRole("menu");
    const row = within(menu).getByRole("menuitem", { name: /Yeni pencere/ });
    expect(within(row).getByText("Ctrl+N")).toBeInTheDocument();
    expect(row.querySelector("svg")).toBeInTheDocument();
    expect(within(menu).getByRole("separator")).toBeInTheDocument();
    await userEvent.keyboard("{End}");
    expect(row).toHaveFocus();
    await userEvent.keyboard("{Home}");
    expect(within(menu).getByRole("menuitemradio")).toHaveFocus();
    await userEvent.keyboard("{ArrowDown}");
    expect(row).toHaveFocus();
    await userEvent.keyboard("{Enter}");
    expect(newWindow).toHaveBeenCalledOnce();
  });

  it.each(["command", "event"])("new_window_failure_notice from %s", async (source) => {
    await mount();
    if (source === "command") {
      newWindow.mockRejectedValueOnce(new CoreError("internal"));
      ctrlN();
    } else await emitWindow("window-open-failed");
    expect(await screen.findByText("Yeni pencere açılamadı.")).toBeInTheDocument();
  });

  it("main_only_startup skips recovery discovery and prefetch for w2", async () => {
    windowLabel = "w2";
    await mount(); await act(async () => { await vi.advanceTimersByTimeAsync(100); });
    expect(recoveryList).not.toHaveBeenCalled();
    expect(takeStartupDocument).not.toHaveBeenCalled();
  });

  it("select_path_activates_tab by docId", async () => {
    await mount(); await open("a"); await open("b");
    await selectA();
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("a.pdf");
  });

  it.each(["Ayarlar", "Yazdır", "Sayfaları düzenle"])("select_path_activates_tab leaves %s open", async (overlay) => {
    await mount(); await open("a"); await open("b");
    if (overlay === "Sayfaları düzenle") {
      fireEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
      fireEvent.click(await screen.findByRole("menuitem", { name: overlay }));
    } else fireEvent.click(screen.getByRole("button", { name: overlay }));
    await flush();
    await selectA();
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("b.pdf");
    if (overlay !== "Ayarlar") {
      ctrlN();
      expect(newWindow).not.toHaveBeenCalled();
    }
  });

  it("open_in_other_window_silent on password retry and in a multi-file drop", async () => {
    await mount(); await open("enc");
    await userEvent.type(screen.getByLabelText("Şifre"), "other{Enter}");
    await flush();
    expect(screen.queryByRole("tab", { name: "enc.pdf" })).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["other-window.pdf", "bad.pdf", "a.pdf"] } }));
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("a.pdf");
    expect(screen.getByRole("alert")).toHaveTextContent(t("notice.openFailed", { count: 1, names: "bad.pdf" }));
    expect(screen.getByRole("alert")).not.toHaveTextContent("other-window.pdf");
  });

  it("settings_changed_applies_without_saving after subscribing before the read", async () => {
    const read = deferred<Settings>();
    getSettings.mockReturnValueOnce(read.promise);
    setWindowBackdrop.mockResolvedValueOnce("acrylic").mockResolvedValueOnce("opaque");
    await mount();
    fireEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    const subscription = listenWindow.mock.calls.findIndex(([name]) => name === "settings-changed");
    expect(subscription).toBeGreaterThanOrEqual(0);
    expect(getSettings).toHaveBeenCalledOnce();
    expect(listenWindow.mock.invocationCallOrder[subscription]).toBeLessThan(getSettings.mock.invocationCallOrder[0]);
    try {
      await emitWindow("settings-changed", { ...DEFAULT_SETTINGS, theme: "dark", backdrop: "acrylic" });
      await act(async () => read.resolve(DEFAULT_SETTINGS));
      expect(document.documentElement).toHaveAttribute("data-theme", "dark");
      expect(screen.getByRole("radio", { name: "Koyu" })).toHaveAttribute("aria-checked", "true");
      expect(setWindowBackdrop).toHaveBeenCalledWith("acrylic", "dark");
      expect(updateSettings).not.toHaveBeenCalled();
    } finally { await syncWindowBackdrop("opaque"); setWindowBackdrop.mockReset(); }
  });

  it("applies the merged settings after a concurrent change arrives during the save", async () => {
    const saved = deferred<Settings>();
    updateSettings.mockReturnValueOnce(saved.promise);
    await mount();
    fireEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    fireEvent.click(screen.getByRole("radio", { name: "Koyu" }));
    expect(updateSettings).toHaveBeenCalledExactlyOnceWith({ theme: "dark" });
    await emitWindow("settings-changed", { ...DEFAULT_SETTINGS, autoRecovery: true });
    await act(async () => saved.resolve({ ...DEFAULT_SETTINGS, autoRecovery: true, theme: "dark" }));
    expect(screen.getByRole("switch", { name: "Otomatik kurtarma" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("radio", { name: "Koyu" })).toHaveAttribute("aria-checked", "true");
    expect(document.documentElement).toHaveAttribute("data-theme", "dark");
    expect(updateSettings).toHaveBeenCalledOnce();
  });

  it("keeps the result of a newer settings save when an older reply arrives late", async () => {
    const first = deferred<Settings>();
    const second = deferred<Settings>();
    updateSettings.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    await mount();
    fireEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    fireEvent.click(screen.getByRole("radio", { name: "Koyu" }));
    fireEvent.click(screen.getByRole("switch", { name: "Otomatik kurtarma" }));
    await act(async () => second.resolve({ ...DEFAULT_SETTINGS, theme: "dark", autoRecovery: true }));
    await act(async () => first.resolve({ ...DEFAULT_SETTINGS, theme: "dark" }));
    expect(screen.getByRole("switch", { name: "Otomatik kurtarma" })).toHaveAttribute("aria-checked", "true");
  });

  it("recent_refresh_on_focus only on the home page", async () => {
    await mount();
    listRecent.mockClear();
    await act(async () => fireEvent.focus(window));
    expect(listRecent).toHaveBeenCalledOnce();
    await open("a");
    await act(async () => fireEvent.focus(window));
    expect(listRecent).toHaveBeenCalledOnce();
  });
});

describe("App password", () => {
  it("asks for a password, asks again when wrong, opens when right", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("enc");
    await userEvent.type(screen.getByLabelText("Şifre"), "yanlis{Enter}"); await flush();
    expect(screen.getByText("Şifre yanlış.")).toBeInTheDocument();
    await userEvent.type(screen.getByLabelText("Şifre"), "test123{Enter}"); await flush();
    expect(screen.queryByLabelText("Şifre")).toBeNull(); expect(document.querySelector('[data-page="0"]')).not.toBeNull();
    expect(JSON.stringify(updatePosition.mock.calls) + JSON.stringify(updateSettings.mock.calls)).not.toContain("test123");
  });
  it("a non-password error on retry closes the tab and shows a notice", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("enc");
    await userEvent.type(screen.getByLabelText("Şifre"), "corrupt{Enter}"); await flush();
    expect(screen.queryAllByRole("tab")).toHaveLength(0);
    expect(screen.getByRole("alert")).toHaveTextContent(t("error.corrupt"));
  });
  it("cancelling the password closes the tab without a session", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("enc");
    await userEvent.click(screen.getByRole("button", { name: "Vazgeç" }));
    expect(screen.queryAllByRole("tab")).toHaveLength(0); expect(closeDocument).not.toHaveBeenCalled();
  });
  it("an encrypted startup document shows the password card", async () => {
    takeStartupDocument.mockResolvedValueOnce({ path: "enc.pdf", fileName: "enc.pdf", doc: null, error: "needs_password" });
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    expect(screen.getByLabelText("Şifre")).toBeInTheDocument();
  });
  it("a late wrong-password result does not undo an opened document", async () => {
    let release = () => {};
    gates.yanlis = () => new Promise<void>((r) => { release = r; });
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("enc");
    await userEvent.type(screen.getByLabelText("Şifre"), "yanlis{Enter}");
    await userEvent.type(screen.getByLabelText("Şifre"), "test123{Enter}"); await flush();
    expect(document.querySelector('[data-page="0"]')).not.toBeNull();
    release(); await flush(); delete gates.yanlis;
    expect(screen.queryByLabelText("Şifre")).toBeNull(); expect(document.querySelector('[data-page="0"]')).not.toBeNull();
    await userEvent.click(screen.getByRole("button", { name: t("tabs.close") }));
    expect(closeDocument).toHaveBeenCalledWith(4);
  });
  it("Escape closes the settings panel first, the password tab stays", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("enc");
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    screen.getByLabelText("Şifre").focus();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("complementary", { name: "Ayarlar" })).toBeNull();
    expect(screen.getAllByRole("tab")).toHaveLength(1); expect(screen.getByLabelText("Şifre")).toBeInTheDocument();
  });
  it("unsent password text does not carry over to another password tab", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("enc"); await open("enc2");
    await userEvent.click(screen.getByText("enc.pdf"));
    await userEvent.type(screen.getByLabelText("Şifre"), "abc");
    await userEvent.click(screen.getByText("enc2.pdf"));
    expect(screen.getByLabelText("Şifre")).toHaveValue("");
  });

  it("thumbnail panel is open by default per tab and the rail toggles it", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    expect(screen.getByRole("complementary", { name: "Sayfa küçük resimleri" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Sayfa küçük resimleri" }));
    expect(screen.queryByRole("complementary", { name: "Sayfa küçük resimleri" })).toBeNull();
    await open("b"); expect(screen.getByRole("complementary", { name: "Sayfa küçük resimleri" })).toBeInTheDocument();
  });
  it("settings replace the thumbnail panel while open", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    expect(screen.queryByRole("complementary", { name: "Sayfa küçük resimleri" })).toBeNull();
  });
  it("rail thumbnails button is pressed only while the panel is visible", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    expect(screen.getByRole("button", { name: "Sayfa küçük resimleri" })).toHaveAttribute("aria-pressed", "false");
    await open("a");
    expect(screen.getByRole("button", { name: "Sayfa küçük resimleri" })).toHaveAttribute("aria-pressed", "true");
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    expect(screen.getByRole("button", { name: "Sayfa küçük resimleri" })).toHaveAttribute("aria-pressed", "false");
  });
});

describe("App document properties", () => {
  const props = () => screen.queryByRole("complementary", { name: "Belge özellikleri" });
  it("Alt+Enter opens and closes the panel", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await userEvent.keyboard("{Alt>}{Enter}{/Alt}"); await flush();
    expect(props()).toBeNull(); // ana sayfada açılmaz
    await open("a");
    await userEvent.keyboard("{Alt>}{Enter}{/Alt}"); await flush();
    expect(await screen.findByText("Başlık A")).toBeInTheDocument();
    expect(props()).toBeInTheDocument();
    expect(screen.queryByRole("complementary", { name: "Sayfa küçük resimleri" })).toBeNull();
    await userEvent.keyboard("{Alt>}{Enter}{/Alt}"); await flush();
    expect(props()).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
    await userEvent.click(screen.getByRole("menuitem", { name: /Belge özellikleri/ }));
    expect(await screen.findByRole("complementary", { name: "Belge özellikleri" })).toBeInTheDocument();
    await userEvent.keyboard("{Escape}"); await flush();
    expect(props()).toBeNull();
  });
  it("settings and properties are never open together", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.keyboard("{Alt>}{Enter}{/Alt}"); await flush();
    expect(await screen.findByRole("complementary", { name: "Belge özellikleri" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    expect(props()).toBeNull();
    expect(screen.getByRole("button", { name: "Ayarlar" })).toHaveAttribute("aria-pressed", "true");
    await userEvent.keyboard("{Alt>}{Enter}{/Alt}"); await flush();
    expect(await screen.findByRole("complementary", { name: "Belge özellikleri" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Ayarlar" })).toHaveAttribute("aria-pressed", "false");
  });
});

describe("App links", () => {
  it("external link opens through the core only when the setting is on", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await flush();
    await userEvent.click(screen.getByRole("button", { name: "https://example.com/" }));
    expect(openExternal).toHaveBeenCalledWith("https://example.com/");
  });
  it("with the setting off, clicking does nothing but the address still shows on hover", async () => {
    const { container } = render(<App initialSettings={{ ...DEFAULT_SETTINGS, openLinks: false }} />); await flush(); await open("a"); await flush();
    expect(container.querySelector(".stage")).toHaveClass("links-off");
    const l = screen.getByRole("button", { name: "https://example.com/" });
    await userEvent.hover(l); expect(noticeBar().getByRole("status")).toHaveTextContent("https://example.com/");
    await userEvent.click(l); expect(openExternal).not.toHaveBeenCalled();
  });
  it("internal link goes to its page", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await flush();
    await userEvent.click(screen.getByRole("button", { name: "Bağlantı: Sayfa 2" })); await flush();
    expect(screen.getByRole("button", { name: /^Sayfa 2 \// })).toBeInTheDocument();
  });
  it("a failed open shows the internal error as a notice", async () => {
    openExternal.mockRejectedValueOnce(new CoreError("internal"));
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await flush();
    const l = screen.getByRole("button", { name: "https://example.com/" });
    await userEvent.click(l); await flush(); await userEvent.unhover(l);
    expect(screen.getByRole("alert")).toHaveTextContent(t("error.internal"));
  });
  it("hover text replaces the notice and the notice returns afterwards, still on its original deadline", async () => {
    fontDocs.add(1);
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await flush();
    expect(noticeBar().getByRole("status")).toHaveTextContent(t("notice.fontSubstituted"));
    const l = screen.getByRole("button", { name: "https://example.com/" });
    await userEvent.hover(l); expect(noticeBar().getByRole("status")).toHaveTextContent("https://example.com/");
    await userEvent.unhover(l); expect(noticeBar().getByRole("status")).toHaveTextContent(t("notice.fontSubstituted"));
    await act(async () => { vi.advanceTimersByTime(NOTICE_MS + 10); });
    expect(noticeBar().queryByRole("status")).toBeNull();
  });
  it("hover text does not stay stuck after an internal link jumps far away", async () => {
    pageLinks.mockImplementation(async (_d, i) => (i === 0 ? [{ rect: { x: 72, y: 100, w: 200, h: 20 }, page: 499, uri: null }] : []));
    try {
      render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("long"); await flush();
      const l = screen.getByRole("button", { name: "Bağlantı: Sayfa 500" });
      await userEvent.hover(l); expect(noticeBar().getByRole("status")).toHaveTextContent("Bağlantı: Sayfa 500");
      await userEvent.click(l); await flush();
      expect(noticeBar().queryByRole("status")).toBeNull();
    } finally { pageLinks.mockImplementation(async (_d, i) => (i === 0 ? LINKS : [])); }
  });
});

describe("App back and forward", () => {
  const at = (n: number) => expect(screen.getByRole("button", { name: new RegExp(`^Sayfa ${n} /`) })).toBeInTheDocument();
  const alt = (k: "Left" | "Right") => userEvent.keyboard(`{Alt>}{Arrow${k}}{/Alt}`).then(() => flush());
  const link = async () => { await userEvent.click(screen.getByRole("button", { name: "Bağlantı: Sayfa 2" })); await flush(); };
  const typePage = async (n: number) => { await userEvent.click(screen.getByRole("button", { name: /^Sayfa \d+ \// })); await userEvent.keyboard(`${n}{Enter}`); await flush(); };
  const start = async (name = "a") => { render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open(name); await flush(); };
  it("link jump then Alt+Left returns to the previous position", async () => {
    await start(); await link(); at(2);
    await alt("Left"); at(1);
    await alt("Right"); at(2);
  });
  it("typed page number is recorded, thumbnail click is not", async () => {
    await start();
    await userEvent.click(screen.getByRole("button", { name: t("thumbs.page", { n: 2 }) })); await flush(); at(2);
    await alt("Left"); at(2); // küçük resim tıklaması geçmişe girmedi
    await typePage(3); at(3);
    await alt("Left"); at(2);
  });
  it("search next to another page is recorded", async () => {
    const rect = { x: 72, y: 90, w: 50, h: 12 };
    searchPages.mockImplementation(async (...a: unknown[]) => (a[2] === 0 ? [{ page: 0, rects: [rect] }, { page: 2, rects: [rect] }] : []));
    await start();
    await userEvent.keyboard("{Control>}f{/Control}");
    await userEvent.type(screen.getByRole("searchbox", { name: "Belgede ara" }), "x");
    await act(async () => { vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS); }); await flush();
    await userEvent.click(screen.getByRole("button", { name: "Sonraki sonuç" })); await flush(); at(3);
    await userEvent.click(document.body); await alt("Left"); at(1);
  });
  it("mouse back button goes back, forward button goes forward", async () => {
    await start(); await link(); at(2);
    const down = new MouseEvent("mousedown", { button: 3, bubbles: true, cancelable: true });
    document.body.dispatchEvent(down); expect(down.defaultPrevented).toBe(true);
    await act(async () => { document.body.dispatchEvent(new MouseEvent("mouseup", { button: 3, bubbles: true, cancelable: true })); }); await flush(); at(1);
    await act(async () => { document.body.dispatchEvent(new MouseEvent("mouseup", { button: 4, bubbles: true, cancelable: true })); }); await flush(); at(2);
  });
  it("Alt+arrows do nothing while typing in a field", async () => {
    await start(); await link(); at(2);
    await userEvent.keyboard("{Control>}f{/Control}");
    await userEvent.keyboard("{Alt>}{ArrowLeft}{/Alt}"); await flush(); at(2);
  });
  it("each tab keeps its own history; closing a tab drops it", async () => {
    await start("a"); await link(); at(2);
    await open("b"); at(1);
    await alt("Left"); at(1); // b'nin geçmişi boş
    await userEvent.click(screen.getByText("a.pdf")); await flush();
    await alt("Left"); at(1);
    await userEvent.click(within(screen.getByRole("tab", { name: "a.pdf" }).closest(".tab") as HTMLElement).getByRole("button", { name: "Sekmeyi kapat" })); await flush();
    await open("a"); await flush();
    await alt("Left"); at(1); // eski geçmiş atıldı (en azından geri gidilecek yer yok)
  });
  it("back after deleting pages goes to the nearest page", async () => {
    docs.a = { ...docs.a, canUndo: true };
    undoPages.mockResolvedValue({ ...docs.a, pageCount: 2, pages: docs.a.pages.slice(0, 2), keys: docs.a.keys.slice(0, 2), renderKeys: docs.a.keys.slice(0, 2), canUndo: false, canRedo: true });
    await start(); await typePage(3); await typePage(1); at(1);
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    await alt("Left");
    expect(screen.getByRole("button", { name: "Sayfa 2 / 2" })).toBeInTheDocument();
  });
});

describe("App multi-file pick", () => {
  const pick = async (paths: string[] | null) => {
    vi.mocked(pickDialog).mockResolvedValue(paths as never);
    await userEvent.keyboard("{Control>}o{/Control}"); await flush(); await flush();
  };
  const tabs = () => screen.getAllByRole("tab").map((x) => x.textContent);
  it("picking three files opens three tabs and shows the first", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await pick(["a.pdf", "b.pdf", "m1.pdf"]);
    expect(vi.mocked(pickDialog).mock.calls[0][0]).toMatchObject({ multiple: true });
    expect(vi.mocked(pickDialog).mock.calls[0][0]!.filters).toEqual([
      { name: t("dialog.docFilter"), extensions: ["pdf", "udf", "md", "markdown"] }, // birleşik grup ilk sırada: pencere UDF ve Markdown'ları da gösterir
      { name: t("dialog.pdfFilter"), extensions: ["pdf"] },
      { name: t("convert.udfFilter"), extensions: ["udf"] },
      { name: t("dialog.mdFilter"), extensions: ["md", "markdown"] },
    ]);
    expect(tabs()).toEqual(["a.pdf", "b.pdf", "m1.pdf"]);
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("a.pdf");
  });
  it("already open file switches to its tab without a new tab", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b");
    await pick(["b.pdf", "A.pdf"]);
    expect(tabs()).toEqual(["a.pdf", "b.pdf"]);
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("b.pdf");
    expect(closeDocument).not.toHaveBeenCalled();
  });
  it("two failures are reported in one notice with their names", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await pick(["bad.pdf", "a.pdf", "locked.pdf"]);
    expect(tabs()).toEqual(["a.pdf"]);
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    expect(screen.getByRole("alert")).toHaveTextContent(t("notice.openFailed", { count: 2, names: "bad.pdf, locked.pdf" }));
  });
  it("a single failing pick keeps the specific message", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await pick(["locked.pdf"]);
    expect(screen.getByRole("alert")).toHaveTextContent(t("error.open_locked"));
  });
  it("mixed pick: open, password, failures, already open", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await pick(["a.pdf", "enc.pdf", "bad.pdf", "A.pdf", "locked.pdf"]);
    expect(screen.getAllByRole("tab")).toHaveLength(2);
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("a.pdf");
    expect(screen.getByRole("alert")).toHaveTextContent(t("notice.openFailed", { count: 2, names: "bad.pdf, locked.pdf" }));
    await userEvent.click(screen.getByText("enc.pdf"));
    expect(screen.getByLabelText("Şifre")).toBeInTheDocument();
  });
  it("dropped files follow the same rule", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["bad.pdf", "a.pdf", "locked.pdf"] } })); await flush(); await flush();
    expect(tabs()).toEqual(["a.pdf"]);
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    expect(screen.getByRole("alert")).toHaveTextContent(t("notice.openFailed", { count: 2, names: "bad.pdf, locked.pdf" }));
  });
  it("31st tab soft-limit notice still once", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await pick(Array.from({ length: 31 }, (_, i) => `m${i + 1}.pdf`));
    expect(screen.getAllByText(t("notice.manyTabs"))).toHaveLength(1);
    await act(async () => { vi.advanceTimersByTime(NOTICE_MS + 10); });
    await pick(["m32.pdf"]);
    expect(screen.queryByText(t("notice.manyTabs"))).toBeNull();
  });
});

describe("App page edits", () => {
  it("31st tab shows the soft-limit notice once per session", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    for (let i = 1; i <= 30; i++) await open(`m${i}`);
    expect(screen.queryByText(t("notice.manyTabs"))).toBeNull();
    await open("m31");
    expect(screen.getByText(t("notice.manyTabs"))).toBeInTheDocument();
    await act(async () => { vi.advanceTimersByTime(NOTICE_MS + 10); });
    expect(screen.queryByText(t("notice.manyTabs"))).toBeNull();
    await open("m32");
    expect(screen.queryByText(t("notice.manyTabs"))).toBeNull();
  });
  it("Ctrl+Z calls undoPages and dispatches edited", async () => {
    docs.a = { ...docs.a, canUndo: true };
    undoPages.mockResolvedValue({ ...docs.a, canUndo: false, canRedo: true });
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    expect(screen.queryAllByLabelText(t("tabs.unsaved"))).toHaveLength(0);
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    expect(undoPages).toHaveBeenCalledWith(1);
    expect(screen.getAllByLabelText(t("tabs.unsaved")).length).toBeGreaterThan(0);
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    expect(undoPages).toHaveBeenCalledTimes(1); // canUndo artık false: çekirdeğe gidilmez
  });
  it("title bar Undo/Redo buttons follow canUndo/canRedo and step history like Ctrl+Z", async () => {
    docs.a = { ...docs.a, canUndo: true, canRedo: false };
    undoPages.mockResolvedValue({ ...docs.a, canUndo: false, canRedo: true });
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    expect(screen.getByRole("button", { name: "Yinele" })).toHaveAttribute("aria-disabled", "true");
    await userEvent.click(screen.getByRole("button", { name: "Geri al" })); await flush();
    expect(undoPages).toHaveBeenCalledWith(1);
    expect(screen.getByRole("button", { name: "Geri al" })).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("button", { name: "Yinele" })).not.toHaveAttribute("aria-disabled");
  });
  it("keeps both quick undo requests outside redaction mode", async () => {
    docs.a = { ...docs.a, canUndo: true };
    const first = deferred<DocInfo>();
    const second = deferred<DocInfo>();
    undoPages.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    expect(undoPages).toHaveBeenCalledOnce();
    await userEvent.click(screen.getByRole("button", { name: "Geri al" }));
    await act(async () => { await vi.advanceTimersByTimeAsync(SETTLE_LIMIT_MS); });
    expect(undoPages.mock.calls).toEqual([[1], [1]]);
    await act(async () => { first.resolve({ ...docs.a, canUndo: true }); }); await flush();
    await act(async () => { second.resolve({ ...docs.a, canUndo: false }); });
  });
  it("title bar Undo waits for an open editor to finish before stepping history", async () => {
    docs.a = { ...docs.a, canUndo: true };
    undoPages.mockResolvedValue({ ...docs.a, canUndo: false, canRedo: true });
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    let finish = () => {};
    const off = registerFlush(1, () => new Promise<void>((r) => { finish = r; }));
    await userEvent.click(screen.getByRole("button", { name: "Geri al" })); await flush();
    expect(undoPages).not.toHaveBeenCalled(); // açık yazı alanı bitmeden geri alınmaz
    await act(async () => { finish(); }); await flush();
    off();
    expect(undoPages).toHaveBeenCalledWith(1);
  });
  it("toolbar opens from rail and closes with Esc and rail button", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    const rail = screen.getByRole("button", { name: "İşaretle" });
    expect(screen.queryByRole("toolbar", { name: "İşaretleme araçları" })).toBeNull();
    await userEvent.click(rail);
    expect(screen.getByRole("toolbar", { name: "İşaretleme araçları" })).toBeInTheDocument();
    expect(rail).toHaveAttribute("aria-pressed", "true");
    await userEvent.click(screen.getByRole("button", { name: "Kalem" }));
    expect(screen.getByRole("button", { name: "Kalem" })).toHaveAttribute("aria-pressed", "true");
    fireEvent.keyDown(window, { key: "Escape" }); // araç → Seç
    expect(screen.getByRole("button", { name: "Seç" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("toolbar", { name: "İşaretleme araçları" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" }); // çubuk kapanır
    expect(screen.queryByRole("toolbar", { name: "İşaretleme araçları" })).toBeNull();
    await userEvent.click(rail);
    await userEvent.click(rail);
    expect(screen.queryByRole("toolbar", { name: "İşaretleme araçları" })).toBeNull();
  });
  it("Esc in a text field leaves the toolbar open", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "İşaretle" }));
    const zoom = screen.getByLabelText(t("rail.zoomInput"));
    zoom.focus();
    fireEvent.keyDown(zoom, { key: "Escape" });
    expect(screen.getByRole("toolbar", { name: "İşaretleme araçları" })).toBeInTheDocument();
  });
  it("Esc with focus on a toolbar button: open picker closes first, then tool, then the bar", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "İşaretle" }));
    await userEvent.click(screen.getByRole("button", { name: "Kalem" }));
    await userEvent.click(screen.getByRole("button", { name: "Başka renk" }));
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("button", { name: "Kalem" })).toHaveAttribute("aria-pressed", "true");
    screen.getByRole("button", { name: "Kalem" }).focus();
    await userEvent.keyboard("{Escape}");
    expect(screen.getByRole("button", { name: "Seç" })).toHaveAttribute("aria-pressed", "true");
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("toolbar", { name: "İşaretleme araçları" })).toBeNull();
    expect(screen.getByRole("button", { name: "İşaretle" })).toHaveFocus();
  });
  it("pen selected, settings open: toolbar hidden, no mark layer, no drawing", async () => {
    applyMarkMock.mockClear();
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "İşaretle" }));
    await userEvent.click(screen.getByRole("button", { name: "Kalem" }));
    await flush();
    expect(document.querySelector(".marklayer")).not.toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    await flush();
    expect(screen.queryByRole("toolbar", { name: "İşaretleme araçları" })).toBeNull();
    expect(document.querySelector(".marklayer")).toBeNull();
    const page = document.querySelector(".page")!;
    const mouse = (t: EventTarget, type: string, x: number, y: number) => act(() => { t.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, buttons: type === "pointerup" ? 0 : 1, clientX: x, clientY: y })); });
    mouse(page, "pointerdown", 10, 10); mouse(window, "pointermove", 40, 40); mouse(window, "pointerup", 40, 40);
    await flush();
    expect(applyMarkMock).not.toHaveBeenCalled();
  });
  it("Ctrl+Z after a pen stroke calls undo", async () => {
    undoPages.mockResolvedValue({ ...docs.a, canUndo: false, canRedo: true });
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "İşaretle" }));
    await userEvent.click(screen.getByRole("button", { name: "Kalem" }));
    await flush();
    const page = document.querySelector(".marklayer")!;
    const mouse = (target: EventTarget, type: string, x: number, y: number) => act(() => { target.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, clientX: x, clientY: y })); });
    await flush();
    mouse(page, "pointerdown", 10, 10); mouse(window, "pointermove", 40, 40); mouse(window, "pointerup", 40, 40);
    await flush();
    expect(applyMarkMock).toHaveBeenCalledTimes(1);
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    expect(undoPages).toHaveBeenCalledWith(1);
  });
  it("Ctrl+Y calls redoPages only when redo is possible", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.keyboard("{Control>}y{/Control}"); await flush();
    expect(redoPages).not.toHaveBeenCalled();
  });
  it("Ctrl+Z inside an input does nothing", async () => {
    docs.a = { ...docs.a, canUndo: true };
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.keyboard("{Control>}f{/Control}");
    expect(screen.getByRole("searchbox", { name: "Belgede ara" })).toHaveFocus();
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    expect(undoPages).not.toHaveBeenCalled();
  });
});

describe("App tool sheets and global history keys", () => {
  for (const [tool, label] of [["merge", "Birleştir"], ["split", "Böl"]] as const) {
    it(`Ctrl+Z and Ctrl+T do nothing while the ${tool} sheet is visible`, async () => {
      docs.a = { ...docs.a, canUndo: true };
      render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
      await userEvent.click(screen.getAllByRole("button", { name: "Yeni sekme" })[0]); await flush(); // boş ana sayfa
      await userEvent.click(screen.getByRole("button", { name: label }));
      await screen.findByRole("dialog", { name: label });
      const tabs = screen.getAllByRole("tab").length;
      await userEvent.keyboard("{Control>}z{/Control}{Control>}t{/Control}"); await flush();
      expect(undoPages).not.toHaveBeenCalled();
      expect(screen.getAllByRole("tab")).toHaveLength(tabs);
    });
  }
});

describe("Settings gear and tool sheets", () => {
  it("the gear is disabled under a tool sheet and an open settings panel closes when the sheet opens", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    const gear = screen.getByRole("button", { name: "Ayarlar" });
    expect(gear).not.toHaveAttribute("aria-disabled");
    await userEvent.click(gear);
    expect(screen.getByRole("complementary", { name: "Ayarlar" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Birleştir" })); // pointerdown yok: panel kendiliğinden kapanmalı
    await screen.findByRole("dialog", { name: "Birleştir" });
    expect(screen.queryByRole("complementary", { name: "Ayarlar" })).toBeNull();
    expect(screen.getByRole("button", { name: "Ayarlar" })).toHaveAttribute("aria-disabled", "true");
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    expect(screen.queryByRole("complementary", { name: "Ayarlar" })).toBeNull();
  });
});

it("opens both save option cards from the tools menu and saves their selections together", async () => {
  render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
  const allTools = screen.getByRole("button", { name: "Tüm araçlar" });
  const card = async (name: string) => {
    await userEvent.click(allTools);
    await userEvent.click(await screen.findByRole("menuitem", { name }));
    return screen.findByRole("alertdialog", { name });
  };
  const compress = await card("Sıkıştır");
  await userEvent.click(within(compress).getByRole("radio", { name: "Güçlü" }));
  await userEvent.click(within(compress).getByRole("button", { name: "Uygula" }));
  expect(allTools).toHaveFocus();
  const security = await card("Şifre ve izinler");
  await userEvent.click(within(security).getByRole("checkbox", { name: "Yazdırmaya izin ver" }));
  await userEvent.click(within(security).getByRole("button", { name: "Uygula" }));
  await userEvent.keyboard("{Control>}s{/Control}");
  await userEvent.click(await screen.findByRole("button", { name: "Üzerine yaz" }));
  await flush();
  expect(saveDocument).toHaveBeenCalledExactlyOnceWith(1, undefined, false, {
    compress: "strong", security: { kind: "set", userPassword: "", allowPrint: false, allowCopy: true, allowModify: true },
  });
  expect(screen.queryByLabelText(t("tabs.unsaved"))).toBeNull();
});

describe("App organize sheet", () => {
  const openSheet = async () => {
    await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
    await userEvent.click(screen.getByRole("menuitem", { name: "Sayfaları düzenle" }));
    return screen.findByRole("dialog", { name: "Sayfaları düzenle" });
  };
  it("title-bar Search and Thumbnails are inert while the sheet is open", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await openSheet();
    for (const n of ["Belgede ara", "Sayfa küçük resimleri"]) expect(screen.getByRole("button", { name: n })).toHaveAttribute("aria-disabled", "true");
  });
  it("title-bar Search and Thumbnails are inert while a Merge sheet is open", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.click(screen.getAllByRole("button", { name: "Yeni sekme" })[0]); await flush();
    await userEvent.click(screen.getByRole("button", { name: "Birleştir" }));
    await screen.findByRole("dialog", { name: "Birleştir" });
    for (const n of ["Belgede ara", "Sayfa küçük resimleri"]) expect(screen.getByRole("button", { name: n })).toHaveAttribute("aria-disabled", "true");
  });
  it("the tools menu opens the sheet; Ctrl+Z steps the draft, not the document, while it is open", async () => {
    docs.a = { ...docs.a, canUndo: true };
    undoPages.mockResolvedValue({ ...docs.a, canUndo: false, canRedo: true });
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await openSheet();
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    expect(undoPages).not.toHaveBeenCalled();
    await userEvent.keyboard("{Escape}"); await flush();
    expect(screen.queryByRole("dialog")).toBeNull();
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    expect(undoPages).toHaveBeenCalledTimes(1);
  });
  it("the sheet belongs to its tab: switching away and back keeps the draft, closing the tab removes it", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await openSheet();
    await userEvent.click(screen.getAllByRole("option")[1]);
    await open("b");
    expect(screen.queryByRole("dialog")).toBeNull();
    await userEvent.click(screen.getAllByRole("tab")[0]);
    expect(screen.getAllByRole("option")[1]).toHaveAttribute("aria-selected", "true");
    await userEvent.click(screen.getAllByRole("button", { name: "Sekmeyi kapat" })[0]);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryAllByRole("option")).toHaveLength(0);
  });
  it("the pinned rail button opens the sheet too", async () => {
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, pinnedTools: ["organize"] }} />); await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "Sayfaları düzenle" }));
    expect(await screen.findByRole("dialog", { name: "Sayfaları düzenle" })).toBeInTheDocument();
  });
  it("Ctrl+Tab and Ctrl+W do nothing while the sheet is open", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b");
    await openSheet();
    await userEvent.keyboard("{Control>}w{/Control}"); await flush();
    expect(screen.getAllByRole("tab")).toHaveLength(2);
  });
});

describe("App marks in the save flow", () => {
  async function startFormattedBox() {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "İşaretle" }));
    const mark = within(screen.getByRole("toolbar", { name: t("mark.toolbar") }));
    await user.click(mark.getByRole("button", { name: "Metin" }));
    fireEvent.pointerDown(document.querySelector(".marklayer")!, { button: 0, clientX: 10, clientY: 10 });
    const editor = screen.getByRole("textbox", { name: "Metin" });
    fireEvent.change(editor, { target: { value: "Yeni metin" } });
    const row = within(screen.getByRole("toolbar", { name: t("mark.objectTools") }));
    await user.click(row.getByRole("button", { name: "Kalın" }));
    await user.click(row.getByRole("button", { name: "Boyut: 14" }));
    await user.click(row.getByRole("option", { name: "24" }));
    expect(editor).toHaveFocus();
    expect(applyMarkMock).not.toHaveBeenCalled();
    return { user, mark, editor };
  }
  const formattedAdd = { kind: "add", mark: { kind: "textBox", text: "Yeni metin", bold: true, size: 24 } };
  it("saves a formatted new text box with one Add while still typing", async () => {
    const { user, editor } = await startFormattedBox();
    await user.keyboard("{Control>}s{/Control}");
    const overwrite = await screen.findByRole("button", { name: "Üzerine yaz" });
    expect(editor).not.toBeInTheDocument();
    expect(applyMarkMock.mock.calls).toMatchObject([[1, 0, formattedAdd]]);
    await user.click(overwrite);
    await flush();
    expect(saveDocument).toHaveBeenCalledTimes(1);
    expect(applyMarkMock.mock.calls).toMatchObject([[1, 0, formattedAdd]]);
  });
  it("commits a formatted new text box once when switching tools while typing", async () => {
    const { user, mark, editor } = await startFormattedBox();
    const pen = mark.getByRole("button", { name: "Kalem" });
    await user.click(pen);
    await flush();
    expect(pen).toHaveAttribute("aria-pressed", "true");
    expect(editor).not.toBeInTheDocument();
    expect(applyMarkMock.mock.calls).toMatchObject([[1, 0, formattedAdd]]);
  });
  const stroke = async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "İşaretle" }));
    await userEvent.click(screen.getByRole("button", { name: "Kalem" }));
    await flush();
    const page = document.querySelector(".marklayer")!;
    const mouse = (target: EventTarget, type: string, x: number, y: number) => act(() => { target.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, clientX: x, clientY: y })); });
    mouse(page, "pointerdown", 10, 10); mouse(window, "pointermove", 40, 40); mouse(window, "pointerup", 40, 40);
    await flush();
  };
  const dots = () => screen.queryAllByLabelText(t("tabs.unsaved"));
  const saveFirst = async () => {
    await userEvent.keyboard("{Control>}s{/Control}");
    await userEvent.click(await screen.findByRole("button", { name: "Üzerine yaz" })); await flush();
  };
  it("marks make the tab dirty", async () => {
    await stroke();
    expect(applyMarkMock).toHaveBeenCalledTimes(1);
    expect(dots().length).toBeGreaterThan(0);
  });
  it("close asks to save after a stroke", async () => {
    await stroke();
    await userEvent.click(screen.getByRole("button", { name: "Sekmeyi kapat" }));
    expect(await screen.findByRole("alertdialog", { name: "a.pdf kaydedilsin mi?" })).toBeInTheDocument();
  });
  it("signed doc asks before first save with marks", async () => {
    docs.a = { ...docs.a, signed: true };
    await stroke();
    await userEvent.keyboard("{Control>}s{/Control}");
    expect(await screen.findByRole("alertdialog", { name: t("save.signedTitle") })).toBeInTheDocument();
    expect(saveDocument).not.toHaveBeenCalled();
  });
  it("no-annotate permission shows note but allows", async () => {
    docPropsMock.mockResolvedValueOnce({ ...(await docPropsMock()), canAnnotate: false });
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "İşaretle" })); await flush();
    expect(screen.getByText(t("mark.noPermission"))).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Kalem" })); await flush();
    const page = document.querySelector(".marklayer")!;
    const mouse = (target: EventTarget, type: string, x: number, y: number) => act(() => { target.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, clientX: x, clientY: y })); });
    mouse(page, "pointerdown", 10, 10); mouse(window, "pointermove", 40, 40); mouse(window, "pointerup", 40, 40);
    await flush();
    expect(applyMarkMock).toHaveBeenCalledTimes(1);
  });
  it("permitted document shows no permission note", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "İşaretle" })); await flush();
    expect(docPropsMock).toHaveBeenCalled();
    expect(screen.queryByText(t("mark.noPermission"))).toBeNull();
  });
  it("verify failure shows sticky error and keeps dirty", async () => {
    saveDocument.mockRejectedValueOnce(new CoreError("marks_verify_failed", docs.a));
    await stroke(); await saveFirst();
    expect(screen.getByRole("alert")).toHaveTextContent(t("save.marksVerifyFailed"));
    await act(async () => { await vi.advanceTimersByTimeAsync(NOTICE_MS + 1000); });
    expect(screen.getByRole("alert")).toBeInTheDocument();
    expect(dots().length).toBeGreaterThan(0);
  });
  it("mark write failure shows page number", async () => {
    saveDocument.mockRejectedValueOnce(new CoreError("mark_write_failed", undefined, 3));
    await stroke(); await saveFirst();
    expect(screen.getByRole("alert")).toHaveTextContent("3. sayfadaki bir ekleme dosyaya yazılamadı; dosya değiştirilmedi.");
    expect(dots().length).toBeGreaterThan(0);
  });
  it("font fallback warning after save", async () => {
    saveDocument.mockResolvedValueOnce({ doc: docs.a, historyCleared: false, warnings: ["font_fallback"], redactionVerified: false });
    await stroke(); await saveFirst();
    expect(screen.getByText(t("mark.fontFallback"))).toBeInTheDocument();
    expect(dots()).toHaveLength(0);
  });
  it("shows the compression failure warning after a successful fallback save", async () => {
    saveDocument.mockResolvedValueOnce({ doc: docs.a, historyCleared: false, warnings: ["compression_failed"], redactionVerified: false });
    await stroke(); await saveFirst();
    expect(screen.getByText("Sıkıştırılamadı; dosya sıkıştırmadan kaydedildi.")).toBeInTheDocument();
    expect(screen.queryByText(t("notice.compression_no_gain"))).toBeNull();
  });
});

describe("App save flows", () => {
  const dirtyA = async (initialSettings = DEFAULT_SETTINGS) => {
    docs.a = { ...docs.a, canUndo: true };
    undoPages.mockResolvedValue({ ...docs.a, canUndo: false, canRedo: true });
    render(<App initialSettings={initialSettings} />); await flush(); await open("a");
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
  };
  const closeRequest = () => { const ev = { prevented: false, preventDefault() { this.prevented = true; } }; act(() => closeHandler(ev)); return ev; };
  const advance = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });

  it("title-bar Search and Thumbnails are inert while a save question is open", async () => {
    await dirtyA();
    closeRequest();
    await screen.findByRole("button", { name: t("save.cancel") });
    for (const n of ["Belgede ara", "Sayfa küçük resimleri"]) expect(screen.getByRole("button", { name: n })).toHaveAttribute("aria-disabled", "true");
  });

  it("close_flow_reports_closing and drains pending paths after cancellation", async () => {
    await dirtyA(); await open("b");
    closeRequest();
    const cancel = await screen.findByRole("button", { name: t("save.cancel") });
    expect(windowClosing).toHaveBeenCalledOnce();
    expect(windowOpen).not.toHaveBeenCalled();
    const drained = takePendingPaths.mock.calls.length;
    takePendingPaths.mockResolvedValueOnce(["r.pdf"]);
    await emitWindow("open-path");
    await emitWindow("select-path", { docId: docs.a.docId });
    expect(takePendingPaths).toHaveBeenCalledTimes(drained);
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("b.pdf");
    await userEvent.click(cancel);
    expect(windowOpen).toHaveBeenCalledOnce();
    expect(await screen.findByRole("tab", { name: "r.pdf" })).toBeInTheDocument();
  });

  it.each(["picker cancellation", "save failure"])("close_flow_reports_closing returns to Open after %s", async (failure) => {
    await dirtyA();
    closeRequest();
    const prompt = await screen.findByRole("alertdialog");
    if (failure === "picker cancellation") {
      vi.mocked(pickSave).mockResolvedValueOnce(null);
      fireEvent.click(within(prompt).getByRole("radio", { name: t("file.saveAs") }));
    } else saveDocument.mockRejectedValueOnce(new CoreError("locked"));
    fireEvent.click(within(prompt).getByRole("button", { name: t("save.saveAll") }));
    await waitFor(() => expect(windowOpen).toHaveBeenCalledOnce());
    expect(windowClosing).toHaveBeenCalledOnce();
    expect(destroyWindow).not.toHaveBeenCalled();
    expect(screen.getByRole("tab", { name: "a.pdf" })).toBeInTheDocument();
  });

  it("returns the window to Open when recovery cleanup fails during close", async () => {
    recoveryDiscardOpen.mockRejectedValueOnce(new CoreError("locked"));
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, autoRecovery: true }} />); await flush(); await open("a");
    closeRequest(); await flush();
    expect(windowClosing).toHaveBeenCalledBefore(recoveryDiscardOpen);
    expect(recoveryDiscardOpen).toHaveBeenCalledBefore(windowOpen);
    expect(windowOpen).toHaveBeenCalledOnce();
    expect(destroyWindow).not.toHaveBeenCalled();
    expect(screen.getByRole("alert")).toHaveTextContent(t("error.internal"));
  });

  it("keeps text correction hidden when closing the app with Settings open", async () => {
    await dirtyA({ ...DEFAULT_SETTINGS, pinnedTools: ["editText"] });
    await userEvent.click(screen.getByRole("button", { name: "Metni düzenle" }));
    const stage = document.querySelector(".stage");
    expect(stage).toHaveClass("mark-open");
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    expect(stage).not.toHaveClass("mark-open");

    closeRequest();
    await screen.findByRole("button", { name: t("save.discardAll") });

    expect(stage).not.toHaveClass("mark-open");
    expect(document.querySelector(".edit-text-layer")).toBeNull();
  });

  it.each(["Yazdır", "Sayfaları düzenle"] as const)("pauses recovery while %s is open and resumes when it closes", async (name) => {
    await dirtyA({ ...DEFAULT_SETTINGS, autoRecovery: true });
    if (name === "Yazdır") {
      fireEvent.keyDown(window, { key: "p", ctrlKey: true });
    } else {
      await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
      await userEvent.click(await screen.findByRole("menuitem", { name }));
    }
    const dialog = await screen.findByRole("dialog", { name });
    await advance(6_000);
    expect(recoveryWrite).not.toHaveBeenCalled();
    const cancel = name === "Yazdır" ? t("print.cancel") : t("common.cancel");
    await userEvent.click(within(dialog).getByRole("button", { name: cancel }));
    await advance(2_100);
    expect(recoveryWrite).toHaveBeenCalledOnce();
  });

  it("pauses recovery during a save and resumes if that save fails", async () => {
    await dirtyA({ ...DEFAULT_SETTINGS, autoRecovery: true });
    let fail!: (reason: Error) => void;
    saveDocument.mockImplementationOnce(() => new Promise((_resolve, reject) => { fail = reject; }));
    await userEvent.keyboard("{Control>}s{/Control}");
    await userEvent.click(await screen.findByRole("button", { name: "Üzerine yaz" }));
    await flush();
    expect(saveDocument).toHaveBeenCalledOnce();
    await advance(6_000);
    expect(recoveryWrite).not.toHaveBeenCalled();
    await act(async () => fail(new CoreError("locked")));
    await advance(1);
    expect(recoveryWrite).toHaveBeenCalledOnce();
  });

  it("restarts the recovery quiet period when the document scrolls or zooms", async () => {
    await dirtyA({ ...DEFAULT_SETTINGS, autoRecovery: true });
    await advance(4_000);
    fireEvent.scroll(document.querySelector(".canvas")!);
    await advance(1_100);
    expect(recoveryWrite).not.toHaveBeenCalled();
    fireEvent.wheel(document.querySelector(".canvas")!, { ctrlKey: true, deltaY: -100 });
    await advance(1_000);
    expect(recoveryWrite).not.toHaveBeenCalled();
    await advance(1_500);
    expect(recoveryWrite).toHaveBeenCalledOnce();
  });

  it("keeps the new recovery setting and shows the generic error if disabling cleanup fails", async () => {
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, autoRecovery: true }} />);
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    updateSettings.mockRejectedValueOnce(new CoreError("locked"));
    const toggle = screen.getByRole("switch", { name: "Otomatik kurtarma" });
    await userEvent.click(toggle);
    expect(updateSettings).toHaveBeenCalledWith({ autoRecovery: false });
    expect(toggle).toHaveAttribute("aria-checked", "false");
    expect(await screen.findByText(t("error.internal"))).toBeInTheDocument();
  });
  it("Ctrl+S on a clean tab does nothing", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.keyboard("{Control>}s{/Control}"); await flush();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(saveDocument).not.toHaveBeenCalled();
  });
  it("Ctrl+S on a dirty tab asks once, then saves and clears the dot", async () => {
    await dirtyA();
    await userEvent.keyboard("{Control>}s{/Control}");
    expect(await screen.findByRole("alertdialog", { name: "a.pdf kaydedilsin mi?" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Üzerine yaz" })); await flush();
    expect(saveDocument).toHaveBeenCalledWith(1, undefined, false);
    expect(screen.queryAllByLabelText(t("tabs.unsaved"))).toHaveLength(0);
  });
  it("Ctrl+Shift+S works on a clean document tab and opens the save dialog; nothing on the home tab", async () => {
    const { save } = await import("@tauri-apps/plugin-dialog");
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await userEvent.keyboard("{Control>}{Shift>}s{/Shift}{/Control}"); await flush();
    expect(save).not.toHaveBeenCalled();
    await open("a");
    await userEvent.keyboard("{Control>}{Shift>}s{/Shift}{/Control}"); await flush();
    expect(save).toHaveBeenCalledOnce();
  });
  it("Ctrl+S, Ctrl+Shift+S and Ctrl+W do nothing while the organize sheet is open", async () => {
    const { save } = await import("@tauri-apps/plugin-dialog");
    vi.mocked(save).mockClear();
    await dirtyA();
    await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
    await userEvent.click(screen.getByRole("menuitem", { name: "Sayfaları düzenle" }));
    await screen.findByRole("dialog", { name: "Sayfaları düzenle" });
    await userEvent.keyboard("{Control>}s{/Control}{Control>}{Shift>}s{/Shift}{/Control}{Control>}w{/Control}"); await flush();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(save).not.toHaveBeenCalled();
    expect(screen.getAllByRole("tab")).toHaveLength(1);
  });
  it("Ctrl+S inside the find box is ignored", async () => {
    await dirtyA();
    await userEvent.keyboard("{Control>}f{/Control}");
    await userEvent.keyboard("{Control>}s{/Control}"); await flush();
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });
  it("Ctrl+W on a dirty tab asks first", async () => {
    await dirtyA();
    await userEvent.keyboard("{Control>}w{/Control}");
    expect(await screen.findByRole("alertdialog", { name: "a.pdf kaydedilsin mi?" })).toBeInTheDocument();
    expect(screen.getAllByRole("tab")).toHaveLength(1);
    await userEvent.click(screen.getByRole("button", { name: "Kaydetme" })); await flush();
    expect(closeDocument).toHaveBeenCalledWith(1);
  });
  it("the Save and Save As title-bar buttons run the flows", async () => {
    const { save } = await import("@tauri-apps/plugin-dialog");
    vi.mocked(save).mockClear();
    await dirtyA();
    await userEvent.click(screen.getByRole("button", { name: "Kaydet" }));
    expect(await screen.findByRole("alertdialog")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Vazgeç" }));
    await userEvent.click(screen.getByRole("button", { name: "Farklı kaydet" })); await flush();
    expect(save).toHaveBeenCalledOnce();
  });
  it("Ctrl+W inside the find box is ignored", async () => {
    await dirtyA();
    await userEvent.keyboard("{Control>}f{/Control}");
    expect(screen.getByRole("searchbox", { name: "Belgede ara" })).toHaveFocus();
    await userEvent.keyboard("{Control>}w{/Control}"); await flush();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(screen.getAllByRole("tab")).toHaveLength(1);
  });
  it.each([false, true])("replays close after the Save As picker (select path: %s)", async (selectPath) => {
    const picker = deferred<string | null>(), write = deferred<SaveResult>(), cleanup = deferred<void>();
    vi.mocked(pickSave).mockReturnValueOnce(picker.promise);
    saveDocument.mockReturnValueOnce(write.promise);
    recoveryDiscardOpen.mockReturnValueOnce(cleanup.promise);
    await dirtyA({ ...DEFAULT_SETTINGS, autoRecovery: true });
    await userEvent.click(screen.getByRole("button", { name: "Farklı kaydet" }));
    await waitFor(() => expect(pickSave).toHaveBeenCalledOnce());
    closeRequest();
    await flush();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(recoveryDiscardOpen).not.toHaveBeenCalled();
    expect(screen.queryByText(t("notice.closingAfterSave"))).toBeNull();
    await act(async () => picker.resolve(selectPath ? "copy.pdf" : null));
    if (selectPath) {
      expect(saveDocument).toHaveBeenCalledWith(1, "copy.pdf", false);
      expect(recoveryDiscardOpen).not.toHaveBeenCalled();
      await act(async () => write.resolve({ doc: docs.a, warnings: [], historyCleared: false, redactionVerified: false }));
    }
    expect(closeWindow).toHaveBeenCalledOnce();
    closeRequest();
    if (!selectPath) await userEvent.click(await screen.findByRole("button", { name: "Kaydetmeden kapat" }));
    await waitFor(() => expect(recoveryDiscardOpen).toHaveBeenCalledOnce());
    expect(destroyWindow).not.toHaveBeenCalled();
    await act(async () => cleanup.resolve());
    expect(destroyWindow).toHaveBeenCalledOnce();
  });

  it("closing a clean window waits for recovery_discard_open", async () => {
    let finish!: () => void;
    recoveryDiscardOpen.mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve; }));
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, autoRecovery: true }} />); await flush(); await open("a");
    expect(closeRequest().prevented).toBe(true);
    await flush();
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(recoveryDiscardOpen).toHaveBeenCalledOnce();
    expect(destroyWindow).not.toHaveBeenCalled();
    await act(async () => finish());
    expect(destroyWindow).toHaveBeenCalledOnce();
  });
  it("closing skips recovery cleanup when automatic recovery is off and no write is pending", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    expect(closeRequest().prevented).toBe(true);
    await flush();
    expect(recoveryDiscardOpen).not.toHaveBeenCalled();
    expect(destroyWindow).toHaveBeenCalledOnce();
  });
  it("closing destroys the window after five seconds if recovery cleanup never finishes", async () => {
    recoveryDiscardOpen.mockReturnValueOnce(deferred<void>().promise);
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, autoRecovery: true }} />); await flush(); await open("a");
    vi.useFakeTimers();
    closeRequest();
    await advance(4_999);
    expect(recoveryDiscardOpen).toHaveBeenCalledOnce();
    expect(destroyWindow).not.toHaveBeenCalled();
    await advance(1);
    expect(destroyWindow).toHaveBeenCalledOnce();
  });
  it.each([false, true])("closing shares the five-second recovery deadline with cleanup (write finishes: %s)", async (writeFinishes) => {
    const write = deferred<"written">();
    recoveryWrite.mockReturnValueOnce(write.promise);
    recoveryDiscardOpen.mockReturnValueOnce(deferred<void>().promise);
    await dirtyA({ ...DEFAULT_SETTINGS, autoRecovery: true });
    await advance(5_000);
    expect(recoveryWrite).toHaveBeenCalledOnce();
    closeRequest();
    const discard = await screen.findByRole("button", { name: "Kaydetmeden kapat" });
    vi.useFakeTimers();
    await act(async () => { fireEvent.click(discard); });
    await advance(4_000);
    expect(recoveryDiscardOpen).not.toHaveBeenCalled();
    if (writeFinishes) {
      await act(async () => write.resolve("written"));
      expect(recoveryDiscardOpen).toHaveBeenCalledOnce();
    }
    await advance(999);
    expect(destroyWindow).not.toHaveBeenCalled();
    await advance(1);
    expect(destroyWindow).toHaveBeenCalledOnce();
    if (!writeFinishes) {
      await act(async () => write.resolve("written"));
      expect(recoveryDiscardOpen).not.toHaveBeenCalled();
      expect(destroyWindow).toHaveBeenCalledOnce();
    }
  });
  it("closing still drains and discards a pending recovery write after automatic recovery is turned off", async () => {
    const write = deferred<"written">();
    recoveryWrite.mockReturnValueOnce(write.promise);
    await dirtyA({ ...DEFAULT_SETTINGS, autoRecovery: true });
    await advance(5_000);
    expect(recoveryWrite).toHaveBeenCalledOnce();
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    await userEvent.click(screen.getByRole("switch", { name: "Otomatik kurtarma" }));
    closeRequest();
    await userEvent.click(await screen.findByRole("button", { name: "Kaydetmeden kapat" }));
    expect(recoveryDiscardOpen).not.toHaveBeenCalled();
    expect(destroyWindow).not.toHaveBeenCalled();
    await act(async () => write.resolve("written"));
    expect(recoveryDiscardOpen).toHaveBeenCalledBefore(destroyWindow);
    expect(destroyWindow).toHaveBeenCalledOnce();
  });
  it("closing the window with an unsaved tab is stopped and asks; Kaydetmeden kapat destroys the window", async () => {
    await dirtyA({ ...DEFAULT_SETTINGS, autoRecovery: true });
    expect(closeRequest().prevented).toBe(true);
    expect(await screen.findByRole("alertdialog", { name: "1 dosyadaki değişiklikler kaydedilsin mi?" })).toBeInTheDocument();
    expect(destroyWindow).not.toHaveBeenCalled();
    expect(recoveryDiscardOpen).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Kaydetmeden kapat" })); await flush();
    expect(recoveryDiscardOpen).toHaveBeenCalledOnce();
    expect(destroyWindow).toHaveBeenCalledOnce();
  });
  describe("closing while a save runs", () => {
    const startSave = async () => {
      await dirtyA();
      let settle!: (ok: boolean) => void;
      saveDocument.mockImplementationOnce(() => new Promise((res, rej) => { settle = (ok) => (ok ? res({ doc: { ...docs.a, canUndo: false }, historyCleared: false, warnings: [], redactionVerified: false }) : rej(new Error("x"))); }));
      await userEvent.keyboard("{Control>}s{/Control}");
      await userEvent.click(await screen.findByRole("button", { name: "Üzerine yaz" })); await flush();
      return (ok: boolean) => act(async () => { settle(ok); await new Promise((r) => setTimeout(r, 0)); });
    };
    it("is prevented with a notice, then the close is re-issued when the save succeeds", async () => {
      const settle = await startSave();
      expect(closeRequest().prevented).toBe(true);
      expect(await screen.findByText(t("notice.closingAfterSave"))).toBeInTheDocument();
      expect(closeWindow).not.toHaveBeenCalled();
      await settle(true);
      expect(closeWindow).toHaveBeenCalledOnce();
    });
    it("is re-issued when the save fails too", async () => {
      const settle = await startSave();
      closeRequest();
      await settle(false);
      expect(closeWindow).toHaveBeenCalledOnce();
    });
    it("without a running job the close request is not re-issued", async () => {
      render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
      expect(closeRequest().prevented).toBe(true);
      await flush();
      expect(destroyWindow).toHaveBeenCalledOnce();
      expect(closeWindow).not.toHaveBeenCalled();
    });
  });
  it("a save that clears history rebuilds the viewer so no stale bitmaps are reused", async () => {
    await dirtyA();
    await act(async () => { vi.advanceTimersByTime(100); }); await flush();
    const before = screenRenderCount.get(1)!;
    saveDocument.mockResolvedValueOnce({ doc: { ...docs.a, canUndo: false }, historyCleared: true, warnings: [], redactionVerified: false });
    await userEvent.keyboard("{Control>}s{/Control}");
    await userEvent.click(await screen.findByRole("button", { name: "Üzerine yaz" })); await flush();
    expect(screen.getByText(t("save.historyCleared"))).toBeInTheDocument();
    await act(async () => { vi.advanceTimersByTime(100); }); await flush();
    expect(screenRenderCount.get(1)).toBeGreaterThan(before);
  });

  it("a history-clearing save drops the inactive document's cached bitmaps", async () => {
    const { save } = await import("@tauri-apps/plugin-dialog");
    vi.mocked(save).mockResolvedValueOnce("copy.pdf");
    let done!: (result: SaveResult) => void;
    saveDocument.mockReturnValueOnce(new Promise((resolve) => { done = resolve; }));
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    const before = screenRenderCount.get(1)!;
    expect(before).toBeGreaterThan(0);
    await userEvent.click(screen.getByRole("button", { name: t("file.saveAs") })); await flush();
    expect(saveDocument).toHaveBeenCalledExactlyOnceWith(1, "copy.pdf", false);
    await open("b");
    const beforeB = screenRenderCount.get(2);
    await act(async () => done({ doc: { ...docs.a, fileName: "copy.pdf" }, historyCleared: true, warnings: [], redactionVerified: false })); await flush();
    expect(screen.getByRole("tab", { name: "b.pdf" })).toHaveAttribute("aria-selected", "true");
    expect(screenRenderCount.get(2)).toBe(beforeB);
    expect(screenRenderCount.get(1)).toBe(before);
    await userEvent.click(screen.getByRole("tab", { name: "copy.pdf" })); await flush();
    expect(screenRenderCount.get(1)).toBeGreaterThan(before);
  });

  it("a Merge sheet belongs to its home tab: switching away keeps the draft, closing the tab releases the workspace", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await userEvent.click(screen.getByRole("button", { name: "Birleştir" }));
    await screen.findByRole("dialog", { name: "Birleştir" });
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["C:/x.pdf", "C:/y.pdf"] } }));
    await flush();
    expect(await screen.findAllByRole("listitem")).toHaveLength(2);
    await open("a"); // meşgul ana sayfa değiştirilmez: yeni sekme
    expect(screen.getAllByRole("tab").map((x) => x.getAttribute("aria-selected"))).toEqual(["false", "true"]);
    expect(screen.queryByRole("dialog")).toBeNull(); // gizli pencere erişim ağacında yok
    await userEvent.click(screen.getAllByRole("tab")[0]);
    expect(screen.getAllByRole("listitem")).toHaveLength(2);
    expect(closeDocument).not.toHaveBeenCalledWith(50);
    await userEvent.click(screen.getAllByRole("button", { name: "Sekmeyi kapat" })[0]);
    expect(closeDocument).toHaveBeenCalledWith(50);
  });

  it("global shortcuts are blocked while the result card is open", async () => {
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:/Out" }} />); await flush();
    await userEvent.click(screen.getByRole("button", { name: "Birleştir" }));
    await screen.findByRole("dialog", { name: "Birleştir" });
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["C:/x.pdf", "C:/y.pdf"] } }));
    await flush();
    await userEvent.click(within(screen.getByRole("dialog", { name: "Birleştir" })).getByRole("button", { name: t("merge.run") }));
    await screen.findByText(t("result.merge"));
    const tabs = screen.getAllByRole("tab").length;
    fireEvent.keyDown(window, { key: "t", ctrlKey: true });
    fireEvent.keyDown(window, { key: "w", ctrlKey: true });
    expect(screen.getAllByRole("tab")).toHaveLength(tabs);
    expect(screen.getByText(t("result.merge"))).toBeInTheDocument();
  });

  it.each([
    ["edit_pending", "Önce kaydedin."],
    ["redact_pending", "Önce silmeleri kaydedin (Uygula ya da Kaydet)."],
  ] as const)("shows the matching Merge notice for %s", async (code, message) => {
    mergePdfs.mockRejectedValueOnce(new CoreError(code));
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:/Out" }} />); await flush();
    await userEvent.click(screen.getByRole("button", { name: "Birleştir" }));
    const sheet = await screen.findByRole("dialog", { name: "Birleştir" });
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["C:/x.pdf", "C:/y.pdf"] } }));
    await flush();
    await userEvent.click(within(sheet).getByRole("button", { name: t("merge.run") }));
    expect(mergePdfs).toHaveBeenCalledOnce(); // çekirdek, yazmaya başlamadan önce reddeder
    expect(screen.getByRole("alert")).toHaveTextContent(message);
    expect(screen.queryByText(t("result.merge"))).toBeNull();
    expect(sheet).toBeInTheDocument();
  });

  it.each([
    ["edit_pending", "Önce kaydedin."],
    ["redact_pending", "Önce silmeleri kaydedin (Uygula ya da Kaydet)."],
  ] as const)("shows the matching Split notice for %s", async (code, message) => {
    splitPdf.mockRejectedValueOnce(new CoreError(code));
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:/Out" }} />); await flush();
    await userEvent.click(screen.getByRole("button", { name: t("split.title") }));
    const sheet = await screen.findByRole("dialog", { name: t("split.title") });
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["a.pdf"] } })); await flush();
    await userEvent.click(within(sheet).getByRole("button", { name: t("split.selectAll") }));
    await userEvent.click(within(sheet).getByRole("button", { name: t("split.run") }));
    expect(splitPdf).toHaveBeenCalledOnce();
    expect(screen.getByRole("alert")).toHaveTextContent(message);
    expect(sheet).toBeInTheDocument();
  });
});


describe("full-screen reading", () => {
  let style: HTMLStyleElement;
  beforeEach(() => {
    style = document.createElement("style");
    style.textContent = readFileSync("src/styles/base.css", "utf8");
    document.documentElement.style.setProperty("--fs-hide-gap", "24px");
    document.head.append(style);
    document.documentElement.style.setProperty("--fs-reveal-px", "4px");
  });
  afterEach(() => { style.remove(); document.documentElement.style.removeProperty("--fs-reveal-px"); document.documentElement.style.removeProperty("--fs-hide-gap"); });
  const key = async (key: string) => { fireEvent.keyDown(document.body, { key }); await flush(); };
  const start = async () => { render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); };
  const full = () => expect(document.querySelector(".app")).toHaveClass("fullscreen");
  const normal = () => expect(document.querySelector(".app")).not.toHaveClass("fullscreen");
  const dirty = async () => {
    docs.a = { ...docs.a, canUndo: true };
    undoPages.mockResolvedValue({ ...docs.a, canUndo: false, canRedo: true });
    await start(); await userEvent.keyboard("{Control>}z{/Control}"); await flush();
  };
  it("F11 enters full screen and hides title bar, rail and panels", async () => {
    await start();
    await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
    const panel = screen.getByRole("complementary", { name: "Ayarlar" });
    await key("F11"); full(); expect(setFullscreen).toHaveBeenCalledWith(true);
    for (const selector of [".titlebar", ".rail", ".thumbs-panel", ".finder"]) expect(document.querySelector(selector)).not.toBeVisible();
    expect(panel).not.toBeVisible();
    await key("Escape"); normal(); // paneller girişte kapandı: ilk Esc çıkar
    expect(document.querySelector(".settings-open")).toBeNull();
  });
  it("Alt+Enter and Ctrl+F are ignored in full screen", async () => {
    await start(); await key("F11"); full();
    fireEvent.keyDown(document.body, { key: "Enter", altKey: true }); await flush();
    fireEvent.keyDown(document.body, { key: "f", ctrlKey: true }); await flush();
    expect(document.querySelector(".settings-open")).toBeNull();
    expect(screen.queryByRole("searchbox")).toBeNull();
    await key("Escape"); normal();
    fireEvent.keyDown(document.body, { key: "f", ctrlKey: true }); await flush();
    expect(screen.getByRole("searchbox")).toBeInTheDocument();
  });
  it("Esc and F11 exit", async () => {
    await start(); await key("F11"); full(); await key("Escape"); normal();
    expect(setFullscreen).toHaveBeenLastCalledWith(false);
    await key("F11"); full(); await key("F11"); normal();
    expect(document.querySelector(".titlebar")).toBeVisible();
    expect(document.querySelector(".rail")).toBeVisible();
  });
  it("keeps the page gap in fullscreen when the mark toolbar closes", async () => {
    const nativeRect = HTMLElement.prototype.getBoundingClientRect;
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this.matches(".canvas")) return new DOMRect(0, 10, 1200, 900);
      if (this.matches(".ann-stack, .ann-bar")) return new DOMRect(0, 30, 300, 44);
      return nativeRect.call(this);
    });
    await start();
    const canvas = document.querySelector<HTMLElement>(".canvas")!;
    const space = () => canvas.style.getPropertyValue("--toolbar-space");
    expect(space()).toBe("16px");
    await userEvent.click(screen.getByRole("button", { name: "İşaretle" }));
    expect(space()).toBe("80px");
    await key("F11"); full();
    expect(document.querySelector(".marktoolbar")).toBeVisible();
    expect(space()).toBe("80px");
    await key("Escape"); full();
    expect(document.querySelector(".marktoolbar")).toBeNull();
    expect(space()).toBe("16px");
    await key("Escape"); normal();
  });
  it("Esc closes an open dialog first and stays full screen", async () => {
    await dirty(); await key("F11"); await userEvent.keyboard("{Control>}w{/Control}");
    expect(await screen.findByRole("alertdialog")).toBeVisible();
    await key("F11"); full(); // açık soru genel kısayolu engeller
    await key("Escape"); expect(screen.queryByRole("alertdialog")).toBeNull(); full();
    await key("Escape"); normal();
  });
  it("top edge shows the strip with name, page and Çık", async () => {
    await start(); await key("F11");
    expect(screen.queryByRole("button", { name: "Tam ekrandan çık (Esc)" })).toBeNull();
    fireEvent.mouseMove(window, { clientY: 5 });
    expect(document.querySelector(".fs-strip")).toBeNull();
    fireEvent.mouseMove(window, { clientY: 4 });
    await screen.findByRole("button", { name: t("fs.exitLabel") });
    const strip = document.querySelector(".fs-strip")!;
    expect(strip).toHaveTextContent("a.pdf"); expect(strip).toHaveTextContent("Sayfa 1 / 3"); expect(strip).toHaveTextContent("Çık · Esc");
    vi.spyOn(strip, "getBoundingClientRect").mockReturnValue({ bottom: 48 } as DOMRect);
    fireEvent.mouseMove(window, { clientY: 72 }); expect(strip).toBeInTheDocument();
    fireEvent.mouseMove(window, { clientY: 73 }); expect(document.querySelector(".fs-strip")).toBeNull();
    fireEvent.mouseMove(window, { clientY: 0 });
    await userEvent.click(screen.getByRole("button", { name: "Tam ekrandan çık (Esc)" })); await flush(); normal();
  }, 15000);
  it("close prompt and notice bar are visible in full screen", async () => {
    await dirty(); await key("F11");
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["notes.txt"] } }));
    expect(noticeBar().getByRole("status")).toBeVisible();
    await userEvent.keyboard("{Control>}w{/Control}");
    expect(await screen.findByRole("alertdialog")).toBeVisible(); full();
  });
  it("switching to a home tab leaves full screen", async () => {
    await start(); await key("F11"); full();
    await userEvent.keyboard("{Control>}t{/Control}"); await flush(); normal();
    expect(setFullscreen).toHaveBeenLastCalledWith(false);
    await key("F11"); normal(); expect(setFullscreen).toHaveBeenCalledTimes(2);
  });
  it("leaving full screen from outside syncs the state", async () => {
    await start(); await key("F11"); full();
    await act(async () => resizeHandler()); await flush(); normal();
    expect(isFullscreen).toHaveBeenCalled(); expect(offResize).toHaveBeenCalled();
    expect(setFullscreen).toHaveBeenCalledTimes(1);
  });
  it("entering full screen closes properties and tools; Esc ignores a text field", async () => {
    await start(); await userEvent.keyboard("{Alt>}{Enter}{/Alt}"); await flush();
    await key("F11"); expect(document.querySelector(".of-side")).not.toBeVisible();
    await key("Escape"); normal();
    await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
    await key("F11"); await key("Escape"); normal();
    expect(screen.queryByRole("menu")).toBeNull();
    await key("F11");
    fireEvent.keyDown(screen.getByLabelText("Yakınlaştırma yüzdesi"), { key: "Escape" }); await flush(); full();
    await key("F11");
    await userEvent.keyboard("{Control>}f{/Control}");
    const input = screen.getByRole("searchbox");
    await key("F11"); fireEvent.keyDown(input, { key: "Escape" }); await flush(); full();
  });
  it("a failed native request keeps the current mode and shows an error", async () => {
    await start(); setFullscreen.mockRejectedValueOnce(new Error("failed"));
    await key("F11"); normal(); expect(screen.getByRole("alert")).toBeVisible();
  });
});

describe("external file changes", () => {
  const changed = "Bu dosya başka bir programda değiştirildi";
  const dirty = changed + "; düzenlemeleriniz kaydedilemez";
  const start = async () => { render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); };
  const poll = async () => { await act(async () => { await vi.advanceTimersByTimeAsync(FILE_CHECK_MS); }); };
  it("poll marks a clean tab changed and shows the reload notice with its tab", async () => {
    await start(); fileStatus.mockResolvedValue("changed"); await poll();
    expect(noticeBar().getByRole("status")).toHaveTextContent(changed);
    expect(screen.getByRole("button", { name: "Yeniden yükle" })).toBeInTheDocument();
    await act(async () => { await vi.advanceTimersByTimeAsync(NOTICE_MS + FILE_CHECK_MS); });
    expect(screen.getByText(changed)).toBeInTheDocument();
    await userEvent.keyboard("{Control>}t{/Control}"); // başka sekmeye geçince gider, dönünce yeniden görünür
    expect(screen.queryByText(changed)).toBeNull();
    await userEvent.keyboard("{Control>}{Shift>}{Tab}{/Shift}{/Control}");
    expect(screen.getByText(changed)).toBeInTheDocument();
  });
  it("a background tab's change shows only on that tab", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await open("b");
    fileStatus.mockImplementation(async (id: number) => (id === 1 ? "changed" : "same")); await poll();
    expect(screen.queryByText(changed)).toBeNull();
    await userEvent.keyboard("{Control>}{Tab}{/Control}");
    expect(screen.getByText(changed)).toBeInTheDocument();
  });
  it("missing then changed gets the reload notice; missing then same clears the flag", async () => {
    await start(); fileStatus.mockResolvedValue("missing"); await poll();
    expect(screen.getByText("Dosya bulunamıyor; bu sekme kaydedilemez")).toBeInTheDocument();
    fileStatus.mockResolvedValue("changed"); await poll();
    expect(screen.getByText(changed)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Yeniden yükle" })).toBeInTheDocument();
    fileStatus.mockResolvedValue("missing"); await poll();
    fileStatus.mockResolvedValue("same"); await poll();
    expect(screen.queryByText(/Dosya bulunamıyor|başka bir programda/)).toBeNull();
  });
  it("dirty tab gets the sticky warning", async () => {
    docs.a = { ...docs.a, canUndo: true };
    await start(); undoPages.mockResolvedValue({ ...docs.a, canUndo: false });
    await userEvent.keyboard("{Control>}z{/Control}");
    fileStatus.mockResolvedValue("changed"); await poll();
    expect(screen.getByText(dirty)).toBeInTheDocument();
    await act(async () => { await vi.advanceTimersByTimeAsync(NOTICE_MS * 2); });
    expect(screen.getByText(dirty)).toBeInTheDocument();
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["a.txt"] } }));
    expect(screen.getByText(t("notice.notOpenable"))).toBeInTheDocument();
    await act(async () => { await vi.advanceTimersByTimeAsync(NOTICE_MS + 1); });
    expect(screen.getByText(dirty)).toBeInTheDocument();
  });
  it("missing file gets the sticky warning and the tab can be closed", async () => {
    await start(); fileStatus.mockResolvedValue("missing"); await poll();
    await act(async () => { await vi.advanceTimersByTimeAsync(NOTICE_MS * 2); });
    expect(screen.getByText("Dosya bulunamıyor; bu sekme kaydedilemez")).toBeInTheDocument();
    await userEvent.keyboard("{Control>}w{/Control}");
    expect(screen.queryByRole("tab")).toBeNull();
  });
  it("reload replaces the document", async () => {
    await start(); fileStatus.mockResolvedValue("changed"); await poll();
    reloadDocument.mockResolvedValue(mk(1, "a.pdf", 2)); fileStatus.mockResolvedValue("same");
    await userEvent.click(screen.getByRole("button", { name: "Yeniden yükle" }));
    expect(screen.getByRole("button", { name: "Sayfa 1 / 2" })).toBeInTheDocument();
    expect(screen.queryByText(changed)).toBeNull();
  });
  it("reload failure shows an error", async () => {
    await start(); fileStatus.mockResolvedValue("changed"); await poll();
    reloadDocument.mockRejectedValue(new CoreError("corrupt"));
    await userEvent.click(screen.getByRole("button", { name: "Yeniden yükle" }));
    expect(screen.getByRole("alert")).toHaveTextContent(t("error.corrupt"));
    await userEvent.keyboard("{Control>}w{/Control}");
    expect(screen.queryByRole("tab")).toBeNull();
  });
  it("window focus triggers an immediate check", async () => {
    await start(); fileStatus.mockClear();
    await act(async () => { window.dispatchEvent(new Event("focus")); });
    expect(fileStatus).toHaveBeenCalledWith(1);
  });
  it("no checks while the window is hidden", async () => {
    await start(); fileStatus.mockClear();
    const hidden = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    await poll(); await act(async () => { window.dispatchEvent(new Event("focus")); });
    hidden.mockRestore();
    expect(fileStatus).not.toHaveBeenCalled();
  });
});

it.each(["Yazdir", "Sayfalari duzenle"])("waits beyond the close timeout before opening %s", async (tool) => {
  render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
  const print = tool === "Yazdir", name = print ? "Yazdır" : "Sayfaları düzenle";
  if (!print) await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
  const done = trackEdit(1);
  try {
    vi.useFakeTimers();
    if (print) fireEvent.keyDown(window, { key: "p", ctrlKey: true });
    else fireEvent.click(screen.getByRole("menuitem", { name: "Sayfaları düzenle" }));
    await act(async () => { await vi.advanceTimersByTimeAsync(SETTLE_LIMIT_MS + 1); });
    expect(screen.queryByRole("dialog", { name })).toBeNull();
  } finally {
    done();
    vi.useRealTimers();
  }
  expect(await screen.findByRole("dialog", { name })).toBeInTheDocument();
});

it("Ctrl+P opens on a document, does nothing on home", async () => {
  render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
  fireEvent.keyDown(window, { key: "p", ctrlKey: true }); await flush(); expect(screen.queryByRole("dialog", { name: "Yazdır" })).toBeNull();
  await open("a"); fireEvent.keyDown(window, { key: "p", ctrlKey: true });
  expect(await screen.findByRole("dialog", { name: "Yazdır" })).toBeInTheDocument();
});
it("restores the selected printer and colour from settings after reopening", async () => {
  const installed = { printers: ["Office", "PDF"], default: "PDF" };
  listPrinters.mockResolvedValueOnce(installed).mockResolvedValueOnce(installed);
  const app = render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
  fireEvent.keyDown(window, { key: "p", ctrlKey: true });
  const dialog = within(await screen.findByRole("dialog", { name: "Yazdır" }));
  await waitFor(() => expect(dialog.getByLabelText("Yazıcı")).toHaveValue("PDF"));
  await userEvent.selectOptions(dialog.getByLabelText("Yazıcı"), "Office");
  await waitFor(() => expect(dialog.getByRole("radio", { name: "Siyah-beyaz" })).toBeEnabled());
  await userEvent.click(dialog.getByRole("radio", { name: "Siyah-beyaz" }));
  fireEvent.change(dialog.getByLabelText("Kopya sayısı"), { target: { value: "3" } });
  fireEvent.change(dialog.getByLabelText("Sayfa aralığı"), { target: { value: "2" } });
  const saved = { ...storedSettings };
  expect(saved).toMatchObject({ printPrinter: "Office", printColor: "mono" });

  app.unmount();
  getSettings.mockResolvedValueOnce(saved);
  render(<App />); await flush(); await open("a");
  fireEvent.keyDown(window, { key: "p", ctrlKey: true });
  const reopened = within(await screen.findByRole("dialog", { name: "Yazdır" }));
  await waitFor(() => expect(reopened.getByRole("radio", { name: "Siyah-beyaz" })).toBeEnabled());
  expect(reopened.getByLabelText("Yazıcı")).toHaveValue("Office");
  expect(reopened.getByRole("radio", { name: "Siyah-beyaz" })).toHaveAttribute("aria-checked", "true");
  expect(reopened.getByLabelText("Kopya sayısı")).toHaveValue(1);
  expect(reopened.getByLabelText("Sayfalar")).toHaveValue("all");
});
it("uses the default printer when the remembered one is missing", async () => {
  listPrinters.mockResolvedValueOnce({ printers: ["Office", "PDF"], default: "PDF" });
  getSettings.mockResolvedValueOnce({ ...DEFAULT_SETTINGS, printPrinter: "Removed", printColor: "mono" });
  render(<App />); await flush(); await open("a");
  fireEvent.keyDown(window, { key: "p", ctrlKey: true });
  const dialog = within(await screen.findByRole("dialog", { name: "Yazdır" }));
  await waitFor(() => expect(dialog.getByRole("radio", { name: "Siyah-beyaz" })).toBeEnabled());
  expect(dialog.getByLabelText("Yazıcı")).toHaveValue("PDF");
  expect(dialog.getByRole("radio", { name: "Siyah-beyaz" })).toHaveAttribute("aria-checked", "true");
});
it("starts with an empty print range and disables printing for an empty custom range", async () => {
  render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
  fireEvent.keyDown(window, { key: "p", ctrlKey: true });
  const dialog = within(await screen.findByRole("dialog", { name: "Yazdır" }));
  const print = dialog.getByRole("button", { name: "Yazdır" });
  await waitFor(() => expect(print).toBeEnabled());
  expect(dialog.getByLabelText("Sayfa aralığı")).toHaveValue("");
  expect(dialog.getByPlaceholderText("1-3, 7")).toBe(dialog.getByLabelText("Sayfa aralığı"));
  await userEvent.selectOptions(dialog.getByLabelText("Sayfalar"), "range");
  expect(print).toBeDisabled();
  expect(dialog.queryByRole("alert")).toBeNull();
});
it("themes native select options globally and hides the focused print range placeholder", () => {
  const base = readFileSync("src/styles/base.css", "utf8");
  const tokens = readFileSync("src/styles/tokens.css", "utf8");
  expect(base).toMatch(/^select option\{[^}]*background:var\(--select-option-bg\);color:var\(--text\)/m);
  expect(tokens).toMatch(/:root\{[^}]*--select-option-bg:var\(--page\);[^}]*color-scheme:light/);
  expect(tokens).toMatch(/\[data-theme=dark\]\{[^}]*--select-option-bg:var\(--canvas\);[^}]*color-scheme:dark/);
  expect(base).toMatch(/#print-range:focus::placeholder\{opacity:0\}/);
});
it("uses the standard rail size and a pixel-aligned danger bar for the redact icon", () => {
  const { container } = renderView(<Icon name="redact" />);
  expect(container.querySelector("svg")).toHaveClass("ic");
  expect(container.querySelector("svg")).not.toHaveAttribute("viewBox");
  expect(readFileSync("src/styles/base.css", "utf8")).not.toMatch(/^\.ic-redact\s*\{/m);
  const bar = container.querySelector('svg[x="50%"][y="50%"] rect[x="-8"][y="5"][width="16"][height="4"]');
  expect(bar).toHaveAttribute("fill", "var(--danger)");
  expect(bar).toHaveAttribute("stroke", "none");
});
it("closing the app while printing cancels then closes", async () => {
  render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
  fireEvent.keyDown(window, { key: "p", ctrlKey: true });
  const dialog = await screen.findByRole("dialog", { name: "Yazdır" }); await flush();
  fireEvent.click(within(dialog).getByRole("button", { name: "Yazdır" })); await flush();
  const preventDefault = vi.fn(); act(() => closeHandler({ preventDefault })); await flush();
  expect(preventDefault).toHaveBeenCalled(); expect(cancelPrintMock).toHaveBeenCalled(); expect(closeWindow).not.toHaveBeenCalled();
  await act(async () => { finishCancel(); }); await flush();
  expect(closeWindow).not.toHaveBeenCalled();
  await act(async () => { finishPrint({ sent: 0, total: 3, cancelled: true, error: null }); }); await flush();
  expect(closeWindow).toHaveBeenCalled();
});
it("returns the window to Open when cancelling print for exit fails", async () => {
  cancelPrintMock.mockRejectedValueOnce(new CoreError("internal"));
  render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
  fireEvent.keyDown(window, { key: "p", ctrlKey: true });
  const dialog = await screen.findByRole("dialog", { name: "Yazdır" }); await flush();
  fireEvent.click(within(dialog).getByRole("button", { name: "Yazdır" })); await flush();
  act(() => closeHandler({ preventDefault() {} })); await flush();
  expect(windowClosing).toHaveBeenCalledBefore(cancelPrintMock);
  expect(windowOpen).toHaveBeenCalledOnce();
  expect(destroyWindow).not.toHaveBeenCalled();
  expect(screen.getByRole("progressbar")).toBeInTheDocument();
  await act(async () => finishPrint({ sent: 3, total: 3, cancelled: false, error: null }));
  expect(closeWindow).not.toHaveBeenCalled();
});
it("print modal protects the source tab from titlebar actions", async () => {
  render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
  fireEvent.keyDown(window, { key: "p", ctrlKey: true }); await screen.findByRole("dialog", { name: "Yazdır" });
  fireEvent.click(screen.getByRole("button", { name: "Sekmeyi kapat" })); await flush();
  expect(closeDocument).not.toHaveBeenCalled(); expect(screen.getByRole("tab", { name: "a.pdf" })).toBeInTheDocument();
});
it("print modal ignores file drops", async () => {
  render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
  fireEvent.keyDown(window, { key: "p", ctrlKey: true }); await screen.findByRole("dialog", { name: "Yazdır" });
  const tabs = screen.getAllByRole("tab").length;
  await act(async () => dropHandler({ payload: { type: "drop", paths: ["b.pdf"] } })); await flush();
  expect(screen.getAllByRole("tab")).toHaveLength(tabs);
});
it("title bar does nothing while the result card is open", async () => {
  render(<App initialSettings={{ ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:/Out" }} />); await flush(); await open("a");
  await userEvent.keyboard("{Control>}t{/Control}");
  await userEvent.click(screen.getByRole("button", { name: "Birleştir" }));
  await screen.findByRole("dialog", { name: "Birleştir" });
  await act(async () => dropHandler({ payload: { type: "drop", paths: ["C:/x.pdf", "C:/y.pdf"] } })); await flush();
  await userEvent.click(within(screen.getByRole("dialog", { name: "Birleştir" })).getByRole("button", { name: t("merge.run") }));
  await screen.findByText(t("result.merge"));
  const tabs = screen.getAllByRole("tab").length;
  fireEvent.click(screen.getAllByRole("button", { name: "Sekmeyi kapat" })[0]); await flush();
  expect(closeDocument).not.toHaveBeenCalledWith(1);
  expect(screen.getAllByRole("tab")).toHaveLength(tabs);
});
it("a running print blocks reloading its document", async () => {
  render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
  fireEvent.keyDown(window, { key: "p", ctrlKey: true });
  const dialog = await screen.findByRole("dialog", { name: "Yazdır" }); await flush();
  fireEvent.click(within(dialog).getByRole("button", { name: "Yazdır" })); await flush();
  fileStatus.mockResolvedValue("changed");
  await act(async () => { await vi.advanceTimersByTimeAsync(FILE_CHECK_MS); });
  fireEvent.click(screen.getByRole("button", { name: "Yeniden yükle" })); await flush();
  expect(reloadDocument).not.toHaveBeenCalled();
});

describe("Task 15 close waits", () => {
  it("Save All closes directly without the writing notice", async () => {
    docs.a = { ...docs.a, canUndo: true };
    undoPages.mockResolvedValue({ ...docs.a, canUndo: false, canRedo: true });
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    act(() => closeHandler({ preventDefault() {} }));
    await screen.findByRole("alertdialog");
    let done!: (r: Awaited<ReturnType<typeof saveDocument>>) => void;
    saveDocument.mockReturnValueOnce(new Promise((r) => { done = r; }));
    await userEvent.click(screen.getByRole("button", { name: t("save.saveAll") }));
    await act(async () => { done({ doc: docs.a, historyCleared: false, warnings: [], redactionVerified: false }); });
    expect(screen.queryByText(t("notice.closingAfterSave"))).toBeNull();
    expect(destroyWindow).toHaveBeenCalledOnce();
    expect(closeWindow).not.toHaveBeenCalled();
  });
  const request = () => {
    const preventDefault = vi.fn();
    act(() => closeHandler({ preventDefault }));
    expect(preventDefault).toHaveBeenCalledOnce();
    expect(screen.getByText(t("notice.closingAfterSave"))).toBeInTheDocument();
    expect(closeWindow).not.toHaveBeenCalled();
    expect(destroyWindow).not.toHaveBeenCalled();
  };
  it("closing while save as writes waits and closes after", async () => {
    const { save } = await import("@tauri-apps/plugin-dialog");
    vi.mocked(save).mockResolvedValueOnce("copy.pdf");
    let done!: (r: Awaited<ReturnType<typeof saveDocument>>) => void;
    saveDocument.mockReturnValueOnce(new Promise((r) => { done = r; }));
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, autoRecovery: true }} />); await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: t("file.saveAs") })); await flush();
    request();
    expect(recoveryDiscardOpen).not.toHaveBeenCalled();
    await act(async () => { done({ doc: docs.a, historyCleared: false, warnings: [], redactionVerified: false }); }); await flush();
    expect(closeWindow).toHaveBeenCalledOnce();
    const preventDefault = vi.fn();
    act(() => closeHandler({ preventDefault })); await flush();
    expect(preventDefault).toHaveBeenCalledOnce();
    expect(recoveryDiscardOpen).toHaveBeenCalledBefore(destroyWindow);
  });
  for (const kind of ["split", "merge"] as const) {
    it(`closing while ${kind} writes waits`, async () => {
      let done!: () => void;
      if (kind === "merge") mergePdfs.mockReturnValueOnce(new Promise((r) => { done = () => r({ fileName: "m.pdf", warnings: [] }); }));
      else splitPdf.mockReturnValueOnce(new Promise((r) => { done = () => r({ written: ["s.pdf"], failedAt: null, error: null, warnings: [] }); }));
      render(<App initialSettings={{ ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:/Out" }} />); await flush();
      const label = t(kind === "merge" ? "merge.title" : "split.title");
      await userEvent.click(screen.getByRole("button", { name: label }));
      await screen.findByRole("dialog", { name: label });
      await act(async () => dropHandler({ payload: { type: "drop", paths: ["a.pdf", "b.pdf"] } })); await flush();
      if (kind === "split") await userEvent.click(screen.getByRole("button", { name: t("split.selectAll") }));
      await userEvent.click(within(screen.getByRole("dialog", { name: label })).getByRole("button", { name: t(kind === "merge" ? "merge.run" : "split.run") })); await flush();
      request();
      await act(async () => done()); await flush();
      expect(closeWindow).toHaveBeenCalledOnce();
    });
  }
  it("closing while extract writes waits", async () => {
    let done!: () => void;
    extractPages.mockReturnValueOnce(new Promise((r) => { done = () => r({ fileName: "e.pdf", warnings: [] }); }));
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:/Out" }} />); await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: t("rail.tools") }));
    await userEvent.click(await screen.findByRole("menuitem", { name: t("organize.title") }));
    const dlg = await screen.findByRole("dialog", { name: t("organize.title") });
    await userEvent.click(within(dlg).getAllByRole("option")[0]);
    await userEvent.click(within(dlg).getByRole("button", { name: t("organize.extract") })); await flush();
    request();
    await act(async () => done()); await flush();
    expect(closeWindow).toHaveBeenCalledOnce();
  });
});

describe("Filigran ve sayfa bilgisi", () => {
  const empty = { watermark: null, numbers: null, headerFooter: null, foreignRemoval: false };
  const title = "Filigran ve sayfa bilgisi";

  async function openPanel() {
    getPageInfo.mockReset().mockResolvedValue(empty);
    previewPageInfo.mockReset().mockResolvedValue(docs.a);
    clearPageInfoPreview.mockReset().mockImplementation(async (id) => id === 1 ? docs.a : docs.b);
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
    await userEvent.click(await screen.findByRole("menuitem", { name: title }));
    return within(await screen.findByRole("complementary", { name: title }));
  }

  it("undo_disabled_with_unapplied_changes_through_app", async () => {
    docs.a = { ...docs.a, canUndo: true, canRedo: true };
    undoPages.mockResolvedValueOnce({ ...docs.a, canUndo: false });
    redoPages.mockResolvedValueOnce(docs.a);
    const panel = await openPanel();
    const undo = screen.getByRole("button", { name: "Geri al" });
    const redo = screen.getByRole("button", { name: "Yinele" });
    const text = await panel.findByRole("textbox", { name: "Metin" });
    fireEvent.change(text, { target: { value: "Taslak" } });
    expect(undo).toHaveAttribute("aria-disabled", "true");
    expect(redo).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(undo); fireEvent.click(redo);
    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    fireEvent.keyDown(window, { key: "y", ctrlKey: true });
    await flush();
    expect(undoPages).not.toHaveBeenCalled();
    expect(redoPages).not.toHaveBeenCalled();
    fireEvent.change(text, { target: { value: "" } });
    fireEvent.keyDown(window, { key: "z", ctrlKey: true }); await flush();
    expect(undoPages).toHaveBeenCalledExactlyOnceWith(1);
    expect(getPageInfo).toHaveBeenCalledTimes(2);
    fireEvent.click(redo); await flush();
    expect(redoPages).toHaveBeenCalledExactlyOnceWith(1);
    expect(getPageInfo).toHaveBeenCalledTimes(3);
  });

  it("zoom_rail_matches_capped_viewer", async () => {
    docs.a = { ...docs.a, resume: { page: 1, zoom: 1.5, offsetFrac: 0, book: false } };
    const rect = HTMLElement.prototype.getBoundingClientRect;
    const measure = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      return this.classList.contains("area") ? new DOMRect(0, 0, 621, 0) : rect.call(this);
    });
    try {
      const panel = await openPanel();
      const pct = screen.getByLabelText("Yakınlaştırma yüzdesi");
      const canvas = document.querySelector(".canvas")!;
      expect(pct).toHaveValue("75%");
      expect(canvas.querySelector(".page")).toHaveStyle({ width: "595px" });
      fireEvent.click(screen.getByRole("button", { name: "Yakınlaştır" }));
      await userEvent.keyboard("{Control>}={/Control}");
      fireEvent.wheel(canvas, { ctrlKey: true, deltaY: -100 });
      await act(async () => { vi.advanceTimersByTime(300); });
      expect(pct).toHaveValue("75%");
      fireEvent.change(pct, { target: { value: "200" } });
      fireEvent.blur(pct);
      expect(pct).toHaveValue("75%");
      fireEvent.click(panel.getByRole("button", { name: "Vazgeç" }));
      expect(pct).toHaveValue("150%");
      expect(canvas.querySelector(".page")).toHaveStyle({ width: "1190px" });
      fireEvent.change(pct, { target: { value: "150" } });
      fireEvent.keyDown(pct, { key: "Enter" });
      await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
      await userEvent.click(await screen.findByRole("menuitem", { name: title }));
      fireEvent.click(screen.getByRole("button", { name: "Uzaklaştır" }));
      expect(pct).toHaveValue("65%");
      await userEvent.keyboard("{Control>}={/Control}");
      expect(pct).toHaveValue("75%");
      fireEvent.wheel(canvas, { ctrlKey: true, deltaY: 100 });
      await act(async () => { vi.advanceTimersByTime(300); });
      expect(pct).toHaveValue("68%");
      fireEvent.wheel(canvas, { ctrlKey: true, deltaY: -100 });
      expect(pct).toHaveValue("75%");
      fireEvent.click(await screen.findByRole("button", { name: "Vazgeç" }));
      expect(pct).toHaveValue("75%");
      expect(canvas.querySelector(".page")).toHaveStyle({ width: "595px" });
    } finally {
      measure.mockRestore();
    }
  });

  it("document_switch_cancels_only_the_old_preview_and_settings_closes_the_panel", async () => {
    const panel = await openPanel();
    const text = await panel.findByRole("textbox", { name: "Metin" });
    fireEvent.change(text, { target: { value: "A belgesi" } });
    await act(async () => { await vi.advanceTimersByTimeAsync(150); });
    const [previewDoc, , previewGen] = previewPageInfo.mock.lastCall!;
    expect(previewDoc).toBe(1);
    clearPageInfoPreview.mockClear();
    await open("b");
    expect(clearPageInfoPreview).toHaveBeenCalledWith(1, expect.any(Number));
    expect(clearPageInfoPreview.mock.calls[0][1]).toBeGreaterThan(previewGen);
    const current = within(await screen.findByRole("complementary", { name: title }));
    expect(await current.findByRole("textbox", { name: "Metin" })).toHaveValue("");
    expect(getPageInfo).toHaveBeenLastCalledWith(2);
    expect(screen.queryByRole("complementary", { name: "Sayfa küçük resimleri" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Ayarlar" })); await flush();
    expect(screen.queryByRole("complementary", { name: title })).toBeNull();
    expect(clearPageInfoPreview).toHaveBeenLastCalledWith(2, expect.any(Number));
  });
});

it("App: converter merge opens merge sheet", async () => {
  batchOfficeMock.mockResolvedValueOnce({ cancelled: false, outcomes: [{ kind: "written", path: "D:/Out/a.pdf" }, { kind: "written", path: "D:/Out/b.pdf" }] });
  render(<App initialSettings={{ ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:/Out" }} />);
  await flush();
  await userEvent.click(screen.getByRole("button", { name: "Dönüştür" }));
  const sheet = await screen.findByRole("dialog", { name: "Dönüştür" });
  fireEvent.click(within(sheet).getByRole("radio", { name: "Office → PDF" }));
  await flush();
  await act(async () => dropHandler({ payload: { type: "drop", paths: ["C:/a.docx", "C:/b.docx"] } }));
  await waitFor(() => expect(within(sheet).getByRole("button", { name: "Dönüştür" })).toBeEnabled());
  fireEvent.click(within(sheet).getByRole("button", { name: "Dönüştür" }));
  await flush();
  await userEvent.click(within(sheet).getByRole("button", { name: "Birleştir" }));
  await flush();
  expect(screen.queryByRole("dialog", { name: "Dönüştür" })).toBeNull();
  const merge = await screen.findByRole("dialog", { name: "Birleştir" });
  await waitFor(() => expect(within(merge).getByText("a.pdf")).toBeInTheDocument());
  expect(within(merge).getByText("b.pdf")).toBeInTheDocument();
});

it("native_drop_goes_to_converter", async () => {
  render(<App initialSettings={DEFAULT_SETTINGS} />);
  await flush();
  await userEvent.click(screen.getByRole("button", { name: "Dönüştür" }));
  const sheet = await screen.findByRole("dialog", { name: "Dönüştür" });
  await act(async () => dropHandler({ payload: { type: "drop", paths: ["C:/photo.jpg", "C:/notes.txt"] } }));
  expect(within(sheet).getByText("photo.jpg")).toBeInTheDocument();
  expect(within(sheet).getByText("notes.txt")).toBeInTheDocument();
  expect(within(sheet).getByText("desteklenmiyor")).toBeInTheDocument();
});

describe("OCR in the document", () => {
  const NOTE = "Bu belge taranmış görünüyor; metni tanımak için OCR";
  const outcome = (o: Partial<import("./api/core").OcrOutcome> = {}): import("./api/core").OcrOutcome => ({
    recognized: 3, total: 3, failed: 0, cancelled: false, droppedHistory: false,
    doc: { ...docs.a, canUndo: true }, ...o,
  });
  const runs = () => { const ocr = deferred<import("./api/core").OcrOutcome>(); runOcrMock.mockReturnValue(ocr.promise); return ocr; };
  const progress = (done: number, total: number) => emitWindow("ocr-progress", { requestId: runOcrMock.mock.calls[0][1], done, total });
  const off = () => ({ ...DEFAULT_SETTINGS, ocrBackground: false }); // okuma kapalı: eski not, hemen (ortak tohumdan sonra kurulur)
  const openDoc = async (settings = off()) => { render(<App initialSettings={settings} />); await flush(); await open("a"); await flush(); };
  const startFromTools = async () => {
    await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
    await userEvent.click(await screen.findByRole("menuitem", { name: "Metni tanı (OCR)" }));
    await flush();
  };
  const search = async (text: string) => {
    await userEvent.keyboard("{Control>}f{/Control}");
    await userEvent.type(screen.getByRole("searchbox", { name: "Belgede ara" }), text);
    await act(async () => { vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS); }); await flush();
  };

  it("shows the scanned note once per document", async () => {
    hasScannedPagesMock.mockResolvedValue(true);
    await openDoc();
    expect(noticeBar().getByText(NOTE)).toBeInTheDocument();
    expect(noticeBar().getByRole("button", { name: "Tanı" })).toBeInTheDocument();
    fireEvent.click(noticeBar().getByRole("button", { name: "Kapat" }));
    await search("zzz"); // sonuçsuz arama notu yeniden çıkarmaz
    expect(noticeBar().queryByText(NOTE)).toBeNull();
    expect(hasScannedPagesMock).toHaveBeenCalledTimes(1);
  });

  it("shows no note when no page is scanned", async () => {
    await openDoc();
    expect(screen.queryByText(NOTE)).toBeNull();
  });

  it("asks again after a cancelled scan and shows the carried note", async () => {
    hasScannedPagesMock.mockRejectedValueOnce(new CoreError("cancelled")).mockResolvedValue(true);
    await openDoc();
    expect(screen.queryByText(NOTE)).toBeNull();
    await act(async () => { await vi.advanceTimersByTimeAsync(1100); }); await flush();
    expect(noticeBar().getByText(NOTE)).toBeInTheDocument();
  });

  it("asks once per document: empty searches after an answer do not query again", async () => {
    await openDoc();
    await search("zzz"); await search("zzzz");
    expect(hasScannedPagesMock).toHaveBeenCalledTimes(1);
    expect(screen.queryByText(NOTE)).toBeNull();
  });

  it("a tab switch ends the note: it was shown once", async () => {
    hasScannedPagesMock.mockImplementation(async (d) => d === 1);
    await openDoc();
    expect(noticeBar().getByText(NOTE)).toBeInTheDocument();
    await open("b");
    expect(screen.queryByText(NOTE)).toBeNull();
    fireEvent.click(screen.getByRole("tab", { name: "a.pdf" })); await flush();
    expect(screen.queryByText(NOTE)).toBeNull();
  });

  it("the note is timed, and an edit or a return to the tab does not bring it back", async () => {
    docs.a = { ...docs.a, canUndo: true };
    undoPages.mockResolvedValue({ ...docs.a, canUndo: false });
    hasScannedPagesMock.mockImplementation(async (d) => d === 1);
    await openDoc();
    await act(async () => { await vi.advanceTimersByTimeAsync(NOTICE_MS + 100); });
    expect(screen.queryByText(NOTE)).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Geri al" })); await flush();
    expect(undoPages).toHaveBeenCalled();
    await open("b");
    fireEvent.click(screen.getByRole("tab", { name: "a.pdf" })); await flush();
    expect(screen.queryByText(NOTE)).toBeNull();
  });

  it("the note's Tanı does nothing while a window such as the organizer is open", async () => {
    hasScannedPagesMock.mockResolvedValue(true);
    await openDoc();
    await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
    await userEvent.click(await screen.findByRole("menuitem", { name: "Sayfaları düzenle" })); await flush();
    expect(await screen.findByRole("dialog", { name: "Sayfaları düzenle" })).toBeVisible();
    fireEvent.click(noticeBar().getByRole("button", { name: "Tanı" })); await flush();
    expect(runOcrMock).not.toHaveBeenCalled();
  });

  it("the note never covers the finish notice, even when the query was still running at start", async () => {
    const q = deferred<boolean>();
    hasScannedPagesMock.mockReturnValue(q.promise);
    const ocr = runs();
    await openDoc();
    await startFromTools();
    await act(async () => { q.resolve(true); }); await flush();
    ocr.resolve(outcome({ recognized: 12, total: 12 })); await flush();
    expect(noticeBar().getByText("12 sayfadan 12'si tanındı.")).toBeInTheDocument();
    expect(screen.queryByText(NOTE)).toBeNull();
  });

  it("a stopped run keeps its notice too: the note was ended by the start", async () => {
    const q = deferred<boolean>();
    hasScannedPagesMock.mockReturnValue(q.promise);
    const ocr = runs();
    await openDoc();
    await startFromTools();
    await act(async () => { q.resolve(true); }); await flush();
    ocr.resolve(outcome({ cancelled: true, recognized: 3, total: 12 })); await flush();
    expect(noticeBar().getByText("OCR durduruldu · 12 sayfadan 3'ü tanındı.")).toBeInTheDocument();
    expect(screen.queryByText(NOTE)).toBeNull();
  });

  it("a successful run ends the note: no note after the run even with a found query", async () => {
    hasScannedPagesMock.mockResolvedValue(true);
    const ocr = runs();
    await openDoc();
    fireEvent.click(noticeBar().getByRole("button", { name: "Tanı" })); await flush();
    ocr.resolve(outcome()); await flush();
    expect(screen.queryByText(NOTE)).toBeNull();
  });

  it("keeps the page bitmaps under the new keys when OCR finishes (no blank page while re-rendering)", async () => {
    const ocr = runs();
    await openDoc();
    const drop = vi.spyOn(LruCache.prototype, "deleteByPrefix");
    const set = vi.spyOn(LruCache.prototype, "set");
    await startFromTools();
    set.mockClear();
    let release = () => {}; gateDoc1 = new Promise<void>((r) => { release = r; }); // yeniden çizim tutulur: yeni anahtardaki bitmap yalnız taşımadan gelebilir
    ocr.resolve(outcome({ doc: { ...docs.a, canUndo: true, keys: ["n0", "n1", "n2"], renderKeys: ["n0", "n1", "n2"] } })); await flush();
    expect(set.mock.calls.some(([key]) => key.startsWith("1:n0:"))).toBe(true);
    expect(drop.mock.calls.filter(([prefix]) => prefix === "1:")).toEqual([]);
    release(); await flush();
    drop.mockRestore(); set.mockRestore();
  });

  it("falls back to dropping the page cache when OCR returns a different page count", async () => {
    const ocr = runs();
    await openDoc();
    const drop = vi.spyOn(LruCache.prototype, "deleteByPrefix");
    await startFromTools();
    ocr.resolve(outcome({ doc: { ...docs.a, canUndo: true, keys: ["n0", "n1"], renderKeys: ["n0", "n1"], pageCount: 2 } })); await flush();
    expect(drop.mock.calls.some(([prefix]) => prefix === "1:")).toBe(true);
    drop.mockRestore();
  });

  it("the note button starts OCR and the tool does too", async () => {
    hasScannedPagesMock.mockResolvedValue(true);
    const ocr = runs();
    await openDoc();
    const run = noticeBar().getByRole("button", { name: "Tanı" });
    act(() => { run.click(); run.click(); }); await flush(); // çift tık tek iş başlatır
    expect(runOcrMock).toHaveBeenCalledTimes(1);
    expect(runOcrMock).toHaveBeenCalledWith(1, expect.stringMatching(/^ocr-/));
    expect(screen.queryByText(NOTE)).toBeNull();
    ocr.resolve(outcome()); await flush();
    await startFromTools();
    expect(runOcrMock).toHaveBeenCalledTimes(2);
  });

  it("shows progress and cancels", async () => {
    const ocr = runs();
    await openDoc(); await startFromTools();
    await progress(2, 12);
    expect(noticeBar().getByText("Sayfa 3 / 12 tanınıyor…")).toBeInTheDocument();
    expect(noticeBar().getByRole("progressbar")).toHaveAttribute("aria-valuenow", "2");
    fireEvent.click(noticeBar().getByRole("button", { name: "İptal" }));
    expect(cancelOcrMock).toHaveBeenCalledWith(runOcrMock.mock.calls[0][1]);
    ocr.resolve(outcome({ cancelled: true, recognized: 0, doc: docs.a })); await flush();
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(document.querySelector(".nb")).toBeNull(); // hiçbir sayfa tanınmadıysa bildirim yok
  });

  it("shows the preparing state while the total is unknown", async () => {
    runs();
    await openDoc(); await startFromTools();
    await progress(0, 0);
    expect(noticeBar().getByRole("progressbar")).not.toHaveAttribute("aria-valuemax"); // belirsiz ilerleme: değer bildirilmez
    expect(noticeBar().getByRole("progressbar")).not.toHaveAttribute("aria-valuenow");
    expect(noticeBar().queryByText(/tanınıyor/)).toBeNull();
    expect(noticeBar().getByText("OCR hazırlanıyor…")).toBeInTheDocument();
    expect(noticeBar().getByRole("button", { name: "İptal" })).toBeInTheDocument();
  });

  it("reports a full result with the Turkish suffix", async () => {
    const ocr = runs();
    await openDoc(); await startFromTools();
    ocr.resolve(outcome({ recognized: 12, total: 12 })); await flush();
    expect(noticeBar().getByText("12 sayfadan 12'si tanındı.")).toBeInTheDocument();
  });

  it("reports a partial result and dropped history", async () => {
    const ocr = runs();
    await openDoc(); await startFromTools();
    ocr.resolve(outcome({ recognized: 10, total: 12, failed: 2, droppedHistory: true })); await flush();
    expect(noticeBar().getByText("12 sayfadan 10'u tanındı", { selector: "strong" })).toBeInTheDocument();
    expect(noticeBar().getByText(/^· 2 sayfa tanınamadı$/)).toBeInTheDocument();
    expect(noticeBar().getByText(t("mark.historyDropped"))).toBeInTheDocument();
  });

  it("uses English strings in English", async () => {
    const ocr = runs();
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, lang: "en" }} />); await flush(); await open("a"); await flush();
    await userEvent.click(screen.getByRole("button", { name: "All tools" }));
    await userEvent.click(await screen.findByRole("menuitem", { name: /recognize text \(OCR\)/i })); await flush();
    await progress(0, 4);
    expect(noticeBar().getByText("Recognizing page 1 of 4…")).toBeInTheDocument();
    ocr.resolve(outcome({ recognized: 3, total: 4, failed: 1 })); await flush();
    expect(noticeBar().getByText("3 of 4 pages recognized", { selector: "strong" })).toBeInTheDocument();
  });

  it("maps ocr_unavailable from the backend to its message", async () => {
    runOcrMock.mockRejectedValue(new CoreError("ocr_unavailable"));
    await openDoc(); await startFromTools();
    expect(noticeBar().getByRole("alert")).toHaveTextContent("Metin tanıma başlatılamadı. Uygulamayı yeniden başlatıp deneyin.");
  });

  it("undo reverts the OCR like other edits", async () => {
    const ocr = runs();
    undoPages.mockResolvedValue({ ...docs.a, canUndo: false, canRedo: true });
    await openDoc(); await startFromTools();
    expect(screen.getByRole("button", { name: "Geri al" })).toHaveAttribute("aria-disabled", "true");
    ocr.resolve(outcome()); await flush();
    await userEvent.click(screen.getByRole("button", { name: "Geri al" }));
    expect(undoPages).toHaveBeenCalledWith(1);
  });

  it("dims editing tools, undo and save while OCR runs, and they do not open", async () => {
    const ocr = runs();
    await openDoc();
    await startFromTools();
    for (const name of [t("mark.open"), t("form.open")]) expect(screen.getByRole("button", { name })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Farklı kaydet" })).toHaveAttribute("aria-disabled", "true");
    await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
    const organize = await screen.findByRole("menuitem", { name: "Sayfaları düzenle" });
    expect(organize).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(organize); await flush();
    expect(screen.queryByRole("dialog", { name: "Sayfaları düzenle" })).toBeNull();
    fireEvent.keyDown(window, { key: "s", ctrlKey: true }); await flush();
    expect(saveDocument).not.toHaveBeenCalled();
    ocr.resolve(outcome()); await flush();
    expect(screen.getByRole("button", { name: t("mark.open") })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Farklı kaydet" })).not.toHaveAttribute("aria-disabled");
    if (!screen.queryByRole("menu")) await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Sayfaları düzenle" })); await flush();
    expect(await screen.findByRole("dialog", { name: "Sayfaları düzenle" })).toBeVisible(); // OCR bitince araçlar yeniden açılır
  });

  it("tells how many pages were recognized when stopped, and says nothing for a zero-scan run", async () => {
    let ocr = runs();
    await openDoc(); await startFromTools();
    ocr.resolve(outcome({ cancelled: true, recognized: 3, total: 12 })); await flush();
    expect(noticeBar().getByText("OCR durduruldu · 12 sayfadan 3'ü tanındı.")).toBeInTheDocument();
    ocr = runs();
    await startFromTools();
    ocr.resolve(outcome({ recognized: 0, total: 0 })); await flush();
    expect(noticeBar().getByText("Bu belgede taranmış sayfa yok.")).toBeInTheDocument();
  });

  it("editing modes opened on another tab stay shut when returning to the OCR tab", async () => {
    const ocr = runs();
    await openDoc(); await startFromTools();
    await open("b");
    await userEvent.click(screen.getByRole("button", { name: t("mark.open") })); await flush();
    expect(document.querySelector(".marktoolbar")).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
    await userEvent.click(await screen.findByRole("menuitem", { name: "Kalıcı sil" })); await flush();
    expect(document.querySelector(".redacttoolbar")).toBeVisible();
    fireEvent.click(screen.getByRole("tab", { name: "a.pdf" })); await flush();
    expect(document.querySelector(".marktoolbar")).toBeNull();
    expect(document.querySelector(".redacttoolbar")).toBeNull();
    ocr.resolve(outcome()); await flush();
  });

  it("the page-info panel opened on another tab does not stay open on the OCR tab", async () => {
    const ocr = runs();
    getPageInfo.mockReset().mockResolvedValue({ watermark: null, numbers: null, headerFooter: null, foreignRemoval: false });
    previewPageInfo.mockReset().mockResolvedValue(docs.a);
    clearPageInfoPreview.mockReset().mockImplementation(async (id) => id === 1 ? docs.a : docs.b);
    await openDoc(); await startFromTools();
    await open("b");
    await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
    await userEvent.click(await screen.findByRole("menuitem", { name: "Filigran ve sayfa bilgisi" })); await flush();
    expect(await screen.findByRole("complementary", { name: "Filigran ve sayfa bilgisi" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: "a.pdf" })); await flush();
    expect(screen.queryByRole("complementary", { name: "Filigran ve sayfa bilgisi" })).toBeNull();
    ocr.resolve(outcome()); await flush();
  });

  it("keeps the finish notice for a document that was in the background and shows it on return", async () => {
    const ocr = runs();
    await openDoc(); await startFromTools();
    await open("b");
    ocr.resolve(outcome({ recognized: 12, total: 12 })); await flush();
    expect(screen.queryByText("12 sayfadan 12'si tanındı.")).toBeNull();
    fireEvent.click(screen.getByRole("tab", { name: "a.pdf" })); await flush();
    expect(noticeBar().getByText("12 sayfadan 12'si tanındı.")).toBeInTheDocument();
  });

  it("keeps a background error for its document too", async () => {
    let fail!: (e: unknown) => void;
    runOcrMock.mockReturnValue(new Promise((_, rej) => { fail = rej; }));
    await openDoc(); await startFromTools();
    await open("b");
    await act(async () => { fail(new CoreError("ocr_unavailable")); }); await flush();
    expect(screen.queryByRole("alert")).toBeNull();
    fireEvent.click(screen.getByRole("tab", { name: "a.pdf" })); await flush();
    expect(noticeBar().getByRole("alert")).toHaveTextContent("Metin tanıma başlatılamadı. Uygulamayı yeniden başlatıp deneyin.");
  });

  it("a stopped run also says the undo history was dropped", async () => {
    const ocr = runs();
    await openDoc(); await startFromTools();
    ocr.resolve(outcome({ cancelled: true, recognized: 3, total: 12, droppedHistory: true })); await flush();
    expect(noticeBar().getByText("OCR durduruldu · 12 sayfadan 3'ü tanındı.")).toBeInTheDocument();
    expect(noticeBar().getByText(t("mark.historyDropped"))).toBeInTheDocument();
  });

  it("a second start from another tab shows the busy message instead of vanishing", async () => {
    runs();
    await openDoc(); await startFromTools();
    await open("b");
    await startFromTools();
    expect(runOcrMock).toHaveBeenCalledTimes(1);
    expect(noticeBar().getByText(t("error.convert_busy"))).toBeInTheDocument();
  });

  it("ignores progress events of another request and blocks Ctrl+Z while running", async () => {
    docs.a = { ...docs.a, canUndo: true };
    runs();
    await openDoc(); await startFromTools();
    await progress(2, 12);
    await emitWindow("ocr-progress", { requestId: "ocr-999", done: 9, total: 99 });
    expect(noticeBar().getByText("Sayfa 3 / 12 tanınıyor…")).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "z", ctrlKey: true }); await flush();
    expect(undoPages).not.toHaveBeenCalled();
  });

  it("closing the window during OCR cancels and waits before closing", async () => {
    const ocr = runs();
    await openDoc(); await startFromTools();
    const ev = { prevented: false, preventDefault() { this.prevented = true; } };
    act(() => closeHandler(ev)); await flush();
    expect(ev.prevented).toBe(true);
    expect(cancelOcrMock).toHaveBeenCalledWith(runOcrMock.mock.calls[0][1]);
    expect(closeWindow).not.toHaveBeenCalled();
    expect(destroyWindow).not.toHaveBeenCalled();
    ocr.resolve(outcome({ cancelled: true, recognized: 0, doc: docs.a })); await flush();
    expect(closeWindow.mock.calls.length + destroyWindow.mock.calls.length).toBeGreaterThan(0);
  });

  it("a cancelled note query is not retried after its document is closed", async () => {
    hasScannedPagesMock.mockRejectedValue(new CoreError("cancelled"));
    await openDoc();
    const calls = hasScannedPagesMock.mock.calls.length;
    fireEvent.click(screen.getByRole("button", { name: "Sekmeyi kapat" })); await flush();
    await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
    expect(hasScannedPagesMock.mock.calls.length).toBe(calls);
  });

  it("closing a tab during OCR cancels and waits before the unsaved-changes question", async () => {
    const ocr = runs();
    await openDoc(); await startFromTools();
    fireEvent.click(screen.getByRole("button", { name: "Sekmeyi kapat" })); await flush();
    expect(cancelOcrMock).toHaveBeenCalledWith(runOcrMock.mock.calls[0][1]);
    expect(screen.queryByText(t("save.closeTabBody"))).toBeNull(); // iş bitmeden soru yok
    ocr.resolve(outcome({ cancelled: true, recognized: 1 })); await flush();
    expect(await screen.findByText(t("save.closeTabBody"))).toBeInTheDocument();
  });
});

describe("Scan tool", () => {
  const FIXED: Settings = { ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:\\Out", updateConsent: false }; // ortak tohum bu satırdan sonra işler
  const photo = ["C:/photos/a.jpg"];
  const openScan = async () => {
    render(<App initialSettings={FIXED} />); await flush();
    await userEvent.click(screen.getByRole("button", { name: "Tara" }));
    return screen.findByRole("dialog", { name: "Tara" });
  };
  const drop = async (paths: string[]) => { await act(async () => dropHandler({ payload: { type: "drop", paths } })); await flush(); };
  const dirtyScan = async () => { const sheet = await openScan(); await drop(photo); await waitFor(() => expect(within(sheet).getAllByRole("listitem")).toHaveLength(1)); return sheet; };
  const question = () => screen.queryByRole("alertdialog", { name: t("scan.closeTitle") });
  const tabClose = (i: number) => document.querySelectorAll<HTMLButtonElement>(".tab .x")[i];
  const answer = async (name: string) => { await act(async () => { fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", { name })); }); await flush(); };
  beforeEach(() => { scanNextId = 1; scanAddMock.mockClear(); scanReleaseMock.mockClear(); scanBuildMock.mockReset(); URL.createObjectURL = vi.fn(() => "blob:x"); URL.revokeObjectURL = vi.fn(); });

  it("a JPEG dropped while Tara is active goes to Tara and is not opened as a PDF", async () => {
    await openScan();
    await drop(photo);
    expect(scanAddMock).toHaveBeenCalledWith(photo);
    expect(screen.queryByText(t("notice.notOpenable"))).toBeNull();
    expect(screen.getAllByRole("tab")).toHaveLength(1);
  });

  it("a non-image drop on Tara shows the unsupported-photo notice, not the not-a-PDF one", async () => {
    await openScan();
    await drop(["C:/docs/a.pdf"]);
    expect(await screen.findByText(t("scan.unsupported"))).toBeInTheDocument();
    expect(screen.queryByText(t("notice.notOpenable"))).toBeNull();
  });

  it("the settings gear is dimmed while Tara is open", async () => {
    await openScan();
    expect(screen.getByRole("button", { name: t("settings.open") })).toHaveAttribute("aria-disabled", "true");
  });

  it("closing a clean Tara needs no question", async () => {
    const sheet = await openScan();
    await userEvent.click(within(sheet).getByRole("button", { name: t("win.close") }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Tara" })).toBeNull());
    expect(question()).toBeNull();
  });

  it("the Tara close button asks once: Cancel keeps the draft, Close drops it and releases the records", async () => {
    const sheet = await dirtyScan();
    await userEvent.click(within(sheet).getByRole("button", { name: t("win.close") }));
    expect(await screen.findByText(t("scan.closeBody"))).toBeInTheDocument();
    expect(question()).toHaveClass("scan-close"); // tam sayı satır yüksekliği: kart yüksekliği kesirli olmasın
    await answer(t("save.cancel"));
    expect(screen.getByRole("dialog", { name: "Tara" })).toBeInTheDocument();
    expect(scanReleaseMock).not.toHaveBeenCalled();
    await userEvent.click(within(sheet).getByRole("button", { name: t("win.close") }));
    await answer(t("win.close"));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Tara" })).toBeNull());
    expect(scanReleaseMock).toHaveBeenCalledWith([1]);
  });

  it("closing the tab of a hidden dirty Tara asks the same question", async () => {
    await dirtyScan();
    await userEvent.click(screen.getByRole("button", { name: "Yeni sekme" })); await flush();
    expect(screen.getAllByRole("tab")).toHaveLength(2);
    expect(screen.queryByRole("dialog", { name: "Tara" })).toBeNull(); // gizli
    await act(async () => { fireEvent.click(tabClose(0)); }); await flush();
    expect(await screen.findByText(t("scan.closeBody"))).toBeInTheDocument();
    expect(screen.getByRole("dialog", { name: "Tara" })).toBeInTheDocument(); // soru sorulmadan önce Tara sekmesi etkinleşir
    await answer(t("save.cancel"));
    expect(screen.getAllByRole("tab")).toHaveLength(2);
    expect(scanReleaseMock).not.toHaveBeenCalled();
    await act(async () => { fireEvent.click(tabClose(0)); }); await flush();
    await answer(t("win.close"));
    expect(screen.getAllByRole("tab")).toHaveLength(1);
    expect(scanReleaseMock).toHaveBeenCalledWith([1]);
  });

  it("closing the window with a dirty hidden Tara asks; Cancel keeps the window, Close closes it", async () => {
    await dirtyScan();
    await userEvent.click(screen.getByRole("button", { name: "Yeni sekme" })); await flush();
    await act(async () => closeHandler({ preventDefault() {} })); await flush();
    expect(await screen.findByText(t("scan.closeBody"))).toBeInTheDocument();
    expect(screen.getByRole("dialog", { name: "Tara" })).toBeInTheDocument();
    await answer(t("save.cancel"));
    expect(destroyWindow).not.toHaveBeenCalled();
    await act(async () => closeHandler({ preventDefault() {} })); await flush();
    await answer(t("win.close"));
    await waitFor(() => expect(destroyWindow).toHaveBeenCalled());
  });

  it("the tab cannot be closed while a PDF is being built", async () => {
    const build = deferred<{ path: string }>();
    scanBuildMock.mockReturnValue(build.promise);
    const sheet = await dirtyScan();
    await userEvent.click(within(sheet).getByRole("button", { name: t("scan.run") }));
    await waitFor(() => expect(scanBuildMock).toHaveBeenCalled());
    await act(async () => { fireEvent.click(tabClose(0)); }); await flush();
    expect(screen.getByRole("dialog", { name: "Tara" })).toBeInTheDocument();
    expect(question()).toBeNull();
    await act(async () => build.resolve({ path: "D:\\Out\\Tarama.pdf" })); await flush();
  });
});

describe("book mode shell", () => {
  const start = async (pinned: string[] = []) => { render(<App initialSettings={{ ...DEFAULT_SETTINGS, pinnedTools: pinned as Settings["pinnedTools"] }} />); await flush(); await open("a"); };
  const bookBtn = () => screen.getByRole("button", { name: "Kitap modu" });
  const coverSwitch = async () => { await userEvent.click(screen.getByRole("button", { name: "Ayarlar" })); return screen.getByRole("switch", { name: "Kapak ayrı" }); };
  it("saves book and cover choices with the position", async () => {
    await start();
    await userEvent.click(bookBtn());
    await act(async () => { vi.advanceTimersByTime(POSITION_SAVE_MS); });
    expect(updatePosition).toHaveBeenLastCalledWith(1, expect.any(Number), expect.any(Number), expect.any(Number), true);
    await userEvent.click(await coverSwitch());
    expect(updateSettings).toHaveBeenLastCalledWith({ bookCoverAlone: false }); // kapak seçimi artık ayardır
  });
  it("dimmed İşaretle leaves book mode and opens marking", async () => {
    await start();
    await userEvent.click(bookBtn());
    expect(bookBtn()).toHaveAttribute("aria-pressed", "true");
    const mark = screen.getByRole("button", { name: "İşaretle" });
    expect(mark).toHaveAttribute("aria-disabled", "true");
    await userEvent.click(mark);
    expect(bookBtn()).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByRole("button", { name: "İşaretle" })).toHaveAttribute("aria-pressed", "true");
  });
  it("Tüm araçlar > Metni düzenle leaves book mode and opens the tool", async () => {
    await start();
    await userEvent.click(bookBtn());
    await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
    const item = await screen.findByRole("menuitem", { name: "Metni düzenle" });
    expect(item).toHaveAttribute("aria-disabled", "true");
    await userEvent.click(item);
    expect(bookBtn()).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByRole("toolbar", { name: "Metni düzenle" })).toBeInTheDocument();
  });
  it("switching to a book-mode tab while a tool is open returns it to single column and keeps the tool", async () => {
    await start(); await open("b");
    await userEvent.click(bookBtn()); // b: kitap
    await userEvent.click(screen.getByRole("tab", { name: "a.pdf" }));
    await userEvent.click(screen.getByRole("button", { name: "İşaretle" }));
    await userEvent.click(screen.getByRole("tab", { name: "b.pdf" }));
    expect(bookBtn()).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByRole("button", { name: "İşaretle" })).toHaveAttribute("aria-pressed", "true");
  });
  it("a tab in book mode stays in book mode after an external reload", async () => {
    await start();
    await userEvent.click(bookBtn());
    reloadDocument.mockResolvedValue(docs.a);
    fileStatus.mockResolvedValue("changed");
    await act(async () => { await vi.advanceTimersByTimeAsync(FILE_CHECK_MS); });
    await userEvent.click(await screen.findByRole("button", { name: "Yeniden yükle" }));
    await waitFor(() => expect(reloadDocument).toHaveBeenCalled());
    await flush();
    expect(bookBtn()).toHaveAttribute("aria-pressed", "true");
  });
  it("book button is inert while an edit tool is open", async () => {
    await start();
    await userEvent.click(screen.getByRole("button", { name: "İşaretle" }));
    expect(bookBtn()).toHaveAttribute("aria-disabled", "true");
    await userEvent.click(bookBtn());
    expect(bookBtn()).toHaveAttribute("aria-pressed", "false");
  });
  it("tools menu closes when the book button is clicked", async () => {
    await start();
    await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
    expect(await screen.findByRole("menu")).toBeInTheDocument();
    await userEvent.click(bookBtn());
    expect(screen.queryByRole("menu")).toBeNull();
  });
  it("book button toggles the mode", async () => {
    await start();
    await userEvent.click(bookBtn());
    expect(bookBtn()).toHaveAttribute("aria-pressed", "true");
    await userEvent.click(bookBtn());
    expect(bookBtn()).toHaveAttribute("aria-pressed", "false");
  });
  it("bookCoverAlone=false reaches the viewer and the page label (rows 1-2)", async () => {
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, bookCoverAlone: false }} />); await flush(); await open("a");
    await userEvent.click(bookBtn());
    expect(screen.getByRole("button", { name: "Sayfa 1–2 / 3" })).toBeInTheDocument();
  });
  it("Esc on the title-bar Search button closes the marking bar", async () => {
    await start();
    await userEvent.click(screen.getByRole("button", { name: "İşaretle" }));
    expect(screen.getByRole("button", { name: "İşaretle" })).toHaveAttribute("aria-pressed", "true");
    const search = screen.getByRole("button", { name: "Belgede ara" });
    search.focus();
    fireEvent.keyDown(search, { key: "Escape" });
    await flush();
    expect(screen.getByRole("button", { name: "İşaretle" })).toHaveAttribute("aria-pressed", "false");
  });
  it("Esc with focus on the title-bar Search button closes the form bar", async () => {
    await start();
    await userEvent.click(screen.getByRole("button", { name: "Form doldur" }));
    expect(screen.getByRole("button", { name: "Form doldur" })).toHaveAttribute("aria-pressed", "true");
    const search = screen.getByRole("button", { name: "Belgede ara" });
    search.focus();
    fireEvent.keyDown(search, { key: "Escape" }); await flush();
    expect(screen.getByRole("button", { name: "Form doldur" })).toHaveAttribute("aria-pressed", "false");
  });
  describe("book fit and gap", () => {
    const native = HTMLElement.prototype.getBoundingClientRect;
    let spies: { mockRestore(): void }[] = [];
    beforeEach(() => {
      spies = [
        vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) { return this.matches(".area") ? { width: 1000 } as DOMRect : native.call(this); }),
        vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(900),
      ];
    });
    afterEach(() => spies.forEach((s) => s.mockRestore()));
    const zoomBox = () => parseFloat((document.querySelector(".page") as HTMLElement).style.width); // sayfa genişliği (px): yüzde metninden ince, zoom ile birebir
    const gapRadio = (name: string) => screen.getByRole("radio", { name });
    const closeSettings = () => userEvent.click(within(screen.getByRole("complementary", { name: "Ayarlar" })).getByRole("button", { name: "Kapat" }));
    it("Boşluklu refits only after the settings panel closes; an unrelated setting does not refit", async () => {
      await start();
      await userEvent.click(bookBtn()); await flush();
      const joined = zoomBox();
      await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
      await userEvent.click(within(screen.getByRole("radiogroup", { name: "Tema" })).getByRole("radio", { name: "Koyu" }));
      await closeSettings(); await flush();
      expect(zoomBox()).toBe(joined);
      await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
      await userEvent.click(gapRadio("Boşluklu")); await flush();
      expect(zoomBox()).toBe(joined);
      await closeSettings(); await flush();
      expect(zoomBox()).not.toBe(joined);
    });
    it("a background book tab refits when it is activated", async () => {
      await start(); await open("b");
      await userEvent.click(bookBtn()); await flush();
      const joined = zoomBox();
      fireEvent.scroll(document.querySelector(".canvas") as HTMLElement, { target: { scrollTop: 100000 } }); await flush(); // son satıra (2–3) kaydır
      expect(screen.getByRole("button", { name: "Sayfa 2–3 / 3" })).toBeInTheDocument();
      await userEvent.click(screen.getByRole("tab", { name: "a.pdf" }));
      await userEvent.click(screen.getByRole("button", { name: "Ayarlar" }));
      await userEvent.click(gapRadio("Boşluklu"));
      await closeSettings(); await flush();
      await userEvent.click(screen.getByRole("tab", { name: "b.pdf" })); await flush();
      expect(zoomBox()).not.toBe(joined);
      expect(screen.getByRole("button", { name: "Sayfa 2–3 / 3" })).toBeInTheDocument(); // okuyucunun yeri 1. satıra atlamaz
    });
    it("bookGap reaches the viewer: the fitted zoom is smaller with gaps", async () => {
      const fitted = async (gap: "joined" | "gap") => {
        const { unmount } = render(<App initialSettings={{ ...DEFAULT_SETTINGS, bookGap: gap }} />); await flush(); await open("a");
        await userEvent.click(bookBtn()); await flush();
        const z = zoomBox();
        unmount();
        return z;
      };
      const joined = await fitted("joined");
      expect(await fitted("gap")).toBeLessThan(joined);
    });
  });
  it("centre button follows overflow and centres the page horizontally", async () => {
    const native = HTMLElement.prototype.getBoundingClientRect;
    const rect = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) { return this.matches(".area") ? { width: 200 } as DOMRect : native.call(this); });
    const sw = vi.spyOn(Element.prototype, "scrollWidth", "get").mockReturnValue(2001);
    const cw = vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(500);
    try {
      await start();
      const center = screen.getByRole("button", { name: "Sayfayı ortala" });
      await waitFor(() => expect(center).toBeEnabled());
      const canvas = document.querySelector(".canvas") as HTMLElement;
      canvas.scrollLeft = 10;
      await userEvent.click(center);
      expect(canvas.scrollLeft).toBe(751); // (2001 - 500) / 2 = 750.5, aygıt pikseline yuvarlanır
    } finally { rect.mockRestore(); sw.mockRestore(); cw.mockRestore(); }
  });
  it("centre button is disabled while the page fits", async () => {
    await start();
    expect(screen.getByRole("button", { name: "Sayfayı ortala" })).toBeDisabled();
  });
  it("empty document keeps the plain 0 / 0 counter in book mode", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("zero");
    await userEvent.click(bookBtn());
    expect(screen.getByRole("button", { name: "Sayfa 0 / 0" })).toBeInTheDocument();
  });
  it("page counter shows the row label in book mode", async () => {
    await start();
    await userEvent.click(bookBtn());
    expect(screen.getByRole("button", { name: "Sayfa 1 / 3" })).toBeInTheDocument(); // kapak tek satır
    await userEvent.click(await coverSwitch());
    expect(screen.getByRole("button", { name: "Sayfa 1–2 / 3" })).toBeInTheDocument();
  });
});

describe("UDF tab (5A)", () => {
  const drop = (...paths: string[]) => act(async () => { dropHandler({ payload: { type: "drop", paths } }); await new Promise((r) => setTimeout(r, 0)); });
  it("opens a dropped .udf with openDocument and shows the seal", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await drop("d.udf"); await flush();
    expect(screen.getByRole("tab")).toHaveTextContent("d.udf");
    expect(document.querySelector(".tab-udf")).not.toBeNull();
  });
  it("a dropped .docx shows the PDF/UDF notice", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await drop("x.docx");
    expect(noticeBar().getByRole("status")).toHaveTextContent(t("notice.notOpenable"));
  });
  it("Ctrl+Z does nothing on a UDF tab but undoes on a PDF tab", async () => {
    docs.u = { ...docs.u, canUndo: true }; docs.a = { ...docs.a, canUndo: true };
    undoPages.mockResolvedValue({ ...docs.a, canUndo: false, canRedo: true });
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await drop("d.udf"); await flush();
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    expect(undoPages).not.toHaveBeenCalled();
    await drop("a.pdf"); await flush();
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    expect(undoPages).toHaveBeenCalledOnce(); // denetim: aynı tuş PDF sekmesinde çalışır
  });
  it("Ctrl+S saves a dirty PDF tab but never a UDF tab; Ctrl+Shift+S on a UDF opens the PDF save dialog", async () => {
    docs.a = { ...docs.a, canUndo: true };
    undoPages.mockResolvedValue({ ...docs.a, canUndo: false, canRedo: true });
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await drop("a.pdf"); await flush();
    await userEvent.keyboard("{Control>}z{/Control}"); await flush(); // sekme kirli
    await userEvent.keyboard("{Control>}s{/Control}"); await flush();
    expect(await screen.findByRole("alertdialog")).toBeInTheDocument(); // denetim: kapısız PDF sekmesinde Ctrl+S ilk kayıt sorusunu açar
    await userEvent.keyboard("{Escape}"); await flush();
    saveDocument.mockClear(); vi.mocked(pickSave).mockClear();
    await drop("d.udf"); await flush();
    await userEvent.keyboard("{Control>}s{/Control}"); await flush();
    expect(saveDocument).not.toHaveBeenCalled();
    expect(pickSave).not.toHaveBeenCalled();
    await userEvent.keyboard("{Control>}{Shift>}s{/Shift}{/Control}"); await flush();
    expect(pickSave).toHaveBeenCalledWith(expect.objectContaining({ defaultPath: "d.pdf" }));
  });
  it("the signature card closes when the active tab changes", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await drop("a.pdf", "d.udf"); await flush();
    await userEvent.click(screen.getByRole("tab", { name: /d\.udf/ }));
    await userEvent.click(screen.getByRole("button", { name: t("udf.signTip") }));
    expect(screen.getByText("Ayşe Örnek")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: t("result.ok") }));
    expect(screen.queryByText("Ayşe Örnek")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: t("udf.signTip") }));
    await userEvent.click(screen.getByRole("tab", { name: /a\.pdf/ }));
    expect(screen.queryByText("Ayşe Örnek")).toBeNull();
  });
  it("a Page info panel left open on a PDF tab does not carry over to a UDF tab, nor dim Book mode", async () => {
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, pinnedTools: ["pageInfo"] as Settings["pinnedTools"] }} />); await flush();
    await drop("a.pdf", "d.udf"); await flush();
    await userEvent.click(screen.getByRole("tab", { name: /a\.pdf/ }));
    await userEvent.click(screen.getByRole("button", { name: t("tools.pageInfo") }));
    await userEvent.click(screen.getByRole("tab", { name: /d\.udf/ }));
    await flush();
    expect(document.querySelector(".stage.pi-open")).toBeNull();
    expect(screen.getByRole("button", { name: t("book.mode") })).not.toHaveAttribute("aria-disabled");
  });
  it("the signature card blocks shortcuts behind it", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await drop("a.pdf", "d.udf"); await flush();
    await userEvent.click(screen.getByRole("tab", { name: /d\.udf/ }));
    await userEvent.click(screen.getByRole("button", { name: t("udf.signTip") }));
    fireEvent.keyDown(window, { key: "Tab", ctrlKey: true });
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("d.udf");
  });
});

describe("UDF missing text warning", () => {
  const start = async (incomplete: boolean) => {
    docs.u = { ...docs.u, udf: { ...docs.u.udf!, incomplete } };
    reloadDocument.mockImplementation(async () => docs.u);
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await open("a");
    await act(async () => { dropHandler({ payload: { type: "drop", paths: ["d.udf"] } }); });
    await flush();
  };
  const next = async () => { await userEvent.keyboard("{Control>}{Tab}{/Control}"); await flush(); };
  const poll = async () => { await act(async () => { await vi.advanceTimersByTimeAsync(FILE_CHECK_MS); }); };
  it("stays until closed, does not come back on tab switch, comes back after reload", async () => {
    await start(true);
    await act(async () => { await vi.advanceTimersByTimeAsync(NOTICE_MS * 2); });
    expect(noticeBar().getByRole("alert")).toHaveTextContent(t("udf.incomplete"));
    await next();
    expect(screen.queryByText(t("udf.incomplete"))).toBeNull(); // PDF sekmesi
    await next();
    await userEvent.click(noticeBar().getByRole("button", { name: t("notice.close") }));
    expect(screen.queryByText(t("udf.incomplete"))).toBeNull();
    await next(); await next();
    expect(screen.queryByText(t("udf.incomplete"))).toBeNull();
    fileStatus.mockImplementation(async (id: number) => (id === 20 ? "changed" : "same")); await poll();
    fileStatus.mockResolvedValue("same");
    await userEvent.click(screen.getByRole("button", { name: t("external.reload") })); await flush();
    expect(screen.getByText(t("udf.incomplete"))).toBeInTheDocument();
  });
  it("the external change notice comes first", async () => {
    await start(true);
    fileStatus.mockImplementation(async (id: number) => (id === 20 ? "changed" : "same")); await poll();
    expect(screen.getByText(t("external.changed"))).toBeInTheDocument();
    expect(screen.queryByText(t("udf.incomplete"))).toBeNull();
  });
  it("shows nothing for a complete document", async () => {
    await start(false);
    expect(screen.queryByText(t("udf.incomplete"))).toBeNull();
  });
});

describe("Markdown open paths (5B)", () => {
  it("md_tips_card_stays_while_typing_and_closes_on_button_esc_mode_and_tab", async () => {
    mdOpenMock.mockReset(); mdOpenMock.mockImplementation(mdOpenImpl);
    Range.prototype.getClientRects = () => ({ length: 0, item: () => null, [Symbol.iterator]: [][Symbol.iterator] }) as unknown as DOMRectList; // jsdom'da yok, CodeMirror ölçerken ister
    render(<App />); await flush();
    const open = async (p: string) => { await act(async () => dropHandler({ payload: { type: "drop", paths: [p] } })); await flush(); };
    await open("D:/n/a.md");
    const card = () => screen.queryByRole("region", { name: t("md.tips") });
    const button = () => screen.getByRole("button", { name: t("md.tips") });
    const show = async () => { await userEvent.click(button()); expect(await screen.findByRole("region", { name: t("md.tips") })).toBeInTheDocument(); };
    expect(screen.queryByRole("button", { name: t("md.tips") })).toBeNull(); // okuma kipi
    await userEvent.click(screen.getByRole("button", { name: t("md.edit") }));
    const editor = await screen.findByRole("textbox", { name: t("md.editorLabel") });
    await act(async () => editor.focus());
    const stage = document.querySelector(".stage")!;
    expect(stage).not.toHaveClass("tips-open");
    await show();
    expect(stage).toHaveClass("tips-open");
    expect(editor).toHaveFocus();
    expect(fireEvent.mouseDown(card()!.querySelector("h2")!)).toBe(false); // odak editörde kalsın
    await userEvent.click(editor); await userEvent.keyboard("x");
    expect(card()).not.toBeNull();
    await userEvent.keyboard("{Escape}"); // editörün içinden
    expect(card()).toBeNull();
    expect(stage).not.toHaveClass("tips-open");
    await show();
    const view = EditorView.findFromDOM(document.querySelector<HTMLElement>(".cm-editor")!)!;
    await act(async () => { view.focus(); view.dispatch({ selection: { anchor: 0, head: 3 } }); });
    await userEvent.keyboard("{Escape}"); // editör seçimi daraltır
    expect(view.state.selection.main.empty).toBe(true);
    expect(card()).not.toBeNull();
    const zoom = screen.getByRole("textbox", { name: t("rail.zoomInput") });
    await userEvent.clear(zoom); await userEvent.type(zoom, "150{Escape}");
    expect(zoom).toHaveValue("100%");
    expect(card()).not.toBeNull();
    await userEvent.click(screen.getByRole("button", { name: t("settings.title") }));
    await userEvent.keyboard("{Escape}");
    expect(card()).not.toBeNull();
    await userEvent.keyboard("{Control>}w{/Control}"); // kaydedilmemiş sekme: soru açılır
    expect(await screen.findByRole("alertdialog")).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(card()).not.toBeNull();
    await userEvent.click(button());
    expect(card()).toBeNull();
    await show(); await userEvent.click(button());
    expect(card()).toBeNull();
    await show(); await userEvent.click(screen.getByRole("button", { name: t("md.read") }));
    expect(card()).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: t("md.edit") }));
    expect(card()).toBeNull(); // durum hatırlanmaz
    await show(); await open("D:/n/b.md");
    expect(card()).toBeNull();
    await userEvent.click(screen.getByRole("tab", { name: /a\.md/ })); await flush();
    expect(card()).toBeNull();
  });
  const tabs = () => screen.getAllByRole("tab").map((x) => x.textContent);
  const pick = async (paths: string[]) => {
    vi.mocked(pickDialog).mockResolvedValue(paths as never);
    await userEvent.keyboard("{Control>}o{/Control}"); await flush(); await flush();
  };
  beforeEach(() => { mdOpenMock.mockReset(); mdOpenMock.mockImplementation(mdOpenImpl); });
  it("open_many_routes_md", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await pick(["a.pdf", "D:\\n\\not.md", "b.markdown"]);
    expect(mdOpenMock.mock.calls.map((c) => c[0])).toEqual(["D:\\n\\not.md", "b.markdown"]);
    expect(tabs()).toHaveLength(3);
  });
  it("open_same_md_twice_activates_existing", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await pick(["D:\\n\\not.md", "a.pdf"]);
    await pick(["d:\\N\\NOT.md"]);
    expect(mdOpenMock).toHaveBeenCalledTimes(1);
    expect(tabs()).toHaveLength(2);
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("not.md");
  });
  it("drop_accepts_md", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["x.md", "y.txt"] } })); await flush();
    expect(mdOpenMock).toHaveBeenCalledWith("x.md");
    expect(tabs()).toEqual(["x.md"]);
  });
  it("not_utf8_notice_on_open", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await pick(["D:/n/utf8.md"]);
    expect(screen.queryByText(t("md.notUtf8"))).toBeNull();
    mdOpenMock.mockImplementationOnce(async (p) => ({ ...(await mdOpenImpl(p)), encoding: "win1254" as never }));
    await pick(["D:/n/eski.md"]);
    expect(await screen.findByText(t("md.notUtf8"))).toBeInTheDocument();
  });
  it("new_markdown_opens_untitled_in_edit", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await userEvent.click(screen.getByRole("button", { name: t("home.newMd") })); await flush();
    expect(tabs()).toEqual(["Adsız.md"]);
    await waitFor(() => expect(document.querySelector(".cm-editor")).not.toBeNull()); // düzenleme görünümünde açılır
    fireEvent.keyDown(document.body, { key: "t", ctrlKey: true }); await flush();
    await userEvent.click(screen.getByRole("button", { name: t("home.newMd") })); await flush();
    expect(tabs()).toEqual(["Adsız.md", "Adsız 2.md"]);
  });
  it("a command-line .md path opens as markdown", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    takePendingPaths.mockResolvedValueOnce(["z.md"]);
    await act(async () => onOpenPath()); await flush();
    expect(mdOpenMock).toHaveBeenCalledWith("z.md");
  });
  it("dedupes against a loading md tab with the same path", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    const d = deferred<Awaited<ReturnType<typeof mdOpenImpl>>>();
    mdOpenMock.mockImplementationOnce(() => d.promise);
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["D:/x/a.md"] } }));
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["D:\\x\\A.md"] } }));
    expect(mdOpenMock).toHaveBeenCalledTimes(1);
    await act(async () => d.resolve(await mdOpenImpl("D:/x/a.md"))); await flush();
    expect(tabs()).toHaveLength(1);
  });
  it("closes the new tab when Rust returns a path another md tab already has", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await pick(["D:\\x\\a.md"]);
    mdOpenMock.mockImplementationOnce(async () => mdOpenImpl("D:\\X\\A.md"));
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["D:/x/other-spelling.md"] } })); await flush();
    expect(tabs()).toHaveLength(1);
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("a.md");
  });
  it("undo_redo_via_titlebar", async () => {
    const rect = { x: 0, y: 0, top: 0, left: 0, bottom: 0, right: 0, width: 0, height: 0, toJSON: () => ({}) };
    Range.prototype.getBoundingClientRect = () => rect as DOMRect;
    Range.prototype.getClientRects = () => ({ length: 0, item: () => null, [Symbol.iterator]: [][Symbol.iterator] }) as unknown as DOMRectList;
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await pick(["D:\\n\\a.md"]);
    const undoBtn = () => screen.getByRole("button", { name: t("edit.undo") }), redoBtn = () => screen.getByRole("button", { name: t("edit.redo") });
    expect(undoBtn()).toHaveAttribute("aria-disabled", "true"); // okuma modunda soluk
    await userEvent.click(screen.getByRole("button", { name: t("md.edit") }));
    await waitFor(() => expect(document.querySelector(".cm-editor")).not.toBeNull()); // CodeMirror tembel yüklenir
    const view = EditorView.findFromDOM(document.querySelector<HTMLElement>(".cm-editor")!)!;
    expect(undoBtn()).toHaveAttribute("aria-disabled", "true");
    act(() => view.dispatch({ changes: { from: view.state.doc.length, insert: "!" }, userEvent: "input.type" }));
    expect(view.state.doc.toString()).toBe("# merhaba!");
    expect(undoBtn()).not.toHaveAttribute("aria-disabled");
    await userEvent.click(undoBtn());
    expect(view.state.doc.toString()).toBe("# merhaba");
    expect(redoBtn()).not.toHaveAttribute("aria-disabled");
    await userEvent.click(redoBtn());
    expect(view.state.doc.toString()).toBe("# merhaba!");
  });
  it("ctrl_w_closes_tab_from_inside_editor", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await pick(["D:\\n\\a.md"]);
    await userEvent.click(screen.getByRole("button", { name: t("md.edit") }));
    await waitFor(() => expect(document.querySelector(".cm-content")).not.toBeNull());
    fireEvent.keyDown(document.querySelector(".cm-content")!, { key: "w", ctrlKey: true }); await flush();
    expect(screen.queryByRole("tab", { name: /a\.md/ })).toBeNull();
  });
  it("ctrl_f_opens_on_md_tab", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await pick(["x.md"]);
    fireEvent.keyDown(document.body, { key: "f", ctrlKey: true }); await flush();
    const box = screen.getByRole("searchbox", { name: "Belgede ara" });
    expect(box).toHaveFocus();
    await userEvent.click(screen.getByRole("button", { name: t("md.edit") }));
    await waitFor(() => expect(document.querySelector(".cm-content")).not.toBeNull());
    fireEvent.keyDown(document.querySelector(".cm-content")!, { key: "f", ctrlKey: true }); await flush();
    expect(screen.getByRole("searchbox", { name: "Belgede ara" })).toHaveFocus(); // düzenleme görünümünde de
    expect(document.querySelector(".cm-search")).toBeNull();
  });
  it("md_counter_renders_and_steps_in_read_mode", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    mdOpenMock.mockImplementationOnce(async (p) => ({ ...(await mdOpenImpl(p)), text: "ab ab ab" }));
    await pick(["x.md"]);
    fireEvent.keyDown(document.body, { key: "f", ctrlKey: true }); await flush();
    await userEvent.type(screen.getByRole("searchbox", { name: "Belgede ara" }), "ab");
    await act(async () => { vi.advanceTimersByTime(400); }); await flush();
    expect(screen.getByText("1 / 3", { selector: ".cnt" })).toBeInTheDocument();
    await userEvent.keyboard("{Enter}");
    expect(screen.getByText("2 / 3", { selector: ".cnt" })).toBeInTheDocument();
    await userEvent.keyboard("{Shift>}{Enter}{/Shift}{Shift>}{Enter}{/Shift}");
    expect(screen.getByText("3 / 3", { selector: ".cnt" })).toBeInTheDocument();
  });
  it("fullscreen_stays_on_md_tab", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush();
    await pick(["x.md"]);
    fireEvent.keyDown(document.body, { key: "F11" }); await flush();
    expect(setFullscreen).toHaveBeenCalledWith(true);
    await flush();
    expect(setFullscreen).not.toHaveBeenCalledWith(false);
  });
});

describe("güncelleme için kapanış", () => {
  const start = async (settings: Settings = DEFAULT_SETTINGS) => { render(<App initialSettings={settings} />); await flush(); };
  const ask = async () => { await act(async () => updateCloseHandler(7)); await flush(); };
  const closeRequest = async () => { await act(async () => closeHandler({ preventDefault() {} })); await flush(); };
  const refusedBusy = () => {
    expect(updateCloseRefused).toHaveBeenCalledOnce();
    expect(closeWindow).not.toHaveBeenCalled();
    expect(noticeBar().getByText(t("update.busy"))).toBeInTheDocument();
  };
  beforeEach(() => {
    updateCloseRefused.mockClear(); windowBusy.mockClear();
    updateCloseBegin.mockClear(); updateCloseBegin.mockResolvedValue(true);
  });

  it("iş yokken pencereyi bugünkü yoldan kapatır", async () => {
    await start(); await open("a");
    await ask();
    expect(updateCloseBegin).toHaveBeenCalledExactlyOnceWith(7);
    expect(closeWindow).toHaveBeenCalledOnce();
    await closeRequest();
    expect(destroyWindow).toHaveBeenCalledOnce();
    expect(updateCloseRefused).not.toHaveBeenCalled();
  });

  it("geç gelen istek bir şey yapmaz", async () => {
    updateCloseBegin.mockResolvedValue(false);
    await start(); await open("a");
    await ask();
    expect(closeWindow).not.toHaveBeenCalled();
    expect(updateCloseRefused).not.toHaveBeenCalled();
  });

  it("dönüştürme sürerken bildirir ve kapatmaya başlamaz; bitince bayrak iner", async () => {
    let done!: () => void;
    batchOfficeMock.mockReturnValueOnce(new Promise((r) => { done = () => r({ cancelled: false, outcomes: [{ kind: "written", path: "D:/Out/a.pdf" }] }); }));
    await start({ ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:/Out" });
    expect(windowBusy).toHaveBeenLastCalledWith(false);
    await userEvent.click(screen.getByRole("button", { name: "Dönüştür" }));
    const sheet = await screen.findByRole("dialog", { name: "Dönüştür" });
    fireEvent.click(within(sheet).getByRole("radio", { name: "Office → PDF" })); await flush();
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["C:/a.docx"] } }));
    await waitFor(() => expect(within(sheet).getByRole("button", { name: "Dönüştür" })).toBeEnabled());
    fireEvent.click(within(sheet).getByRole("button", { name: "Dönüştür" })); await flush();
    expect(windowBusy).toHaveBeenLastCalledWith(true);
    await ask();
    refusedBusy();
    await act(async () => done()); await flush();
    expect(windowBusy).toHaveBeenLastCalledWith(false);
  });

  it("tarama derlenirken kapatmaya başlamaz", async () => {
    scanBuildMock.mockReset(); scanBuildMock.mockReturnValue(new Promise(() => {}));
    URL.createObjectURL = vi.fn(() => "blob:x"); URL.revokeObjectURL = vi.fn();
    await start({ ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:\\Out" });
    await userEvent.click(screen.getByRole("button", { name: "Tara" }));
    const sheet = await screen.findByRole("dialog", { name: "Tara" });
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["C:/photos/a.jpg"] } })); await flush();
    await waitFor(() => expect(within(sheet).getAllByRole("listitem")).toHaveLength(1));
    await userEvent.click(within(sheet).getByRole("button", { name: t("scan.run") }));
    await waitFor(() => expect(scanBuildMock).toHaveBeenCalled());
    expect(windowBusy).toHaveBeenLastCalledWith(true);
    await ask();
    refusedBusy();
  });

  it("yazdırma sürerken kapatmaya başlamaz", async () => {
    await start(); await open("a");
    fireEvent.keyDown(window, { key: "p", ctrlKey: true });
    const dialog = await screen.findByRole("dialog", { name: "Yazdır" }); await flush();
    fireEvent.click(within(dialog).getByRole("button", { name: "Yazdır" })); await flush();
    expect(windowBusy).toHaveBeenLastCalledWith(true);
    await ask();
    refusedBusy();
    expect(cancelPrintMock).not.toHaveBeenCalled();
    await act(async () => { finishPrint({ sent: 3, total: 3, cancelled: false, error: null }); }); await flush();
    expect(windowBusy).toHaveBeenLastCalledWith(false);
  });

  it("OCR sürerken kapatmaya başlamaz", async () => {
    runOcrMock.mockReturnValue(new Promise(() => {}));
    await start(); await open("a");
    await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
    await userEvent.click(await screen.findByRole("menuitem", { name: "Metni tanı (OCR)" })); await flush();
    expect(windowBusy).toHaveBeenLastCalledWith(true);
    await ask();
    refusedBusy();
    expect(cancelOcrMock).not.toHaveBeenCalled();
  });

  it("birleştirme sürerken kapatmaya başlamaz", async () => {
    mergePdfs.mockReturnValueOnce(new Promise(() => {}));
    await start({ ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:/Out" });
    const label = t("merge.title");
    await userEvent.click(screen.getByRole("button", { name: label }));
    await screen.findByRole("dialog", { name: label });
    await act(async () => dropHandler({ payload: { type: "drop", paths: ["a.pdf", "b.pdf"] } })); await flush();
    await userEvent.click(within(screen.getByRole("dialog", { name: label })).getByRole("button", { name: t("merge.run") })); await flush();
    await ask();
    refusedBusy();
  });

  it("açık soru varken ret bildirir; elle kapatmada bildirmez", async () => {
    docs.a = { ...docs.a, canUndo: true };
    undoPages.mockResolvedValue({ ...docs.a, canUndo: false, canRedo: true });
    await start(); await open("a");
    await userEvent.keyboard("{Control>}z{/Control}"); await flush();
    await userEvent.keyboard("{Control>}w{/Control}"); await screen.findByRole("button", { name: t("save.cancel") });
    await closeRequest();
    expect(updateCloseRefused).not.toHaveBeenCalled();
    await ask(); await closeRequest();
    expect(updateCloseRefused).toHaveBeenCalledOnce();
    expect(destroyWindow).not.toHaveBeenCalled();
  });

  it("süren kayıt beklenir: ret yok, kayıt bitince kapanır", async () => {
    let done!: (value: Awaited<ReturnType<typeof saveDocument>>) => void;
    saveDocument.mockImplementationOnce(() => new Promise((r) => { done = r; }));
    await start(); await open("a");
    vi.mocked(pickSave).mockResolvedValueOnce("D:/Out/a.pdf");
    await userEvent.click(screen.getByRole("button", { name: t("file.saveAs") })); await flush();
    expect(saveDocument).toHaveBeenCalledOnce();
    await ask(); await closeRequest();
    expect(windowClosing).toHaveBeenCalledOnce();
    expect(destroyWindow).not.toHaveBeenCalled();
    expect(updateCloseRefused).not.toHaveBeenCalled();
    await act(async () => { done({ doc: docs.a, historyCleared: false, warnings: [], redactionVerified: false }); }); await flush();
    expect(closeWindow).toHaveBeenCalledTimes(2); // güncelleme isteği + kayıt bitince yeniden
  });
});

describe("güncelleme izni ve sürüm notları", () => {
  const asking: Settings = { ...DEFAULT_SETTINGS, updateConsent: null };
  const card = () => screen.queryByRole("alertdialog", { name: t("update.consentTitle") });
  const panel = () => document.querySelector(".un-panel");
  // Kurtarma listesi iki çizim karesinden sonra istenir.
  const start = async (settings: Settings) => { render(<App initialSettings={settings} />); await act(async () => { await vi.advanceTimersByTimeAsync(100); }); await flush(); };
  const answer = async (name: "Hayır" | "Denetle") => { await userEvent.click(within(card()!).getByRole("button", { name })); await flush(); };
  beforeEach(() => { updateTakeNotes.mockReset().mockResolvedValue(null); updateNotesShown.mockClear(); updateCloseBegin.mockClear(); updateCloseBegin.mockResolvedValue(true); updateCloseRefused.mockClear(); });

  it("kart kurtarma listesi bilinmeden çıkmaz", async () => {
    let listed!: (rows: []) => void;
    recoveryList.mockReturnValue(new Promise((r) => { listed = r; }));
    await start(asking);
    expect(card()).toBeNull();
    await act(async () => listed([])); await flush();
    expect(card()).not.toBeNull();
  });

  it("kurtarma kartı varken bekler", async () => {
    recoveryList.mockResolvedValue([{ kind: "pdf", id: "r", fileName: "r.pdf", folder: "D:\\x", original: "D:\\x\\r.pdf", editedAt: 0, encrypted: false, broken: false }]);
    await start(asking);
    expect(card()).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: t("recovery.later") })); await flush();
    expect(card()).not.toBeNull();
  });

  it.each([["Hayır", false], ["Denetle", true]] as const)("%s yalnız updateConsent yazar", async (name, value) => {
    await start(asking);
    await answer(name);
    expect(updateSettings).toHaveBeenCalledExactlyOnceWith({ updateConsent: value });
    expect(card()).toBeNull();
  });

  it("Escape bu çalıştırmada gizler, hiçbir şey yazmaz", async () => {
    await start(asking);
    await userEvent.keyboard("{Escape}"); await flush();
    expect(card()).toBeNull();
    expect(updateSettings).not.toHaveBeenCalled();
  });

  it("ikinci pencerede ne kart ne notlar", async () => {
    windowLabel = "w2";
    updateTakeNotes.mockResolvedValue("1.0.6");
    await start(asking);
    expect(card()).toBeNull();
    expect(updateTakeNotes).not.toHaveBeenCalled();
  });

  it("kart açıkken gelen dosya yanıttan sonra açılır", async () => {
    await start(asking);
    await open("a");
    expect(document.querySelector('[role="tab"][data-tip="a.pdf"]')).toBeNull();
    await answer("Hayır");
    await waitFor(() => expect(screen.getByRole("tab", { name: "a.pdf" })).toBeInTheDocument());
  });

  it("açılıştaki dosya kartın arkasında açılır, kaybolmaz", async () => {
    takeStartupDocument.mockResolvedValue({ path: "a.pdf", fileName: "a.pdf", doc: docs.a, error: null });
    await start(asking);
    await answer("Hayır");
    expect(screen.getByRole("tab", { name: "a.pdf" })).toBeInTheDocument();
  });

  it.each(["answer", "later"])("notlar izin kartı geçilince (%s) bir kez çıkar", async (how) => {
    updateTakeNotes.mockResolvedValue("1.0.6");
    await start(asking);
    expect(updateTakeNotes).not.toHaveBeenCalled();
    expect(updateNotesShown).not.toHaveBeenCalled();
    if (how === "answer") await answer("Hayır"); else { await userEvent.keyboard("{Escape}"); await flush(); }
    expect(panel()).not.toBeNull();
    expect(updateTakeNotes).toHaveBeenCalledOnce();
    expect(updateNotesShown).toHaveBeenCalledOnce();
  });

  it("Ayarlar açılınca notlar kalıcı kapanır", async () => {
    updateTakeNotes.mockResolvedValue("1.0.6");
    await start(DEFAULT_SETTINGS);
    expect(panel()).not.toBeNull();
    const gear = screen.getByRole("button", { name: t("settings.open") });
    await userEvent.click(gear); await flush();
    expect(panel()).toBeNull();
    await userEvent.click(gear); await flush();
    expect(panel()).toBeNull();
  });

  it("küçük resim düğmesi notları kapatır ve küçük resimleri gösterir; sayfa bilgisi ve özellikler de kapatır", async () => {
    updateTakeNotes.mockResolvedValue("1.0.6");
    await start(DEFAULT_SETTINGS);
    await open("a");
    expect(panel()).not.toBeNull(); // varsayılan küçük resim paneli notları kapatmaz
    const thumbs = screen.getByRole("button", { name: t("rail.thumbs") });
    await userEvent.click(thumbs); await flush();
    expect(panel()).toBeNull();
    expect(thumbs).toHaveAttribute("aria-pressed", "true");
  });

  it("belge özellikleri açılınca notlar kapanır", async () => {
    updateTakeNotes.mockResolvedValue("1.0.6");
    await start(DEFAULT_SETTINGS);
    await open("a");
    fireEvent.keyDown(window, { key: "Enter", altKey: true }); await flush();
    expect(panel()).toBeNull();
  });

  it("izin kartı güncelleme için kapanışı engellemez", async () => {
    await start(asking);
    await act(async () => updateCloseHandler(7)); await flush();
    expect(closeWindow).toHaveBeenCalledOnce();
    await act(async () => closeHandler({ preventDefault() {} })); await flush();
    expect(destroyWindow).toHaveBeenCalledOnce();
    expect(updateCloseRefused).not.toHaveBeenCalled();
    expect(updateSettings).not.toHaveBeenCalled();
  });
});

describe("background reading", () => {
  const NOTE = "Taranmış belge: metin seçilebilir ve aranabilir. Kalitesini artırmak veya dosyaya eklemek için";
  const OLD = "Bu belge taranmış görünüyor; metni tanımak için OCR";
  const rect = { x: 72, y: 90, w: 50, h: 12 };
  const read = (over: Partial<import("./api/core").OcrText> = {}) => emitWindow("ocr-text", { docId: 1, keys: [], done: 0, total: 3, state: "reading", cleared: false, ...over });
  const openDoc = async (settings = DEFAULT_SETTINGS) => { render(<App initialSettings={settings} />); await flush(); await open("a"); await flush(); };
  const tick = async (ms: number) => { await act(async () => { await vi.advanceTimersByTimeAsync(ms); }); await flush(); };
  const search = async (text: string) => {
    await userEvent.keyboard("{Control>}f{/Control}");
    await userEvent.type(screen.getByRole("searchbox", { name: "Belgede ara" }), text);
    await tick(SEARCH_DEBOUNCE_MS);
  };
  const ring = () => screen.queryByRole("img", { name: /sayfalar okunuyor/i });
  const count = () => document.querySelector(".finder .cnt")!.textContent;

  it("reports the active document and page; scrolling is debounced, no identical repeats", async () => {
    await openDoc();
    expect(readingFocus.mock.calls).toEqual([[1, 0]]);
    const canvas = document.querySelector<HTMLElement>(".canvas")!;
    const scroll = (top: number) => act(async () => { canvas.scrollTop = top; fireEvent.scroll(canvas); });
    await scroll(1200); await scroll(2400);
    expect(readingFocus).toHaveBeenCalledTimes(1);
    await tick(250);
    expect(readingFocus.mock.calls).toEqual([[1, 0], [1, 2]]);
    await scroll(2401); await tick(250);
    expect(readingFocus).toHaveBeenCalledTimes(2);
    await open("b");
    expect(readingFocus.mock.lastCall).toEqual([2, 0]);
    await userEvent.click(screen.getByRole("button", { name: "Yeni sekme" })); await flush();
    expect(readingFocus.mock.lastCall).toEqual([null, 0]);
  });

  it("closing the last document reports null", async () => {
    await openDoc();
    fireEvent.click(screen.getByRole("button", { name: "Sekmeyi kapat" })); await flush();
    expect(readingFocus.mock.lastCall).toEqual([null, 0]);
  });

  it("shows the ring after 300 ms, never says 'not found' while reading, and ends quietly", async () => {
    hasScannedPagesMock.mockResolvedValue(true);
    await openDoc();
    await read({ done: 1 });
    await search("zzz");
    expect(ring()).toBeInTheDocument(); // okuma arama açılmadan 300 ms'yi geçti
    expect(ring()).toHaveAccessibleName("Şimdilik sonuç yok · sayfalar okunuyor: 1 / 3");
    expect(screen.queryByText("Sonuç bulunamadı")).toBeNull();
    await read({ done: 3, state: "done" });
    expect(ring()).toBeNull();
    expect(count()).toBe("Sonuç bulunamadı");
  });

  it("no ring for a reading that ends within 300 ms", async () => {
    hasScannedPagesMock.mockResolvedValue(true);
    await openDoc(); await search("zzz");
    await read(); await tick(200);
    expect(ring()).toBeNull(); expect(count()).toBe("");
    await read({ done: 3, state: "done" }); await tick(500);
    expect(ring()).toBeNull();
  });

  it.each([
    ["no scanned pages", false, {}, "reading"],
    ["stopped", true, {}, "stopped"],
    ["reading off", true, { ocrBackground: false }, "reading"],
  ] as const)("no ring when %s", async (_name, scanned, settings, state) => {
    hasScannedPagesMock.mockResolvedValue(scanned);
    await openDoc({ ...DEFAULT_SETTINGS, ...settings });
    await read({ state }); await tick(400);
    await search("zzz"); await tick(400);
    expect(ring()).toBeNull();
    expect(count()).toBe("Sonuç bulunamadı");
  });

  it("shows the notice once, after the first page's text, and lets it expire", async () => {
    hasScannedPagesMock.mockResolvedValue(true);
    await openDoc();
    await read();
    expect(noticeBar().queryByText(NOTE)).toBeNull();
    expect(noticeBar().queryByText(OLD)).toBeNull();
    await read({ keys: ["k0"], done: 1 });
    expect(noticeBar().getByText(NOTE)).toBeInTheDocument();
    expect(noticeBar().getByRole("button", { name: "Tanı" })).toBeInTheDocument();
    await tick(READ_NOTE_MS - 1000);
    expect(noticeBar().getByText(NOTE)).toBeInTheDocument();
    await tick(1100);
    expect(noticeBar().queryByText(NOTE)).toBeNull();
    await open("b"); fireEvent.click(screen.getByRole("tab", { name: "a.pdf" })); await flush();
    await read({ keys: ["k1"], done: 2 });
    expect(noticeBar().queryByText(NOTE)).toBeNull();
  });

  it("stopped reading falls back to the old text, timed", async () => {
    hasScannedPagesMock.mockResolvedValue(true);
    await openDoc();
    await read({ state: "stopped" });
    expect(noticeBar().getByText(OLD)).toBeInTheDocument();
    await tick(NOTICE_MS + 100);
    expect(noticeBar().queryByText(OLD)).toBeNull();
  });

  it("replaces one page's hits, also during the first pass, and keeps the current hit and the view", async () => {
    docs.r = mk(5, "r.pdf", 45);
    let release = () => {};
    const gate = new Promise<void>((r) => { release = r; });
    let readPage = false;
    searchPages.mockImplementation(async (...a: unknown[]) => {
      const [, , from, to] = a as number[];
      if (from === 20 && to === 40) await gate;
      if (from === 0 && to === 20) return [{ page: 5, rects: [rect] }];
      if (from === 2 && to === 3 && readPage) return [{ page: 2, rects: [rect] }];
      if (from === 5 && to === 6) return [{ page: 5, rects: [{ ...rect }] }];
      return [];
    });
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("r"); await flush();
    await search("x");
    expect(count()).toBe("1 / 1");
    const canvas = document.querySelector<HTMLElement>(".canvas")!, at = canvas.scrollTop;
    readPage = true;
    await read({ docId: 5, keys: ["k2", "k5"], done: 2, total: 45 }); // ilk tur sürüyor: sıraya girer
    await act(async () => release()); await flush();
    expect(searchPages.mock.calls.slice(-2).map((c) => c.slice(2, 4))).toEqual([[2, 3], [5, 6]]);
    expect(searchPages.mock.calls.every((c) => c[5] === true)).toBe(true);
    expect(count()).toBe("2 / 2");
    expect(canvas.scrollTop).toBe(at);
  });

  it("finishing without any text gives the old note", async () => {
    hasScannedPagesMock.mockResolvedValue(true);
    await openDoc();
    expect(noticeBar().queryByText(OLD)).toBeNull();
    await read({ state: "done", done: 3 });
    expect(noticeBar().getByText(OLD)).toBeInTheDocument();
  });

  it("the note waits until an error notice is closed; cleared text takes the note back", async () => {
    hasScannedPagesMock.mockResolvedValue(true);
    await openDoc();
    await open("bad");
    const error = noticeBar().getByRole("alert");
    await read({ keys: ["k0"], done: 1 });
    expect(error).toBeInTheDocument();
    expect(noticeBar().queryByText(NOTE)).toBeNull();
    fireEvent.click(noticeBar().getByRole("button", { name: "Kapat" })); await flush();
    expect(noticeBar().getByText(NOTE)).toBeInTheDocument();
    await open("b");
    await open("bad");
    await read({ docId: 2, keys: ["k0"], done: 1 });
    await read({ docId: 2, keys: ["k0"], cleared: true });
    fireEvent.click(noticeBar().getByRole("button", { name: "Kapat" })); await flush();
    expect(noticeBar().queryByText(NOTE)).toBeNull();
  });

  it.each([["on", DEFAULT_SETTINGS.ocrLang, true], ["off", DEFAULT_SETTINGS.ocrLang, false]] as const)("cleared text (reading %s) searches all pages again without emptying the list", async (_name, ocrLang, ocrBackground) => {
    docs.r = mk(5, "r.pdf", 45);
    searchPages.mockImplementation(async (...a: unknown[]) => (a[2] === 0 ? [{ page: 0, rects: [rect] }] : []));
    render(<App initialSettings={{ ...DEFAULT_SETTINGS, ocrLang, ocrBackground }} />); await flush(); await open("r"); await flush();
    await search("x");
    searchPages.mockClear();
    await read({ docId: 5, keys: ["k30"], total: 45, cleared: true });
    expect(searchPages.mock.calls.map((c) => c.slice(2, 4))).toEqual([[0, 20], [20, 40], [40, 45]]);
    expect(count()).toBe("1 / 1");
  });

  it("shows the ring while the scan query is still unanswered", async () => {
    hasScannedPagesMock.mockReturnValue(new Promise<boolean>(() => {}));
    await openDoc(); await search("zzz");
    await read(); await tick(400);
    expect(ring()).toBeInTheDocument();
  });

  it.each([["stays put after the user moved", true], ["jumps when the user has not moved", false]] as const)("a late first hit %s", async (_name, moved) => {
    docs.r = mk(5, "r.pdf", 45);
    let found = false;
    searchPages.mockImplementation(async (...a: unknown[]) => (found && a[2] === 30 ? [{ page: 30, rects: [rect] }] : []));
    render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("r"); await flush();
    await search("x");
    const canvas = document.querySelector<HTMLElement>(".canvas")!;
    if (moved) { await act(async () => { canvas.scrollTop = 1200; fireEvent.scroll(canvas); }); await flush(); }
    const at = canvas.scrollTop;
    found = true;
    await read({ docId: 5, keys: ["k30"], done: 1, total: 45 });
    expect(count()).toBe("1 / 1");
    if (!moved) { expect(canvas.scrollTop).toBeGreaterThan(at); return; }
    expect(canvas.scrollTop).toBe(at);
    expect(document.querySelector(".hit.cur")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Önceki sonuç" })); await flush();
    expect(canvas.scrollTop).toBeGreaterThan(at);
  });
});

describe("background reading: first page and inserted pages", () => {
  const rect = { x: 72, y: 90, w: 50, h: 12 };
  const read = (over: Partial<import("./api/core").OcrText> = {}) => emitWindow("ocr-text", { docId: 1, keys: [], done: 0, total: 3, state: "reading", cleared: false, ...over });
  const openDoc = async (name = "a") => { render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open(name); await flush(); };
  const hold = () => { let release = () => {}; gateDoc1 = new Promise<void>((r) => { release = r; }); return async () => { await act(async () => release()); await flush(); }; };

  it("reports a document only after its first page is painted, releasing the previous one meanwhile", async () => {
    await openDoc("b");
    const release = hold();
    await open("a");
    expect(readingFocus.mock.calls).toEqual([[2, 0], [null, 0]]);
    await release();
    expect(readingFocus.mock.lastCall).toEqual([1, 0]);
    // Çizilmiş belgeye dönüş hemen bildirilir, yeni çizimi beklemez.
    hold();
    fireEvent.click(screen.getByRole("tab", { name: "b.pdf" })); await flush();
    readingFocus.mockClear();
    fireEvent.click(screen.getByRole("tab", { name: "a.pdf" })); await flush();
    expect(readingFocus.mock.calls).toEqual([[1, 0]]);
  });

  it("starts reading after a first page that fails to render", async () => {
    gateDoc1 = Promise.reject(new CoreError("internal"));
    gateDoc1.catch(() => {});
    await openDoc();
    expect(readingFocus.mock.calls).toEqual([[1, 0]]);
  });

  it("releases a reloaded document (PDF or converted UDF) until it is painted again", async () => {
    await openDoc();
    fileStatus.mockResolvedValue("changed");
    await act(async () => { await vi.advanceTimersByTimeAsync(FILE_CHECK_MS); }); await flush();
    const release = hold();
    readingFocus.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "Yeniden yükle" })); await flush();
    expect(readingFocus.mock.calls).toEqual([[null, 0]]);
    await release();
    expect(readingFocus.mock.calls).toEqual([[null, 0], [1, 0]]);
  });

  it("reports null on a Markdown tab", async () => {
    await openDoc();
    takePendingPaths.mockResolvedValueOnce(["D:\\n\\not.md"]);
    await act(async () => onOpenPath()); await flush();
    expect(readingFocus.mock.lastCall).toEqual([null, 0]);
  });

  it("asks about scanned pages again after an insertion, not after a rotation, and waits for the new pages", async () => {
    const keys = ["0:0:0", "0:1:0", "0:2:0"];
    docs.a = { ...docs.a, keys, renderKeys: keys, canUndo: true };
    const rotated = ["0:0:90", "0:1:0", "0:2:0"], inserted = [...rotated, "1:0:0"];
    undoPages.mockResolvedValueOnce({ ...docs.a, keys: rotated, renderKeys: rotated })
      .mockResolvedValueOnce({ ...docs.a, keys: inserted, renderKeys: inserted, pageCount: 4, pages: [...docs.a.pages, docs.a.pages[0]] });
    searchPages.mockResolvedValue([]);
    await openDoc();
    await read({ state: "done", done: 3 });
    expect(hasScannedPagesMock).toHaveBeenCalledTimes(1);
    const undo = async () => { fireEvent.click(screen.getByRole("button", { name: "Geri al" })); await flush(); };
    await undo();
    expect(hasScannedPagesMock).toHaveBeenCalledTimes(1);
    hasScannedPagesMock.mockResolvedValue(true);
    await undo();
    expect(hasScannedPagesMock).toHaveBeenCalledTimes(2);
    await userEvent.keyboard("{Control>}f{/Control}");
    await userEvent.type(screen.getByRole("searchbox", { name: "Belgede ara" }), "zzz");
    await act(async () => { await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS + 400); }); await flush();
    expect(screen.queryByText("Sonuç bulunamadı")).toBeNull();
    expect(screen.getByRole("img", { name: /sayfalar okunuyor/i })).toBeInTheDocument();
    expect(noticeBar().queryByText(/taranmış/i)).toBeNull(); // eski "done" eski notu çıkarmaz
    searchPages.mockResolvedValue([{ page: 3, rects: [rect] }]);
    await read({ keys: ["1:0:0"], done: 4, total: 4, state: "done" });
    expect(noticeBar().getByText(/Taranmış belge: metin seçilebilir/)).toBeInTheDocument();
    expect(screen.queryByRole("img", { name: /sayfalar okunuyor/i })).toBeNull();
  });

  it("asks about scanned pages again after a reload from disk", async () => {
    await openDoc();
    await read({ state: "done", done: 3 });
    expect(hasScannedPagesMock).toHaveBeenCalledTimes(1);
    hasScannedPagesMock.mockResolvedValue(true);
    reloadDocument.mockImplementation(async () => ({ ...docs.a, keys: [...docs.a.keys] })); // gerçek komut her yüklemede yeni dizi döndürür
    fileStatus.mockResolvedValue("changed");
    await act(async () => { await vi.advanceTimersByTimeAsync(FILE_CHECK_MS); }); await flush();
    fireEvent.click(screen.getByRole("button", { name: "Yeniden yükle" })); await flush();
    expect(hasScannedPagesMock).toHaveBeenCalledTimes(2);
    await read();
    await userEvent.keyboard("{Control>}f{/Control}");
    await userEvent.type(screen.getByRole("searchbox", { name: "Belgede ara" }), "zzz");
    await act(async () => { await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS + 400); }); await flush();
    expect(screen.getByRole("img", { name: /sayfalar okunuyor/i })).toBeInTheDocument();
  });
});
