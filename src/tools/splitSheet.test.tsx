import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CoreError, DEFAULT_SETTINGS, type DocInfo, type Settings } from "../api/core";
import { setLang, t } from "../i18n";

const A4 = { widthPt: 595, heightPt: 842 };
const info = (n: number): DocInfo => ({ docId: 7, pageCount: n, pages: Array.from({ length: n }, () => A4), fileName: "rapor.pdf", resume: null, keys: [], renderKeys: [], signed: false, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true } });
const openWorkspace = vi.fn(async (_p: string, _pw?: string) => info(12));
const renderRef = vi.fn(() => new Promise<never>(() => {}));
const splitPdf = vi.fn(async (_id: number, _parts: number[][], _dir: string) => ({ written: ["rapor_1-3.pdf", "rapor_4-48.pdf"], failedAt: null as number | null, error: null as string | null, warnings: [] as string[] }));
const revealInFolder = vi.fn(async (_p: string) => {});
const closeDocument = vi.fn(async (_id: number) => {});
const dialogOpen = vi.fn();
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  openWorkspace: (p: string, pw?: string) => openWorkspace(p, pw),
  renderRef: () => renderRef(),
  splitPdf: (id: number, parts: number[][], dir: string) => splitPdf(id, parts, dir),
  revealInFolder: (p: string) => revealInFolder(p),
  closeDocument: (id: number) => closeDocument(id),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: (...a: unknown[]) => dialogOpen(...a) }));

import { SplitSheet } from "./SplitSheet";

