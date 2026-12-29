import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { CoreError, type DocInfo, type SaveResult } from "../api/core";
import { setLang, t } from "../i18n";
import { Dialog } from "../shell/Dialog";
import { NoticeBar, type Notice } from "../shell/NoticeBar";
import { useTabs } from "../tabs/useTabs";
import { epochOf, registerFlush, SETTLE_LIMIT_MS, trackEdit, withEdit } from "../viewer/editEpoch";

const saveDocument = vi.fn<typeof import("../api/core").saveDocument>();
const saveFlattened = vi.fn<(id: number, path: string, cleanMetadata: boolean) => Promise<{ warnings: string[] }>>();
const saveUdfPdf = vi.fn<(id: number, path: string) => Promise<void>>();
const openFile = vi.fn<(path: string) => void>();
vi.mock("../api/core", async (orig) => ({ ...(await orig<typeof import("../api/core")>()), saveUdfPdf: (id: number, path: string) => saveUdfPdf(id, path), saveDocument: (...args: Parameters<typeof saveDocument>) => saveDocument(...args), saveFlattened: (id: number, path: string, cleanMetadata = false) => saveFlattened(id, path, cleanMetadata) }));
const saveDialog = vi.fn<(o: unknown) => Promise<string | null>>();
vi.mock("@tauri-apps/plugin-dialog", () => ({ save: (o: unknown) => saveDialog(o) }));

import { useSave } from "./useSave";

const mk = (docId: number, fileName: string, signed = false): DocInfo => ({ docId, pageCount: 1, pages: [{ widthPt: 1, heightPt: 1 }], fileName, resume: null, keys: ["k0"], renderKeys: ["k0"], signed, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true } });
const ok = (doc: DocInfo, over: Partial<SaveResult> = {}): SaveResult => ({ doc, historyCleared: false, warnings: [], redactionVerified: false, ...over });

let api!: ReturnType<typeof useSave>;
let tabs!: ReturnType<typeof useTabs>;
const closeApp = vi.fn();
const confirmRedact = vi.fn<(id: number) => Promise<{ cleanMetadata: boolean; release(): void } | null>>();
const historyCleared = vi.fn();
function Harness() {
  tabs = useTabs();
  const [notice, setNotice] = useState<Notice | null>(null);
  api = useSave({ get: tabs.get, dispatch: tabs.dispatch, setNotice: (text, opts) => setNotice((last) => text === null ? null : {
    id: (last?.id ?? 0) + 1, text, kind: opts?.kind ?? "info", sticky: opts?.kind === "error" || !!opts?.sticky, action: opts?.action, sub: opts?.sub,
  }), closeTab: (id) => tabs.dispatch({ type: "close", tabId: id }), closeApp, openFile: (p) => openFile(p), onHistoryCleared: historyCleared, confirmRedact: (id) => confirmRedact(id) });
  return (<div><div data-testid="notice"><NoticeBar notice={notice} onDismiss={() => setNotice(null)} /></div><output data-testid="saving">{[...api.saving].join(",")}</output>{api.dialog}</div>);
}
interface Spec { udf?: boolean; incomplete?: boolean; name: string; signed?: boolean; dirty?: boolean; asked?: boolean; redacted?: number }
function setup(specs: Spec[]) {
  render(<Harness />);
  act(() => {
    specs.forEach((s, i) => {
      const doc = { ...mk(i + 1, s.name, s.signed), redacted: s.redacted ?? 0, ...(s.udf ? { udf: { signed: false, signRead: true, signers: [], verifyCode: null, incomplete: !!s.incomplete } } : {}) };
      tabs.dispatch({ type: "openStart", path: `D:\\x\\${s.name}`, fileName: s.name });
      tabs.dispatch({ type: "opened", tabId: i + 1, doc });
      if (s.dirty !== false) tabs.dispatch({ type: "edited", tabId: i + 1, doc });
      if (s.asked) tabs.dispatch({ type: "firstSaveAsked", tabId: i + 1 });
    });
  });
}
const tab = (id: number) => tabs.get().tabs.find((x) => x.id === id)!;
const press = (name: string) => userEvent.click(screen.getByRole("button", { name }));
const run = <T,>(f: () => Promise<T>) => act(f);
const kind = () => {
  const pill = screen.getByTestId("notice").querySelector(".nb");
  if (pill?.classList.contains("err")) return "error";
  return pill?.classList.contains("ok") ? "ok" : "info";
};
const notice = () => screen.getByTestId("notice").textContent;
const edit = (id: number) => act(() => tabs.dispatch({ type: "edited", tabId: id, doc: tab(id).doc! }));

beforeEach(() => {
  setLang("tr");
  saveDocument.mockReset(); saveUdfPdf.mockReset(); saveUdfPdf.mockResolvedValue(); openFile.mockReset(); saveFlattened.mockReset(); saveFlattened.mockResolvedValue({ warnings: [] }); saveDialog.mockReset(); closeApp.mockReset(); historyCleared.mockReset(); confirmRedact.mockReset();
  saveDocument.mockImplementation(async (id) => ok(mk(id, "a.pdf")));
});

