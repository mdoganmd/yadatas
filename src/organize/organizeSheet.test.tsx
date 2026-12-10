import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CoreError, DEFAULT_SETTINGS, type DocInfo, type PageRef, type Settings } from "../api/core";
import { setLang, t } from "../i18n";

const applyPages = vi.fn(async (_id: number, _p: PageRef[]): Promise<DocInfo> => doc());
const addSource = vi.fn(async (_id: number, _path: string, _pw?: string) => ({ source: 1, pages: [{ widthPt: 595, heightPt: 842 }, { widthPt: 595, heightPt: 842 }], fileName: "x.pdf" }));
const bitmap = () => ({ width: 1, height: 1, downscaled: false, fontSubstituted: false, data: new ImageData(new Uint8ClampedArray(4), 1, 1) });
const renderRef = vi.fn((_id: number, _p: PageRef, _s: number) => new Promise<ReturnType<typeof bitmap>>(() => {})); // çizimler beklemede kalır: testler act dışı durum güncellemesi görmez
const extractPages = vi.fn(async (_id: number, _p: PageRef[], _dir: string) => ({ fileName: "out.pdf", warnings: [] as string[] }));
const dialogOpen = vi.fn();
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  applyPages: (id: number, p: PageRef[]) => applyPages(id, p),
  addSource: (id: number, path: string, pw?: string) => addSource(id, path, pw),
  renderRef: (id: number, p: PageRef, s: number) => renderRef(id, p, s),
  extractPages: (id: number, p: PageRef[], dir: string) => extractPages(id, p, dir),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: (...a: unknown[]) => dialogOpen(...a) }));

import { OrganizeSheet } from "./OrganizeSheet";

const doc = (n = 4, signed = false): DocInfo => ({
  docId: 1, pageCount: n, pages: Array.from({ length: n }, () => ({ widthPt: 595, heightPt: 842 })), fileName: "a.pdf", resume: null,
  keys: Array.from({ length: n }, (_, i) => `0:${i}:0`), renderKeys: Array.from({ length: n }, (_, i) => `0:${i}:0`), signed, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true },
});
const onApplied = vi.fn(), onClose = vi.fn(), onNotice = vi.fn(), onResult = vi.fn();
const show = (o: { doc?: DocInfo; settings?: Settings; notified?: Set<string> } = {}) =>
  render(<OrganizeSheet hidden={false} doc={o.doc ?? doc()} sourcePath={"C:\\docs\\a.pdf"} settings={o.settings ?? DEFAULT_SETTINGS} notified={o.notified ?? new Set()} onApplied={onApplied} onClose={onClose} onNotice={onNotice} onResult={onResult} />);
const cards = () => screen.getAllByRole("option");
const btn = (name: string) => screen.getByRole("button", { name });
/** Basar, eşiği aşıp `over` kartının üstüne sürükler; bırakma işlevini döndürür (jsdom'da yerleşim yok: kutular 0 genişlikli, x>0 sağ yarı, x<=0 sol yarıdır). */
const dragTo = (from: HTMLElement, over: HTMLElement, x = 60, upY = 0) => {
  document.elementFromPoint = () => over;
  fireEvent.pointerDown(from, { button: 0, pointerId: 1, clientX: 50, clientY: 0 });
  fireEvent.pointerMove(from, { pointerId: 1, clientX: x, clientY: 0 });
  return () => fireEvent.pointerUp(from, { pointerId: 1, clientX: x, clientY: upY });
};
const applied = () => applyPages.mock.calls[0][1].map((p) => `${p.page}:${p.rotation}`);

beforeEach(() => {
  setLang("tr");
  renderRef.mockReset().mockImplementation(() => new Promise(() => {}));
  for (const m of [applyPages, addSource, renderRef, extractPages, dialogOpen, onApplied, onClose, onNotice, onResult]) m.mockClear();
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});

