import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { CoreError, type FileStamp, type MdOpen, type MdStatus } from "../api/core";
import { setLang, t } from "../i18n";
import { useMdWatch } from "../markdown/useMdWatch";
import { MdBackups } from "../recovery/mdBackups";
import { NoticeBar, type Notice } from "../shell/NoticeBar";
import { useTabs } from "../tabs/useTabs";

const mdSave = vi.fn<(...a: unknown[]) => Promise<FileStamp>>();
const mdOpen = vi.fn<(p: string, record?: boolean) => Promise<MdOpen>>();
const mdStatus = vi.fn<(p: string, s: FileStamp) => Promise<MdStatus>>();
const mdSavePdf = vi.fn<(...a: unknown[]) => Promise<unknown>>();
const mdRecoveryWrite = vi.fn(async (_a: unknown) => "bk1");
const mdRecoveryDiscard = vi.fn(async (_id: string) => {});
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  mdSave: (...a: unknown[]) => mdSave(...a), mdOpen: (p: string, ...r: boolean[]) => mdOpen(p, ...r), mdStatus: (p: string, s: FileStamp) => mdStatus(p, s), mdSavePdf: (...a: unknown[]) => mdSavePdf(...a),
  mdRecoveryWrite: (a: unknown) => mdRecoveryWrite(a), mdRecoveryDiscard: (id: string) => mdRecoveryDiscard(id),
}));
const saveDialog = vi.fn<(o: { defaultPath?: string; filters?: { name: string }[] }) => Promise<string | null>>();
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: (o: never) => saveDialog(o) }));

import { useSave } from "./useSave";

const P = "D:\\n\\a.md";
const st = (n: number): FileStamp => ({ size: n, mtimeMs: n });
const opened = (over: Partial<MdOpen> = {}): MdOpen => ({ path: P, fileName: "a.md", text: "# a", encoding: "utf8", lineEnding: "lf", stamp: st(1), ...over });

let api!: ReturnType<typeof useSave>;
let tabs!: ReturnType<typeof useTabs>;
const closeApp = vi.fn();
const shown: string[] = []; // gösterilen bütün bildirimler
const closeTab = vi.fn();
const openFile = vi.fn();
function Harness() {
  tabs = useTabs();
  const [notice, setNotice] = useState<Notice | null>(null);
  const [backups] = useState(() => new MdBackups((tabId, id) => tabs.dispatch({ type: "mdBackup", tabId, id })));
  const setN = (text: string | null, opts?: { kind?: "ok" | "error" | "info"; sticky?: boolean; action?: Notice["action"]; sub?: string[] }) => { if (text) shown.push(text); setNotice((last) => text === null ? null : { id: (last?.id ?? 0) + 1, text, kind: opts?.kind ?? "info", sticky: !!opts?.sticky, action: opts?.action, sub: opts?.sub }); };
  api = useSave({ get: tabs.get, dispatch: tabs.dispatch, setNotice: setN, closeTab: (id) => { closeTab(id); tabs.dispatch({ type: "close", tabId: id }); }, closeApp, openFile: (p) => openFile(p), mdBackups: backups, onHistoryCleared: () => {}, confirmRedact: async () => null });
  useMdWatch({ get: tabs.get, dispatch: tabs.dispatch, isSaving: (id) => api.isTabSaving(id), setNotice: setN, resolveConflict: (id, d) => api.resolveMdConflict(id, d) });
  return <div><div data-testid="notice"><NoticeBar notice={notice} onDismiss={() => setNotice(null)} /></div>{api.dialog}</div>;
}
const tab = (id = 1) => tabs.get().tabs.find((x) => x.id === id)!;
function setup(over: Partial<MdOpen> = {}, edit: string | null = "# b") {
  render(<Harness />);
  act(() => {
    tabs.dispatch({ type: "openStart", path: P, fileName: "a.md" });
    tabs.dispatch({ type: "mdOpened", tabId: 1, open: opened(over) });
    if (edit !== null) tabs.dispatch({ type: "mdEdited", tabId: 1, text: edit });
  });
}
const focus = () => act(async () => { window.dispatchEvent(new Event("focus")); await new Promise((r) => setTimeout(r, 0)); });
const notice = () => screen.getByTestId("notice").textContent;
const changed = () => new CoreError("changed_on_disk");