describe("save", () => {
  const setCompress = (level: "light" | "balanced" | "strong" | null) =>
    act(() => tabs.dispatch({ type: "setCompress", tabId: 1, level }));
  const security = { kind: "set", userPassword: "örnek", allowPrint: true, allowCopy: false, allowModify: true } as const;
  const setSecurity = () => act(() => tabs.dispatch({ type: "setSecurity", tabId: 1, security }));

  it("cards_do_not_overwrite_each_other", () => {
    setup([{ name: "a.pdf", dirty: false }]);
    setCompress("strong");
    setSecurity();
    expect(tab(1).saveOptions).toEqual({ compress: "strong", security });
    setCompress(null);
    expect(tab(1).saveOptions).toEqual({ security });
    expect(tab(1).dirty).toBe(true);
  });

  it("option_chosen_during_save_survives", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    setCompress("light");
    let resolve!: (result: SaveResult) => void;
    saveDocument.mockImplementationOnce(() => new Promise((r) => { resolve = r; }));
    let saving!: Promise<boolean>;
    act(() => { saving = api.save(1); });
    setCompress("strong");
    await run(async () => { resolve(ok(mk(1, "a.pdf"))); await saving; });
    expect(tab(1).dirty).toBe(true);
    expect(tab(1).saveOptions).toEqual({ compress: "strong" });
  });

  it("cancel_option_clears_dirty_if_no_edits", () => {
    setup([{ name: "a.pdf", dirty: false }]);
    setCompress("light");
    expect(tab(1).dirty).toBe(true);
    setCompress(null);
    expect(tab(1).dirty).toBe(false);
    edit(1);
    setCompress("light");
    setCompress(null);
    expect(tab(1).dirty).toBe(true);
  });

  it("save_sends_and_clears_options", async () => {
    setup([{ name: "a.pdf", asked: true, dirty: false }]);
    setCompress("balanced");
    setSecurity();
    saveDialog.mockResolvedValueOnce("copy.pdf");
    expect(await run(() => api.saveAs(1))).toBe(true);
    expect(saveDocument).toHaveBeenCalledWith(1, "copy.pdf", false, { compress: "balanced", security });
    expect(tab(1).dirty).toBe(false);
    expect(tab(1).saveOptions).toBeNull();
  });

  it("save_failure_keeps_pending_options", async () => {
    setup([{ name: "a.pdf", asked: true, dirty: false }]);
    setCompress("strong");
    setSecurity();
    saveDocument.mockRejectedValueOnce(new CoreError("locked"));
    expect(await run(() => api.save(1))).toBe(false);
    expect(tab(1).dirty).toBe(true);
    expect(tab(1).saveOptions).toEqual({ compress: "strong", security });
  });

  it("keeps sent options after a stale save response", async () => {
    setup([{ name: "a.pdf", asked: true, dirty: false }]);
    setCompress("strong");
    saveDocument.mockImplementationOnce(async () => {
      await withEdit(1, async () => tabs.dispatch({ type: "edited", tabId: 1, doc: tab(1).doc! }));
      return ok(mk(1, "a.pdf"));
    });
    expect(await run(() => api.save(1))).toBe(true);
    expect(tab(1)).toMatchObject({ dirty: true, documentDirty: true, saveOptions: { compress: "strong" } });
  });

  it("placed_not_reopened_consumes_sent_options", async () => {
    setup([{ name: "a.pdf", asked: true, dirty: false }]);
    setCompress("light");
    setSecurity();
    saveDocument.mockRejectedValueOnce(new CoreError("placed_not_reopened"));
    expect(await run(() => api.save(1))).toBe(false);
    expect(saveDocument).toHaveBeenCalledExactlyOnceWith(1, undefined, false, { compress: "light", security });
    expect(tab(1)).toMatchObject({ saveOptions: null, dirty: false });
    expect(notice()).toContain("Kaydedildi, ancak dosya yeniden açılamadı.");
    expect(screen.queryByRole("button", { name: "Yeniden yükle" })).toBeNull();
    edit(1);
    expect(await run(() => api.save(1))).toBe(true);
    expect(saveDocument).toHaveBeenNthCalledWith(2, 1, undefined, false);
  });

  it("consumes options after Save As placement while retaining the current document and its edits", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    const { doc, path } = tab(1);
    setCompress("light");
    saveDialog.mockResolvedValueOnce("copy.pdf");
    saveDocument.mockRejectedValueOnce(new CoreError("placed_not_reopened"));
    expect(await run(() => api.saveAs(1))).toBe(false);
    expect(tab(1)).toMatchObject({ doc, path, saveOptions: null, dirty: true, documentDirty: true });
  });

  it("keeps options chosen during a save that placed the file without reopening it", async () => {
    setup([{ name: "a.pdf", asked: true, dirty: false }]);
    setCompress("light");
    let reject!: (error: CoreError) => void;
    saveDocument.mockImplementationOnce(() => new Promise((_resolve, fail) => { reject = fail; }));
    let saving!: Promise<boolean>;
    act(() => { saving = api.save(1); });
    setCompress("strong");
    await run(async () => { reject(new CoreError("placed_not_reopened")); await saving; });
    expect(tab(1)).toMatchObject({ dirty: true, saveOptions: { compress: "strong" } });
  });
  it("passes the metadata choice on overwrite and keeps it off for direct Save As", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    expect(await run(() => api.save(1, { cleanMetadata: true }))).toBe(true);
    expect(saveDocument).toHaveBeenNthCalledWith(1, 1, undefined, true);
    saveDialog.mockResolvedValueOnce("D:\\y\\copy.pdf");
    expect(await run(() => api.saveAs(1))).toBe(true);
    expect(saveDocument).toHaveBeenNthCalledWith(2, 1, "D:\\y\\copy.pdf", false);
  });
  it("refreshes cleared undo history on a failed save without marking the tab saved", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    const updated = mk(1, "a.pdf");
    const failure = Object.assign(new CoreError("locked"), { doc: updated });
    saveDocument.mockRejectedValueOnce(failure);
    act(() => tabs.dispatch({ type: "edited", tabId: 1, doc: { ...updated, canUndo: true } }));
    expect(await run(() => api.save(1))).toBe(false);
    expect(tab(1).dirty).toBe(true);
    expect(tab(1).doc!.canUndo).toBe(false);
    expect(historyCleared).toHaveBeenCalledWith(1);
    expect(notice()).toBe("Kaydedilemedi: dosya başka bir programda açık.");
  });
  it("first save asks, second does not", async () => {
    setup([{ name: "a.pdf" }]);
    let p!: Promise<boolean>;
    act(() => { p = api.save(1); });
    expect(await screen.findByRole("alertdialog", { name: "a.pdf kaydedilsin mi?" })).toBeInTheDocument();
    expect(screen.getByText("Üzerine yazarsanız özgün dosya, yaptığınız değişikliklerle değiştirilir.")).toBeInTheDocument();
    await press("Üzerine yaz");
    expect(await run(() => p)).toBe(true);
    expect(saveDocument).toHaveBeenCalledWith(1, undefined, false);
    expect(tab(1)).toMatchObject({ dirty: false, firstSaveAsked: true });
    edit(1);
    expect(await run(() => api.save(1))).toBe(true);
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(saveDocument).toHaveBeenCalledTimes(2);
  });

  it("first save: Farklı kaydet opens the save dialog and saves there", async () => {
    setup([{ name: "a.pdf" }]);
    saveDialog.mockResolvedValue("D:\\y\\copy.pdf");
    saveDocument.mockResolvedValue(ok(mk(1, "copy.pdf")));
    let p!: Promise<boolean>;
    act(() => { p = api.save(1); });
    await screen.findByRole("alertdialog");
    await press("Farklı kaydet");
    expect(await run(() => p)).toBe(true);
    expect(saveDocument).toHaveBeenCalledWith(1, "D:\\y\\copy.pdf", false);
    expect(tab(1)).toMatchObject({ dirty: false, path: "D:\\y\\copy.pdf", fileName: "copy.pdf" });
  });

  it("first save: Vazgeç saves nothing", async () => {
    setup([{ name: "a.pdf" }]);
    let p!: Promise<boolean>;
    act(() => { p = api.save(1); });
    await screen.findByRole("alertdialog");
    await press("Vazgeç");
    expect(await run(() => p)).toBe(false);
    expect(saveDocument).not.toHaveBeenCalled();
    expect(tab(1).dirty).toBe(true);
  });

  it("Ctrl+Shift+S opens the save dialog without asking for an unsigned doc", async () => {
    setup([{ name: "a.pdf" }]);
    saveDialog.mockResolvedValue("D:\\y\\b.pdf");
    saveDocument.mockResolvedValue(ok(mk(1, "b.pdf")));
    expect(await run(() => api.saveAs(1))).toBe(true);
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(saveDialog).toHaveBeenCalledWith({ defaultPath: "D:\\x\\a.pdf", filters: [{ name: "PDF belgeleri", extensions: ["pdf"] }] });
    expect(saveDocument).toHaveBeenCalledWith(1, "D:\\y\\b.pdf", false);
    expect(tab(1)).toMatchObject({ path: "D:\\y\\b.pdf", fileName: "b.pdf", dirty: false });
  });

  it("cancelling the save dialog does nothing and says nothing", async () => {
    setup([{ name: "a.pdf" }]);
    saveDialog.mockResolvedValue(null);
    expect(await run(() => api.saveAs(1))).toBe(false);
    expect(saveDocument).not.toHaveBeenCalled();
    expect(notice()).toBe("");
  });

  it.each([
    ["locked", "Kaydedilemedi: dosya başka bir programda açık."],
    ["target_is_source", "Bu dosyadan sayfa eklendi; başka bir ad seçin."],
    ["target_open", "Bu dosya başka bir sekmede açık."],
  ] as const)("Farklı kaydet reports %s for the chosen path", async (code, text) => {
    setup([{ name: "a.pdf", asked: true }]);
    const original = "D:\\x\\a.pdf";
    saveDialog.mockResolvedValueOnce("D:\\x\\b.pdf").mockResolvedValueOnce(original);
    saveDocument.mockResolvedValueOnce(ok(mk(1, "b.pdf"))).mockRejectedValueOnce(new CoreError(code));
    expect(await run(() => api.saveAs(1))).toBe(true);
    edit(1);
    expect(await run(() => api.saveAs(1))).toBe(false);
    expect(saveDocument).toHaveBeenLastCalledWith(1, original, false);
    expect(notice()).toBe(text);
    expect(tab(1)).toMatchObject({ fileName: "b.pdf", dirty: true });
  });

  it("signed doc confirms before save once", async () => {
    setup([{ name: "a.pdf", signed: true }]);
    let p!: Promise<boolean>;
    act(() => { p = api.save(1); });
    expect(await screen.findByRole("alertdialog", { name: "İmza geçersiz olacak, kaydedilsin mi?" })).toBeInTheDocument();
    expect(screen.getByText("a.pdf dijital olarak imzalı. Değişiklikler imzayı geçersiz kılar.")).toBeInTheDocument();
    await press("Kaydet");
    await screen.findByRole("alertdialog", { name: "a.pdf kaydedilsin mi?" }); // imza sorusu ilk kayıt sorusundan önce
    await press("Üzerine yaz");
    expect(await run(() => p)).toBe(true);
    edit(1);
    expect(await run(() => api.save(1))).toBe(true);
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(saveDocument).toHaveBeenCalledTimes(2);
  });

  it("signed doc: cancelling the signature question saves nothing", async () => {
    setup([{ name: "a.pdf", signed: true }]);
    let p!: Promise<boolean>;
    act(() => { p = api.save(1); });
    await screen.findByRole("alertdialog");
    await press("Vazgeç");
    expect(await run(() => p)).toBe(false);
    expect(saveDocument).not.toHaveBeenCalled();
  });

  it.each(["Vazgeç", "Kaydet"])("signed doc: direct Save As asks before the file dialog (%s)", async (answer) => {
    setup([{ name: "a.pdf", signed: true }]);
    saveDialog.mockResolvedValue("D:\\y\\copy.pdf");
    let p!: Promise<boolean>;
    act(() => { p = api.saveAs(1); });
    expect(await screen.findByRole("alertdialog", { name: "İmza geçersiz olacak, kaydedilsin mi?" })).toBeInTheDocument();
    expect(saveDialog).not.toHaveBeenCalled();
    expect(saveDocument).not.toHaveBeenCalled();
    await press(answer);
    expect(await run(() => p)).toBe(answer === "Kaydet");
    if (answer === "Kaydet") {
      expect(saveDialog).toHaveBeenCalledOnce();
      expect(saveDocument).toHaveBeenCalledWith(1, "D:\\y\\copy.pdf", false);
    } else {
      expect(saveDialog).not.toHaveBeenCalled();
      expect(saveDocument).not.toHaveBeenCalled();
    }
  });

  it("signed doc: choosing Save As from Save asks the signature question only once", async () => {
    setup([{ name: "a.pdf", signed: true }]);
    saveDialog.mockResolvedValue("D:\\y\\copy.pdf");
    let p!: Promise<boolean>;
    act(() => { p = api.save(1); });
    await screen.findByRole("alertdialog", { name: "İmza geçersiz olacak, kaydedilsin mi?" });
    await press("Kaydet");
    await screen.findByRole("alertdialog", { name: "a.pdf kaydedilsin mi?" });
    await press("Farklı kaydet");
    expect(saveDialog).toHaveBeenCalledOnce();
    expect(await run(() => p)).toBe(true);
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("history cleared shows notice, resets the document's caches and bumps the edit epoch", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    saveDocument.mockResolvedValue(ok(mk(1, "a.pdf"), { historyCleared: true, warnings: ["tags_removed"] }));
    const before = epochOf(1);
    await run(() => api.save(1));
    expect(notice()).toBe("Dosya büyük olduğu için kayıttan önceki adımlar geri alınamayacak. · Erişilebilirlik etiketleri yeni dosyaya taşınmadı.");
    expect(historyCleared).toHaveBeenCalledWith(1);
    expect(epochOf(1)).toBeGreaterThan(before);
  });

  it("unknown warning codes are not shown", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    saveDocument.mockResolvedValue(ok(mk(1, "a.pdf"), { warnings: ["something_new" as never] }));
    await run(() => api.save(1));
    expect(notice()).toBe("");
  });

  it.each([
    ["locked", "Kaydedilemedi: dosya başka bir programda açık."],
    ["disk_full", "Kaydedilemedi: diskte yer yok."],
    ["read_only", "Kaydedilemedi: bu konuma yazma izni yok. Farklı kaydet'i deneyin."],
    ["source_changed", "Kaynak dosya dışarıda değişti, kaydedilmedi."],
    ["verify_failed", "Kaydedilemedi, özgün dosya değişmedi."],
    ["target_open", "Bu dosya başka bir sekmede açık."],
    ["target_is_source", "Bu dosyadan sayfa eklendi; başka bir ad seçin."],
    ["encryption_keep_failed", "Şifreli belge kaydedilemedi, özgün dosya değişmedi."],
    ["target_exists", "Bu adda bir dosya var."],
    ["saved_reopen_failed", "Kaydedildi, ancak dosya yeniden açılamadı. Sekmeyi kapatıp dosyayı yeniden açın."],
    ["internal", "Beklenmeyen bir hata oluştu."],
  ] as const)("error code %s maps to message and keeps dirty", async (code, text) => {
    setup([{ name: "a.pdf", asked: true }]);
    saveDocument.mockRejectedValue(new CoreError(code));
    expect(await run(() => api.save(1))).toBe(false);
    expect(notice()).toBe(text);
    expect(kind()).toBe("error");
    expect(tab(1).dirty).toBe(true);
  });

  it("saving indicator shows while request pending", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    let done!: (r: SaveResult) => void;
    saveDocument.mockReturnValue(new Promise((r) => { done = r; }));
    let p!: Promise<boolean>;
    act(() => { p = api.save(1); });
    expect(screen.getByTestId("saving")).toHaveTextContent("1");
    expect(api.isSaving()).toBe(true);
    await run(async () => { done(ok(mk(1, "a.pdf"))); await p; });
    expect(screen.getByTestId("saving")).toHaveTextContent("");
    expect(api.isSaving()).toBe(false);
  });

  it("a second save of the same tab waits for the pending one and counts as saved", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    let done!: (r: SaveResult) => void;
    saveDocument.mockReturnValue(new Promise((r) => { done = r; }));
    let p!: Promise<boolean>, q!: Promise<boolean>;
    act(() => { p = api.save(1); });
    act(() => { q = api.save(1); });
    await run(async () => { done(ok(mk(1, "a.pdf"))); });
    expect(await run(() => p)).toBe(true);
    expect(await run(() => q)).toBe(true);
    expect(saveDocument).toHaveBeenCalledOnce();
    expect(notice()).toBe("");
  });

  it("Save As on a document whose save is pending waits, then saves to the chosen path", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    let done!: (r: SaveResult) => void;
    saveDocument.mockReturnValueOnce(new Promise((r) => { done = r; }));
    saveDialog.mockResolvedValue("D:\\y\\c.pdf");
    let p!: Promise<boolean>, q!: Promise<boolean>;
    act(() => { p = api.save(1); });
    act(() => { q = api.saveAs(1); });
    await run(async () => { done(ok(mk(1, "a.pdf"))); await p; });
    expect(await run(() => q)).toBe(true);
    expect(saveDocument.mock.calls).toEqual([[1, undefined, false], [1, "D:\\y\\c.pdf", false]]);
  });

  it("a save that changed nothing but failed is retried by the waiting caller", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    let fail!: (e: Error) => void;
    saveDocument.mockReturnValueOnce(new Promise((_r, j) => { fail = j; }));
    let p!: Promise<boolean>, q!: Promise<boolean>;
    act(() => { p = api.save(1); });
    act(() => { q = api.save(1); });
    await run(async () => { fail(new CoreError("locked")); await p; });
    expect(await run(() => q)).toBe(true);
    expect(saveDocument).toHaveBeenCalledTimes(2);
  });
});

