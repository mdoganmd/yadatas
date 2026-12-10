import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CoreError, DEFAULT_SETTINGS, type DocInfo, type FieldValue, type FieldView, type FormInfo, type MarkView, type PageFields, type SetFieldResult } from "../api/core";
import { setLang, t } from "../i18n";
import { NOTICE_MS } from "../shell/NoticeBar";
import { scrollClear } from "./form";
import { FieldEditor } from "./FieldEditor";
import { needsSettle } from "../viewer/editEpoch";

let onOpenPath: () => void = () => {};
let onCloseRequested: (e: { preventDefault(): void }) => void = () => {};
const nativeClose = vi.fn();
const destroyWindow = vi.fn();
const discardRecovery = vi.fn(async () => {});
let docPages = [{ widthPt: 595, heightPt: 842 }, { widthPt: 595, heightPt: 842 }];
const mockDocPages = (p: typeof docPages) => { docPages = p; };
const mkDoc = (docId: number, fileName: string, canUndo = false): DocInfo => ({ docId, pageCount: 2, pages: docPages, fileName, resume: null, keys: ["0:0:0", "0:1:0"], renderKeys: ["0:0:0", "0:1:0"], signed: false, canUndo, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true } });
const takePendingPaths = vi.fn(async (): Promise<string[]> => []);
const formInfoMock = vi.fn(async (_id: number): Promise<FormInfo> => ({ hasFields: true, hasScripts: false, xfa: false }));
let canFillForms = true;
const db: Record<number, PageFields> = {};
const setFieldExtra = vi.fn();
let ver = 0;
let setGate: Promise<void> | null = null;
let pageGate: Promise<void> | null = null;
const pageFieldsMock = vi.fn(async (_d: number, i: number): Promise<PageFields> => { if (pageGate && i === 1) await pageGate; return db[i] ?? { fields: [], skipped: false }; });
const setFieldMock = vi.fn(async (_d: number, i: number, obj: number, v: FieldValue): Promise<SetFieldResult> => {
  if (setGate) await setGate;
  const target = db[i].fields.find((f) => f.obj === obj)!;
  for (const [pi, p] of Object.entries(db)) {
    p.fields = p.fields.map((f) => {
      if (Number(pi) === i && f.obj === obj) return { ...f, value: v };
      if (f.name === target.name && f.kind.type === target.kind.type && !("toggle" in v)) return { ...f, value: v }; // aynı adlı alanlar değeri paylaşır
      if (Number(pi) === i && "toggle" in v && v.toggle && f.kind.type === "radio" && target.kind.type === "radio" && f.name === target.name) return { ...f, value: { toggle: null } }; // grup adıyla
      return f;
    });
  }
  ver++;
  return { info: { ...mkDoc(1, "a.pdf", true), keys: [`0:0:0:f${ver}`, `0:1:0:f${ver}`], renderKeys: [`0:0:0:f${ver}`, `0:1:0:f${ver}`] }, fields: db[i].fields, droppedHistory: false }; // her düzenleme yeni sayfa anahtarları verir
});
let saveGate: Promise<void> | null = null;
let renumber = false;
const saveDocument = vi.fn(async (id: number, _p?: string) => {
  if (saveGate) await saveGate;
  if (renumber) { for (const i of [0, 1]) db[i] = { ...db[i], fields: db[i].fields.map((f) => ({ ...f, obj: f.obj + 10 })) }; return { doc: { ...mkDoc(id, "a.pdf"), keys: ["0:0:0:s", "0:1:0:s"], renderKeys: ["0:0:0:s", "0:1:0:s"] }, historyCleared: false, warnings: [] as string[] }; } // kayıt nesne numaralarını değiştirir, sayfa anahtarları değişir
  return { doc: mkDoc(id, "a.pdf"), historyCleared: false, warnings: [] as string[] };
});
const saveFlattenedMock = vi.fn(async (_id: number, _p: string): Promise<{ warnings: string[] }> => ({ warnings: [] }));
const undoPages = vi.fn(async (_id: number): Promise<DocInfo | null> => null);
let marksList: MarkView[] = [];
let fileState: "same" | "changed" | "missing" = "same";
let renderGate: Promise<void> | null = null;
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  openDocument: async (p: string) => mkDoc(p === "b.pdf" ? 2 : 1, p),
  takePendingPaths: () => takePendingPaths(),
  takeStartupDocument: async () => null,
  windowClosing: async () => {},
  windowOpen: async () => {},
  listRecent: async () => [],
  closeDocument: async () => {},
  recoveryList: async () => [],
  recoveryDiscardOpen: () => discardRecovery(),
  listSignatures: async () => [],
  updatePosition: async () => {},
  updateSettings: async () => {},
  searchPages: async () => [],
  pageLinks: async () => [],
  pageMarks: async () => ({ marks: marksList, skipped: false }),
  fileStatus: async () => fileState,
  reloadDocument: async () => mkDoc(1, "a.pdf"),
  setGeneration: async () => {},
  documentFonts: async () => [],
  renderRef: () => new Promise(() => {}),
  reportFirstPaint: async () => {},
  renderPage: async () => { if (renderGate) await renderGate; return { width: 1, height: 1, downscaled: false, fontSubstituted: false, data: new ImageData(new Uint8ClampedArray(4), 1, 1) }; },
  formInfo: (id: number) => formInfoMock(id),
  pageFields: (d: number, i: number) => pageFieldsMock(d, i),
  saveDocument: (id: number, p?: string) => saveDocument(id, p),
  saveFlattened: (id: number, p: string) => saveFlattenedMock(id, p),
  setField: (d: number, i: number, o: number, v: FieldValue, n: string, kd: string) => { setFieldExtra(n, kd); return setFieldMock(d, i, o, v); },
  undoPages: (id: number) => undoPages(id),
  documentProperties: async () => ({ fileName: "a.pdf", path: "D:\\x\\a.pdf", folder: "D:\\x", fileSize: 1, title: null, author: null, subject: null, keywords: null, creator: null, producer: null, created: null, modified: null, pdfVersion: "1.7", encrypted: false, signed: false, canPrint: true, canCopy: true, canAnnotate: true, canFillForms }),
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () => ({
    listen: async (name: string, cb: typeof onOpenPath) => { if (name === "open-path") onOpenPath = cb; return () => {}; },
  }),
}));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }) }));
const saveDialogMock = vi.fn(async (_o?: unknown): Promise<string | null> => null);
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(), save: (o: unknown) => saveDialogMock(o) }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ setFullscreen: async () => {}, isFullscreen: async () => false, onResized: async () => () => {}, onCloseRequested: async (cb: typeof onCloseRequested) => { onCloseRequested = cb; return () => {}; }, destroy: destroyWindow, minimize: () => {}, toggleMaximize: () => {}, close: nativeClose }),
}));

import App from "../App";

const tick = (ms = NOTICE_MS + 100) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });
const open = async (name: string) => { takePendingPaths.mockResolvedValueOnce([`${name}.pdf`]); await act(async () => onOpenPath()); await flush(); };
const setup = async (settings = DEFAULT_SETTINGS) => { render(<App initialSettings={settings} />); await flush(); await open("a"); await flush(); };
const formBtn = () => screen.getByRole("button", { name: t("form.open") });
const bar = () => screen.queryByRole("toolbar", { name: t("form.toolbar") });

beforeEach(() => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  takePendingPaths.mockReset(); takePendingPaths.mockResolvedValue([]);
  formInfoMock.mockReset(); formInfoMock.mockResolvedValue({ hasFields: true, hasScripts: false, xfa: false });
  docPages = [{ widthPt: 595, heightPt: 842 }, { widthPt: 595, heightPt: 842 }]; canFillForms = true; marksList = []; fileState = "same"; renderGate = null;
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(900);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); setLang("tr"); });