beforeEach(() => {
  setLang("tr");
  shown.length = 0;
  for (const m of [mdSave, mdOpen, mdStatus, mdSavePdf, mdRecoveryWrite, mdRecoveryDiscard, saveDialog, closeApp, closeTab, openFile]) m.mockReset();
  mdSave.mockImplementation(async () => st(2));
  mdOpen.mockImplementation(async () => opened({ text: "# disk", stamp: st(5) }));
  mdStatus.mockImplementation(async () => ({ status: "same", stamp: st(1) }));
  mdSavePdf.mockResolvedValue({ failedImages: 0, webImages: 0 });
  mdRecoveryWrite.mockResolvedValue("bk1"); mdRecoveryDiscard.mockResolvedValue();
});

describe("md save", () => {
  it("ctrl_s_saves_md_and_clears_dirty", async () => {
    setup();
    await act(async () => { await api.save(1, { onlyIfDirty: true }); });
    expect(mdSave).toHaveBeenCalledWith(P, "# b", "lf", false, st(1));
    expect(tab()).toMatchObject({ dirty: false, md: { savedText: "# b", stamp: st(2) } });
  });
  it("save_after_unseen_external_change_asks", async () => {
    setup();
    mdSave.mockRejectedValueOnce(changed());
    let done!: Promise<boolean>;
    await act(async () => { done = api.save(1); });
    expect(await screen.findByText(t("md.changedTitle"))).toBeInTheDocument();
    expect(mdSave).toHaveBeenCalledTimes(1); // dosyaya yazılmadı
    expect(tab().dirty).toBe(true);
    await act(async () => { await userEvent.keyboard("{Escape}"); await done; });
    expect(tab()).toMatchObject({ dirty: true, md: { text: "# b", conflict: true } });
    expect(mdSave).toHaveBeenCalledTimes(1);
  });
  it("keep_mine_then_save_overwrites", async () => {
    setup();
    mdSave.mockRejectedValueOnce(changed());
    mdStatus.mockResolvedValue({ status: "changed", stamp: st(5) }); // kartın gösterildiği andaki disk
    await act(async () => { void api.save(1); });
    await act(async () => { await userEvent.click(await screen.findByRole("button", { name: t("md.keepMine") })); });
    expect(mdSave).toHaveBeenCalledTimes(2);
    expect(mdSave.mock.calls[1][4]).toEqual(st(5)); // beklenen = görülen disk damgası
    expect(tab()).toMatchObject({ dirty: false, md: { conflict: false, stamp: st(2) } });
  });
  it("keep_mine_on_save_path_second_change_asks_again", async () => {
    setup();
    mdSave.mockRejectedValueOnce(changed());
    mdStatus.mockResolvedValue({ status: "changed", stamp: st(5) });
    mdSave.mockRejectedValueOnce(changed()); // kart ile yazma arasında yine değişti
    await act(async () => { void api.save(1); });
    await act(async () => { await userEvent.click(await screen.findByRole("button", { name: t("md.keepMine") })); });
    expect(mdSave).toHaveBeenCalledTimes(2);
    expect(await screen.findByText(t("md.changedTitle"))).toBeInTheDocument(); // kart yeniden
    expect(tab().dirty).toBe(true);
  });
  it("load_new_replaces_text", async () => {
    setup();
    mdSave.mockRejectedValueOnce(changed());
    await act(async () => { void api.save(1); });
    await act(async () => { await userEvent.click(await screen.findByRole("button", { name: t("md.loadNew") })); });
    expect(mdOpen).toHaveBeenLastCalledWith(P); // kullanıcının seçimi: belge son belgelerde başa geçer
    expect(tab()).toMatchObject({ dirty: false, md: { text: "# disk", stamp: st(5) } });
    expect(mdSave).toHaveBeenCalledTimes(1);
  });
  it("untitled_save_opens_picker", async () => {
    render(<Harness />);
    act(() => { tabs.dispatch({ type: "newHome" }); tabs.dispatch({ type: "mdNew", tabId: 1, fileName: "Adsız.md" }); tabs.dispatch({ type: "mdEdited", tabId: 1, text: "yeni" }); });
    saveDialog.mockResolvedValueOnce("D:\\n\\yeni.md");
    await act(async () => { await api.save(1); });
    expect(saveDialog).toHaveBeenCalledWith(expect.objectContaining({ defaultPath: "Adsız.md", filters: [{ name: t("dialog.mdFilter"), extensions: ["md"] }] }));
    expect(mdSave).toHaveBeenCalledWith("D:\\n\\yeni.md", "yeni", "lf", false, null);
    expect(tab()).toMatchObject({ path: "D:\\n\\yeni.md", fileName: "yeni.md", dirty: false });
    saveDialog.mockResolvedValueOnce(null);
    act(() => { tabs.dispatch({ type: "mdEdited", tabId: 1, text: "daha" }); });
    saveDialog.mockClear(); mdSave.mockClear();
    await act(async () => { await api.saveAs(1); });
    expect(saveDialog).toHaveBeenCalledTimes(1); expect(mdSave).not.toHaveBeenCalled(); // vazgeçildi
  });
  it("win1254_first_save_shows_utf8_notice", async () => {
    setup({ encoding: "win1254" });
    await act(async () => { await api.save(1); });
    expect(notice()).toContain(t("md.savedUtf8"));
    expect(mdSave.mock.calls[0][3]).toBe(false); // BOM yazılmaz
    act(() => { tabs.dispatch({ type: "mdEdited", tabId: 1, text: "# c" }); });
    await act(async () => { await api.save(1); }); // gerçekten ikinci kayıt
    expect(mdSave).toHaveBeenCalledTimes(2);
    expect(shown.filter((x) => x === t("md.savedUtf8"))).toHaveLength(1); // uyarı yalnız ilk kayıtta
  });
  it("utf8bom_is_written_with_bom", async () => {
    setup({ encoding: "utf8bom" });
    await act(async () => { await api.save(1); });
    expect(mdSave.mock.calls[0][3]).toBe(true);
    expect(notice()).not.toContain(t("md.savedUtf8"));
  });
  it("close_tab_asks_for_dirty_md", async () => {
    setup();
    let done!: Promise<void>;
    await act(async () => { done = api.requestCloseTab(1); });
    expect(screen.getByText(t("save.askTitle", { name: "a.md" }))).toBeInTheDocument();
    await act(async () => { await userEvent.click(screen.getByRole("button", { name: t("file.save") })); await done; });
    expect(mdSave).toHaveBeenCalledTimes(1);
    expect(closeTab).toHaveBeenCalledWith(1);
  });
  it("close_tab_dont_save_discards_recovery_copy_and_closes", async () => {
    setup();
    act(() => { tabs.dispatch({ type: "mdBackup", tabId: 1, id: "bk9" }); });
    let done!: Promise<void>;
    await act(async () => { done = api.requestCloseTab(1); });
    await act(async () => { await userEvent.click(screen.getByRole("button", { name: t("save.dontSave") })); await done; });
    expect(mdSave).not.toHaveBeenCalled();
    expect(mdRecoveryDiscard).toHaveBeenCalledWith("bk9");
    expect(closeTab).toHaveBeenCalledWith(1);
  });
  it("close_tab_clean_md_closes_without_asking", async () => {
    setup({}, null);
    await act(async () => { await api.requestCloseTab(1); });
    expect(closeTab).toHaveBeenCalledWith(1);
  });
  it("close_app_asks_for_dirty_md", async () => {
    setup();
    let done!: Promise<void>;
    await act(async () => { done = api.requestCloseApp(); });
    expect(screen.getByText(t("save.closeAppTitle", { count: 1 }))).toBeInTheDocument();
    expect(closeApp).not.toHaveBeenCalled();
    await act(async () => { await userEvent.click(screen.getByRole("button", { name: t("save.saveAll") })); await done; });
    expect(mdSave).toHaveBeenCalledTimes(1);
    expect(closeApp).toHaveBeenCalledTimes(1);
  });
  it("save_discards_recovery_copy_after_write_and_next_edit_opens_new_record", async () => {
    setup();
    act(() => { tabs.dispatch({ type: "mdBackup", tabId: 1, id: "bk1" }); });
    await act(async () => { await api.save(1); });
    expect(mdRecoveryDiscard).toHaveBeenCalledWith("bk1");
    expect(tab().md!.backupId).toBeNull();
  });
  it("save_pdf_shows_open_action", async () => {
    setup({}, null);
    saveDialog.mockResolvedValueOnce("D:\\n\\a.pdf");
    await act(async () => { await api.savePdf(1); });
    expect(saveDialog).toHaveBeenCalledWith(expect.objectContaining({ defaultPath: "D:\\n\\a.pdf" }));
    expect(mdSavePdf).toHaveBeenCalledWith("# a", P, "D:\\n\\a.pdf", "a4");
    expect(mdSave).not.toHaveBeenCalled();
    expect(notice()).toContain(t("udf.savedPdf"));
    await act(async () => { await userEvent.click(screen.getByRole("button", { name: t("udf.open") })); });
    expect(openFile).toHaveBeenCalledWith("D:\\n\\a.pdf");
    setLang("en"); saveDialog.mockResolvedValueOnce("D:\\n\\b.pdf");
    await act(async () => { await api.savePdf(1); });
    expect(mdSavePdf.mock.calls[1][3]).toBe("letter");
  });
});

