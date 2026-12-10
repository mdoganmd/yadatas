import { readFileSync } from "node:fs";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_SETTINGS, type DocInfo, type FormInfo, type MarkView } from "../api/core";
import { setLang, t } from "../i18n";
import { NOTICE_MS } from "../shell/NoticeBar";
import { Rail } from "../shell/Rail";
import { FormToolbar } from "./FormToolbar";
import { formatToday, initialFormState } from "./form";

let onOpenPath: () => void = () => {};
const mkDoc = (docId: number, fileName: string): DocInfo => ({ docId, pageCount: 2, pages: [{ widthPt: 595, heightPt: 842 }, { widthPt: 595, heightPt: 842 }], fileName, resume: null, keys: ["k0", "k1"], renderKeys: ["k0", "k1"], signed: false, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true } });
const takePendingPaths = vi.fn(async (): Promise<string[]> => []);
const formInfoMock = vi.fn(async (_id: number): Promise<FormInfo> => ({ hasFields: true, hasScripts: false, xfa: false }));
let canFillForms = true;
let marksList: MarkView[] = [];
let fileState: "same" | "changed" | "missing" = "same";
let renderGate: Promise<void> | null = null;
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  openDocument: async (p: string) => mkDoc(p === "b.pdf" ? 2 : 1, p),
  takePendingPaths: () => takePendingPaths(),
  takeStartupDocument: async () => null,
  listRecent: async () => [],
  closeDocument: async () => {},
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
  pageFields: async () => ({ fields: [], skipped: false }),
  documentProperties: async () => ({ fileName: "a.pdf", path: "D:\\x\\a.pdf", folder: "D:\\x", fileSize: 1, title: null, author: null, subject: null, keywords: null, creator: null, producer: null, created: null, modified: null, pdfVersion: "1.7", encrypted: false, signed: false, canPrint: true, canCopy: true, canAnnotate: true, canFillForms }),
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () => ({
    listen: async (name: string, cb: typeof onOpenPath) => { if (name === "open-path") onOpenPath = cb; return () => {}; },
  }),
}));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }) }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(), save: vi.fn(async () => null) }));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ setFullscreen: async () => {}, isFullscreen: async () => false, onResized: async () => () => {}, onCloseRequested: async () => () => {}, destroy: () => {}, minimize: () => {}, toggleMaximize: () => {}, close: () => {} }),
}));

import App from "../App";

const tick = (ms = NOTICE_MS + 100) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });
const open = async (name: string) => { takePendingPaths.mockResolvedValueOnce([`${name}.pdf`]); await act(async () => onOpenPath()); await flush(); };
const setup = async () => { render(<App initialSettings={DEFAULT_SETTINGS} />); await flush(); await open("a"); await flush(); };
const formBtn = () => screen.getByRole("button", { name: t("form.open") });
const markBtn = () => screen.getByRole("button", { name: t("mark.open") });
const bar = () => screen.queryByRole("toolbar", { name: t("form.toolbar") });
const markBar = () => screen.queryByRole("toolbar", { name: t("mark.toolbar") });

beforeEach(() => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  takePendingPaths.mockReset(); takePendingPaths.mockResolvedValue([]);
  formInfoMock.mockReset(); formInfoMock.mockResolvedValue({ hasFields: true, hasScripts: false, xfa: false });
  canFillForms = true; marksList = []; fileState = "same"; renderGate = null;
  vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(900);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); setLang("tr"); });