const TEXT = { type: "text", multiline: false, comb: false, maxLen: null, password: false } as const;
const F = (obj: number, o: Partial<FieldView> = {}): FieldView => ({ obj, name: `f${obj}`, kind: TEXT, rect: { x: 10, y: 10 + 30 * obj, w: 100, h: 20 }, value: { text: "" }, readonly: false, required: false, tab: obj, fontSize: 0, align: 0, ...o });
const give = (p0: FieldView[], p1: FieldView[] = [], skipped = false) => { db[0] = { fields: p0, skipped }; db[1] = { fields: p1, skipped: false }; };
const fill = async (p0: FieldView[], p1: FieldView[] = [], skipped = false) => { give(p0, p1, skipped); await setup(); await userEvent.click(formBtn()); await flush(); };
const box = (name: string) => document.querySelector<HTMLElement>(`.fieldlayer [aria-label="${name}"]`)!;
const byObj = (n: number) => document.querySelector<HTMLElement>(`.fieldlayer [data-obj="${n}"]`)!;
const editor = (name: string) => document.querySelector<HTMLInputElement>(".ff-edit input, .ff-edit textarea") ?? (screen.getByRole("textbox", { name }) as HTMLInputElement);

describe("form field layer", () => {
  beforeEach(() => { ver = 0; setGate = null; pageFieldsMock.mockClear(); saveDocument.mockClear(); setFieldMock.mockClear(); undoPages.mockReset(); undoPages.mockResolvedValue(null); });

  it("fields drawn over rects on rotated page", async () => {
    mockDocPages([{ widthPt: 842, heightPt: 595 }, { widthPt: 595, heightPt: 842 }]); // 90° döndürülmüş sayfa: kutu ekran koordinatlarında gelir
    await fill([F(1, { rect: { x: 700, y: 500, w: 80, h: 20 } })]);
    const b = box("f1"), page = b.closest<HTMLElement>(".page")!, k = parseFloat(page.style.width) / 842;
    expect(parseFloat(b.style.left) / k).toBeCloseTo(700); expect(parseFloat(b.style.top) / k).toBeCloseTo(500);
    expect(parseFloat(b.style.width) / k).toBeCloseTo(80); expect(parseFloat(b.style.height) / k).toBeCloseTo(20);
  });

  it("click text field opens editor and commit sends one setField", async () => {
    await fill([F(1)]);
    await userEvent.click(box("f1"));
    await userEvent.type(editor("f1"), "Ayşe Yılmaz{Enter}");
    expect(setFieldMock).toHaveBeenCalledTimes(1);
    expect(setFieldMock).toHaveBeenCalledWith(1, 0, 1, { text: "Ayşe Yılmaz" });
    expect(document.querySelector(".ff-edit")).toBeNull();
    await userEvent.click(box("f1")); // değişmeden bitirilen düzenleme geri alma adımı üretmez
    await userEvent.keyboard("{Enter}");
    expect(setFieldMock).toHaveBeenCalledTimes(1);
  });

  it("comb field splits into maxLen cells", async () => {
    await fill([F(1, { kind: { ...TEXT, comb: true, maxLen: 11 } })]);
    expect(box("f1").querySelectorAll(".ff-comb-lines i")).toHaveLength(11);
    await userEvent.click(box("f1"));
    await userEvent.type(editor("f1"), "123");
    const cells = [...document.querySelectorAll(".ff-edit-comb span")];
    expect(cells).toHaveLength(11);
    expect(cells.slice(0, 4).map((c) => c.textContent)).toEqual(["1", "2", "3", ""]);
  });

  it("maxLen cannot be exceeded including paste", async () => {
    await fill([F(1, { kind: { ...TEXT, maxLen: 5 } })]);
    await userEvent.click(box("f1"));
    await userEvent.type(editor("f1"), "abc");
    await userEvent.paste("defgh");
    expect(editor("f1").value).toBe("abcde");
    fireEvent.change(editor("f1"), { target: { value: "abcdefgh" } }); // sınırı aşan değer (yapıştırma kesilir, hata yok)
    expect(editor("f1").value).toBe("abcde");
    await userEvent.keyboard("{Enter}");
    expect(setFieldMock).toHaveBeenCalledWith(1, 0, 1, { text: "abcde" });
    expect(screen.queryByText(t("error.internal"))).toBeNull();
  });

  it("multiline uses textarea", async () => {
    await fill([F(1, { kind: { ...TEXT, multiline: true }, rect: { x: 10, y: 10, w: 200, h: 60 } })]);
    await userEvent.click(box("f1"));
    expect(editor("f1").tagName).toBe("TEXTAREA");
    await userEvent.type(editor("f1"), "bir{Enter}iki");
    expect(setFieldMock).not.toHaveBeenCalled(); // Enter satır ekler
    await userEvent.keyboard("{Escape}");
    expect(setFieldMock).toHaveBeenCalledWith(1, 0, 1, { text: "bir\niki" });
  });

  it("checkbox toggles with click and Space", async () => {
    await fill([F(1, { kind: { type: "checkbox", on: "Evet" }, value: { toggle: null } })]);
    await userEvent.click(box("f1"));
    expect(setFieldMock).toHaveBeenLastCalledWith(1, 0, 1, { toggle: "Evet" });
    await flush();
    expect(box("f1")).toHaveAttribute("aria-checked", "true");
    box("f1").focus();
    await userEvent.keyboard(" ");
    expect(setFieldMock).toHaveBeenLastCalledWith(1, 0, 1, { toggle: null });
    expect(setFieldMock).toHaveBeenCalledTimes(2);
  });

  it("radio selects one in group", async () => {
    const R = (obj: number, on: string) => F(obj, { name: "grup", kind: { type: "radio", on, noToggleOff: false, inUnison: false }, value: { toggle: null } });
    await fill([R(1, "A"), R(2, "B")]);
    await userEvent.click(byObj(1)); await flush();
    await userEvent.click(byObj(2)); await flush();
    expect(setFieldMock.mock.calls.map((c) => [c[2], c[3]])).toEqual([[1, { toggle: "A" }], [2, { toggle: "B" }]]);
    expect(byObj(1)).toHaveAttribute("aria-checked", "false");
    expect(byObj(2)).toHaveAttribute("aria-checked", "true");
  });

  it("combo shows options and editable accepts typing", async () => {
    const options = [{ export: "a", label: "Ankara" }, { export: "i", label: "İzmir" }];
    await fill([F(1, { name: "il", kind: { type: "combo", options, editable: false }, value: { choice: [] } }), F(2, { name: "diger", kind: { type: "combo", options, editable: true }, value: { choice: [] } })]);
    await userEvent.click(box("il"));
    expect(screen.getAllByRole("option").map((o) => o.textContent)).toEqual(["Ankara", "İzmir"]);
    await userEvent.click(screen.getByRole("option", { name: "İzmir" }));
    expect(setFieldMock).toHaveBeenLastCalledWith(1, 0, 1, { choice: ["i"] });
    await flush();
    await userEvent.click(box("diger"));
    expect(screen.getAllByRole("option")).toHaveLength(2);
    await userEvent.type(editor("diger"), "Bursa{Enter}");
    expect(setFieldMock).toHaveBeenLastCalledWith(1, 0, 2, { choice: ["Bursa"] });
  });

  it.each([{ key: "ArrowDown", altKey: true }, { key: "F4" }])("opens the editable combo and picks by keyboard (%o)", async (key) => {
    const options = [{ export: "a", label: "Ankara" }, { export: "i", label: "İzmir" }];
    await fill([F(1, { name: "il", kind: { type: "combo", options, editable: true }, value: { choice: [] } })]);
    await act(async () => box("il").focus());
    expect(screen.queryByRole("listbox")).toBeNull();
    fireEvent.keyDown(editor("il"), key);
    expect(screen.getByRole("listbox", { name: "il" })).toBeInTheDocument();
    fireEvent.keyDown(editor("il"), { key: "ArrowDown" });
    fireEvent.keyDown(editor("il"), { key: "Enter" });
    await flush();
    expect(setFieldMock).toHaveBeenCalledExactlyOnceWith(1, 0, 1, { choice: ["i"] });
    expect(box("il")).toHaveFocus();
    fireEvent.keyDown(box("il"), key);
    expect(screen.getByRole("combobox", { name: "il" })).toHaveAttribute("aria-controls", screen.getByRole("listbox", { name: "il" }).id);
  });

  it("keeps the editable combo list closed when Tab enters the field", async () => {
    const options = [{ export: "a", label: "Ankara" }];
    await fill([F(1, { name: "ad", tab: 0 }), F(2, { name: "il", tab: 1, kind: { type: "combo", options, editable: true }, value: { choice: [] } })]);
    await userEvent.click(box("ad"));
    await userEvent.tab();
    expect(screen.getByRole("combobox", { name: "il" })).toHaveFocus();
    expect(screen.queryByRole("listbox", { name: "il" })).toBeNull();
  });

  it.each(["keyboard", "mouse"])("reopens the editable combo on click after Escape closes a %s-opened list", async (method) => {
    const options = [{ export: "a", label: "Ankara" }];
    await fill([F(1, { name: "il", kind: { type: "combo", options, editable: true }, value: { choice: [] } })]);
    if (method === "keyboard") {
      await act(async () => box("il").focus());
      await userEvent.keyboard("{F4}");
    } else {
      await userEvent.click(box("il"));
    }
    const input = screen.getByRole("combobox", { name: "il" });
    expect(screen.getByRole("listbox", { name: "il" })).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("listbox", { name: "il" })).toBeNull();
    expect(input).toHaveFocus();
    await userEvent.click(input);
    expect(screen.getByRole("listbox", { name: "il" })).toBeInTheDocument();
  });

  it("opens the next editable combo when clicked while another list is open", async () => {
    const kind = { type: "combo", options: [{ export: "a", label: "Ankara" }], editable: true } satisfies FieldView["kind"];
    await fill([F(1, { name: "ilk", kind, value: { choice: [] } }), F(2, { name: "ikinci", kind, value: { choice: [] }, rect: { x: 10, y: 100, w: 100, h: 20 } })]);
    await userEvent.click(box("ilk"));
    expect(screen.getByRole("listbox", { name: "ilk" })).toBeInTheDocument();
    await userEvent.click(box("ikinci"));
    expect(screen.getByRole("combobox", { name: "ikinci" })).toHaveFocus();
    expect(screen.queryByRole("listbox", { name: "ilk" })).toBeNull();
    expect(screen.queryByRole("listbox", { name: "ikinci" })).toBeInTheDocument();
  });

  it("list multi-select with Ctrl", async () => {
    const options = [{ export: "a", label: "Alfa" }, { export: "b", label: "Beta" }, { export: "c", label: "Gama" }];
    await fill([F(1, { name: "liste", kind: { type: "list", options, multi: true }, value: { choice: [] }, rect: { x: 10, y: 10, w: 120, h: 60 } })]);
    await userEvent.click(box("liste")); // kapalı liste sayfanın kendi çizimini örtmez; açılınca seçenekler görünür
    expect(box("liste").querySelector(".ff-choice")).not.toBeNull();
    await userEvent.click(screen.getByRole("option", { name: "Beta" })); await flush();
    fireEvent.click(screen.getByRole("option", { name: "Gama" }), { ctrlKey: true }); await flush();
    expect(setFieldMock.mock.calls.map((c) => c[3])).toEqual([{ choice: ["b"] }, { choice: ["b", "c"] }]);
    fireEvent.click(screen.getByRole("option", { name: "Beta" }), { ctrlKey: true }); await flush();
    expect(setFieldMock).toHaveBeenLastCalledWith(1, 0, 1, { choice: ["c"] });
  });

  it("combo is operable from the keyboard (active option, Enter picks, Esc closes)", async () => {
    const options = [{ export: "x", label: "Bir" }, { export: "x", label: "İki" }, { export: "c", label: "Üç" }]; // aynı dışa aktarma değeri iki kez
    await fill([F(1, { name: "il", kind: { type: "combo", options, editable: false }, value: { choice: [] } })]);
    box("il").focus();
    await userEvent.keyboard("{Enter}");
    expect(box("il")).toHaveAttribute("aria-expanded", "true");
    const opt = (n: string) => screen.getByRole("option", { name: n });
    expect(box("il")).toHaveAttribute("aria-activedescendant", opt("Bir").id);
    await userEvent.keyboard("{ArrowDown}{ArrowDown}{ArrowDown}"); // sondan öteye geçmez
    expect(box("il")).toHaveAttribute("aria-activedescendant", opt("Üç").id);
    await userEvent.keyboard("{ArrowUp}");
    expect(opt("İki")).toHaveClass("active"); expect(opt("Bir")).not.toHaveClass("active");
    await userEvent.keyboard("{Home}"); expect(opt("Bir")).toHaveClass("active");
    await userEvent.keyboard("{End}"); expect(opt("Üç")).toHaveClass("active");
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("option")).toBeNull(); expect(setFieldMock).not.toHaveBeenCalled();
    await userEvent.keyboard("{ArrowDown}{ArrowDown}{Enter}"); // yeniden açılır, ikinci seçenek
    expect(setFieldMock).toHaveBeenLastCalledWith(1, 0, 1, { choice: ["x"] });
    expect(screen.queryByRole("option")).toBeNull();
  });

  it("multi list keyboard: Enter selects only the active option, Ctrl+Space toggles it", async () => {
    const options = [{ export: "a", label: "Alfa" }, { export: "b", label: "Beta" }, { export: "c", label: "Gama" }];
    await fill([F(1, { name: "liste", kind: { type: "list", options, multi: true }, value: { choice: [] }, rect: { x: 10, y: 10, w: 120, h: 60 } })]);
    box("liste").focus();
    await userEvent.keyboard("{Enter}{ArrowDown}{Enter}"); await flush();
    expect(setFieldMock).toHaveBeenLastCalledWith(1, 0, 1, { choice: ["b"] });
    expect(screen.getByRole("option", { name: "Beta" })).toHaveAttribute("aria-selected", "true"); // çok seçimli liste açık kalır
    await userEvent.keyboard("{ArrowDown}{Control>} {/Control}"); await flush();
    expect(setFieldMock).toHaveBeenLastCalledWith(1, 0, 1, { choice: ["b", "c"] });
    await userEvent.keyboard("{Control>} {/Control}"); await flush();
    expect(setFieldMock).toHaveBeenLastCalledWith(1, 0, 1, { choice: ["b"] });
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("option")).toBeNull();
  });

  it("failed write drops the guessed value from the pending overlay", async () => {
    const options = [{ export: "a", label: "Alfa" }, { export: "b", label: "Beta" }];
    const fl = (obj: number, name: string) => F(obj, { name, kind: { type: "combo", options, editable: false }, value: { choice: [] } });
    await fill([fl(1, "il"), fl(2, "diger")], [fl(3, "il")]);
    let release!: () => void;
    pageGate = new Promise<void>((r) => { release = r; }); // 2. sayfa yenilenmez: bekleyen değerler hemen bırakılmaz
    await userEvent.click(box("il")); await userEvent.click(screen.getByRole("option", { name: "Alfa" })); await flush();
    setFieldMock.mockRejectedValueOnce(new CoreError("corrupt"));
    await userEvent.click(box("diger")); await userEvent.click(screen.getByRole("option", { name: "Beta" })); await flush();
    await userEvent.click(box("diger"));
    expect(screen.getByRole("option", { name: "Beta" })).toHaveAttribute("aria-selected", "false");
    pageGate = null; release(); await flush();
  });

  it("readonly not editable", async () => {
    await fill([F(1, { readonly: true, value: { text: "sabit" } })]);
    const b = box(`f1 (${t("form.readonly")})`);
    expect(b).toBeInTheDocument();
    await userEvent.click(b);
    expect(document.querySelector(".ff-edit")).toBeNull();
    expect(setFieldMock).not.toHaveBeenCalled();
  });

  it("button and signature show tips and do nothing", async () => {
    await fill([F(1, { name: "gonder", kind: { type: "button" }, tab: 4294967295 }), F(2, { name: "imza", kind: { type: "signature" }, tab: 4294967295, rect: { x: 10, y: 100, w: 200, h: 50 } })]);
    await userEvent.hover(box(t("form.sigLabel")));
    expect(screen.getByRole("tooltip")).toHaveTextContent(t("form.sigTip"));
    expect(screen.getByText(t("form.sigHint"))).toBeInTheDocument();
    await userEvent.unhover(box(t("form.sigLabel")));
    await userEvent.hover(box("gonder"));
    expect(screen.getByRole("tooltip")).toHaveTextContent(t("form.buttonTip"));
    await userEvent.click(box("gonder")); await userEvent.click(box(t("form.sigLabel")));
    expect(document.querySelector(".ff-edit")).toBeNull();
    expect(setFieldMock).not.toHaveBeenCalled();
  });

  it("Tab and Shift+Tab follow tab order across pages", async () => {
    await fill([F(1, { name: "B", tab: 1 }), F(2, { name: "A", tab: 0 })], [F(3, { name: "C", tab: 0 })]);
    await userEvent.click(box("A"));
    expect(editor("A")).toHaveFocus();
    await userEvent.tab(); // A → B (sayfa içi tab sırası)
    expect(editor("B")).toHaveFocus();
    await userEvent.tab(); // sayfa sonu → 2. sayfanın ilk alanı
    await flush();
    expect(editor("C")).toHaveFocus();
    await userEvent.tab({ shift: true }); // geri: 1. sayfanın son alanı
    await flush();
    expect(editor("B")).toHaveFocus();
    await userEvent.tab({ shift: true });
    expect(editor("A")).toHaveFocus();
  });

  it("Esc ends editing then closes mode", async () => {
    await fill([F(1)]);
    await userEvent.click(box("f1"));
    await userEvent.type(editor("f1"), "yazı");
    await userEvent.keyboard("{Escape}");
    expect(setFieldMock).toHaveBeenCalledWith(1, 0, 1, { text: "yazı" }); // Esc yazılanı korur
    expect(document.querySelector(".ff-edit")).toBeNull();
    expect(bar()).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    expect(bar()).toBeNull();
  });

  it("undo after field change calls undo", async () => {
    await fill([F(1)]);
    await userEvent.click(box("f1"));
    await userEvent.type(editor("f1"), "x{Enter}"); await flush();
    expect(document.querySelector(".ff-edit")).toBeNull();
    await userEvent.keyboard("{Control>}z{/Control}");
    expect(undoPages).toHaveBeenCalledTimes(1);
  });

  it("skipped notice once per document", async () => {
    await fill([], [], true);
    await tick();
    expect(screen.queryByText(t("form.skipped"))).toBeInTheDocument();
    await tick();
    expect(screen.queryByText(t("form.skipped"))).toBeNull();
    await userEvent.click(within(bar()!).getByRole("button", { name: t("form.close") }));
    await userEvent.click(formBtn()); await flush(); await tick();
    expect(screen.queryByText(t("form.skipped"))).toBeNull();
  });
});