describe("OrganizeSheet", () => {
  it("apply sends draft to applyPages and closes", async () => {
    show();
    await userEvent.click(cards()[1]);
    await userEvent.click(btn(t("organize.rotateRight")));
    await userEvent.click(btn(t("organize.apply")));
    expect(applyPages).toHaveBeenCalledTimes(1);
    expect(applyPages.mock.calls[0][0]).toBe(1);
    expect(applied()).toEqual(["0:0", "1:90", "2:0", "3:0"]);
    expect(onApplied).toHaveBeenCalledTimes(1);
    expect(onClose).toHaveBeenCalledTimes(1);
  });
  it("an unchanged draft closes without calling the core", async () => {
    show();
    await userEvent.click(btn(t("organize.apply")));
    expect(applyPages).not.toHaveBeenCalled();
    expect(onClose).toHaveBeenCalledTimes(1);
  });
  it("a failed apply keeps the sheet open with a notice", async () => {
    applyPages.mockRejectedValueOnce(new CoreError("invalid_pages"));
    show();
    await userEvent.click(cards()[0]);
    await userEvent.click(btn(t("organize.rotateLeft")));
    await userEvent.click(btn(t("organize.apply")));
    expect(onNotice).toHaveBeenCalledWith(t("error.internal"), { kind: "error" });
    expect(onClose).not.toHaveBeenCalled();
  });
  it("cancel discards", async () => {
    show();
    await userEvent.click(cards()[0]);
    await userEvent.click(btn(t("organize.delete")));
    await userEvent.click(btn(t("common.cancel")));
    expect(applyPages).not.toHaveBeenCalled();
    expect(onClose).toHaveBeenCalledTimes(1);
  });
  it("Escape closes without applying", async () => {
    show();
    await userEvent.click(cards()[0]);
    await userEvent.click(btn(t("organize.delete")));
    await userEvent.keyboard("{Escape}");
    expect(applyPages).not.toHaveBeenCalled();
    expect(onClose).toHaveBeenCalledTimes(1);
  });
  it.each([
    ["ask", null, "D:\\Picked", "D:\\Picked"],
    ["source", null, null, "C:\\docs"],
    ["fixed", "E:\\Fixed", null, "E:\\Fixed"],
  ] as const)("extract uses output folder setting (%s)", async (outputMode, outputDir, picked, want) => {
    dialogOpen.mockResolvedValue(picked);
    show({ settings: { ...DEFAULT_SETTINGS, outputMode, outputDir } });
    await userEvent.click(cards()[2]);
    await userEvent.click(btn(t("organize.extract")));
    expect(extractPages).toHaveBeenCalledTimes(1);
    expect(extractPages.mock.calls[0][2]).toBe(want);
    expect(extractPages.mock.calls[0][1].map((p) => p.page)).toEqual([2]);
    expect(dialogOpen).toHaveBeenCalledTimes(outputMode === "ask" ? 1 : 0);
    expect(onResult).toHaveBeenCalledWith({ kind: "extract", dir: want, files: ["out.pdf"], warnings: [] });
    expect(onNotice).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled(); // the draft stays
  });
  it("extract cancelled in the folder picker writes nothing and shows no notice", async () => {
    dialogOpen.mockResolvedValue(null);
    show();
    await userEvent.click(cards()[0]);
    await userEvent.click(btn(t("organize.extract")));
    expect(extractPages).not.toHaveBeenCalled();
    expect(onNotice).not.toHaveBeenCalled();
  });
  it("extract warnings are passed to the result card", async () => {
    extractPages.mockResolvedValueOnce({ fileName: "out.pdf", warnings: ["tags_removed"] });
    show({ settings: { ...DEFAULT_SETTINGS, outputMode: "source" } });
    await userEvent.click(cards()[0]);
    await userEvent.click(btn(t("organize.extract")));
    expect(onResult.mock.calls.at(-1)![0].warnings).toEqual(["tags_removed"]);
  });
  it("signed doc shows notice on first apply", async () => {
    const notified = new Set<string>();
    const { unmount } = show({ doc: doc(4, true), notified });
    await userEvent.click(cards()[0]);
    await userEvent.click(btn(t("organize.rotateLeft")));
    await userEvent.click(btn(t("organize.apply")));
    expect(onNotice).toHaveBeenCalledWith(t("notice.signedApply"));
    unmount(); onNotice.mockClear();
    show({ doc: doc(4, true), notified });
    await userEvent.click(cards()[0]);
    await userEvent.click(btn(t("organize.rotateLeft")));
    await userEvent.click(btn(t("organize.apply")));
    expect(onNotice).not.toHaveBeenCalled();
  });
  it("Delete and Ctrl+A shortcuts", async () => {
    show();
    await userEvent.keyboard("{Control>}a{/Control}");
    expect(cards().every((c) => c.getAttribute("aria-selected") === "true")).toBe(true);
    await userEvent.keyboard("{Delete}");
    expect(cards()).toHaveLength(4); // all pages cannot be deleted
    expect(onNotice).toHaveBeenCalledWith(t("organize.cannotDeleteAll"));
    await userEvent.click(cards()[1]);
    await userEvent.keyboard("{Delete}");
    expect(cards()).toHaveLength(3);
  });
  it("Delete does nothing while a dialog (result card) is open over the sheet", async () => {
    show();
    await userEvent.click(cards()[1]);
    const scrim = document.body.appendChild(document.createElement("div"));
    scrim.className = "dlg-scrim";
    const b = scrim.appendChild(document.createElement("button"));
    b.focus();
    await userEvent.keyboard("{Delete}");
    expect(cards()).toHaveLength(4);
    scrim.remove();
  });
  it("Ctrl+Z / Ctrl+Y step the draft, not the document", async () => {
    show();
    await userEvent.click(cards()[0]);
    await userEvent.keyboard("{Delete}");
    expect(cards()).toHaveLength(3);
    await userEvent.keyboard("{Control>}z{/Control}");
    expect(cards()).toHaveLength(4);
    await userEvent.keyboard("{Control>}y{/Control}");
    expect(cards()).toHaveLength(3);
    await userEvent.click(btn(t("organize.undo")));
    expect(cards()).toHaveLength(4);
  });
  it("the summary shows the page and selected counts", async () => {
    show();
    expect(screen.getByText(t("organize.pages", { count: 4 }), { exact: false })).toBeInTheDocument();
    await userEvent.click(cards()[0]);
    expect(screen.getByText(t("organize.selected", { count: 1 }))).toBeInTheDocument();
  });
  it("buttons sit where the mockup puts them", () => {
    show();
    const dlg = screen.getByRole("dialog");
    const header = dlg.querySelector("header")!, footer = screen.getByRole("toolbar");
    const groups = footer.querySelectorAll(".org-mfoot-grp");
    expect(within(groups[1] as HTMLElement).getByRole("button", { name: t("common.cancel") })).toBeInTheDocument();
    expect(within(groups[1] as HTMLElement).getByRole("button", { name: t("organize.apply") })).toBeInTheDocument();
    for (const k of ["rotateLeft", "rotateRight", "extract", "delete"] as const) expect(within(groups[0] as HTMLElement).getByRole("button", { name: t(`organize.${k}`) })).toBeInTheDocument();
    const acts = header.querySelector(".org-mhead-acts") as HTMLElement;
    for (const k of ["insert", "undo", "redo"] as const) expect(within(acts).getByRole("button", { name: t(`organize.${k}`) })).toBeInTheDocument();
    expect(within(header).getByRole("heading", { name: t("organize.title") })).toBeInTheDocument();
    expect(within(header).getByText(t("organize.draftNote"))).toBeInTheDocument();
  });
  it("dragging a page drops it at the marker and moves the whole selection", async () => {
    show();
    fireEvent.click(cards()[0]);
    fireEvent.click(cards()[1], { ctrlKey: true });
    dragTo(cards()[0], cards()[3])();
    fireEvent.click(btn(t("organize.apply")));
    await vi.waitFor(() => expect(applied()).toEqual(["2:0", "3:0", "0:0", "1:0"]));
  });
  it("pressing an unselected page and dragging selects it alone and moves it", async () => {
    show();
    fireEvent.click(cards()[0]);
    dragTo(cards()[2], cards()[0], 0)();
    expect(cards()[0]).toHaveAttribute("aria-selected", "true"); // taşınan sayfa şimdi 1.
    expect(cards()[1]).toHaveAttribute("aria-selected", "false");
    fireEvent.click(btn(t("organize.apply")));
    await vi.waitFor(() => expect(applied()).toEqual(["2:0", "0:0", "1:0", "3:0"]));
  });
  it("a move under the threshold is a click: selection behaves as usual and nothing moves", async () => {
    show();
    const up = dragTo(cards()[0], cards()[3], 53);
    up();
    fireEvent.click(cards()[0]);
    expect(document.querySelector(".is-floating")).toBeNull();
    expect(cards()[0]).toHaveAttribute("aria-selected", "true");
    expect(btn(t("organize.undo"))).toBeDisabled();
  });
  it("the click that follows a real drag does not change the selection", () => {
    show();
    fireEvent.click(cards()[1]);
    dragTo(cards()[1], cards()[3])();
    fireEvent.click(cards()[1]); // sürüklemeden sonra tarayıcının gönderdiği tıklama
    expect(cards()[3]).toHaveAttribute("aria-selected", "true"); // seçim hâlâ taşınan sayfada
  });
  it("Escape cancels a drag, release outside the window too", () => {
    show();
    const up = dragTo(cards()[0], cards()[3]);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(document.querySelector(".is-floating")).toBeNull();
    up();
    dragTo(cards()[0], cards()[3], 60, -5)();
    expect(btn(t("organize.undo"))).toBeDisabled();
    expect(onClose).not.toHaveBeenCalled();
  });
  it("thumbnails render by page content, so reordering does not re-render them", async () => {
    renderRef.mockImplementation(async () => bitmap());
    show();
    await act(async () => {});
    expect(renderRef).toHaveBeenCalledTimes(4);
    await userEvent.click(cards()[0]);
    await userEvent.click(btn(t("organize.rotateLeft"))); // only this page's key changed
    await act(async () => {});
    expect(renderRef).toHaveBeenCalledTimes(5);
  });
});