describe("closing", () => {
  it('save all then close shows no "Kaydediliyor" notice and closes', async () => {
    setup([{ name: "a.pdf", asked: true }]);
    let savingAtClose: boolean | undefined;
    closeApp.mockImplementationOnce(() => { savingAtClose = api.isSaving?.(); });
    let closing!: Promise<void>;
    act(() => { closing = api.requestCloseApp(); });
    await screen.findByRole("alertdialog");
    await press("Tümünü kaydet");
    await run(() => closing);
    expect(closeApp).toHaveBeenCalledOnce();
    expect(savingAtClose).toBe(false);
    expect(notice()).toBe("");
  });
  it("closing dirty tab asks; Kaydetme closes without saving", async () => {
    setup([{ name: "a.pdf" }]);
    let p!: Promise<void>;
    act(() => { p = api.requestCloseTab(1); });
    expect(await screen.findByRole("alertdialog", { name: "a.pdf kaydedilsin mi?" })).toBeInTheDocument();
    expect(screen.getByText("Kaydetmezseniz bu dosyadaki değişiklikler kaybolur.")).toBeInTheDocument();
    await press("Kaydetme");
    await run(() => p);
    expect(saveDocument).not.toHaveBeenCalled();
    expect(tabs.get().tabs).toHaveLength(0);
  });

  it("closing dirty tab: Vazgeç keeps it; Kaydet saves then closes", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    let p!: Promise<void>;
    act(() => { p = api.requestCloseTab(1); });
    await screen.findByRole("alertdialog");
    await press("Vazgeç");
    await run(() => p);
    expect(tabs.get().tabs).toHaveLength(1);
    act(() => { p = api.requestCloseTab(1); });
    await screen.findByRole("alertdialog");
    await press("Kaydet");
    await run(() => p);
    expect(saveDocument).toHaveBeenCalledOnce();
    expect(tabs.get().tabs).toHaveLength(0);
  });

  it("a failed save keeps the tab open", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    saveDocument.mockRejectedValue(new CoreError("locked"));
    let p!: Promise<void>;
    act(() => { p = api.requestCloseTab(1); });
    await screen.findByRole("alertdialog");
    await press("Kaydet");
    await run(() => p);
    expect(tabs.get().tabs).toHaveLength(1);
  });

  it.each([false, true])("asks again after a stale close-tab save (pending options: %s)", async (options) => {
    setup([{ name: "a.pdf", asked: true }]);
    if (options) act(() => tabs.dispatch({ type: "setCompress", tabId: 1, level: "strong" }));
    saveDocument.mockImplementationOnce(async () => {
      await withEdit(1, async () => tabs.dispatch({ type: "edited", tabId: 1, doc: tab(1).doc! }));
      return ok(mk(1, "a.pdf"));
    });
    let p!: Promise<void>;
    act(() => { p = api.requestCloseTab(1); });
    await screen.findByRole("alertdialog");
    await press("Kaydet");
    const again = await screen.findByRole("alertdialog", { name: "a.pdf kaydedilsin mi?" });
    expect(within(again).getByText("Kaydetmezseniz bu dosyadaki değişiklikler kaybolur.")).toBeInTheDocument();
    expect(tab(1).saveOptions).toEqual(options ? { compress: "strong" } : null);
    await press("Kaydet");
    await run(() => p);
    expect(saveDocument).toHaveBeenCalledTimes(2);
    expect(tabs.get().tabs).toHaveLength(0);
  });

  it("closing a clean tab with an open editor asks: the editor text is committed first", async () => {
    setup([{ name: "a.pdf", dirty: false }]);
    const off = registerFlush(1, async () => { await new Promise((r) => setTimeout(r, 5)); tabs.dispatch({ type: "edited", tabId: 1, doc: tab(1).doc! }); });
    let p!: Promise<void>;
    act(() => { p = api.requestCloseTab(1); });
    expect(await screen.findByRole("alertdialog", { name: "a.pdf kaydedilsin mi?" })).toBeInTheDocument();
    await press("Vazgeç");
    await run(() => p);
    off();
  });

  it("closing the app with a clean tab and an open editor asks too", async () => {
    setup([{ name: "a.pdf", dirty: false }]);
    const off = registerFlush(1, async () => { await new Promise((r) => setTimeout(r, 5)); tabs.dispatch({ type: "edited", tabId: 1, doc: tab(1).doc! }); });
    let p!: Promise<void>;
    act(() => { p = api.requestCloseApp(); });
    await screen.findByRole("alertdialog");
    expect(closeApp).not.toHaveBeenCalled();
    await press("Vazgeç");
    await run(() => p);
    off();
  });

  it.each(["tab", "app"] as const)("closing the %s asks about a clean tab whose edit times out", async (target) => {
    setup([{ name: "a.pdf", dirty: false }, { name: "b.pdf", dirty: false }]);
    vi.useFakeTimers();
    const done = trackEdit(1);
    let p!: Promise<void>;
    try {
      act(() => { p = target === "tab" ? api.requestCloseTab(1) : api.requestCloseApp(); });
      await act(() => vi.advanceTimersByTimeAsync(SETTLE_LIMIT_MS));
    } finally {
      done();
      vi.useRealTimers();
    }
    expect(tabs.get().tabs.map((x) => x.id)).toEqual([1, 2]);
    expect(closeApp).not.toHaveBeenCalled();
    const name = target === "tab" ? "a.pdf kaydedilsin mi?" : "1 dosyadaki değişiklikler kaydedilsin mi?";
    const dlg = await screen.findByRole("alertdialog", { name });
    if (target === "app") {
      expect(within(dlg).getByText("a.pdf")).toBeInTheDocument();
      expect(within(dlg).queryByText("b.pdf")).toBeNull();
    }
    await press("Vazgeç");
    await run(() => p);
    expect(tab(1).dirty).toBe(false);
  });

  it.each(["tab", "app"] as const)("keeps the %s open if an unsettled draft still cannot be saved", async (target) => {
    setup([{ name: "a.pdf", dirty: false, asked: true }]);
    const off = registerFlush(1, async () => false);
    try {
      let p!: Promise<void>;
      act(() => { p = target === "tab" ? api.requestCloseTab(1) : api.requestCloseApp(); });
      await screen.findByRole("alertdialog", { name: target === "tab" ? "a.pdf kaydedilsin mi?" : "1 dosyadaki değişiklikler kaydedilsin mi?" });
      await press(target === "tab" ? "Kaydet" : "Tümünü kaydet");
      await run(() => p);
      expect(saveDocument).not.toHaveBeenCalled();
      expect(closeApp).not.toHaveBeenCalled();
      expect(tab(1).dirty).toBe(false);
    } finally {
      off();
    }
  });

  it("closing a clean tab needs no question", async () => {
    setup([{ name: "a.pdf", dirty: false }]);
    await run(() => api.requestCloseTab(1));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(tabs.get().tabs).toHaveLength(0);
  });

  it("closing app with nothing dirty closes at once", async () => {
    setup([{ name: "a.pdf", dirty: false }]);
    await run(() => api.requestCloseApp());
    expect(closeApp).toHaveBeenCalledOnce();
  });

  it("closing app lists all dirty files with per-file choice for unsaved-before files", async () => {
    setup([{ name: "a.pdf" }, { name: "b.pdf", asked: true }, { name: "c.pdf", dirty: false }]);
    saveDialog.mockResolvedValue("D:\\y\\a2.pdf");
    let p!: Promise<void>;
    act(() => { p = api.requestCloseApp(); });
    const dlg = await screen.findByRole("alertdialog", { name: "2 dosyadaki değişiklikler kaydedilsin mi?" });
    expect(within(dlg).getByText("a.pdf")).toBeInTheDocument();
    expect(within(dlg).getByText("b.pdf")).toBeInTheDocument();
    expect(within(dlg).queryByText("c.pdf")).toBeNull();
    const group = within(dlg).getByRole("radiogroup", { name: "a.pdf için kayıt biçimi" });
    expect(within(group).getByRole("radio", { name: "Üzerine yaz" })).toBeChecked(); // varsayılan
    expect(within(dlg).getAllByRole("radiogroup")).toHaveLength(1); // b.pdf daha önce soruldu
    await userEvent.click(within(group).getByRole("radio", { name: "Farklı kaydet" }));
    await press("Tümünü kaydet");
    await run(() => p);
    expect(saveDialog).toHaveBeenCalledOnce();
    expect(saveDocument.mock.calls).toEqual([[1, "D:\\y\\a2.pdf", false], [2, undefined, false]]);
    expect(closeApp).toHaveBeenCalledOnce();
  });

  it("Kaydetmeden kapat closes without saving; Vazgeç stays", async () => {
    setup([{ name: "a.pdf" }]);
    let p!: Promise<void>;
    act(() => { p = api.requestCloseApp(); });
    await screen.findByRole("alertdialog");
    await press("Vazgeç");
    await run(() => p);
    expect(closeApp).not.toHaveBeenCalled();
    act(() => { p = api.requestCloseApp(); });
    await screen.findByRole("alertdialog");
    await press("Kaydetmeden kapat");
    await run(() => p);
    expect(closeApp).toHaveBeenCalledOnce();
    expect(saveDocument).not.toHaveBeenCalled();
  });

  it("failed save during app close keeps app open and names the file", async () => {
    setup([{ name: "a.pdf", asked: true }, { name: "b.pdf", asked: true }]);
    saveDocument.mockImplementation(async (id) => { if (id === 2) throw new CoreError("locked"); return ok(mk(id, "a.pdf")); });
    let p!: Promise<void>;
    act(() => { p = api.requestCloseApp(); });
    await screen.findByRole("alertdialog");
    await press("Tümünü kaydet");
    await run(() => p);
    expect(closeApp).not.toHaveBeenCalled();
    expect(notice()).toBe("b.pdf kaydedilemedi, uygulama kapatılmadı. Kaydedilemedi: dosya başka bir programda açık.");
    expect(kind()).toBe("error");
    expect(tab(1).dirty).toBe(false);
    expect(tab(2).dirty).toBe(true);
  });

  it("cancelling Farklı kaydet during app close counts as not saved", async () => {
    setup([{ name: "a.pdf" }]);
    saveDialog.mockResolvedValue(null);
    let p!: Promise<void>;
    act(() => { p = api.requestCloseApp(); });
    const dlg = await screen.findByRole("alertdialog");
    await userEvent.click(within(dlg).getByRole("radio", { name: "Farklı kaydet" }));
    await press("Tümünü kaydet");
    await run(() => p);
    expect(closeApp).not.toHaveBeenCalled();
    expect(notice()).toBe("a.pdf kaydedilemedi, uygulama kapatılmadı.");
  });
});