describe("form field layer, review round 2", () => {
  beforeEach(() => { ver = 0; setGate = null; pageFieldsMock.mockClear(); saveDocument.mockClear(); setFieldMock.mockClear(); });
  const two = (name = "ortak") => [F(1, { name, tab: 0 }), F(2, { name, tab: 1, rect: { x: 10, y: 100, w: 100, h: 20 } })];

  it("Tab keeps the committed value for the next widget of the same field", async () => {
    let release!: () => void;
    setGate = new Promise<void>((r) => { release = r; });
    await fill(two());
    await userEvent.click(byObj(1));
    await userEvent.type(editor("ortak"), "abc");
    await userEvent.tab(); // commit henüz dönmedi
    expect(editor("ortak").value).toBe("abc"); // ikinci düzenleyici eski değerle değil, işlenen değerle açılır
    await userEvent.keyboard("{Enter}");
    release(); await flush();
    expect(setFieldMock).toHaveBeenCalledTimes(1); // değişmeyen değer yeniden yazılmaz (eski değer geri yazılmaz)
    expect(setFieldMock).toHaveBeenCalledWith(1, 0, 1, { text: "abc" });
  });

  it("page keys change after an edit and layers refresh", async () => {
    await fill([F(1, { name: "ortak" })], [F(3, { name: "ortak" })]);
    await flush();
    const before = pageFieldsMock.mock.calls.filter((c) => c[1] === 1).length;
    await userEvent.click(byObj(1));
    await userEvent.type(editor("ortak"), "yeni{Enter}"); await flush(); await flush();
    expect(pageFieldsMock.mock.calls.filter((c) => c[1] === 1).length).toBeGreaterThan(before); // aynı adlı alanın sayfası yeni anahtarla yeniden okundu
    await userEvent.click(byObj(3));
    expect(editor("ortak").value).toBe("yeni");
  });

  it("radio grouping follows field names", async () => {
    const R = (obj: number, name: string, on: string, v: string | null = null) => F(obj, { name, kind: { type: "radio", on, noToggleOff: false, inUnison: false }, value: { toggle: v }, rect: { x: 10, y: 10 + 30 * obj, w: 16, h: 16 } });
    await fill([R(1, "g1", "A"), R(2, "g1", "B"), R(3, "g2", "A", "A"), R(4, "g2", "B")]);
    await userEvent.click(byObj(2)); await flush();
    expect(byObj(2)).toHaveAttribute("aria-checked", "true");
    expect(byObj(3)).toHaveAttribute("aria-checked", "true"); // öbür grup etkilenmez
    await userEvent.click(byObj(1)); await flush();
    expect(byObj(2)).toHaveAttribute("aria-checked", "false");
    expect(byObj(3)).toHaveAttribute("aria-checked", "true");
  });

  it("malformed comb MaxLen draws no cells", async () => {
    await fill([F(1, { kind: { ...TEXT, comb: true, maxLen: 2000000000 } }), F(2, { kind: { ...TEXT, comb: true, maxLen: 50 }, rect: { x: 10, y: 60, w: 30, h: 20 } })]);
    expect(document.querySelectorAll(".ff-comb-lines")).toHaveLength(0); // 1. aşırı büyük, 2. hücre 3 px'ten dar
    await userEvent.click(byObj(1));
    expect(editor("f1").tagName).toBe("INPUT");
    expect(document.querySelector(".ff-edit-comb")).toBeNull();
  });

  it("open editors take the mouse and multiline editor uses the PDF font size", async () => {
    const css = readFileSync(resolve(__dirname, "../styles/base.css"), "utf8");
    expect(css).toMatch(/\.ff-edit\{[^}]*pointer-events:auto/);
    expect(css).toMatch(/\.ff-edit input,\.ff-edit textarea\{[^}]*font:inherit/);
    await fill([F(1, { kind: { ...TEXT, multiline: true }, fontSize: 9, rect: { x: 10, y: 10, w: 200, h: 60 } })]);
    const k = parseFloat(byObj(1).closest<HTMLElement>(".page")!.style.width) / 595;
    await userEvent.click(byObj(1));
    expect(parseFloat(editor("f1").parentElement!.style.fontSize)).toBeCloseTo(9 * k);
  });

  it("read-only toggles ignore focus and keys", async () => {
    await fill([F(1, { name: "ro", readonly: true, kind: { type: "checkbox", on: "Evet" }, value: { toggle: null } })]);
    const b = byObj(1);
    b.focus();
    expect(document.activeElement).not.toBe(b);
    fireEvent.keyDown(b, { key: " " }); fireEvent.keyDown(b, { key: "Enter" });
    await userEvent.click(b);
    expect(setFieldMock).not.toHaveBeenCalled();
  });

  it("scrollClear keeps the target clear of the toolbar and the notice bar", () => {
    const sc = document.createElement("div"), bar = document.createElement("div"), nb = document.createElement("div"), el = document.createElement("div");
    sc.className = "canvas"; bar.className = "ann-stack"; nb.className = "nb"; sc.append(el); document.body.append(sc, bar, nb);
    let st = 0;
    Object.defineProperty(sc, "scrollTop", { get: () => st, set: (v) => { st = v; } });
    const rect = (top: number, bottom: number) => ({ top, bottom, left: 0, right: 1, width: 1, height: bottom - top, x: 0, y: top, toJSON() {} }) as DOMRect;
    sc.getBoundingClientRect = () => rect(0, 800); bar.getBoundingClientRect = () => rect(20, 100); nb.getBoundingClientRect = () => rect(740, 776);
    let y = 60; // alan kutusu içerikte y konumunda; görünür konum = y - scrollTop
    el.getBoundingClientRect = () => rect(y - st, y - st + 20);
    scrollClear(el);
    expect(y - st).toBeGreaterThanOrEqual(100); // çubuğun altında
    y = 790; st = 0; // alt bildirim çubuğunun altı
    scrollClear(el);
    expect(y - st + 20).toBeLessThanOrEqual(740);
    sc.remove(); bar.remove(); nb.remove();
  });

  it("Tab target is scrolled clear of the toolbar", async () => {
    await fill([F(1, { name: "A", tab: 0 }), F(2, { name: "B", tab: 1 })]);
    const sc = document.querySelector<HTMLElement>(".canvas")!, bar = document.querySelector<HTMLElement>(".ann-stack")!;
    let st = 0;
    Object.defineProperty(sc, "scrollTop", { get: () => st, set: (v) => { st = v; }, configurable: true });
    const rect = (top: number, bottom: number) => ({ top, bottom, left: 0, right: 1, width: 1, height: bottom - top, x: 0, y: top, toJSON() {} }) as DOMRect;
    sc.getBoundingClientRect = () => rect(0, 900); bar.getBoundingClientRect = () => rect(20, 100);
    const spy = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this === sc) return rect(0, 900);
      if (this === bar) return rect(20, 100);
      return this.classList.contains("ff-edit") ? rect(40 - st, 60 - st) : rect(0, 0);
    });
    await userEvent.click(byObj(1));
    await userEvent.tab();
    const top = editor("B").parentElement!.getBoundingClientRect().top;
    expect(top).toBeGreaterThanOrEqual(100);
    spy.mockRestore();
  });

  it("rapid Ctrl-clicks keep every list selection", async () => {
    const options = [{ export: "a", label: "Alfa" }, { export: "b", label: "Beta" }, { export: "c", label: "Gama" }];
    await fill([F(1, { name: "liste", kind: { type: "list", options, multi: true }, value: { choice: [] }, rect: { x: 10, y: 10, w: 120, h: 60 } })]);
    let release!: () => void;
    setGate = new Promise<void>((r) => { release = r; }); // çekirdek yanıtı gelmeden art arda tıklanır
    await userEvent.click(box("liste"));
    fireEvent.click(screen.getByRole("option", { name: "Alfa" }), { ctrlKey: true });
    fireEvent.click(screen.getByRole("option", { name: "Gama" }), { ctrlKey: true });
    fireEvent.click(screen.getByRole("option", { name: "Beta" }), { ctrlKey: true });
    expect(screen.getAllByRole("option").filter((o) => o.getAttribute("aria-selected") === "true").map((o) => o.textContent)).toEqual(["Alfa", "Beta", "Gama"]);
    setGate = null; release(); await flush(); await flush(); // bekleyen yazımlar bırakılır
  });

  it("editable combo opened and left keeps a valid empty export", async () => {
    const options = [{ export: "", label: "(yok)" }, { export: "x", label: "X" }];
    await fill([F(1, { name: "c", kind: { type: "combo", options, editable: true }, value: { choice: [""] } })]);
    await userEvent.click(box("c"));
    await userEvent.keyboard("{Enter}");
    expect(setFieldMock).not.toHaveBeenCalled();
  });

  it("selected option shows a checkmark and closed list does not cover the page", async () => {
    const options = [{ export: "a", label: "Ankara" }, { export: "i", label: "İzmir" }];
    await fill([F(1, { name: "il", kind: { type: "combo", options, editable: false }, value: { choice: ["i"] } })]);
    expect(document.querySelector(".ff-choice")).toBeNull();
    await userEvent.click(box("il"));
    expect(box("il")).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("option", { name: "İzmir" }).querySelector("svg")).not.toBeNull();
    expect(screen.getByRole("option", { name: "Ankara" }).querySelector("svg")).toBeNull();
  });

  it("maxLen counts Unicode characters like the core", async () => {
    await fill([F(1, { kind: { ...TEXT, maxLen: 3 } })]);
    await userEvent.click(byObj(1));
    expect(editor("f1")).not.toHaveAttribute("maxlength");
    await userEvent.paste("a😀b😀c");
    expect(editor("f1").value).toBe("a😀b");
    await userEvent.keyboard("{Enter}");
    expect(setFieldMock).toHaveBeenCalledWith(1, 0, 1, { text: "a😀b" });
  });

  it("Ctrl+S while a field editor is focused commits the field and saves", async () => {
    await fill([F(1)]);
    await userEvent.click(byObj(1));
    await userEvent.type(editor("f1"), "kayıt");
    await userEvent.keyboard("{Control>}s{/Control}");
    let n = 0; while (n < 60 && !screen.queryByText("Üzerine yaz")) { await tick(100); n++; }
     await userEvent.click(screen.getByText("Üzerine yaz")); await flush();
    expect(setFieldMock).toHaveBeenCalledWith(1, 0, 1, { text: "kayıt" });
    expect(saveDocument).toHaveBeenCalledWith(1, undefined);
    expect(setFieldMock.mock.invocationCallOrder[0]).toBeLessThan(saveDocument.mock.invocationCallOrder[0]);
  });
});