describe("OrganizeSheet fix round 1", () => {
  const order = () => applyPages.mock.calls[0][1].map((p) => p.page);
  it("Ctrl+Arrow / Home / End move the selection, each one undo step", async () => {
    show(); // 4 pages
    expect(screen.getByRole("listbox")).toHaveAttribute("aria-keyshortcuts", expect.stringContaining("Control+ArrowRight"));
    await userEvent.click(cards()[1]);
    await userEvent.keyboard("{Control>}{ArrowRight}{/Control}");
    await userEvent.keyboard("{Control>}{End}{/Control}");
    await userEvent.keyboard("{Control>}{ArrowLeft}{/Control}");
    await userEvent.keyboard("{Control>}{Home}{/Control}");
    await userEvent.click(btn(t("organize.apply")));
    expect(order()).toEqual([1, 0, 2, 3]);
    expect(applyPages).toHaveBeenCalledTimes(1);
  });
  it("keyboard moves are one history step each and no-ops at the edges", async () => {
    show();
    await userEvent.click(cards()[0]);
    await userEvent.keyboard("{Control>}{ArrowLeft}{/Control}"); // already first: no step
    expect(btn(t("organize.undo"))).toBeDisabled();
    await userEvent.keyboard("{Control>}{ArrowRight}{/Control}");
    await userEvent.keyboard("{Control>}{ArrowRight}{/Control}");
    await userEvent.keyboard("{Control>}z{/Control}");
    await userEvent.click(btn(t("organize.apply")));
    expect(order()).toEqual([1, 0, 2, 3]);
  });
  it("keyboard moves are ignored while the password card is open", async () => {
    dialogOpen.mockResolvedValue("C:\\x\\enc.pdf");
    addSource.mockRejectedValueOnce(new CoreError("needs_password"));
    show();
    await userEvent.click(cards()[0]);
    await userEvent.click(btn(t("organize.insert")));
    await screen.findByLabelText(t("password.label"));
    fireEvent.keyDown(document.body, { key: "Home", ctrlKey: true });
    fireEvent.keyDown(document.body, { key: "ArrowRight", ctrlKey: true });
    expect(btn(t("organize.undo"))).toBeDisabled();
  });
  it("dragging shows a floating card and removes it afterwards", () => {
    show();
    const up = dragTo(cards()[0], cards()[3]);
    const g = document.querySelector(".is-floating") as HTMLElement;
    expect(g).not.toBeNull();
    expect(document.body.contains(g)).toBe(true);
    up();
    expect(document.body.contains(g)).toBe(false);
  });
  it("the page number is below the card only, not on the thumbnail", () => {
    show();
    expect(document.querySelectorAll(".org-sheet .org-sheet-no")).toHaveLength(0);
    expect(document.querySelectorAll(".org-num")[2].textContent).toBe("3");
  });
  describe("viewport rendering", () => {
    const watchers: { el: Element; cb: (e: { isIntersecting: boolean }[]) => void }[] = [];
    beforeEach(() => {
      vi.stubGlobal("IntersectionObserver", class {
        cb: (e: { isIntersecting: boolean }[]) => void;
        constructor(cb: (e: { isIntersecting: boolean }[]) => void) { this.cb = cb; }
        observe(el: Element) { watchers.push({ el, cb: this.cb }); }
        disconnect() {}
      });
      watchers.length = 0;
    });
    afterEach(() => vi.unstubAllGlobals());
    it("cards outside the viewport do not render until they become visible", async () => {
      renderRef.mockImplementation(async () => bitmap());
      show();
      await act(async () => {});
      expect(renderRef).not.toHaveBeenCalled();
      expect(document.querySelectorAll(".org-sheet canvas")).toHaveLength(0);
      await act(async () => { watchers.slice(0, 2).forEach((w) => w.cb([{ isIntersecting: true }])); });
      expect(renderRef).toHaveBeenCalledTimes(2);
      expect(document.querySelectorAll(".org-sheet canvas")).toHaveLength(2);
      await act(async () => { watchers[0].cb([{ isIntersecting: false }]); });
      expect(document.querySelectorAll(".org-sheet canvas")).toHaveLength(1); // backing store released
    });
  });
  it("Escape inside the password card keeps the sheet open and closes only the card", async () => {
    dialogOpen.mockResolvedValue("C:\\x\\enc.pdf");
    addSource.mockRejectedValueOnce(new CoreError("needs_password"));
    show();
    await userEvent.click(btn(t("organize.insert")));
    await screen.findByLabelText(t("password.label"));
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByLabelText(t("password.label"))).toBeNull();
    expect(onClose).not.toHaveBeenCalled();
    // focus outside the card (document level) still only closes the card
    addSource.mockRejectedValueOnce(new CoreError("needs_password"));
    await userEvent.click(btn(t("organize.insert")));
    await screen.findByLabelText(t("password.label"));
    (document.activeElement as HTMLElement).blur();
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(screen.queryByLabelText(t("password.label"))).toBeNull();
    expect(onClose).not.toHaveBeenCalled();
  });
  it("the sheet body is inert while the password card is shown", async () => {
    dialogOpen.mockResolvedValue("C:\\x\\enc.pdf");
    addSource.mockRejectedValueOnce(new CoreError("needs_password"));
    show();
    await userEvent.click(btn(t("organize.insert")));
    await screen.findByLabelText(t("password.label"));
    expect(screen.getByRole("listbox").closest(".org-mbody")).toHaveAttribute("inert");
  });
  it("Cancel is disabled and Escape ignored while an apply is in flight", async () => {
    let done: (d: DocInfo) => void = () => {};
    applyPages.mockImplementationOnce(() => new Promise<DocInfo>((r) => { done = r; }));
    show();
    await userEvent.click(cards()[0]);
    await userEvent.click(btn(t("organize.rotateLeft")));
    await userEvent.click(btn(t("organize.apply")));
    expect(btn(t("common.cancel"))).toBeDisabled();
    await userEvent.keyboard("{Escape}");
    expect(onClose).not.toHaveBeenCalled();
    await act(async () => done(doc()));
    expect(onApplied).toHaveBeenCalledTimes(1);
    expect(onClose).toHaveBeenCalledTimes(1);
  });
  it("a double click on the add button opens one file picker", async () => {
    let finish: (p: string | null) => void = () => {};
    dialogOpen.mockImplementation(() => new Promise((r) => { finish = r; }));
    show();
    fireEvent.click(btn(t("organize.insert")));
    fireEvent.click(btn(t("organize.insert")));
    expect(dialogOpen).toHaveBeenCalledTimes(1);
    await act(async () => finish(null));
  });
  it("unknown core warning codes are passed through (the card filters them)", async () => {
    extractPages.mockResolvedValueOnce({ fileName: "out.pdf", warnings: ["tags_removed", "something_new"] });
    show({ settings: { ...DEFAULT_SETTINGS, outputMode: "source" } });
    await userEvent.click(cards()[0]);
    await userEvent.click(btn(t("organize.extract")));
    expect(onResult.mock.calls.at(-1)![0].warnings).toEqual(["tags_removed", "something_new"]); // the card filters unknown codes (resultCard)
  });
  it("reopening with already-rotated pages shows the right orientation and tags", async () => {
    // DocInfo.pages are as-displayed sizes: a page stored 595x842 and rotated 90 arrives as 842x595.
    const d: DocInfo = { ...doc(2), pages: [{ widthPt: 842, heightPt: 595 }, { widthPt: 842, heightPt: 595 }], keys: ["0:0:90", "0:1:0"], renderKeys: ["0:0:90", "0:1:0"] };
    show({ doc: d });
    const sheets = () => [...document.querySelectorAll<HTMLElement>(".org-sheet")];
    expect(sheets()[0].style.width).toBe("136px"); // landscape box
    expect(within(cards()[0]).getByText("90°")).toBeInTheDocument();
    expect(within(cards()[1]).getByText(t("organize.landscape"))).toBeInTheDocument();
    await userEvent.click(cards()[0]);
    await userEvent.click(btn(t("organize.rotateLeft"))); // 90 -> 0: back to the stored portrait shape
    expect(sheets()[0].style.width).toBe("96px");
    expect(within(cards()[0]).queryByText("90°")).toBeNull();
    expect(within(cards()[0]).queryByText(t("organize.landscape"))).toBeNull();
  });
  it("the drag clone is a plain decoration without check badge or interactive attributes, and is removed on unmount", () => {
    const { unmount } = show();
    fireEvent.click(cards()[0]); // selected card has a check badge
    dragTo(cards()[0], cards()[3]);
    const g = document.querySelector(".is-floating") as HTMLElement;
    expect(g.querySelector(".org-chk")).toBeNull();
    for (const a of ["role", "tabindex", "draggable", "aria-selected", "aria-label"]) expect(g.hasAttribute(a)).toBe(false);
    unmount();
    expect(document.querySelector(".is-floating")).toBeNull();
  });
  it("keyboard moves, Delete and draft undo do nothing while an apply is in flight", async () => {
    let done: (d: DocInfo) => void = () => {};
    applyPages.mockImplementationOnce(() => new Promise<DocInfo>((r) => { done = r; }));
    show();
    await userEvent.click(cards()[0]);
    await userEvent.click(btn(t("organize.rotateLeft")));
    await userEvent.click(btn(t("organize.apply")));
    await userEvent.keyboard("{Delete}");
    await userEvent.keyboard("{Control>}{End}{/Control}");
    await userEvent.keyboard("{Control>}z{/Control}");
    expect(cards()).toHaveLength(4);
    expect(applyPages.mock.calls[0][1].map((p) => `${p.page}:${p.rotation}`)).toEqual(["0:270", "1:0", "2:0", "3:0"]);
    expect(btn(t("organize.undo"))).not.toBeDisabled(); // draft untouched: the rotate step is still undoable, undo key did nothing
    await act(async () => done(doc()));
  });
});