describe("closing app (fix round)", () => {
  it("Save All keeps per-file choices when a signed document asks its signature question first", async () => {
    setup([{ name: "a.pdf", signed: true }, { name: "b.pdf" }]);
    saveDialog.mockResolvedValue("D:\\y\\b2.pdf");
    let p!: Promise<void>;
    act(() => { p = api.requestCloseApp(); });
    const dlg = await screen.findByRole("alertdialog");
    await userEvent.click(within(within(dlg).getByRole("radiogroup", { name: "b.pdf için kayıt biçimi" })).getByRole("radio", { name: "Farklı kaydet" }));
    await press("Tümünü kaydet");
    await screen.findByRole("alertdialog", { name: "İmza geçersiz olacak, kaydedilsin mi?" });
    await press("Kaydet");
    await run(() => p);
    expect(saveDocument.mock.calls).toEqual([[1, undefined, false], [2, "D:\\y\\b2.pdf", false]]);
    expect(closeApp).toHaveBeenCalledOnce();
  });

  it("a second close request while Save All runs is ignored", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    let done!: (r: SaveResult) => void;
    saveDocument.mockReturnValue(new Promise((r) => { done = r; }));
    let p!: Promise<void>;
    act(() => { p = api.requestCloseApp(); });
    await screen.findByRole("alertdialog");
    await press("Tümünü kaydet");
    expect(api.dialogOpen).toBe(true); // kısayollar da kapalı
    await run(() => api.requestCloseApp());
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(closeApp).not.toHaveBeenCalled();
    await run(async () => { done(ok(mk(1, "a.pdf"))); await p; });
    expect(closeApp).toHaveBeenCalledOnce();
    expect(api.dialogOpen).toBe(false);
  });
});