describe("form field layer, review round 3", () => {
  beforeEach(() => { ver = 0; setGate = null; pageFieldsMock.mockClear(); saveDocument.mockClear(); setFieldMock.mockClear(); });
  const rect = (left: number, top: number, right: number, bottom: number) => ({ top, bottom, left, right, width: right - left, height: bottom - top, x: left, y: top, toJSON() {} }) as DOMRect;

  it("cross-page Tab keeps the pending value of a shared field", async () => {
    let release!: () => void;
    setGate = new Promise<void>((r) => { release = r; });
    await fill([F(1, { name: "ortak" })], [F(3, { name: "ortak" })]);
    await userEvent.click(byObj(1));
    await userEvent.type(editor("ortak"), "abc");
    await userEvent.tab(); // sayfa sonu: 2. sayfanın aynı adlı alanı, ilk yazım dönmeden açılır
    await flush();
    expect(editor("ortak").value).toBe("abc");
    await userEvent.keyboard("{Enter}"); // dokunulmayan düzenleyici hiçbir şey yazmaz
    release(); await flush(); await flush();
    expect(setFieldMock).toHaveBeenCalledTimes(1);
    expect(setFieldMock).toHaveBeenCalledWith(1, 0, 1, { text: "abc" });
  });

  it("Ctrl+S waits for every queued write", async () => {
    const options = [{ export: "a", label: "Alfa" }, { export: "b", label: "Beta" }, { export: "c", label: "Gama" }];
    await fill([F(1, { name: "liste", kind: { type: "list", options, multi: true }, value: { choice: [] }, rect: { x: 10, y: 10, w: 120, h: 60 } })]);
    let release!: () => void;
    setGate = new Promise<void>((r) => { release = r; });
    await userEvent.click(box("liste"));
    fireEvent.click(screen.getByRole("option", { name: "Alfa" }), { ctrlKey: true });
    fireEvent.click(screen.getByRole("option", { name: "Beta" }), { ctrlKey: true });
    fireEvent.click(screen.getByRole("option", { name: "Gama" }), { ctrlKey: true });
    expect(needsSettle(1)).toBe(true); // yazımlar daha başlamadan Kaydet bekler
    await userEvent.keyboard("{Control>}s{/Control}");
    setGate = null; release();
    let n = 0;
    while (n < 80 && !screen.queryByText("Üzerine yaz")) { await tick(100); n++; }
    await userEvent.click(screen.getByText("Üzerine yaz")); await flush();
    expect(setFieldMock).toHaveBeenCalledTimes(3);
    expect(saveDocument).toHaveBeenCalledTimes(1);
    expect(Math.max(...setFieldMock.mock.invocationCallOrder)).toBeLessThan(saveDocument.mock.invocationCallOrder[0]);
  });

  it("scrollClear scrolls horizontally and ignores a toolbar that does not cover the field", () => {
    const sc = document.createElement("div"), bar = document.createElement("div"), el = document.createElement("div");
    sc.className = "canvas"; bar.className = "ann-stack"; sc.append(el); document.body.append(sc, bar);
    let st = 0, sl = 0, x = 1500, y = 30;
    Object.defineProperty(sc, "scrollTop", { get: () => st, set: (v) => { st = Math.max(0, v); } }); // tarayıcı gibi negatif kaydırma kırpılır
    Object.defineProperty(sc, "scrollLeft", { get: () => sl, set: (v) => { sl = Math.max(0, v); } });
    sc.getBoundingClientRect = () => rect(0, 0, 1000, 800); bar.getBoundingClientRect = () => rect(400, 20, 600, 100);
    el.getBoundingClientRect = () => rect(x - sl, y - st, x - sl + 100, y - st + 20);
    scrollClear(el);
    expect(x - sl + 100).toBeLessThanOrEqual(1000); // sağ kenarın ötesindeki alan yatayda görünür
    expect(x - sl).toBeGreaterThanOrEqual(0);
    x = 100; sl = 0; st = 500; y = 530; // çubuğun solunda: örtülmez, dikey kaydırma gerekmez
    scrollClear(el);
    expect(st).toBe(500);
    x = 450; y = 30; sl = 0; st = 0; // çubuğun altında kalan ama kaydırılamayan alan (sayfa 1'in en üstü): negatif kaydırma kırpılır, çökmez
    scrollClear(el);
    expect(st).toBe(0);
    sc.remove(); bar.remove();
  });
});