describe("md external change loop", () => {
  it("md_status_loop_runs_without_pdf_tabs", async () => {
    vi.useFakeTimers();
    try {
      setup({}, null);
      await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
      expect(mdStatus).toHaveBeenCalledWith(P, st(1));
    } finally { vi.useRealTimers(); }
  });
  it("own_save_is_not_external", async () => {
    setup();
    await act(async () => { await api.save(1); });
    mdStatus.mockImplementation(async (_p, s) => ({ status: s.size === 2 ? "same" : "changed", stamp: st(2) })); // disk: kendi yazdığımız damga
    await focus();
    expect(mdStatus).toHaveBeenCalledWith(P, st(2));
    expect(tab()).toMatchObject({ dirty: false, md: { conflict: false, text: "# b" } });
    expect(mdOpen).not.toHaveBeenCalled();
    expect(screen.queryByText(t("md.changedTitle"))).toBeNull();
  });
  it("external_change_clean_reloads_silently", async () => {
    setup({}, null);
    mdStatus.mockResolvedValue({ status: "changed", stamp: st(5) });
    await focus();
    expect(tab().md).toMatchObject({ text: "# disk", stamp: st(5) });
    expect(mdOpen).toHaveBeenCalledWith(P, false); // son belgeler sırası değişmez
    expect(screen.queryByText(t("md.changedTitle"))).toBeNull();
  });
  it("external_change_dirty_asks", async () => {
    setup();
    mdStatus.mockResolvedValue({ status: "changed", stamp: st(5) });
    await focus();
    expect(screen.getByText(t("md.changedTitle"))).toBeInTheDocument();
    expect(tab().md).toMatchObject({ text: "# b", conflict: true }); // yazılan silinmedi
    expect(mdOpen).not.toHaveBeenCalled();
  });
  it("keep_mine_stops_repeating_card", async () => {
    setup();
    mdStatus.mockImplementation(async (_p, s) => (s.size === 5 ? { status: "same", stamp: st(5) } : { status: "changed", stamp: st(5) }));
    await focus();
    await act(async () => { await userEvent.click(screen.getByRole("button", { name: t("md.keepMine") })); });
    expect(tab().md).toMatchObject({ stamp: st(5), conflict: false, text: "# b" });
    await focus(); await focus();
    expect(screen.queryByText(t("md.changedTitle"))).toBeNull();
    mdSave.mockClear();
    await act(async () => { await api.save(1); });
    expect(mdSave.mock.calls[0][4]).toEqual(st(5));
  });
  it("second_external_change_after_keep_asks_again", async () => {
    setup();
    mdStatus.mockResolvedValue({ status: "changed", stamp: st(5) });
    await focus();
    await act(async () => { await userEvent.click(await screen.findByRole("button", { name: t("md.keepMine") })); });
    expect(tab().md!.stamp).toEqual(st(5));
    mdStatus.mockImplementation(async (_p, s) => (s.size === 8 ? { status: "same", stamp: st(8) } : { status: "changed", stamp: st(8) }));
    await focus();
    expect(await screen.findByText(t("md.changedTitle"))).toBeInTheDocument(); // yeni değişiklik: yeni kart
    expect(mdSave).not.toHaveBeenCalled();
  });
  it("recovered_md_changed_on_disk_asks_on_save", async () => {
    render(<Harness />);
    act(() => {
      tabs.dispatch({ type: "openStart", path: P, fileName: "a.md", recoveryId: "r1" });
      tabs.dispatch({ type: "mdRecovered", tabId: 1, rec: { original: P, fileName: "a.md", text: "kurtarilan", lineEnding: "lf", bom: false, stamp: st(1), external: "changed" }, disk: opened({ text: "disk", stamp: st(5) }) });
    });
    mdStatus.mockResolvedValue({ status: "changed", stamp: st(5) });
    await act(async () => { void api.save(1); });
    expect(await screen.findByText(t("md.changedTitle"))).toBeInTheDocument();
    expect(mdSave).not.toHaveBeenCalled(); // sormadan yazılmaz
    await act(async () => { await userEvent.click(screen.getByRole("button", { name: t("md.keepMine") })); });
    expect(mdSave).toHaveBeenCalledTimes(1);
  });
  it("conflict_card_names_the_file", async () => {
    setup();
    mdSave.mockRejectedValueOnce(changed());
    await act(async () => { void api.save(1); });
    expect(await screen.findByText("a.md")).toBeInTheDocument();
  });
  it("save_as_onto_another_open_tab_path_is_refused", async () => {
    setup();
    act(() => { tabs.dispatch({ type: "openStart", path: "D:\\n\\b.md", fileName: "b.md" }); tabs.dispatch({ type: "mdOpened", tabId: 2, open: opened({ path: "D:\\n\\b.md", fileName: "b.md" }) }); });
    saveDialog.mockResolvedValueOnce("d:/n/B.md");
    await act(async () => { await api.saveAs(1); });
    expect(mdSave).not.toHaveBeenCalled();
    expect(notice()).toContain(t("error.target_open"));
  });
  it("save_pdf_lists_failed_and_web_images", async () => {
    setup({}, null);
    mdSavePdf.mockResolvedValue({ failedImages: 2, webImages: 1 });
    saveDialog.mockResolvedValueOnce("D:\\n\\a.pdf");
    await act(async () => { await api.savePdf(1); });
    expect(notice()).toContain(t("convert.mdFailedImages", { n: 2 }));
    expect(notice()).toContain(t("convert.mdWebImages", { n: 1 }));
  });
  it("ctrl_s_on_empty_untitled_opens_picker", async () => {
    render(<Harness />);
    act(() => { tabs.dispatch({ type: "newHome" }); tabs.dispatch({ type: "mdNew", tabId: 1, fileName: "Adsız.md" }); });
    saveDialog.mockResolvedValueOnce(null);
    await act(async () => { await api.save(1, { onlyIfDirty: true }); });
    expect(saveDialog).toHaveBeenCalledTimes(1);
  });
  it("dismissed_card_does_not_reopen_every_check", async () => {
    setup();
    mdStatus.mockResolvedValue({ status: "changed", stamp: st(5) });
    await focus();
    await act(async () => { await userEvent.keyboard("{Escape}"); });
    await focus(); await focus();
    expect(screen.queryByText(t("md.changedTitle"))).toBeNull();
    expect(tab().md!.conflict).toBe(true);
  });
  it("status_reply_during_save_is_ignored", async () => {
    setup();
    let reply!: (r: MdStatus) => void;
    mdStatus.mockImplementationOnce(() => new Promise((r) => { reply = r; }));
    await focus(); // istek gitti, yanıt bekleniyor
    await act(async () => { await api.save(1); }); // arada kayıt oldu: damga 2
    await act(async () => { reply({ status: "changed", stamp: st(9) }); await new Promise((r) => setTimeout(r, 0)); });
    expect(screen.queryByText(t("md.changedTitle"))).toBeNull();
    expect(tab().md).toMatchObject({ conflict: false, text: "# b", stamp: st(2) });
    expect(mdOpen).not.toHaveBeenCalled();
  });
  it("missing_file_marks_dirty", async () => {
    setup({}, null);
    mdStatus.mockResolvedValue({ status: "missing", stamp: null });
    await focus();
    expect(tab()).toMatchObject({ dirty: true, md: { diskGone: true, text: "# a" } });
    expect(notice()).toContain(t("external.missing"));
    mdStatus.mockResolvedValue({ status: "changed", stamp: st(7) }); // dosya geri geldi, farklı: bugünkü "değişti" kuralları (kirli: soru)
    await focus();
    expect(screen.getByText(t("md.changedTitle"))).toBeInTheDocument();
    // Ctrl+S dosyayı aynı yola yeniden yazar
    await act(async () => { await userEvent.click(screen.getByRole("button", { name: t("md.keepMine") })); });
    expect(mdSave).toHaveBeenCalledTimes(0);
    mdSave.mockClear();
    await act(async () => { await api.save(1); });
    expect(mdSave).toHaveBeenCalledWith(P, "# a", "lf", false, st(7));
    expect(tab()).toMatchObject({ dirty: false, md: { diskGone: false } });
  });
});