describe("closing app (fix round 2)", () => {
  it("a second close request while the prompt is open keeps the picked choices", async () => {
    setup([{ name: "a.pdf" }]);
    saveDialog.mockResolvedValue("D:\\y\\a2.pdf");
    let p!: Promise<void>;
    act(() => { p = api.requestCloseApp(); });
    const dlg = await screen.findByRole("alertdialog");
    await userEvent.click(within(dlg).getByRole("radio", { name: "Farklı kaydet" }));
    await run(() => api.requestCloseApp());
    expect(within(screen.getByRole("alertdialog")).getByRole("radio", { name: "Farklı kaydet" })).toBeChecked();
    await press("Tümünü kaydet");
    await run(() => p);
    expect(saveDocument.mock.calls).toEqual([[1, "D:\\y\\a2.pdf", false]]);
  });

  it("title-bar style save, save as and tab close are inert while Save All runs", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    let done!: (r: SaveResult) => void;
    saveDocument.mockReturnValue(new Promise((r) => { done = r; }));
    let p!: Promise<void>;
    act(() => { p = api.requestCloseApp(); });
    await screen.findByRole("alertdialog");
    await press("Tümünü kaydet");
    expect(await run(() => api.save(1))).toBe(false);
    expect(await run(() => api.saveAs(1))).toBe(false);
    await run(() => api.requestCloseTab(1));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(saveDialog).not.toHaveBeenCalled();
    expect(tabs.get().tabs).toHaveLength(1);
    await run(async () => { done(ok(mk(1, "a.pdf"))); await p; });
    expect(saveDocument).toHaveBeenCalledOnce();
  });
});