describe("form field layer, review round 4", () => {
  beforeEach(() => { ver = 0; setGate = null; pageFieldsMock.mockClear(); saveDocument.mockClear(); setFieldMock.mockClear(); undoPages.mockReset(); undoPages.mockResolvedValue(null); });
  const rect = (left: number, top: number, right: number, bottom: number) => ({ top, bottom, left, right, width: right - left, height: bottom - top, x: left, y: top, toJSON() {} }) as DOMRect;

  it("untouched editor follows the refreshed value and a typed draft is kept", () => {
    const f = F(1);
    const onDone = vi.fn();
    const props = { field: f, label: "f1", k: 1, maxLen: null, comb: false, multiline: false, password: false, onDone };
    const { rerender } = render(<FieldEditor {...props} initial="old" />);
    rerender(<FieldEditor {...props} initial="new" />); // sayfa yenilendi, kullanıcı yazmadı
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
    expect(onDone).toHaveBeenLastCalledWith("new", "enter", false);
    onDone.mockClear();
    const r2 = render(<FieldEditor {...props} initial="old" />);
    fireEvent.change(r2.getAllByRole("textbox").at(-1)!, { target: { value: "typed" } });
    r2.rerender(<FieldEditor {...props} initial="new" />);
    fireEvent.keyDown(r2.getAllByRole("textbox").at(-1)!, { key: "Enter" });
    expect(onDone).toHaveBeenLastCalledWith("typed", "enter", true);
  });

  it("picking from an editable combo after typing writes once", async () => {
    const options = [{ export: "a", label: "Ankara" }, { export: "b", label: "Bursa" }];
    await fill([F(1, { name: "c", kind: { type: "combo", options, editable: true }, value: { choice: [] } })]);
    await userEvent.click(byObj(1));
    await userEvent.type(editor("c"), "Bur");
    await userEvent.click(screen.getByRole("option", { name: "Ankara" }));
    await flush(); await flush();
    expect(setFieldMock).toHaveBeenCalledTimes(1);
    expect(setFieldMock).toHaveBeenCalledWith(1, 0, 1, { choice: ["a"] });
  });

  it("pending toggles are shared across pages", async () => {
    const C = (obj: number) => F(obj, { name: "kabul", kind: { type: "checkbox", on: "Evet" }, value: { toggle: null }, rect: { x: 10, y: 10, w: 16, h: 16 } });
    await fill([C(1)], [C(3)]);
    let release!: () => void;
    setGate = new Promise<void>((r) => { release = r; });
    await userEvent.click(byObj(1));
    await userEvent.click(byObj(3)); // ilk yazım dönmeden: bekleyen değer "Evet" görünür, ikinci tık kapatır
    setGate = null; release(); await flush(); await flush();
    expect(setFieldMock.mock.calls.map((c) => c[3])).toEqual([{ toggle: "Evet" }, { toggle: null }]);
  });

  it("Ctrl+Z waits for a pending field write", async () => {
    await fill([F(1, { kind: { type: "checkbox", on: "Evet" }, value: { toggle: null } })]);
    let release!: () => void;
    setGate = new Promise<void>((r) => { release = r; });
    await userEvent.click(byObj(1));
    await userEvent.keyboard("{Control>}z{/Control}");
    await flush();
    expect(undoPages).not.toHaveBeenCalled();
    setGate = null; release(); await flush(); await flush(); await flush();
    expect(undoPages).toHaveBeenCalledTimes(1);
    expect(setFieldMock.mock.invocationCallOrder[0]).toBeLessThan(undoPages.mock.invocationCallOrder[0]);
  });

  it("scrollClear checks the toolbar against the field's final horizontal position", () => {
    const sc = document.createElement("div"), bar = document.createElement("div"), el = document.createElement("div");
    sc.className = "canvas"; bar.className = "ann-stack"; sc.append(el); document.body.append(sc, bar);
    let st = 500, sl = 0;
    Object.defineProperty(sc, "scrollTop", { get: () => st, set: (v) => { st = Math.max(0, v); } });
    Object.defineProperty(sc, "scrollLeft", { get: () => sl, set: (v) => { sl = Math.max(0, v); } });
    sc.getBoundingClientRect = () => rect(0, 0, 1000, 800); bar.getBoundingClientRect = () => rect(850, 20, 1000, 100);
    el.getBoundingClientRect = () => rect(1500 - sl, 530 - st, 1600 - sl, 550 - st); // başta sağ dışında; yatay kaydırınca çubuğun altına gelir
    scrollClear(el);
    expect(1500 - sl).toBeLessThan(1000);
    expect(530 - st).toBeGreaterThanOrEqual(100);
    sc.remove(); bar.remove();
  });
});


