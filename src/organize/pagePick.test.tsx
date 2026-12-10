import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CoreError, DEFAULT_SETTINGS, type DocInfo, type PageRef } from "../api/core";
import { setLang, t } from "../i18n";

const pagesOf = (n: number) => Array.from({ length: n }, () => ({ widthPt: 595, heightPt: 842 }));
const applyPages = vi.fn(async (_id: number, _p: PageRef[]): Promise<DocInfo> => doc());
const addSource = vi.fn(async (_id: number, _path: string, _pw?: string) => ({ source: 1, pages: pagesOf(5), fileName: "ek.pdf" }));
const renderRef = vi.fn((_id: number, _p: PageRef, _s: number) => new Promise<never>(() => {}));
const dialogOpen = vi.fn();
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  applyPages: (id: number, p: PageRef[]) => applyPages(id, p),
  addSource: (id: number, path: string, pw?: string) => addSource(id, path, pw),
  renderRef: (id: number, p: PageRef, s: number) => renderRef(id, p, s),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: (...a: unknown[]) => dialogOpen(...a) }));

import { OrganizeSheet } from "./OrganizeSheet";

const doc = (n = 4): DocInfo => ({
  docId: 1, pageCount: n, pages: pagesOf(n), fileName: "a.pdf", resume: null,
  keys: Array.from({ length: n }, (_, i) => `0:${i}:0`), renderKeys: Array.from({ length: n }, (_, i) => `0:${i}:0`), signed: false, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true },
});
const onApplied = vi.fn(), onClose = vi.fn(), onNotice = vi.fn();
const show = () => render(<OrganizeSheet hidden={false} doc={doc()} sourcePath={"C:\\docs\\a.pdf"} settings={DEFAULT_SETTINGS} notified={new Set()} onApplied={onApplied} onClose={onClose} onNotice={onNotice} onResult={vi.fn()} />);
const btn = (name: string) => screen.getByRole("button", { name });
const dlg = () => screen.getByRole("dialog", { name: t("pick.title") });
const pickCards = () => [...dlg().querySelectorAll<HTMLElement>('[role="option"]')];
const sheetCards = () => screen.getAllByRole("option").filter((c) => !dlg().contains(c));
const sheetCardsClosed = () => screen.getAllByRole("option");
const open = async () => { dialogOpen.mockResolvedValue("C:\\x\\ek.pdf"); await userEvent.click(btn(t("organize.insert"))); await screen.findByRole("dialog", { name: t("pick.title") }); };
const selected = () => pickCards().flatMap((c, i) => (c.getAttribute("aria-selected") === "true" ? [i] : []));
const noPicker = () => expect(screen.queryByRole("dialog", { name: t("pick.title") })).toBeNull();

beforeEach(() => {
  setLang("tr");
  renderRef.mockReset().mockImplementation(() => new Promise(() => {}));
  for (const m of [applyPages, addSource, dialogOpen, onApplied, onClose, onNotice]) m.mockClear();
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});