describe("pending saves (fix round 2)", () => {
  it("two waiters on a failing pending save retry one after the other, never concurrently", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    let fail!: (e: Error) => void;
    let active = 0, overlap = false;
    saveDocument.mockReturnValueOnce(new Promise((_r, j) => { fail = j; }));
    saveDocument.mockImplementation(async (id) => { active++; overlap ||= active > 1; await new Promise((r) => setTimeout(r, 5)); active--; return ok(mk(id, "a.pdf")); });
    let p!: Promise<boolean>, q!: Promise<boolean>, r!: Promise<boolean>;
    act(() => { p = api.save(1); });
    act(() => { q = api.save(1); r = api.save(1); });
    await run(async () => { fail(new CoreError("locked")); await Promise.all([p, q, r]); });
    expect(await Promise.all([p, q, r])).toEqual([false, true, true]);
    expect(saveDocument).toHaveBeenCalledTimes(2); // ilk (başarısız) + tek yeniden deneme; sonuncu bekleyen onu görüp biter
    expect(overlap).toBe(false);
  });

  it("an edit finished while a save runs keeps the tab dirty and the newer document state", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    let done!: (r: SaveResult) => void;
    saveDocument.mockReturnValueOnce(new Promise((r) => { done = r; }));
    let p!: Promise<boolean>;
    act(() => { p = api.save(1); });
    const newer: DocInfo = { ...mk(1, "a.pdf"), keys: ["k1"], renderKeys: ["k1"], canUndo: true };
    await run(async () => { await withEdit(1, async () => {}); tabs.dispatch({ type: "edited", tabId: 1, doc: newer }); }); // işaret yanıtı kayıt yanıtından önce geldi
    await run(async () => { done(ok(mk(1, "a.pdf"))); await p; });
    expect(tabs.get().tabs[0].dirty).toBe(true);
    expect(tabs.get().tabs[0].doc?.keys).toEqual(["k1"]);
    saveDocument.mockResolvedValueOnce(ok(mk(1, "a.pdf")));
    await run(() => api.save(1)); // sonraki Kaydet yazar
    expect(saveDocument).toHaveBeenCalledTimes(2);
  });

  it("waiters that settled after a failed save join one retry instead of each writing", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    let fail!: (e: Error) => void, flushDone!: () => void;
    saveDocument.mockReturnValueOnce(new Promise((_r, j) => { fail = j; }));
    saveDocument.mockImplementation(async (id) => { await new Promise((r) => setTimeout(r, 5)); return ok(mk(id, "a.pdf")); });
    const gate = new Promise<void>((res) => { flushDone = res; }); // açık düzenleyici: yeniden deneme yazımı bunu bekler
    let p!: Promise<boolean>, q!: Promise<boolean>, r!: Promise<boolean>;
    act(() => { p = api.save(1); });
    const off = registerFlush(1, () => gate); // ilk kayıt başladıktan sonra
    act(() => { q = api.save(1); r = api.save(1); });
    await run(async () => { fail(new CoreError("locked")); await new Promise((x) => setTimeout(x, 20)); flushDone(); await Promise.all([p, q, r]); });
    off();
    expect(await Promise.all([p, q, r])).toEqual([false, true, true]);
    expect(saveDocument).toHaveBeenCalledTimes(2); // ilk (başarısız) + tek yeniden deneme
  });
});

describe("Dialog", () => {
  const spec = (over: Partial<Parameters<typeof Dialog>[0]> = {}) => ({
    title: "Başlık", body: "Gövde", onCancel: vi.fn(), actions: [
      { label: "Vazgeç", kind: "secondary" as const, onClick: vi.fn() },
      { label: "Tamam", kind: "primary" as const, onClick: vi.fn() },
    ], ...over,
  });

  it("focuses the primary action, not the first; Escape cancels", async () => {
    const p = spec();
    render(<Dialog {...p} />);
    expect(screen.getByRole("alertdialog", { name: "Başlık" })).toHaveAttribute("aria-modal", "true");
    expect(screen.getByRole("button", { name: "Tamam" })).toHaveFocus();
    await userEvent.keyboard("{Escape}");
    expect(p.onCancel).toHaveBeenCalledOnce();
  });

  it("Tab stays inside the dialog and actions call their handlers", async () => {
    const p = spec();
    render(<><button>dışarıda</button><Dialog {...p} /></>);
    await userEvent.tab();
    expect(screen.getByRole("button", { name: "Vazgeç" })).toHaveFocus(); // sarar: ilk eyleme
    await userEvent.click(screen.getByRole("button", { name: "Vazgeç" }));
    expect(p.actions[0].onClick).toHaveBeenCalledOnce();
  });
});

it("save and save as are refused with the same text when the file changed outside", async () => {
  setup([{ name: "a.pdf", asked: true }]);
  for (const status of ["changed", "missing"] as const) {
    act(() => tabs.dispatch({ type: "external", tabId: 1, status }));
    const text = status === "missing" ? "Dosya bulunamıyor; bu sekme kaydedilemez" : "Bu dosya başka bir programda değiştirildi; düzenlemeleriniz kaydedilemez";
    expect(await run(() => api.save(1))).toBe(false);
    expect(notice()).toBe(text); expect(kind()).toBe("error");
    expect(await run(() => api.saveAs(1))).toBe(false);
    expect(notice()).toBe(text); expect(kind()).toBe("error");
  }
  expect(saveDocument).not.toHaveBeenCalled();
  expect(saveDialog).not.toHaveBeenCalled();
});