describe("form field layer, review round 5", () => {
  beforeEach(() => { ver = 0; setGate = null; pageGate = null; pageFieldsMock.mockClear(); saveDocument.mockClear(); setFieldMock.mockClear(); undoPages.mockReset(); undoPages.mockResolvedValue(null); });
  const CB = (obj: number, name: string) => F(obj, { name, kind: { type: "checkbox", on: "Evet" }, value: { toggle: null }, rect: { x: 10, y: 10 + 30 * obj, w: 16, h: 16 } });

  it("title-bar Save waits for pending field writes", async () => {
    await fill([CB(1, "a"), CB(2, "b"), CB(3, "c")]);
    await userEvent.click(byObj(1)); await flush(); await flush(); // 1. yazım işlendi: sekme kirli
    await userEvent.click(document.querySelector('.tbk[aria-label="Kaydet"]')!); // ilk kayıt sorusu (tembel pencere) bir kez cevaplanır
    let n = 0;
    while (n < 80 && !screen.queryByText("Üzerine yaz")) { await tick(100); n++; }
    await userEvent.click(screen.getByText("Üzerine yaz")); await flush();
    expect(saveDocument).toHaveBeenCalledTimes(1);
    await userEvent.click(byObj(2)); await flush(); await flush(); // yeniden kirli
    let release!: () => void;
    setGate = new Promise<void>((r) => { release = r; });
    await userEvent.click(byObj(3)); // bekleyen yazım
    await userEvent.click(document.querySelector('.tbk[aria-label="Kaydet"]')!);
    await flush(); await flush();
    expect(saveDocument).toHaveBeenCalledTimes(1); // yazım bitmeden kayıt başlamaz
    setGate = null; release();
    await flush(); await flush(); await flush();
    expect(setFieldMock).toHaveBeenCalledTimes(3);
    expect(saveDocument).toHaveBeenCalledTimes(2);
    expect(setFieldMock.mock.invocationCallOrder[2]).toBeLessThan(saveDocument.mock.invocationCallOrder[1]);
  });

  it("Ctrl+Z undoes the document it was pressed in even after a tab switch", async () => {
    await fill([CB(1, "a")]);
    let release!: () => void;
    setGate = new Promise<void>((r) => { release = r; });
    await userEvent.click(byObj(1));
    await userEvent.keyboard("{Control>}z{/Control}");
    await open("b"); await flush(); // sekme B'ye geçildi
    setGate = null; release();
    await flush(); await flush(); await flush();
    expect(undoPages.mock.calls.map((c) => c[0])).toEqual([1]);
  });

  it("a shared list keeps its pending selection until every page has refreshed", async () => {
    const options = [{ export: "a", label: "Alfa" }, { export: "b", label: "Beta" }, { export: "c", label: "Gama" }];
    const L = (obj: number) => F(obj, { name: "liste", kind: { type: "list", options, multi: true }, value: { choice: ["a"] }, rect: { x: 10, y: 10, w: 120, h: 60 } });
    await fill([L(1)], [L(3)]);
    let release!: () => void;
    pageGate = new Promise<void>((r) => { release = r; }); // 2. sayfanın yenilenmesi geciker
    await userEvent.click(byObj(1));
    fireEvent.click(within(byObj(1)).getByRole("option", { name: "Beta" }), { ctrlKey: true });
    await flush(); await flush(); // yazım bitti; kuyruk boş, 2. sayfa henüz eski değerde
    await userEvent.click(byObj(3));
    fireEvent.click(within(byObj(3)).getByRole("option", { name: "Gama" }), { ctrlKey: true });
    await flush();
    expect(setFieldMock.mock.calls.map((c) => c[3])).toEqual([{ choice: ["a", "b"] }, { choice: ["a", "b", "c"] }]);
    pageGate = null; release(); await flush(); await flush();
  });
});