describe("form fill mode", () => {
  it("rail gets exactly one new button with tip", () => {
    const props = { fullscreen: false, onFullscreen: vi.fn(), zoom: 1, onZoom: vi.fn(), page: 1, pageCount: 2, onGoToPage: vi.fn(), onOpen: vi.fn(), disabled: false, canCenter: true, onCenter: vi.fn(), markOpen: false, onToggleMark: vi.fn(), formOpen: false, onToggleForm: vi.fn(), toolsOpen: false, onToggleTools: vi.fn(), onCloseTools: vi.fn(), pinned: [], onPin: vi.fn(), onTool: vi.fn(), onProperties: vi.fn(), propertiesDisabled: false };
    const { container } = render(<Rail {...props} />);
    const names = [...container.querySelectorAll<HTMLElement>("button.ib")].map((b) => b.getAttribute("aria-label"));
    expect(names).toEqual([t("rail.open"), t("rail.fullscreen"), t("rail.center"), t("book.mode"), t("mark.open"), t("form.open"), t("rail.zoomIn"), t("rail.zoomOut"), t("rail.tools")]);
    expect(screen.getByRole("button", { name: t("form.open") })).toHaveAttribute("data-tip", "Form doldur");
  });

  it("form mode and annotate toolbar are mutually exclusive", async () => {
    await setup();
    await userEvent.click(markBtn());
    expect(markBar()).toBeInTheDocument();
    await userEvent.click(formBtn());
    expect(bar()).toBeInTheDocument(); expect(markBar()).toBeNull();
    expect(markBtn()).toHaveAttribute("aria-pressed", "false"); expect(formBtn()).toHaveAttribute("aria-pressed", "true");
    await userEvent.click(markBtn());
    expect(markBar()).toBeInTheDocument(); expect(bar()).toBeNull();
  });

  it("toolbar matches mockup order and tips", () => {
    const onFlatten = vi.fn(), onChange = vi.fn();
    render(<FormToolbar s={initialFormState} onChange={onChange} onFlatten={onFlatten} onClose={vi.fn()} />);
    const tb = screen.getByRole("toolbar", { name: "Form doldurma araçları" });
    const today = formatToday("tr");
    expect(today).toMatch(/^\d{2}\.\d{2}\.\d{4}$/);
    expect(within(tb).getAllByRole("button").map((b) => [b.getAttribute("aria-label"), b.getAttribute("title")])).toEqual([
      ["Onay işareti (✓)", "Onay işareti (✓)"], ["Çarpı işareti (✗)", "Çarpı işareti (✗)"], [`Tarih (${today})`, `Tarih (${today})`],
      ["Metin kutusu", "Metin kutusu"], ["İmza", "İmza"], ["Formu sabitleyerek kaydet…", "Formu sabitleyerek kaydet…"], ["Kapat", "Kapat (Esc)"],
    ]);
    expect(tb.querySelectorAll(".ann-vsep")).toHaveLength(3);
    fireEvent.click(screen.getByRole("button", { name: "Formu sabitleyerek kaydet…" }));
    expect(onFlatten).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "Onay işareti (✓)" }));
    expect(onChange).toHaveBeenCalledWith({ tool: "check" });
    expect(formatToday("en", new Date(2026, 10, 20))).toBe("11/20/2026");
    expect(formatToday("tr", new Date(2026, 10, 20))).toBe("20.11.2026");
  });

  it("has-fields notice once per document", async () => {
    await setup();
    expect(await screen.findByText(t("form.hasFields"))).toBeInTheDocument();
    await act(async () => { vi.advanceTimersByTime(NOTICE_MS + 100); });
    expect(screen.queryByText(t("form.hasFields"))).toBeNull();
    await open("b"); await flush();
    await userEvent.click(screen.getAllByRole("tab")[0]); await flush(); // a'ya dönüş: yeniden bildirim yok
    expect(screen.queryByText(t("form.hasFields"))).toBeNull();
    expect(formInfoMock.mock.calls.filter(([id]) => id === 1)).toHaveLength(1);
  });

  it("no-fields notice when mode opens on plain doc", async () => {
    formInfoMock.mockResolvedValue({ hasFields: false, hasScripts: false, xfa: false });
    await setup();
    expect(screen.queryByText(t("form.hasFields"))).toBeNull();
    expect(screen.queryByText(t("form.noFields"))).toBeNull(); // mod açılmadan yok
    await userEvent.click(formBtn()); await flush();
    expect(screen.getByText(t("form.noFields"))).toBeInTheDocument();
  });

  it("scripts notice once", async () => {
    formInfoMock.mockResolvedValue({ hasFields: true, hasScripts: true, xfa: false });
    await setup();
    await userEvent.click(formBtn()); await flush();
    expect(screen.getByText(t("form.hasFields"))).toBeInTheDocument(); // sıra: önce ilk boyama uyarısı
    await tick();
    expect(screen.getByText(t("form.noScripts"))).toBeInTheDocument();
    await act(async () => { vi.advanceTimersByTime(NOTICE_MS + 100); }); // uyarı kendiliğinden silinir
    expect(screen.queryByText(t("form.noScripts"))).toBeNull();
    await userEvent.click(formBtn()); await userEvent.click(formBtn()); await flush();
    expect(screen.queryByText(t("form.noScripts"))).toBeNull();
  });

  it("no-permission notice but mode works", async () => {
    canFillForms = false;
    await setup();
    await userEvent.click(formBtn()); await tick();
    expect(screen.getByText(t("form.noPermission"))).toBeInTheDocument();
    expect(bar()).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: t("form.check") }));
    expect(screen.getByRole("button", { name: t("form.check") })).toHaveAttribute("aria-pressed", "true");
  });

  it("Esc order ends at closing mode and focuses rail button", async () => {
    await setup();
    await userEvent.click(formBtn());
    await userEvent.click(screen.getByRole("button", { name: t("form.textBox") }));
    expect(screen.getByRole("button", { name: t("form.textBox") })).toHaveAttribute("aria-pressed", "true");
    (document.activeElement as HTMLElement | null)?.blur();
    await userEvent.keyboard("{Escape}");
    expect(bar()).toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("form.textBox") })).toHaveAttribute("aria-pressed", "false");
    await userEvent.keyboard("{Escape}");
    expect(bar()).toBeNull();
    expect(formBtn()).toHaveFocus();
  });

  it("Esc closing the mode focuses the rail button even when focus was on another rail control", async () => {
    await setup();
    await userEvent.click(formBtn());
    screen.getByRole("button", { name: t("rail.zoomIn") }).focus();
    await userEvent.keyboard("{Escape}");
    expect(bar()).toBeNull();
    expect(formBtn()).toHaveFocus();
  });

  it("Esc inside a text field does not touch the mode", async () => {
    await setup();
    await userEvent.click(formBtn());
    await userEvent.click(screen.getByRole("button", { name: t("form.textBox") }));
    const inp = document.body.appendChild(document.createElement("input"));
    inp.focus();
    await userEvent.keyboard("{Escape}");
    expect(bar()).toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("form.textBox") })).toHaveAttribute("aria-pressed", "true");
    inp.remove();
  });

  it("selection controls follow the shown toolbar after switching from form Text box to Annotate", async () => {
    marksList = [{ id: 6, origin: { kind: "new" }, mark: { kind: "textBox", rect: { x: 100, y: 300, w: 200, h: 30 }, text: "Merhaba", font: "calibri", size: 14, bold: false, italic: false, color: [29, 34, 44], bake: false } }];
    await setup();
    await userEvent.click(formBtn());
    await userEvent.click(screen.getByRole("button", { name: t("form.textBox") }));
    await userEvent.click(markBtn()); await flush();
    const K = Math.round(595 * 4 / 3) / 595;
    const pg = document.querySelector(".page")!;
    await act(async () => { pg.dispatchEvent(Object.assign(new MouseEvent("pointerdown", { bubbles: true, cancelable: true, button: 0, clientX: 150 * K, clientY: 315 * K }), { pointerId: 1 })); });
    await act(async () => { window.dispatchEvent(Object.assign(new MouseEvent("pointerup", { bubbles: true, clientX: 150 * K, clientY: 315 * K }), { pointerId: 1 })); });
    await flush();
    const slot = document.querySelector(".mark-stage .ann-ctx-slot")!;
    expect(within(slot as HTMLElement).getByRole("button", { name: t("mark.delete") })).toBeInTheDocument();
  });

  it("find-bar overlap follows the shown toolbar after switching", async () => {
    await setup();
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
      const c = this.className?.toString() ?? "";
      const l = c.includes("marktoolbar") || c.includes("finder") ? 0 : 1000;
      return { left: l, right: l + 100, top: 0, bottom: 0, width: 100, height: 0, x: l, y: 0, toJSON() {} } as DOMRect;
    });
    await userEvent.keyboard("{Control>}f{/Control}"); await flush();
    await userEvent.click(markBtn()); await flush();
    expect(document.querySelector(".stage")).toHaveClass("mark-low"); // İşaretle çubuğu arama çubuğuyla çakışır
    await userEvent.click(formBtn()); await flush();
    expect(document.querySelector(".stage")).not.toHaveClass("mark-low"); // Form çubuğu çakışmaz
  });

  it("notices queue within one opening: permission, then no-fields, each once per document", async () => {
    canFillForms = false;
    formInfoMock.mockResolvedValue({ hasFields: false, hasScripts: false, xfa: false });
    await setup();
    await userEvent.click(formBtn()); await flush();
    expect(screen.getByText(t("form.noPermission"))).toBeInTheDocument();
    await act(async () => { await vi.advanceTimersByTimeAsync(NOTICE_MS + 100); });
    expect(screen.getByText(t("form.noFields"))).toBeInTheDocument();
    await act(async () => { await vi.advanceTimersByTimeAsync(NOTICE_MS + 100); });
    await userEvent.click(formBtn()); await userEvent.click(formBtn()); await flush();
    expect(screen.queryByText(t("form.noPermission"))).toBeNull();
    expect(screen.queryByText(t("form.noFields"))).toBeNull();
  });

  it("closing the last document closes form mode", async () => {
    await setup();
    await userEvent.click(formBtn());
    await userEvent.click(screen.getByRole("button", { name: t("form.check") }));
    await userEvent.keyboard("{Control>}w{/Control}"); await flush();
    await open("a"); await flush();
    expect(bar()).toBeNull();
    expect(formBtn()).toHaveAttribute("aria-pressed", "false");
    await userEvent.click(formBtn());
    expect(screen.getByRole("button", { name: t("form.check") })).toHaveAttribute("aria-pressed", "false");
  });

  it("switching document keeps form mode open, resets the tool and runs the new document's notices", async () => {
    formInfoMock.mockImplementation(async (id: number) => ({ hasFields: id === 1, hasScripts: false, xfa: false }));
    await setup();
    await userEvent.click(formBtn());
    await userEvent.click(screen.getByRole("button", { name: t("form.textBox") }));
    expect(screen.queryByText(t("form.noFields"))).toBeNull();
    await open("b"); await flush();
    expect(bar()).toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("form.textBox") })).toHaveAttribute("aria-pressed", "false");
    expect(document.querySelector(".marklayer")).toBeNull(); // yerleştirme yok
    expect(screen.getByText(t("form.noFields"))).toBeInTheDocument();
    await userEvent.click(screen.getAllByRole("tab")[0]); await flush();
    expect(bar()).toBeInTheDocument();
  });

  it("form notices share one queue: a queued notice is not replaced by the first-paint one and waits for the current to end", async () => {
    canFillForms = false;
    formInfoMock.mockResolvedValue({ hasFields: true, hasScripts: true, xfa: false });
    await setup();
    await userEvent.click(formBtn()); await flush();
    expect(screen.getByText(t("form.hasFields"))).toBeInTheDocument(); // yerine izin uyarısı geçmez
    await tick();
    expect(screen.getByText(t("form.noPermission"))).toBeInTheDocument();
    await tick();
    expect(screen.getByText(t("form.noScripts"))).toBeInTheDocument();
    await tick();
    expect(screen.queryByText(t("form.noScripts"))).toBeNull();
  });

  it("the queue does not advance while the current notice is paused by hover", async () => {
    canFillForms = false;
    formInfoMock.mockResolvedValue({ hasFields: true, hasScripts: true, xfa: false });
    await setup();
    await userEvent.click(formBtn()); await flush();
    await tick();
    const pill = screen.getByText(t("form.noPermission")).closest(".nb")!;
    fireEvent.mouseEnter(pill);
    await tick(3 * NOTICE_MS);
    expect(screen.getByText(t("form.noPermission"))).toBeInTheDocument();
    expect(screen.queryByText(t("form.noScripts"))).toBeNull();
    fireEvent.mouseLeave(pill);
    await tick();
    expect(screen.getByText(t("form.noScripts"))).toBeInTheDocument();
  });

  it("closing the last PDF while a Home tab is active closes form mode", async () => {
    await setup();
    await userEvent.click(formBtn());
    await userEvent.keyboard("{Control>}t{/Control}"); await flush();
    await userEvent.click(screen.getAllByRole("button", { name: "Sekmeyi kapat" })[0]); await flush();
    expect(screen.queryAllByRole("tab", { name: /a\.pdf/ })).toHaveLength(0);
    expect(formBtn()).toHaveAttribute("aria-pressed", "false");
    await open("b"); await flush();
    expect(bar()).toBeNull();
  });

  it("clicking the already selected Text box tool restarts it", async () => {
    await setup();
    await userEvent.click(formBtn());
    await userEvent.click(screen.getByRole("button", { name: t("form.textBox") }));
    const before = document.querySelector(".marklayer");
    expect(before).not.toBeNull();
    await userEvent.click(screen.getByRole("button", { name: t("form.textBox") }));
    expect(screen.getByRole("button", { name: t("form.textBox") })).toHaveAttribute("aria-pressed", "true");
    expect(document.querySelector(".marklayer")).not.toBe(before);
  });

  it("text box button opens the 2A text tool, check keeps the mark layer closed and Esc ends the stamp tool", async () => {
    await setup();
    await userEvent.click(formBtn());
    await userEvent.click(screen.getByRole("button", { name: t("form.textBox") }));
    expect(document.querySelector(".marklayer.tool-text")).not.toBeNull();
    await userEvent.click(screen.getByRole("button", { name: t("form.check") }));
    expect(document.querySelector(".marklayer")).toBeNull();
    expect(screen.getByRole("button", { name: t("form.check") })).toHaveAttribute("aria-pressed", "true");
    await userEvent.keyboard("{Escape}");
    expect(screen.getByRole("button", { name: t("form.check") })).toHaveAttribute("aria-pressed", "false");
    expect(bar()).not.toBeNull();
  });

  it("signature button opens the 2A signature dialog", async () => {
    await setup();
    await userEvent.click(formBtn());
    await userEvent.click(screen.getByRole("button", { name: t("form.signature") }));
    await flush();
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });

  it("a file-changed warning shows at once with its Reload button, replacing the current form notice", async () => {
    await setup();
    expect(await screen.findByText(t("form.hasFields"))).toBeInTheDocument();
    fileState = "changed";
    await tick(3000);
    expect(screen.getByText(/Bu dosya başka bir programda değiştirildi/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Yeniden yükle" })).toBeInTheDocument();
    expect(screen.queryByText(t("form.hasFields"))).toBeNull();
  });

  it("the interrupted form notice comes back after the file warning ends", async () => {
    await setup();
    expect(await screen.findByText(t("form.hasFields"))).toBeInTheDocument();
    fileState = "missing";
    await tick(3000);
    expect(screen.queryByText(t("form.hasFields"))).toBeNull();
    expect(screen.getByText(t("external.missing"))).toBeInTheDocument();
    fileState = "same";
    await tick(3000);
    expect(screen.queryByText(t("external.missing"))).toBeNull();
    expect(screen.getByText(t("form.hasFields"))).toBeInTheDocument();
    expect(formInfoMock).toHaveBeenCalledTimes(1); // yeniden okunmadı, sıradan döndü
  });

  it("reload does not announce fields before the replacement paints", async () => {
    await setup();
    expect(await screen.findByText(t("form.hasFields"))).toBeInTheDocument();
    await tick();
    fileState = "changed";
    await tick(3000);
    let release!: () => void;
    renderGate = new Promise<void>((r) => { release = r; });
    await userEvent.click(screen.getByRole("button", { name: "Yeniden yükle" })); await flush(); await flush();
    expect(screen.queryByText(t("form.hasFields"))).toBeNull();
    expect(formInfoMock).toHaveBeenCalledTimes(1);
    renderGate = null; release(); await flush(); await flush();
    expect(await screen.findByText(t("form.hasFields"))).toBeInTheDocument();
    expect(formInfoMock).toHaveBeenCalledTimes(2);
  });

  it("reload drops the cached form info and notices for that document", async () => {
    await setup();
    expect(await screen.findByText(t("form.hasFields"))).toBeInTheDocument();
    expect(formInfoMock).toHaveBeenCalledTimes(1);
    await act(async () => { vi.advanceTimersByTime(NOTICE_MS + 100); });
    fileState = "changed";
    await act(async () => { await vi.advanceTimersByTimeAsync(3000); });
    await userEvent.click(screen.getByRole("button", { name: "Yeniden yükle" })); await flush(); await flush();
    expect(formInfoMock).toHaveBeenCalledTimes(2);
    expect(await screen.findByText(t("form.hasFields"))).toBeInTheDocument();
  });

  // Çubuk transform ile ortalanırsa kesirli piksele oturur ve simgeler bulanık çizilir (K, 22 Kasım 2026 denemesi).
  it("the toolbar stack is centred without a transform so icons land on whole pixels", () => {
    const rule = readFileSync("src/styles/base.css", "utf8").split(/\r?\n/).find((l) => l.startsWith(".ann-stack{"))!;
    expect(rule).not.toMatch(/transform/);
    expect(rule).toMatch(/margin-inline:auto/);
    // Çubuk boyutları tam piksel olmalı (ölçekle çarpılmış kesirli aralık yok) ve simge çizgisi 18 px'te 1,5 px.
    const css = readFileSync("src/styles/base.css", "utf8");
    expect(css.split(/\r?\n/).filter((l) => /^\.(ann-|ctx-)/.test(l)).filter((l) => l.includes("--ann-scale"))).toEqual([]);
    expect(css).toMatch(/\.ann-tbtn \.ic\{[^}]*stroke-width:var\(--ann-stroke\)/);

  });
});