describe("settle before close", () => {
  it("a question opened while the app close settles does not drop the close", async () => {
    setup([{ name: "a.pdf", dirty: false }, { name: "b.pdf" }]);
    const off = registerFlush(1, () => new Promise((r) => setTimeout(r, 80)));
    let app!: Promise<void>, tab!: Promise<void>;
    act(() => { app = api.requestCloseApp(); });
    act(() => { tab = api.requestCloseTab(2); });
    expect(await screen.findByRole("alertdialog", { name: "b.pdf kaydedilsin mi?" })).toBeInTheDocument();
    await press("Vazgeç");
    await run(() => tab);
    // kapatma düşmedi: b.pdf hâlâ kirli olduğu için şimdi uygulama kapatma sorusu gelir
    expect(await screen.findByRole("alertdialog", { name: "1 dosyadaki değişiklikler kaydedilsin mi?" })).toBeInTheDocument();
    expect(closeApp).not.toHaveBeenCalled();
    await press("Vazgeç");
    await run(() => app);
    off();
  });
});

describe("flattened save", () => {
  it.each(["changed", "missing"] as const)("exports a recovered tab with a %s original and keeps the tab dirty", async (external) => {
    setup([{ name: "a.pdf" }]);
    act(() => tabs.dispatch({ type: "recovered", tabId: 1, result: { doc: tab(1).doc!, path: tab(1).path!, external, resumePage: 1 } }));
    saveDialog.mockResolvedValue("D:\\x\\flat.pdf");
    expect(await run(() => api.saveFlat(1))).toBe(true);
    expect(saveFlattened).toHaveBeenCalledWith(1, "D:\\x\\flat.pdf", false);
    expect(tab(1)).toMatchObject({ recovered: true, dirty: true, external });
  });
  it("signed doc asks before flattened save", async () => {
    setup([{ name: "a.pdf", signed: true }]);
    saveDialog.mockResolvedValue("D:\\x\\o.pdf");
    let p!: Promise<boolean>;
    act(() => { p = api.saveFlat(1); });
    expect(await screen.findByRole("alertdialog")).toBeInTheDocument();
    expect(saveDialog).not.toHaveBeenCalled();
    await press("Kaydet");
    expect(await run(() => p)).toBe(true);
    expect(saveFlattened).toHaveBeenCalledWith(1, "D:\\x\\o.pdf", false);
    // aynı oturumda ikinci kez sorulmaz
    expect(await run(() => api.saveFlat(1))).toBe(true);
    expect(saveFlattened).toHaveBeenCalledTimes(2);
  });
  it("flattened save on a tab with unsaved erasures opens the card first; Vazgeç saves nothing", async () => {
    const release = vi.fn();
    confirmRedact.mockResolvedValueOnce({ cleanMetadata: true, release });
    setup([{ name: "a.pdf", redacted: 2 }]);
    saveDialog.mockResolvedValue("D:\\x\\o.pdf");
    expect(await run(() => api.saveFlat(1))).toBe(true);
    expect(confirmRedact).toHaveBeenCalledExactlyOnceWith(1);
    expect(saveFlattened).toHaveBeenCalledWith(1, "D:\\x\\o.pdf", true);
    expect(release).toHaveBeenCalledOnce();
    confirmRedact.mockResolvedValueOnce({ cleanMetadata: false, release });
    expect(await run(() => api.saveFlat(1))).toBe(true);
    expect(saveFlattened).toHaveBeenLastCalledWith(1, "D:\\x\\o.pdf", false);
    confirmRedact.mockResolvedValueOnce(null);
    saveFlattened.mockClear(); saveDialog.mockClear();
    expect(await run(() => api.saveFlat(1))).toBe(false);
    expect(saveDialog).not.toHaveBeenCalled();
    expect(saveFlattened).not.toHaveBeenCalled();
  });
  it("flattened save opens save-as and keeps tab dirty", async () => {
    setup([{ name: "a.pdf" }]);
    saveDialog.mockResolvedValue("D:\\x\\a (sabit).pdf");
    expect(await run(() => api.saveFlat(1))).toBe(true);
    expect(saveDialog).toHaveBeenCalledWith(expect.objectContaining({ defaultPath: "D:\\x\\a (sabit).pdf" }));
    expect(saveFlattened).toHaveBeenCalledWith(1, "D:\\x\\a (sabit).pdf", false);
    expect(saveDocument).not.toHaveBeenCalled();
    expect(notice()).toBe("Sabitlenmiş form kaydedildi: a (sabit).pdf");
    expect(tab(1)).toMatchObject({ dirty: true, path: "D:\\x\\a.pdf" });
  });
  it("cancelled save-as writes nothing", async () => {
    setup([{ name: "a.pdf" }]);
    saveDialog.mockResolvedValue(null);
    expect(await run(() => api.saveFlat(1))).toBe(false);
    expect(saveFlattened).not.toHaveBeenCalled();
    expect(notice()).toBe("");
  });
  it("same file shows flatten_same_file error", async () => {
    setup([{ name: "a.pdf" }]);
    saveDialog.mockResolvedValue("D:\\x\\a.pdf");
    saveFlattened.mockRejectedValueOnce(new CoreError("flatten_same_file"));
    expect(await run(() => api.saveFlat(1))).toBe(false);
    expect(notice()).toBe("Sabitlenmiş form açık dosyanın üzerine kaydedilemez; başka bir ad seçin.");
    expect(kind()).toBe("error");
    expect(tab(1).dirty).toBe(true);
  });
  it("verify failure shows sticky error and keeps dirty", async () => {
    setup([{ name: "a.pdf" }]);
    saveDialog.mockResolvedValue("D:\\x\\o.pdf");
    saveFlattened.mockRejectedValueOnce(new CoreError("form_verify_failed"));
    expect(await run(() => api.saveFlat(1))).toBe(false);
    expect(notice()).toBe("Form değerleri dosyaya doğru yazılamadı; dosya değiştirilmedi.");
    expect(kind()).toBe("error");
    expect(tab(1).dirty).toBe(true);
  });
  it("a warning-free flattened save shows a success notice", async () => {
    setup([{ name: "a.pdf" }]);
    saveDialog.mockResolvedValue("D:\\x\\o.pdf");
    await run(() => api.saveFlat(1));
    expect(notice()).toBe("Sabitlenmiş form kaydedildi: o.pdf");
    expect(kind()).toBe("ok");
    expect(screen.getByTestId("notice").querySelector(".nb-ring .ic path")).toHaveAttribute("d", "M5 12.5l4.5 4.5L19 7");
  });
  it("font fallback warning is shown with the done notice", async () => {
    setup([{ name: "a.pdf" }]);
    saveDialog.mockResolvedValue("D:\\x\\o.pdf");
    saveFlattened.mockResolvedValueOnce({ warnings: ["font_fallback"] });
    await run(() => api.saveFlat(1));
    expect(notice()).toContain("Sabitlenmiş form kaydedildi: o.pdf · ");
    expect(kind()).toBe("info");
  });
});