describe("form field layer, review round 6", () => {
  beforeEach(() => { ver = 0; setGate = null; pageGate = null; saveGate = null; pageFieldsMock.mockClear(); saveDocument.mockClear(); setFieldMock.mockClear(); undoPages.mockReset(); undoPages.mockResolvedValue(null); });

  it("undo drops the pending overlay of the document", async () => {
    const options = [{ export: "a", label: "Alfa" }, { export: "b", label: "Beta" }];
    const L = (obj: number) => F(obj, { name: "liste", kind: { type: "list", options, multi: true }, value: { choice: ["a"] }, rect: { x: 10, y: 10, w: 120, h: 60 } });
    await fill([L(1)], [L(3)]);
    let release!: () => void;
    pageGate = new Promise<void>((r) => { release = r; }); // 2. sayfa yenilenmedi: bekleyen değer tutuluyor
    await userEvent.click(byObj(1));
    fireEvent.click(within(byObj(1)).getByRole("option", { name: "Beta" }), { ctrlKey: true });
    await flush(); await flush();
    await userEvent.keyboard("{Control>}z{/Control}");
    await flush(); await flush();
    expect(undoPages).toHaveBeenCalledTimes(1);
    await userEvent.click(byObj(3));
    expect(within(byObj(3)).getByRole("option", { name: "Beta" })).toHaveAttribute("aria-selected", "false"); // geri alınan değer artık görünmez
    pageGate = null; release(); await flush(); await flush();
  });
});


describe("form field layer, review round 7", () => {
  beforeEach(() => { ver = 0; setGate = null; pageGate = null; saveGate = null; renumber = false; pageFieldsMock.mockClear(); saveDocument.mockClear(); setFieldMock.mockClear(); });
  const CB = (obj: number, name: string) => F(obj, { name, kind: { type: "checkbox", on: "Evet" }, value: { toggle: null }, rect: { x: 10, y: 10 + 30 * obj, w: 16, h: 16 } });
  const saveBtn = () => document.querySelector('.tbk[aria-label="Kaydet"]')!;

  it("fields are locked while a save runs and use the refreshed object numbers afterwards", async () => {
    await fill([CB(1, "a"), F(2, { name: "t", rect: { x: 10, y: 100, w: 100, h: 20 } })]);
    await userEvent.click(byObj(1)); await flush(); await flush(); // sekme kirli
    expect(setFieldMock).toHaveBeenCalledTimes(1);
    let release!: () => void;
    saveGate = new Promise<void>((r) => { release = r; });
    renumber = true;
    await userEvent.click(saveBtn());
    let n = 0;
    while (n < 80 && !screen.queryByText("Üzerine yaz")) { await tick(100); n++; }
    await userEvent.click(screen.getByText("Üzerine yaz")); await flush();
    expect(saveDocument).toHaveBeenCalledTimes(1); // kayıt sürüyor
    expect(document.querySelector(".fieldlayer")).toHaveClass("locked");
    await userEvent.click(byObj(2)); // metin alanı: düzenleyici açılmaz
    await userEvent.click(byObj(1)); // onay kutusu: yazım yok
    expect(byObj(1)).toHaveAttribute("tabindex", "-1"); expect(byObj(2)).toHaveAttribute("tabindex", "-1"); // kilitliyken yerel odak da yok
    expect(document.activeElement).not.toBe(byObj(1)); expect(document.activeElement).not.toBe(byObj(2));
    expect(document.querySelector(".ff-edit")).toBeNull();
    expect(setFieldMock).toHaveBeenCalledTimes(1);
    saveGate = null; release();
    await flush(); await flush(); await flush();
    expect(document.querySelector(".fieldlayer")).not.toHaveClass("locked");
    expect(byObj(2)).toBeNull(); // eski nesil numarası artık yok; kayıt alanları yeniden numaraladı
    await userEvent.click(byObj(12));
    await userEvent.type(editor("t"), "yeni{Enter}");
    expect(setFieldMock).toHaveBeenLastCalledWith(1, 0, 12, { text: "yeni" });
  });
});


describe("form field layer, review round 8", () => {
  beforeEach(() => { ver = 0; setGate = null; pageGate = null; saveGate = null; renumber = false; pageFieldsMock.mockClear(); saveDocument.mockClear(); setFieldMock.mockClear(); setFieldExtra.mockClear(); });
  const CB = (obj: number, name: string) => F(obj, { name, kind: { type: "checkbox", on: "Evet" }, value: { toggle: null }, rect: { x: 10, y: 10 + 30 * obj, w: 16, h: 16 } });
  const saveBtn = () => document.querySelector('.tbk[aria-label="Kaydet"]')!;
  it("setField sends the field name and kind; a stale object number shows the error and re-reads the page", async () => {
    await fill([F(1, { name: "ad" })]);
    setFieldMock.mockRejectedValueOnce(new CoreError("field_not_found")); // çekirdek: numaradaki alan bu değil
    const reads = pageFieldsMock.mock.calls.filter((c) => c[1] === 0).length;
    await userEvent.click(byObj(1));
    await userEvent.type(editor("ad"), "x{Enter}"); await flush(); await flush();
    expect(setFieldExtra).toHaveBeenCalledWith("ad", "text");
    expect(await screen.findByText(t("error.internal"))).toBeInTheDocument();
    expect(pageFieldsMock.mock.calls.filter((c) => c[1] === 0).length).toBeGreaterThan(reads);
  });

  it("starting a save closes an open list and drops a pending Tab request", async () => {
    const options = [{ export: "a", label: "Ankara" }, { export: "i", label: "İzmir" }];
    let relPage!: () => void;
    pageGate = new Promise<void>((r) => { relPage = r; }); // 2. sayfanın alanları okunmaz: Tab isteği bekler
    give([F(1, { name: "ad", tab: 0 }), CB(2, "kutu"), F(3, { name: "il", kind: { type: "combo", options, editable: false }, value: { choice: [] }, tab: 2, rect: { x: 10, y: 150, w: 100, h: 20 } })], [F(4, { name: "ikinci" })]);
    await setup(); await userEvent.click(formBtn()); await flush();
    await userEvent.click(byObj(2)); await flush(); await flush(); // sekme kirli
    await userEvent.click(saveBtn()); // ilk kayıt sorusu bir kez cevaplanır; sonraki Ctrl+S doğrudan yazar (fare basışı olmaz)
    let n = 0;
    while (n < 80 && !screen.queryByText("Üzerine yaz")) { await tick(100); n++; }
    await userEvent.click(screen.getByText("Üzerine yaz")); await flush();
    expect(saveDocument).toHaveBeenCalledTimes(1);
    await userEvent.click(byObj(2)); await flush(); await flush(); // yeniden kirli
    await userEvent.click(byObj(3));
    expect(document.querySelector(".ff-choice")).not.toBeNull();
    byObj(3).focus(); fireEvent.keyDown(byObj(3), { key: "Tab" }); // 1. sayfanın son alanı: 2. sayfaya geçiş isteği bekler
    let release!: () => void;
    saveGate = new Promise<void>((r) => { release = r; });
    await userEvent.keyboard("{Control>}s{/Control}");
    await flush(); await flush(); await flush();
    expect(saveDocument).toHaveBeenCalledTimes(2);
    expect(document.querySelector(".fieldlayer")).toHaveClass("locked");
    expect(document.querySelector(".ff-choice")).toBeNull(); // açık liste kayıt başlarken kapandı
    await userEvent.click(byObj(3)); // kilitliyken liste açılmaz
    expect(document.querySelector(".ff-choice")).toBeNull();
    saveGate = null; release(); await flush(); await flush(); await flush();
    pageGate = null; relPage(); await flush(); await flush(); await flush(); // 2. sayfa şimdi okunur
    expect(document.querySelector(".ff-edit")).toBeNull(); // bekleyen Tab isteği yerine getirilmedi
  });
});