describe("page picker", () => {
  it("choosing a file opens the picker instead of inserting", async () => {
    show();
    await open();
    expect(pickCards()).toHaveLength(5);
    expect(sheetCards()).toHaveLength(4);
    expect(dlg()).toHaveTextContent("ek.pdf");
    expect(dlg()).toHaveTextContent(t("pick.pages", { count: 5 }));
  });
  it("nothing selected at start; add is disabled and reads Sayfaları ekle", async () => {
    show();
    await open();
    expect(selected()).toEqual([]);
    expect(dlg()).toHaveTextContent(t("pick.none"));
    expect(btn(t("pick.addNone"))).toBeDisabled();
  });
  it("a plain click toggles a page on and off; Shift+click selects a range", async () => {
    show();
    await open();
    const c = pickCards();
    await userEvent.click(c[1]);
    await userEvent.click(c[3]);
    expect(selected()).toEqual([1, 3]);
    await userEvent.click(c[1]);
    expect(selected()).toEqual([3]);
    fireEvent.click(c[0], { shiftKey: true });
    expect(selected()).toEqual([0, 1, 2, 3]);
    expect(dlg()).toHaveTextContent(t("pick.selected", { count: 4 }));
  });
  it("Space and Enter toggle the focused page", async () => {
    show();
    await open();
    const c = pickCards();
    c[2].focus();
    await userEvent.keyboard(" ");
    await userEvent.keyboard("{Enter}");
    expect(selected()).toEqual([]);
    await userEvent.keyboard("{Enter}");
    expect(selected()).toEqual([2]);
  });
  it("Tümünü seç becomes Seçimi kaldır when all are selected", async () => {
    show();
    await open();
    await userEvent.click(btn(t("pick.selectAll")));
    expect(selected()).toEqual([0, 1, 2, 3, 4]);
    expect(btn(t("pick.add", { count: 5 }))).toBeEnabled();
    await userEvent.click(btn(t("pick.clear")));
    expect(selected()).toEqual([]);
    fireEvent.keyDown(document.body, { key: "a", ctrlKey: true });
    expect(selected()).toEqual([0, 1, 2, 3, 4]);
  });
  it("add inserts chosen pages after the selected page and selects them", async () => {
    show();
    await userEvent.click(sheetCardsClosed()[1]);
    await open();
    const c = pickCards();
    await userEvent.click(c[0]);
    await userEvent.click(c[3]);
    await userEvent.click(btn(t("pick.add", { count: 2 })));
    noPicker();
    const cards = screen.getAllByRole("option");
    expect(cards).toHaveLength(6);
    expect(cards.map((x) => x.getAttribute("aria-selected"))).toEqual(["false", "false", "true", "true", "false", "false"]);
    await userEvent.click(btn(t("organize.apply")));
    expect(applyPages.mock.calls[0][1].map((p) => `${p.source}:${p.page}`)).toEqual(["0:0", "0:1", "1:0", "1:3", "0:2", "0:3"]);
  });
  it("cancel inserts nothing", async () => {
    show();
    await open();
    await userEvent.click(pickCards()[0]);
    await userEvent.click(btn(t("pick.cancel")));
    noPicker();
    expect(sheetCardsClosed()).toHaveLength(4);
  });
  it("encrypted file asks the password first, then opens the picker", async () => {
    dialogOpen.mockResolvedValue("C:\\x\\enc.pdf");
    addSource.mockRejectedValueOnce(new CoreError("needs_password")).mockRejectedValueOnce(new CoreError("wrong_password"));
    show();
    await userEvent.click(btn(t("organize.insert")));
    await userEvent.type(await screen.findByLabelText(t("password.label")), "nope{Enter}");
    expect(await screen.findByText(t("error.wrong_password"))).toBeInTheDocument();
    await userEvent.type(screen.getByLabelText(t("password.label")), "good{Enter}");
    await screen.findByRole("dialog", { name: t("pick.title") });
    expect(addSource).toHaveBeenLastCalledWith(1, "C:\\x\\enc.pdf", "good");
    expect(screen.queryByLabelText(t("password.label"))).toBeNull();
    expect(sheetCards()).toHaveLength(4);
  });
  it("corrupt file shows an error and no picker", async () => {
    dialogOpen.mockResolvedValue("C:\\x\\bad.pdf");
    addSource.mockRejectedValueOnce(new CoreError("corrupt"));
    show();
    await userEvent.click(btn(t("organize.insert")));
    await vi.waitFor(() => expect(onNotice).toHaveBeenCalled());
    expect(onNotice.mock.calls[0][1]).toEqual({ kind: "error" });
    noPicker();
  });
  it("Escape closes the picker but not the sheet", async () => {
    show();
    await open();
    await userEvent.keyboard("{Escape}");
    noPicker();
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole("dialog", { name: t("organize.title") })).toBeInTheDocument();
  });
  it("the sheet's shortcuts do not run while the picker is open", async () => {
    show();
    await userEvent.click(sheetCardsClosed()[0]);
    await open();
    fireEvent.keyDown(document.body, { key: "Delete" });
    fireEvent.keyDown(document.body, { key: "z", ctrlKey: true });
    expect(sheetCards()).toHaveLength(4);
    expect(btn(t("organize.undo"))).toBeDisabled();
  });
  describe("viewport", () => {
    beforeEach(() => {
      let seen = 0;
      vi.stubGlobal("IntersectionObserver", class {
        constructor(private cb: (e: { isIntersecting: boolean }[]) => void) {}
        observe() { if (seen++ < 24) this.cb([{ isIntersecting: true }]); } // yalnız ilk 24 kart görünür sayılır
        disconnect() {}
      });
    });
    afterEach(() => vi.unstubAllGlobals());
    it("only visible thumbnails are rendered", async () => {
      addSource.mockResolvedValueOnce({ source: 1, pages: pagesOf(300), fileName: "buyuk.pdf" });
      show();
      await act(async () => {});
      await open();
      await act(async () => {});
      expect(pickCards()).toHaveLength(300);
      expect(renderRef.mock.calls.length).toBeGreaterThan(0);
      expect(renderRef.mock.calls.length).toBeLessThan(300);
    });
  });
});