describe("save with unsaved erasures", () => {
  const release = vi.fn();
  beforeEach(() => { release.mockReset(); confirmRedact.mockImplementation(async () => ({ cleanMetadata: true, release })); });

  it("Save opens the card first, saves with the card's metadata choice and releases", async () => {
    setup([{ name: "a.pdf", asked: true, redacted: 2 }]);
    expect(await run(() => api.save(1))).toBe(true);
    expect(confirmRedact).toHaveBeenCalledExactlyOnceWith(1);
    expect(saveDocument).toHaveBeenCalledExactlyOnceWith(1, undefined, true);
    expect(release).toHaveBeenCalledOnce();
    confirmRedact.mockResolvedValueOnce({ cleanMetadata: false, release });
    act(() => tabs.dispatch({ type: "edited", tabId: 1, doc: { ...tab(1).doc!, redacted: 1 } }));
    expect(await run(() => api.save(1))).toBe(true);
    expect(saveDocument).toHaveBeenLastCalledWith(1, undefined, false);
  });
  it("the confirmed Apply save does not open the card again", async () => {
    setup([{ name: "a.pdf", asked: true, redacted: 2 }]);
    expect(await run(() => api.save(1, { cleanMetadata: true, confirmed: true }))).toBe(true);
    expect(confirmRedact).not.toHaveBeenCalled();
  });
  it("card Vazgeç saves nothing and keeps the tab dirty, silently", async () => {
    setup([{ name: "a.pdf", asked: true, redacted: 2 }]);
    confirmRedact.mockResolvedValueOnce(null);
    expect(await run(() => api.save(1))).toBe(false);
    expect(saveDocument).not.toHaveBeenCalled();
    expect(tab(1).dirty).toBe(true);
    expect(notice()).toBe("");
  });
  it("Save as opens the card, then the file dialog with the card's metadata choice", async () => {
    setup([{ name: "a.pdf", redacted: 2 }]);
    saveDialog.mockResolvedValueOnce("D:\\y\\copy.pdf");
    expect(await run(() => api.saveAs(1))).toBe(true);
    expect(confirmRedact).toHaveBeenCalledOnce();
    expect(saveDocument).toHaveBeenCalledExactlyOnceWith(1, "D:\\y\\copy.pdf", true);
    expect(release).toHaveBeenCalledOnce();
  });
  it("Save as: card Vazgeç opens no file dialog", async () => {
    setup([{ name: "a.pdf", redacted: 2 }]);
    confirmRedact.mockResolvedValueOnce(null);
    expect(await run(() => api.saveAs(1))).toBe(false);
    expect(saveDialog).not.toHaveBeenCalled();
  });
  it("no card without erasures", async () => {
    setup([{ name: "a.pdf", asked: true }]);
    saveDialog.mockResolvedValueOnce("D:\\y\\copy.pdf");
    await run(() => api.save(1)); await run(() => api.saveAs(1));
    expect(confirmRedact).not.toHaveBeenCalled();
    expect(saveDocument.mock.calls).toEqual([[1, undefined, false], [1, "D:\\y\\copy.pdf", false]]);
  });
  it("closing a tab with Kaydet opens the card; Vazgeç keeps the tab open and dirty", async () => {
    setup([{ name: "a.pdf", asked: true, redacted: 2 }]);
    confirmRedact.mockResolvedValueOnce(null);
    let p!: Promise<void>;
    act(() => { p = api.requestCloseTab(1); });
    await screen.findByRole("alertdialog");
    await press("Kaydet");
    await run(() => p);
    expect(confirmRedact).toHaveBeenCalledOnce();
    expect(tab(1).dirty).toBe(true);
    act(() => { p = api.requestCloseTab(1); });
    await screen.findByRole("alertdialog");
    await press("Kaydet");
    await run(() => p);
    expect(saveDocument).toHaveBeenCalledExactlyOnceWith(1, undefined, true);
    expect(tabs.get().tabs.some((x) => x.id === 1)).toBe(false);
  });
  it("Tümünü kaydet shows the card for the erased tab, continues after it and stops on Vazgeç", async () => {
    setup([{ name: "a.pdf", asked: true }, { name: "b.pdf", asked: true, redacted: 1 }, { name: "c.pdf", asked: true }]);
    confirmRedact.mockResolvedValueOnce(null);
    let p!: Promise<void>;
    act(() => { p = api.requestCloseApp(); });
    await screen.findByRole("alertdialog");
    await press("Tümünü kaydet");
    await run(() => p);
    expect(confirmRedact).toHaveBeenCalledExactlyOnceWith(2);
    expect(saveDocument.mock.calls).toEqual([[1, undefined, false]]);
    expect(closeApp).not.toHaveBeenCalled();
    expect(tab(2).dirty).toBe(true);
    act(() => { p = api.requestCloseApp(); });
    await screen.findByRole("alertdialog");
    await press("Tümünü kaydet");
    await run(() => p);
    expect(saveDocument.mock.calls.slice(1)).toEqual([[2, undefined, true], [3, undefined, false]]);
    expect(closeApp).toHaveBeenCalledOnce();
  });
});

describe("UDF save as PDF", () => {
  it("writes a PDF next to the UDF without touching the tab, and Aç opens it", async () => {
    setup([{ name: "d.udf", udf: true, dirty: false }]);
    saveDialog.mockResolvedValue("D:\\x\\d.pdf");
    await run(() => api.saveAs(1));
    expect(saveDialog).toHaveBeenCalledWith(expect.objectContaining({ defaultPath: "D:\\x\\d.pdf" }));
    expect(saveUdfPdf).toHaveBeenCalledWith(1, "D:\\x\\d.pdf");
    expect(saveDocument).not.toHaveBeenCalled();
    expect(tab(1).path).toBe("D:\\x\\d.udf");
    expect(tab(1).fileName).toBe("d.udf");
    expect(notice()).toContain(t("udf.savedPdf"));
    await press(t("udf.open"));
    expect(openFile).toHaveBeenCalledWith("D:\\x\\d.pdf");
  });
  it.each([true, false])("adds the missing text line only when incomplete (%s)", async (incomplete) => {
    setup([{ name: "d.udf", udf: true, dirty: false, incomplete }]);
    saveDialog.mockResolvedValue("D:\\x\\d.pdf");
    await run(() => api.saveAs(1));
    expect(notice()).toContain(t("udf.savedPdf"));
    expect(notice()!.includes(t("udf.incomplete"))).toBe(incomplete);
  });
  it("shows the target_open error text", async () => {
    setup([{ name: "d.udf", udf: true, dirty: false }]);
    saveDialog.mockResolvedValue("D:\\x\\d.pdf");
    saveUdfPdf.mockRejectedValue(new CoreError("target_open"));
    await run(() => api.saveAs(1));
    expect(notice()).toContain(t("error.target_open"));
  });
});