describe("form field layer, review round 9", () => {
  beforeEach(() => { ver = 0; setGate = null; pageGate = null; saveGate = null; renumber = false; pageFieldsMock.mockClear(); saveDocument.mockClear(); setFieldMock.mockClear(); });

  it("pasting into a full field inserts only what fits and keeps the rest", async () => {
    await fill([F(1, { kind: { ...TEXT, maxLen: 5 } })]);
    await userEvent.click(byObj(1));
    await userEvent.type(editor("f1"), "ABCDE");
    editor("f1").setSelectionRange(1, 1);
    await userEvent.paste("XY");
    expect(editor("f1").value).toBe("ABCDE"); // eski davranış: "AXYBC" (bütün sonuç kırpılıyordu)
    editor("f1").setSelectionRange(1, 3); // seçili 2 harfin yerine 3 harf: yalnız 2'si sığar
    await userEvent.paste("XYZ");
    expect(editor("f1").value).toBe("AXYDE");
  });

  it("focus stays on the field box after Enter so Tab continues in form order", async () => {
    await fill([F(1, { name: "A", tab: 0 }), F(2, { name: "B", tab: 1 })]);
    await userEvent.click(byObj(1));
    await userEvent.type(editor("A"), "x{Enter}");
    expect(document.querySelector(".ff-edit")).toBeNull();
    expect(document.activeElement).toBe(byObj(1)); // kutuda; düzenleyici yeniden açılmadı
    await userEvent.tab();
    expect(editor("B")).toHaveFocus();
  });
});


describe("form values in the save flow (Task 10)", () => {
  beforeEach(() => { ver = 0; setGate = null; setFieldMock.mockClear(); saveDocument.mockClear(); saveFlattenedMock.mockClear(); saveDialogMock.mockReset(); saveDialogMock.mockResolvedValue(null); });
  const saveBtn = () => document.querySelector<HTMLButtonElement>('.tbk[aria-label="Kaydet"]')!;

  it("field change makes the tab dirty", async () => {
    await fill([F(1)]);
    expect(saveBtn()).toHaveAttribute("aria-disabled", "true");
    await userEvent.click(byObj(1)); await userEvent.type(editor("f1"), "x"); await userEvent.keyboard("{Enter}"); await flush(); await flush();
    expect(saveBtn()).not.toHaveAttribute("aria-disabled", "true");
  });

  it("close asks to save after filling", async () => {
    await fill([F(1)]);
    await userEvent.click(byObj(1)); await userEvent.type(editor("f1"), "x"); await userEvent.keyboard("{Enter}"); await flush(); await flush();
    await userEvent.click(document.querySelector<HTMLElement>('.tab-close, [aria-label="Sekmeyi kapat"]')!); await flush();
    expect(await screen.findByRole("alertdialog", { name: "a.pdf kaydedilsin mi?" })).toBeInTheDocument();
  });

  it.each([true, false])("replays close after flatten and waits for save and recovery cleanup (during picker: %s)", async (duringPicker) => {
    give([F(1)]);
    await setup({ ...DEFAULT_SETTINGS, autoRecovery: true });
    await userEvent.click(formBtn());
    await userEvent.click(byObj(1));
    await userEvent.type(editor("f1"), "x{Enter}");
    await flush();
    nativeClose.mockClear(); destroyWindow.mockClear(); discardRecovery.mockClear();
    const requestClose = () => act(() => onCloseRequested({ preventDefault: () => {} }));
    let pick!: (p: string) => void, finishFlatten!: (r: { warnings: string[] }) => void, finishSave!: () => void, finishRecovery!: () => void;
    saveDialogMock.mockReturnValueOnce(new Promise((r) => { pick = r; }));
    saveFlattenedMock.mockReturnValueOnce(new Promise((r) => { finishFlatten = r; }));
    saveGate = new Promise<void>((r) => { finishSave = r; });
    discardRecovery.mockReturnValueOnce(new Promise<void>((r) => { finishRecovery = r; }));
    try {
      await userEvent.click(screen.getByRole("button", { name: t("form.flatten") }));
      expect(saveDialogMock).toHaveBeenCalledOnce();
      if (duringPicker) {
        requestClose();
        await flush();
        expect(screen.queryByRole("alertdialog")).toBeNull();
        expect(screen.queryByText(t("notice.closingAfterSave"))).toBeNull();
      }
      await act(async () => pick("sabit.pdf"));
      expect(saveFlattenedMock).toHaveBeenCalledOnce();
      expect(nativeClose).not.toHaveBeenCalled();
      if (!duringPicker) {
        requestClose();
        expect(screen.getByText(t("notice.closingAfterSave"))).toBeInTheDocument();
      }
      await act(async () => finishFlatten({ warnings: [] }));
      await flush();
      expect(nativeClose).toHaveBeenCalledOnce();
      requestClose();
      await userEvent.click(await screen.findByRole("button", { name: "Tümünü kaydet" }));
      expect(saveDocument).toHaveBeenCalledOnce();
      expect(discardRecovery).not.toHaveBeenCalled();
      await act(async () => finishSave());
      await flush();
      expect(discardRecovery).toHaveBeenCalledOnce();
      expect(destroyWindow).not.toHaveBeenCalled();
      await act(async () => finishRecovery());
      expect(destroyWindow).toHaveBeenCalledOnce();
    } finally {
      saveGate = null;
      finishSave();
      finishRecovery();
    }
  });

  it("flatten button saves through the dialog after pending field writes, then shows the notice", async () => {
    await fill([F(1)]);
    saveDialogMock.mockResolvedValue("D:/x/a (sabit).pdf");
    let release!: () => void;
    setGate = new Promise<void>((r) => { release = r; });
    await userEvent.click(byObj(1)); await userEvent.type(editor("f1"), "x"); await userEvent.keyboard("{Enter}"); await flush();
    await userEvent.click(screen.getByRole("button", { name: t("form.flatten") })); await flush(); await flush(); await flush();
    expect(saveFlattenedMock).not.toHaveBeenCalled(); // yazım tutuluyor
    setGate = null; release(); await flush(); await flush(); await flush();
    expect(setFieldMock.mock.invocationCallOrder[0]).toBeLessThan(saveFlattenedMock.mock.invocationCallOrder[0]);
    expect(saveFlattenedMock).toHaveBeenCalledWith(1, "D:/x/a (sabit).pdf");
    expect(saveDocument).not.toHaveBeenCalled();
    expect(screen.getByText("Sabitlenmiş form kaydedildi: a (sabit).pdf")).toBeInTheDocument();
    expect(saveBtn()).not.toHaveAttribute("aria-disabled", "true"); // sekme kirli kalır
  });
});