const FIXED: Settings = { ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:\\Out" };
const onClose = vi.fn(), onNotice = vi.fn(), onBusy = vi.fn(), onResult = vi.fn();
const addRef: { current: ((paths: string[]) => void) | null } = { current: null };
const PATH = "C:\\docs\\rapor.pdf";
const btn = (name: string) => screen.getByRole("button", { name });
const mode = (k: "secili" | "her" | "aralik" | "n") => screen.getByRole("radio", { name: new RegExp(t(`split.mode.${k}`)) });
const sheet = (settings: Settings) => <SplitSheet settings={settings} addRef={addRef} hidden={false} onBusy={onBusy} onClose={onClose} onNotice={onNotice} onResult={onResult} />;
/** Dosya seçilir ve sayfalar gelene kadar beklenir. */
const show = async (settings: Settings = FIXED) => {
  const r = render(sheet(settings));
  dialogOpen.mockResolvedValueOnce(PATH);
  await userEvent.click(btn(t("split.pick")));
  await screen.findByRole("option", { name: t("split.page", { n: 12 }) }, { timeout: 5000 });
  return r;
};

beforeEach(() => {
  setLang("tr"); addRef.current = null;
  for (const m of [openWorkspace, splitPdf, revealInFolder, closeDocument, dialogOpen, onClose, onNotice, onBusy, onResult]) m.mockClear();
  splitPdf.mockImplementation(async () => ({ written: ["rapor_1-3.pdf", "rapor_4-48.pdf"], failedAt: null, error: null, warnings: [] }));
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});

afterEach(() => { vi.restoreAllMocks(); });

describe("SplitSheet", () => {
  it("the empty area is a button that opens the file picker; it is disabled while loading", async () => {
    render(sheet(FIXED));
    const area = btn(`${t("split.emptyTitle")} ${t("split.emptyHint")}`);
    expect(area).toBeEnabled();
    let release!: (d: DocInfo) => void;
    openWorkspace.mockImplementationOnce(() => new Promise<DocInfo>((r) => { release = r; }));
    dialogOpen.mockResolvedValueOnce(PATH);
    await userEvent.click(area);
    expect(dialogOpen).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(area).toBeDisabled());
    release({ pageCount: 12 } as DocInfo);
  });

  it("modes appear in the required order", async () => {
    await show();
    const names = screen.getAllByRole("radio").map((r) => r.textContent ?? "");
    const order = ["secili", "her", "aralik", "n"] as const;
    expect(names).toHaveLength(4);
    order.forEach((k, i) => expect(names[i]).toContain(t(`split.mode.${k}`)));
    expect(names[1]).toContain(t("split.mode.herHint"));
  });

  it("default mode is select", async () => {
    await show();
    expect(mode("secili")).toHaveAttribute("aria-checked", "true");
    expect(btn(t("split.run"))).toBeDisabled(); // seçili sayfa yok
    await userEvent.click(screen.getByRole("option", { name: t("split.page", { n: 5 }) }));
    expect(btn(t("split.run"))).toBeEnabled();
  });

  it("select mode sends the selected pages as one part", async () => {
    await show();
    for (const n of [12, 5, 6]) await userEvent.click(screen.getByRole("option", { name: t("split.page", { n }) }));
    expect(screen.getByText(t("split.previewCount", { count: 1 }))).toBeInTheDocument();
    expect(screen.getByText("rapor_5-6-12.pdf")).toBeInTheDocument();
    await userEvent.click(btn(t("split.run")));
    await waitFor(() => expect(splitPdf).toHaveBeenCalledWith(7, [[4, 5, 11]], "D:\\Out"));
  });

  it("range field shows placeholder example", async () => {
    await show();
    await userEvent.click(mode("aralik"));
    expect(screen.getByPlaceholderText(t("split.rangesPlaceholder"))).toBeInTheDocument();
    expect(t("split.rangesPlaceholder")).toBe("Örn. 1-3, 5, 8-12");
  });

  it("clicking between thumbnails adds a marker and updates the text", async () => {
    await show();
    await userEvent.click(mode("aralik"));
    await userEvent.click(screen.getByRole("button", { name: t("split.gap", { p: 3 }) }));
    await userEvent.click(screen.getByRole("button", { name: t("split.gap", { p: 10 }) }));
    expect(screen.getByLabelText(t("split.rangesAria"))).toHaveValue("1-3, 4-10, 11-12");
    expect(screen.getByText(t("split.previewCount", { count: 3 }))).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: t("split.gap", { p: 10 }) })); // işaret kalkar
    expect(screen.getByLabelText(t("split.rangesAria"))).toHaveValue("1-3, 4-12");
  });

  it("typed ranges drive the parts sent to the core", async () => {
    await show();
    await userEvent.click(mode("aralik"));
    await userEvent.type(screen.getByLabelText(t("split.rangesAria")), "1-3, 5, 12-");
    await userEvent.click(btn(t("split.run")));
    await waitFor(() => expect(splitPdf).toHaveBeenCalledWith(7, [[0, 1, 2], [4], [11]], "D:\\Out"));
  });

  it("invalid range shows which part is wrong and disables Böl", async () => {
    await show();
    await userEvent.click(mode("aralik"));
    expect(btn(t("split.run"))).toBeDisabled(); // boş aralık
    const field = screen.getByLabelText(t("split.rangesAria"));
    await userEvent.type(field, "1-3, 5-2");
    expect(screen.getByRole("alert")).toHaveTextContent(t("split.err.reversed", { at: "5-2" }));
    expect(field).toHaveAttribute("aria-invalid", "true");
    expect(btn(t("split.run"))).toBeDisabled();
    await userEvent.clear(field);
    await userEvent.type(field, "1-3, 13");
    expect(screen.getByRole("alert")).toHaveTextContent(t("split.err.outOfRange", { at: "13", pages: 12 }));
  });

  it("marker clicks keep excluded pages and typed order", async () => {
    await show();
    await userEvent.click(mode("aralik"));
    const field = screen.getByLabelText(t("split.rangesAria"));
    fireEvent.change(field, { target: { value: "1-3, 9-12" } });
    screen.getAllByRole("button", { name: /bölme işareti$/ }).forEach((g) => expect(g).toHaveAttribute("aria-pressed", "false")); // yazıda hiç işaret yok
    await userEvent.click(screen.getByRole("button", { name: t("split.gap", { p: 10 }) }));
    expect(field).toHaveValue("1-3, 9-10, 11-12");
    fireEvent.change(field, { target: { value: "9-12, 1-3" } });
    await userEvent.click(screen.getByRole("button", { name: t("split.gap", { p: 10 }) }));
    expect(field).toHaveValue("9-10, 11-12, 1-3");
  });

  it("merging follows the part that starts at the next page, and the cut follows the text", async () => {
    await show();
    await userEvent.click(mode("aralik"));
    const field = screen.getByLabelText(t("split.rangesAria"));
    fireEvent.change(field, { target: { value: "4-8, 9-12, 1-3" } });
    const gap = () => screen.getByRole("button", { name: t("split.gap", { p: 3 }) });
    expect(gap()).toHaveAttribute("aria-pressed", "true");
    await userEvent.click(gap());
    expect(field).toHaveValue("9-12, 1-8");
    expect(gap()).toHaveAttribute("aria-pressed", "false");
    await userEvent.click(gap());
    expect(field).toHaveValue("9-12, 1-3, 4-8");
    expect(gap()).toHaveAttribute("aria-pressed", "true");
  });

  it("gaps that cannot act are disabled and add no history step", async () => {
    await show();
    await userEvent.click(mode("aralik"));
    const field = screen.getByLabelText(t("split.rangesAria"));
    fireEvent.change(field, { target: { value: "1-3, 9-12" } });
    for (const p of [3, 5, 8]) { // parça sonu (sonraki sayfa dışarıda) ve dışarıda bırakılan sayfalar
      const g = screen.getByRole("button", { name: t("split.gap", { p }) });
      expect(g).toBeDisabled();
      expect(g).not.toHaveAttribute("title");
      await userEvent.click(g);
    }
    expect(screen.getByRole("button", { name: t("split.gap", { p: 10 }) })).toBeEnabled();
    await userEvent.click(btn(t("organize.undo"))); // tek adım: yazı
    expect(field).toHaveValue("");
    await userEvent.click(btn(t("organize.undo"))); // sıradaki adım kip değişimi: tıklamalar adım eklemedi
    expect(mode("secili")).toHaveAttribute("aria-checked", "true");
    expect(btn(t("organize.undo"))).toBeDisabled();
  });

  it("steps that change nothing are not recorded", async () => {
    await show();
    await userEvent.click(mode("secili")); // zaten bu kip
    await userEvent.click(btn(t("split.clear"))); // zaten boş
    expect(btn(t("organize.undo"))).toBeDisabled();
    await userEvent.click(btn(t("split.selectAll")));
    await userEvent.click(btn(t("split.selectAll"))); // zaten hepsi seçili
    await userEvent.click(btn(t("organize.undo")));
    expect(btn(t("organize.undo"))).toBeDisabled(); // tek adım vardı
    expect(screen.getByRole("option", { name: t("split.page", { n: 1 }) })).toHaveAttribute("aria-selected", "false");
  });

  it("Ctrl+Z is ignored while the password card is showing", async () => {
    openWorkspace.mockRejectedValueOnce(new CoreError("needs_password"));
    render(sheet(FIXED));
    dialogOpen.mockResolvedValueOnce(PATH);
    await userEvent.click(btn(t("split.pick")));
    await screen.findByLabelText(t("password.label"));
    const ev = new KeyboardEvent("keydown", { key: "z", ctrlKey: true, bubbles: true, cancelable: true });
    document.body.dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(false);
  });

  it("invalid range shows no tags or shading", async () => {
    await show();
    await userEvent.click(mode("aralik"));
    const field = screen.getByLabelText(t("split.rangesAria"));
    fireEvent.change(field, { target: { value: "1-3, 9-12" } });
    expect(screen.getAllByText(/^Dosya [0-9]$/)).toHaveLength(2);
    fireEvent.change(field, { target: { value: "1-3, 9-1" } });
    expect(screen.queryAllByText(/^Dosya [0-9]$/)).toHaveLength(0);
    expect(document.querySelector(".bs-g0, .bs-g1")).toBeNull();
    screen.getAllByRole("button", { name: /bölme işareti$/ }).forEach((g) => expect(g).toBeDisabled());
  });

  it("undo and redo restore mode, text and selection; Ctrl+Z is native inside fields", async () => {
    await show();
    await userEvent.click(screen.getByRole("option", { name: t("split.page", { n: 2 }) }));
    await userEvent.click(mode("aralik"));
    const field = screen.getByLabelText(t("split.rangesAria"));
    await userEvent.type(field, "1-3");
    await userEvent.keyboard("{Control>}z{/Control}"); // alanda: tarayıcıya bırakılır, adım geri alınmaz
    expect(mode("aralik")).toHaveAttribute("aria-checked", "true");
    await userEvent.click(btn(t("organize.undo"))); // yazı tek adım
    expect(field).toHaveValue("");
    await userEvent.click(btn(t("organize.undo")));
    expect(mode("secili")).toHaveAttribute("aria-checked", "true");
    await userEvent.keyboard("{Control>}z{/Control}");
    expect(screen.getByRole("option", { name: t("split.page", { n: 2 }) })).toHaveAttribute("aria-selected", "false");
    await userEvent.keyboard("{Control>}y{/Control}");
    expect(screen.getByRole("option", { name: t("split.page", { n: 2 }) })).toHaveAttribute("aria-selected", "true");
    expect(btn(t("organize.redo"))).toBeEnabled();
  });

  it("inputs and buttons are disabled while splitting", async () => {
    let done!: () => void;
    splitPdf.mockImplementationOnce(() => new Promise((res) => { done = () => res({ written: ["a.pdf"], failedAt: null, error: null, warnings: [] }); }));
    await show();
    await userEvent.click(mode("aralik"));
    await userEvent.type(screen.getByLabelText(t("split.rangesAria")), "1-3");
    await userEvent.click(btn(t("split.run")));
    await waitFor(() => expect(screen.getByLabelText(t("split.rangesAria"))).toBeDisabled());
    expect(btn(t("organize.undo"))).toBeDisabled();
    done();
    await waitFor(() => expect(onClose).toHaveBeenCalled());
  });

  it("a pending erasure in an open tab blocks splitting with the save-first notice", async () => {
    splitPdf.mockRejectedValueOnce(new CoreError("redact_pending"));
    await show();
    await userEvent.click(mode("her"));
    await userEvent.click(btn(t("split.run")));
    await waitFor(() => expect(onNotice).toHaveBeenCalledWith(t("redact.mergePending"), expect.anything()));
    expect(onClose).not.toHaveBeenCalled();
    expect(onResult).not.toHaveBeenCalled();
  });

  it("every N shows the split point count", async () => {
    await show();
    await userEvent.click(mode("n"));
    const field = screen.getByLabelText(t("split.everyAria"));
    fireEvent.change(field, { target: { value: "5" } });
    expect(screen.getByText(t("split.cutPoints", { count: 2 }))).toBeInTheDocument(); // 12 sayfa → 3 parça
    fireEvent.change(field, { target: { value: "" } });
    expect(btn(t("split.run"))).toBeDisabled();
    fireEvent.change(field, { target: { value: "0" } });
    expect(btn(t("split.run"))).toBeDisabled();
  });

  it("every page mode splits into single pages", async () => {
    await show();
    await userEvent.click(mode("her"));
    await userEvent.click(btn(t("split.run")));
    await waitFor(() => expect(splitPdf).toHaveBeenCalled());
    expect(splitPdf.mock.calls[0][1]).toHaveLength(12);
    expect(splitPdf.mock.calls[0][1][11]).toEqual([11]);
  });

  it("success calls onResult with dir, files and warnings, then closes the sheet", async () => {
    await show();
    await userEvent.click(mode("her"));
    await userEvent.click(btn(t("split.run")));
    await waitFor(() => expect(onResult).toHaveBeenCalled());
    expect(onResult).toHaveBeenCalledWith({ kind: "split", dir: "D:\\Out", files: ["rapor_1-3.pdf", "rapor_4-48.pdf"], warnings: [] });
    expect(onNotice).not.toHaveBeenCalled();
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(closeDocument).toHaveBeenCalledWith(7);
  });

  it("partial split failure shows a sticky error with Klasörü aç and no card", async () => {
    splitPdf.mockResolvedValueOnce({ written: ["rapor_1.pdf", "rapor_2.pdf"], failedAt: 2, error: "disk_full", warnings: ["tags_removed"] });
    await show();
    await userEvent.click(mode("her"));
    await userEvent.click(btn(t("split.run")));
    await waitFor(() => expect(onNotice).toHaveBeenCalled());
    expect(onNotice.mock.calls[0][0]).toBe(t("split.partial", { count: 2, k: 3, error: t("error.disk_full") }));
    expect(onNotice.mock.calls[0][1].kind).toBe("error");
    expect(onNotice.mock.calls[0][1].action.label).toBe(t("organize.revealFolder"));
    onNotice.mock.calls[0][1].action.run();
    expect(revealInFolder).toHaveBeenCalledWith("D:\\Out\\rapor_1.pdf");
    expect(onResult).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled(); // yarım kalan işte pencere açık kalır
    await waitFor(() => expect(btn(t("split.run"))).toBeEnabled());
  });

  it("does nothing when the folder picker is dismissed", async () => {
    await show({ ...DEFAULT_SETTINGS, outputMode: "ask" });
    await userEvent.click(mode("her"));
    dialogOpen.mockResolvedValueOnce(null);
    await userEvent.click(btn(t("split.run")));
    await waitFor(() => expect(dialogOpen).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(btn(t("split.run"))).toBeEnabled()); // işlem bitti
    expect(splitPdf).not.toHaveBeenCalled();
    expect(onNotice).not.toHaveBeenCalled();
  });

  it("password protected source asks for the password", async () => {
    openWorkspace.mockRejectedValueOnce(new CoreError("needs_password"));
    render(sheet(FIXED));
    dialogOpen.mockResolvedValueOnce(PATH);
    await userEvent.click(btn(t("split.pick")));
    await userEvent.type(await screen.findByLabelText(t("password.label")), "gizli{Enter}");
    await waitFor(() => expect(openWorkspace).toHaveBeenLastCalledWith(PATH, "gizli"));
    await screen.findByRole("option", { name: t("split.page", { n: 1 }) }, { timeout: 5000 });
  });

  it("releases the workspace on unmount and reports busy", async () => {
    const { unmount } = await show();
    unmount();
    expect(closeDocument).toHaveBeenCalledWith(7);
    expect(onBusy).toHaveBeenLastCalledWith(false);
  });
});
