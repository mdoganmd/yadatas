import { expectTypeOf, vi } from "vitest";
import { setLang } from "../i18n";
const invokeMock = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...a: unknown[]) => invokeMock(...a) }));
const listenMock = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/event", () => ({ listen: (...a: unknown[]) => listenMock(...a) }));
const windowListenMock = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/webviewWindow", () => ({ getCurrentWebviewWindow: () => ({ listen: windowListenMock }) }));
import {
  addImage, addImageBytes, applyMark, deleteSignature, imagePreview, listSignatures, pageMarks, pageText, saveSignature, saveSignatureFromPath,
  applyPages, CoreError, decodePage, extractPages, mergePdfs, openDocument, openWorkspace, pageLinks, redoPages, renderPage, renderRef,
  documentFonts, documentProperties, estimateCompressedSize, cancelEstimate, revealInFolder, drafts, applyDraft, erase, findText, saveDocument, searchPages, splitPdf, undoPages, addSource,
  formInfo, pageFields, setField, saveFlattened, editLines, editLine, setPageInfo,
  cancelPrint, convertFiles, listPrinters, onBatchExportProgress, onBatchOcrProgress, onConvertProgress, onPrintProgress, printDocument, printerCaps, printerPaper, printerSettings,
  batchOfficePdf, officeApps, onBatchOfficeProgress, batchUdfPdf, onBatchUdfProgress, saveUdfPdf, mdOpen, mdSave, mdSavePdf,
  recoveryDelete, recoveryDiscardOpen, recoveryList, recoveryOpen, recoveryWrite,
} from "./core";
import type { FieldValue, LineEdit, MarkOp, PageInfo, PrintRequest } from "./core";

it("keeps all 8 office error codes instead of mapping them to internal", async () => {
  for (const code of ["office_encrypted", "office_open_failed", "office_word_missing", "office_excel_missing", "office_powerpoint_missing", "office_empty", "office_unresponsive", "office_timeout"]) {
    invokeMock.mockReset().mockRejectedValueOnce({ code });
    await expect(batchOfficePdf({ inputs: [], outDir: null }, "j")).rejects.toMatchObject({ code });
  }
});

it("keeps read_only_udf and calls save_udf_pdf", async () => {
  invokeMock.mockReset().mockRejectedValueOnce({ code: "read_only_udf" });
  await expect(saveUdfPdf(1, "a.pdf")).rejects.toMatchObject({ code: "read_only_udf" });
  invokeMock.mockReset().mockResolvedValue(undefined);
  await saveUdfPdf(2, "b.pdf");
  expect(invokeMock).toHaveBeenLastCalledWith("save_udf_pdf", { docId: 2, path: "b.pdf" });
});

it("keeps udf_open_failed and calls the udf command", async () => {
  invokeMock.mockReset().mockRejectedValueOnce({ code: "udf_open_failed" });
  await expect(batchUdfPdf({ inputs: [], outDir: null }, "j")).rejects.toMatchObject({ code: "udf_open_failed" });
  const job = { inputs: ["a.udf"], outDir: null };
  invokeMock.mockReset().mockResolvedValue({ outcomes: [], cancelled: false });
  await batchUdfPdf(job, "j1");
  expect(invokeMock).toHaveBeenLastCalledWith("batch_udf_pdf", { job, jobId: "j1" });
  windowListenMock.mockReset().mockResolvedValue(vi.fn());
  await onBatchUdfProgress(vi.fn(), "j1");
  expect(windowListenMock.mock.calls[0][0]).toBe("batch-udf-progress");
});

it("calls the office commands and filters office progress by job", async () => {
  invokeMock.mockReset().mockResolvedValue({ word: true, excel: false, powerpoint: false });
  await officeApps();
  expect(invokeMock).toHaveBeenLastCalledWith("office_apps", undefined);
  const job = { inputs: ["a.docx"], outDir: null };
  await batchOfficePdf(job, "j1");
  expect(invokeMock).toHaveBeenLastCalledWith("batch_office_pdf", { job, jobId: "j1" });
  windowListenMock.mockReset().mockResolvedValue(vi.fn());
  const cb = vi.fn();
  await onBatchOfficeProgress(cb, "j1");
  expect(windowListenMock.mock.calls[0][0]).toBe("batch-office-progress");
  const handler = windowListenMock.mock.calls[0][1];
  handler({ payload: { jobId: "other", kind: "started", file: 0 } });
  handler({ payload: { jobId: "j1", kind: "started", file: 1 } });
  expect(cb).toHaveBeenCalledTimes(1);
});

it("preserves the invalid_dpi conversion error", async () => {
  invokeMock.mockReset().mockRejectedValueOnce({ code: "invalid_dpi" });
  await expect(convertFiles({
    kind: "pdfToImages", inputs: [], dpi: 96, format: { kind: "png" }, outDir: "out",
  }, "test-job")).rejects.toMatchObject({ code: "invalid_dpi" });
});

it("delivers the combined PDF completions together and filters progress by job", async () => {
  const first = { jobId: "job", file: 0, done: 1, total: 1 };
  const other = { ...first, jobId: "other" };
  const completed = [first, { ...first, file: 1 }].map((event) => ({ ...event, outcome: { kind: "done", files: 0 } }));
  const unlisten = vi.fn();
  const receive = vi.fn();
  windowListenMock.mockImplementationOnce(async (_name: string, listener: (e: { payload: unknown }) => void) => {
    listener({ payload: other });
    listener({ payload: first });
    listener({ payload: [...completed, other] });
    return unlisten;
  });
  expect(await onConvertProgress(receive, "job")).toBe(unlisten);
  expect(windowListenMock.mock.lastCall).toEqual(["convert-progress", expect.any(Function)]);
  expect(receive.mock.calls).toEqual([[[first]], [completed]]);
});

it.each([
  ["batch-ocr-progress", onBatchOcrProgress],
  ["batch-export-progress", onBatchExportProgress],
] as const)("filters %s events by job id", async (name, subscribe) => {
  const mine = { jobId: "job", kind: "page", file: 0, done: 1, total: 2 };
  const unlisten = vi.fn();
  const receive = vi.fn();
  windowListenMock.mockImplementationOnce(async (_name: string, listener: (e: { payload: unknown }) => void) => {
    listener({ payload: { ...mine, jobId: "other" } });
    listener({ payload: mine });
    return unlisten;
  });
  expect(await (subscribe as (cb: typeof receive, id: string) => Promise<unknown>)(receive, "job")).toBe(unlisten);
  expect(windowListenMock.mock.lastCall![0]).toBe(name);
  expect(receive.mock.calls).toEqual([[mine]]);
});

it("requires and sends the page-info apply generation", async () => {
  expectTypeOf<Parameters<typeof setPageInfo>[2]>().toEqualTypeOf<number>();
  const info: PageInfo = { watermark: null, numbers: null, headerFooter: null, foreignRemoval: false };
  invokeMock.mockReset().mockResolvedValueOnce({});
  await setPageInfo(1, info, 5);
  expect(invokeMock).toHaveBeenCalledWith("set_page_info", { docId: 1, info, generation: 5 });
});

it("sends the recovery commands with the Rust DTO argument names", async () => {
  invokeMock.mockReset().mockResolvedValueOnce("written").mockResolvedValueOnce(undefined);
  expect(await recoveryWrite(7, 12, 100_000, 3)).toBe("written");
  await recoveryDiscardOpen();
  expect(invokeMock.mock.calls).toEqual([
    ["recovery_write", { docId: 7, rev: 12, editedAt: 100_000, page: 3 }],
    ["recovery_discard_open", undefined],
  ]);
});

it("calls the native list, password open and delete recovery endpoints", async () => {
  const id = "a".repeat(32);
  invokeMock.mockReset().mockResolvedValueOnce([]).mockRejectedValueOnce({ code: "recovery_already_open" }).mockResolvedValueOnce(undefined);
  expect(await recoveryList()).toEqual([]);
  await expect(recoveryOpen(id, "test-password")).rejects.toMatchObject({ code: "recovery_already_open" });
  await recoveryDelete(id);
  expect(invokeMock.mock.calls).toEqual([
    ["recovery_list", undefined],
    ["recovery_open", { id, password: "test-password" }],
    ["recovery_delete", { id }],
  ]);
});

it("sends text, mark, image, and signature commands", async () => {
  invokeMock.mockReset();
  const op = { kind: "delete", id: 4 } as const;
  const image = { imageId: 2, widthPt: 20, heightPt: 10 };
  const marks = [{ id: 4, origin: { kind: "new" }, mark: { kind: "note", at: { x: 10, y: 20 }, text: "a", created: "" } }];
  const applied = { info: { hasMarks: true }, marks: [], droppedHistory: false };
  const lines = [{ chars: [{ c: "a", quad: {} }] }];
  const signatures = [{ id: "1", created: 1, pngBase64: "png" }, { id: "2", created: 2, pngBase64: null, broken: true }];
  invokeMock.mockResolvedValueOnce(lines).mockResolvedValueOnce({ marks, skipped: true }).mockResolvedValueOnce(applied)
    .mockResolvedValueOnce(image).mockResolvedValueOnce(image).mockResolvedValueOnce(signatures)
    .mockResolvedValueOnce("1").mockResolvedValueOnce("2").mockResolvedValueOnce("preview").mockResolvedValueOnce(undefined);
  expect(await pageText(7, 3)).toEqual(lines);
  expect(await pageMarks(7, 3)).toEqual({ marks, skipped: true });
  expect(await applyMark(7, 3, op)).toEqual(applied);
  expect(await addImage(7, "photo.png")).toEqual(image);
  expect(await addImageBytes(7, "png")).toEqual(image);
  expect(await listSignatures()).toEqual(signatures);
  expect(await saveSignature("png")).toBe("1");
  expect(await saveSignatureFromPath("a.png")).toBe("2");
  expect(await imagePreview("a.png")).toBe("preview");
  await deleteSignature("1");
  expect(invokeMock.mock.calls).toEqual([
    ["page_text", { docId: 7, index: 3 }],
    ["page_marks", { docId: 7, index: 3 }],
    ["apply_mark", { docId: 7, index: 3, op }],
    ["add_image", { docId: 7, path: "photo.png" }],
    ["add_image_bytes", { docId: 7, pngBase64: "png" }],
    ["list_signatures", undefined],
    ["save_signature", { pngBase64: "png" }],
    ["save_signature_from_path", { path: "a.png" }],
    ["image_preview", { path: "a.png" }],
    ["delete_signature", { id: "1" }],
  ]);
});

it.each([
  "invalid_mark", "mark_not_found", "image_too_large", "image_invalid",
  "marks_verify_failed", "mark_write_failed", "signature_store_failed", "signature_limit",
])("preserves the mark and signature error code %s", async (code) => {
  invokeMock.mockRejectedValueOnce({ code });
  await expect(pageMarks(7, 3)).rejects.toMatchObject({ code });
});

it("sends form commands", async () => {
  invokeMock.mockReset();
  const info = { hasFields: true, hasScripts: false, xfa: false };
  const fields = { fields: [], skipped: false };
  const set = { info: { hasMarks: true }, fields: [], droppedHistory: false };
  const values: FieldValue[] = [{ text: "ğ" }, { toggle: null }, { toggle: "Yes" }, { choice: ["a", "b"] }];
  invokeMock.mockResolvedValueOnce(info).mockResolvedValueOnce(fields);
  for (let i = 0; i < values.length; i++) invokeMock.mockResolvedValueOnce(set);
  expect(await formInfo(7)).toEqual(info);
  expect(await pageFields(7, 3)).toEqual(fields);
  for (const v of values) expect(await setField(7, 3, 12, v, "adsoyad", "text")).toEqual(set);
  invokeMock.mockResolvedValueOnce({ warnings: ["font_fallback"] });
  expect(await saveFlattened(7, "D:\\o.pdf")).toEqual({ warnings: ["font_fallback"] });
  expect(invokeMock.mock.calls).toEqual([
    ["form_info", { docId: 7 }],
    ["page_fields", { docId: 7, index: 3 }],
    ...values.map((value) => ["set_field", { docId: 7, index: 3, obj: 12, value, name: "adsoyad", kind: "text" }]),
    ["save_flattened", { docId: 7, path: "D:\\o.pdf", cleanMetadata: false }],
  ]);
});

it.each(["field_not_found", "field_invalid", "form_verify_failed", "flatten_same_file"])("preserves the form error code %s", async (code) => {
  invokeMock.mockRejectedValueOnce({ code });
  await expect(setField(7, 3, 1, { text: "a" }, "a", "text")).rejects.toMatchObject({ code });
});

it("decodes header and pixels", () => {
  const buf = new ArrayBuffer(12 + 2 * 1 * 4);
  const v = new DataView(buf);
  v.setUint32(0, 2, true);
  v.setUint32(4, 1, true);
  v.setUint32(8, 3, true);
  new Uint8Array(buf, 12).set([255, 0, 0, 255, 0, 255, 0, 255]);
  const p = decodePage(buf);
  expect([p.width, p.height, p.downscaled, p.fontSubstituted]).toEqual([2, 1, true, true]);
  v.setUint32(8, 1, true);
  expect(decodePage(buf).fontSubstituted).toBe(false);
  expect(Array.from(p.data.data)).toEqual([255, 0, 0, 255, 0, 255, 0, 255]);
});

it("rejects a truncated buffer", () => {
  expect(() => decodePage(new ArrayBuffer(8))).toThrow();
});

it("rejects a length that does not match the header", () => {
  const buf = new ArrayBuffer(12 + 4);
  new DataView(buf).setUint32(0, 2, true);
  new DataView(buf).setUint32(4, 2, true);
  expect(() => decodePage(buf)).toThrow();
});

it.each([[{ code: "corrupt" }, "corrupt"], [{ code: "nope" }, "internal"], [{}, "internal"], [null, "internal"], ["text", "internal"]])(
  "maps invoke rejection %j to code %s", async (rejection, code) => {
    invokeMock.mockRejectedValueOnce(rejection);
    await expect(openDocument("x")).rejects.toMatchObject({ code });
  });
it("save error carries the page of a failed mark write", async () => {
  invokeMock.mockRejectedValueOnce({ code: "mark_write_failed", page: 3 });
  await expect(saveDocument(1)).rejects.toMatchObject({ code: "mark_write_failed", page: 3 });
});
it("renderPage turns a malformed buffer into CoreError internal", async () => {
  invokeMock.mockResolvedValueOnce(new ArrayBuffer(8));
  await expect(renderPage(1, 0, 1, 1)).rejects.toBeInstanceOf(CoreError);
});
it("save failure carries the current document state without hiding the write error", async () => {
  const doc = { docId: 1, pageCount: 2, pages: [], keys: ["a", "b"], fileName: "a.pdf", resume: null, signed: false, canUndo: false, canRedo: false, hasMarks: false };
  invokeMock.mockRejectedValueOnce({ code: "locked", doc });
  await expect(saveDocument(1)).rejects.toMatchObject({ code: "locked", doc });
});
it("openDocument sends the password only when given", async () => {
  invokeMock.mockReset();
  invokeMock.mockResolvedValue({}); await openDocument("a"); await openDocument("b", "pw");
  expect(invokeMock.mock.calls.map((c) => c[1])).toEqual([{ path: "a", password: null }, { path: "b", password: "pw" }]);
});
it("searchPages and pageLinks call their commands", async () => {
  invokeMock.mockReset();
  invokeMock.mockResolvedValue([]);
  await searchPages(1, "x", 0, 20, 100);
  await pageLinks(1, 3);
  expect(invokeMock.mock.calls).toEqual([
    ["search_pages", { docId: 1, query: "x", from: 0, to: 20, maxHits: 100 }],
    ["page_links", { docId: 1, index: 3 }],
  ]);
});
it.each([
  "invalid_pages", "target_exists", "target_open", "target_is_source", "locked", "disk_full", "read_only", "source_changed", "verify_failed",
  "encryption_keep_failed", "saved_reopen_failed", "placed_not_reopened", "password_invalid", "password_too_long",
])("maps the new code %s to CoreError", async (code) => {
  invokeMock.mockRejectedValueOnce({ code });
  await expect(saveDocument(1)).rejects.toMatchObject({ code });
});
it("preserves warnings when a placed save cannot be reopened", async () => {
  invokeMock.mockRejectedValueOnce({ code: "placed_not_reopened", warnings: ["compression_no_gain", "font_fallback"] });
  await expect(saveDocument(1)).rejects.toMatchObject({
    code: "placed_not_reopened", warnings: ["compression_no_gain", "font_fallback"],
  });
});
it("saveDocument sends cleanMetadata, default false", async () => {
  invokeMock.mockReset();
  invokeMock.mockResolvedValue({});
  await saveDocument(1, undefined, true);
  await saveDocument(1, "x.pdf", false);
  expect(invokeMock.mock.calls).toEqual([
    ["save_document", { docId: 1, path: null, cleanMetadata: true }],
    ["save_document", { docId: 1, path: "x.pdf", cleanMetadata: false }],
  ]);
});
it("sends the one-time save options", async () => {
  const options = { compress: "balanced", security: { kind: "remove" } } as const;
  invokeMock.mockReset().mockResolvedValueOnce({});
  await saveDocument(3, undefined, false, options);
  expect(invokeMock).toHaveBeenCalledWith("save_document", { docId: 3, path: null, cleanMetadata: false, options });
});
it("discards stale compression estimates for the same document", async () => {
  let finishFirst!: (value: { requestId: number; bytes: number; plainBytes: number }) => void;
  invokeMock.mockReset()
    .mockImplementationOnce(() => new Promise((resolve) => { finishFirst = resolve; }))
    .mockResolvedValueOnce({ requestId: 15, bytes: 80, plainBytes: 100 });
  const first = estimateCompressedSize(2, "light", 14);
  const discarded = expect(first).rejects.toMatchObject({ code: "cancelled" });
  await expect(estimateCompressedSize(2, "strong", 15)).resolves.toEqual({ requestId: 15, bytes: 80, plainBytes: 100 });
  finishFirst({ requestId: 14, bytes: 100, plainBytes: 100 });
  await discarded;
  expect(invokeMock.mock.calls).toEqual([
    ["estimate_compressed_size", { docId: 2, level: "light", requestId: 14 }],
    ["estimate_compressed_size", { docId: 2, level: "strong", requestId: 15 }],
  ]);
});
it("redaction commands send the documented arguments", async () => {
  invokeMock.mockReset();
  invokeMock.mockResolvedValue(null);
  const rect = { x: 1, y: 2, w: 3, h: 4 };
  await drafts(1);
  await applyDraft(1, { add: [{ page: 0, rect, fill: "white" }] });
  await applyDraft(1, { update: { page: 2, id: 5, rect, fill: "black" } });
  await applyDraft(1, { delete: [5, 6] });
  await erase(1);
  await findText(1, { text: "ad" });
  await findText(1, { pattern: "iban" }, 50);
  await findText(1, { text: "a" }, 4_294_967_296);
  await findText(1, { text: "b" }, 0);
  await findText(1, { text: "c" }, 7.9);
  expect(invokeMock.mock.calls).toEqual([
    ["drafts", { docId: 1 }],
    ["apply_draft", { docId: 1, op: { add: [{ page: 0, rect, fill: "white" }] } }],
    ["apply_draft", { docId: 1, op: { update: { page: 2, id: 5, rect, fill: "black" } } }],
    ["apply_draft", { docId: 1, op: { delete: [5, 6] } }],
    ["erase", { docId: 1 }],
    ["find_text", { docId: 1, query: { text: "ad" }, maxHits: 1000 }],
    ["find_text", { docId: 1, query: { pattern: "iban" }, maxHits: 50 }],
    ["find_text", { docId: 1, query: { text: "a" }, maxHits: 1000 }],
    ["find_text", { docId: 1, query: { text: "b" }, maxHits: 1000 }],
    ["find_text", { docId: 1, query: { text: "c" }, maxHits: 7 }],
  ]);
});
it.each([
  "draft_not_found", "draft_invalid", "redact_failed", "redact_verify_failed", "redact_unsupported_content", "redact_unsupported_image", "redact_pending", "correction_pending",
])("maps the redaction code %s to CoreError", async (code) => {
  invokeMock.mockRejectedValueOnce({ code });
  await expect(erase(1)).rejects.toMatchObject({ code });
});
it("redaction errors carry the 1-based page", async () => {
  invokeMock.mockRejectedValueOnce({ code: "redact_failed", page: 4 });
  await expect(erase(1)).rejects.toMatchObject({ code: "redact_failed", page: 4 });
});
it.each(["unreachableText", "imageText", "partialLetter"])("carries the %s redaction refusal reason and draft id", async (reason) => {
  invokeMock.mockRejectedValueOnce({ code: "redact_refused", draft: 42, reason });
  await expect(erase(1)).rejects.toMatchObject({ code: "redact_refused", draft: 42, reason });
});
it("forwards explicit correction confirmation to erase", async () => {
  await erase(1, true);
  expect(invokeMock).toHaveBeenCalledWith("erase", { docId: 1, confirmCorrection: true });
});
it("carries the edit refusal reason", async () => {
  invokeMock.mockRejectedValueOnce({ code: "edit_refused", reason: "noRoom" });
  await expect(openDocument("a.pdf")).rejects.toMatchObject({ code: "edit_refused", reason: "noRoom", draft: undefined });
});
it("carries the pending correction error without changing its code", async () => {
  invokeMock.mockRejectedValueOnce({ code: "edit_pending" });
  await expect(mergePdfs(1, [0], "D:/Out", "m")).rejects.toMatchObject({ code: "edit_pending" });
});
it("invokes both line edit commands and returns their DTOs", async () => {
  invokeMock.mockReset();
  const rect = { x: 1, y: 2, w: 3, h: 4 };
  const edit: LineEdit = { line: rect, text: "Yeni", font: "arial", size: 12, bold: false, italic: false, color: [1, 2, 3] };
  const lines = { scanned: false, lines: [{
    rect, baseline: 5, text: "Eski", font: "Cambria", nearest: "arial", size: 12, bold: false, italic: false,
    color: [1, 2, 3], status: "editable", fontWarning: "notInstalled",
  }] };
  const applied = { info: { hasMarks: true }, marks: [{ id: 4, origin: { kind: "new" }, mark: {
    kind: "textBox", rect, text: "Yeni", font: "arial", size: 12, bold: false, italic: false, color: [1, 2, 3], bake: true,
  } }], droppedHistory: false, behindHidden: false, fontWarning: "styleMissing" };
  invokeMock.mockResolvedValueOnce(lines).mockResolvedValueOnce(JSON.parse(JSON.stringify(applied)));
  expect(await editLines(7, 3)).toEqual(lines);
  const result = await editLine(7, 3, edit);
  expect(result).toEqual(applied);
  expect(result.fontWarning).toBe("styleMissing");
  expect(invokeMock.mock.calls).toEqual([
    ["edit_lines", { docId: 7, index: 3 }],
    ["edit_line", { docId: 7, index: 3, edit }],
  ]);
});
it("does not send a text box's bake flag back with a mark update", async () => {
  invokeMock.mockReset();
  const mark = {
    kind: "textBox", rect: { x: 1, y: 2, w: 3, h: 4 }, text: "Yeni", font: "arial", original: "Arial",
    size: 12, bold: false, italic: false, color: [1, 2, 3],
  } satisfies Omit<Extract<import("./core").Mark, { kind: "textBox" }>, "bake">;
  const op: MarkOp = { kind: "update", id: 4, mark: { ...mark, bake: true } };
  invokeMock.mockResolvedValueOnce(JSON.parse('{"fontWarning":"licenseForbids"}'));
  expect((await applyMark(7, 3, op)).fontWarning).toBe("licenseForbids");
  expect(invokeMock).toHaveBeenCalledWith("apply_mark", { docId: 7, index: 3, op: { kind: "update", id: 4, mark } });
});
it("renderRef decodes the page buffer and rejects a malformed one", async () => {
  const buf = new ArrayBuffer(12 + 4);
  const v = new DataView(buf);
  v.setUint32(0, 1, true);
  v.setUint32(4, 1, true);
  invokeMock.mockReset();
  invokeMock.mockResolvedValueOnce(buf);
  const p = await renderRef(7, { source: 1, page: 2, rotation: 90 }, 1.5);
  expect([p.width, p.height]).toEqual([1, 1]);
  expect(invokeMock).toHaveBeenCalledWith("render_ref", { docId: 7, source: 1, page: 2, rotation: 90, scale: 1.5 });
  invokeMock.mockResolvedValueOnce(new ArrayBuffer(8));
  await expect(renderRef(7, { source: 0, page: 0, rotation: 0 }, 1)).rejects.toMatchObject({ code: "internal" });
});
it("document properties and fonts call their commands", async () => {
  invokeMock.mockReset();
  invokeMock.mockResolvedValue([]);
  await documentProperties(3);
  await documentFonts(3);
  expect(invokeMock.mock.calls).toEqual([
    ["document_properties", { docId: 3 }],
    ["document_fonts", { docId: 3 }],
  ]);
});
it("page-edit commands send the documented arguments", async () => {
  setLang("tr");
  invokeMock.mockReset();
  invokeMock.mockResolvedValue(null);
  const pages = [{ source: 0, page: 1, rotation: 0 }];
  await applyPages(1, pages);
  await undoPages(1);
  await redoPages(1);
  await addSource(1, "a.pdf");
  await addSource(1, "b.pdf", "pw");
  await saveDocument(1);
  await saveDocument(1, "x.pdf");
  await extractPages(1, pages, "d");
  await openWorkspace("w.pdf");
  await splitPdf(1, [[0, 1]], "d");
  await mergePdfs(1, [1, 0], "D:\out", "m.pdf");
  await revealInFolder("r.pdf");
  expect(invokeMock.mock.calls).toEqual([
    ["apply_pages", { docId: 1, pages }],
    ["undo_pages", { docId: 1 }],
    ["redo_pages", { docId: 1 }],
    ["add_source", { docId: 1, path: "a.pdf", password: null }],
    ["add_source", { docId: 1, path: "b.pdf", password: "pw" }],
    ["save_document", { docId: 1, path: null, cleanMetadata: false }],
    ["save_document", { docId: 1, path: "x.pdf", cleanMetadata: false }],
    ["extract_pages", { docId: 1, pages, dir: "d", language: "tr" }],
    ["open_workspace", { path: "w.pdf", password: null }],
    ["split_pdf", { docId: 1, parts: [[0, 1]], dir: "d", language: "tr" }],
    ["merge_pdfs", { docId: 1, order: [1, 0], dir: "D:\out", name: "m.pdf" }],
    ["reveal_in_folder", { path: "r.pdf" }],
  ]);
});

it("sends the current output language and the cancelled estimate request ID", async () => {
  invokeMock.mockReset().mockResolvedValue(null);
  const job = { kind: "pdfToImages", inputs: [], dpi: 96, format: { kind: "png" }, outDir: "out" } as const;
  setLang("en");
  try {
    await splitPdf(7, [[0]], "out");
    await convertFiles({ ...job, inputs: [] }, "job");
    await cancelEstimate(7, 10);
    expect(invokeMock.mock.calls).toEqual([
      ["split_pdf", { docId: 7, parts: [[0]], dir: "out", language: "en" }],
      ["convert_files", { job: { ...job, language: "en" }, jobId: "job" }],
      ["cancel_estimate", { docId: 7, requestId: 10 }],
    ]);
  } finally {
    setLang("tr");
  }
});
it.each(["no_printer", "print_failed", "print_busy"])("maps the print code %s to CoreError", async (code) => {
  invokeMock.mockRejectedValueOnce({ code });
  await expect(listPrinters()).rejects.toMatchObject({ code });
});
it("print calls use their commands and arguments", async () => {
  invokeMock.mockReset();
  invokeMock.mockResolvedValue(null);
  const req: PrintRequest = { printer: "P", copies: 2, pages: [0, 2], orientation: "auto", scale: { percent: 80 }, jobName: "a.pdf" };
  await listPrinters();
  await printerSettings("P");
  await printerPaper("P");
  await printDocument(5, req);
  await cancelPrint(5);
  expect(invokeMock.mock.calls).toEqual([
    ["list_printers", undefined],
    ["printer_settings", { printer: "P" }],
    ["printer_paper", { printer: "P", paper: null }],
    ["print_document", { docId: 5, req }],
    ["cancel_print", { docId: 5 }],
  ]);
});
it("printer capabilities and selected paper use their commands", async () => {
  invokeMock.mockReset();
  const caps = { color: true, duplex: true, papers: [{ id: 9, name: "A4", widthMm: 210, heightMm: 297 }], current: { color: "mono", duplex: "long", paper: 9 } };
  invokeMock.mockResolvedValueOnce(caps).mockResolvedValueOnce(null);
  expect(await printerCaps("P")).toEqual(caps);
  await printerPaper("P", 9);
  expect(invokeMock.mock.calls).toEqual([
    ["printer_caps", { printer: "P" }],
    ["printer_paper", { printer: "P", paper: 9 }],
  ]);
});
it("print request carries optional color duplex and paper settings", async () => {
  invokeMock.mockReset();
  invokeMock.mockResolvedValue(null);
  const req: PrintRequest = { printer: "P", copies: 1, pages: [0], orientation: "auto", scale: "fit", jobName: "a.pdf", color: "mono", duplex: "short", paper: 9 };
  await printDocument(5, req);
  expect(invokeMock).toHaveBeenCalledWith("print_document", { docId: 5, req });
});
it("onPrintProgress passes the payload to the callback and returns the unlisten function", async () => {
  const unlisten = () => {};
  listenMock.mockImplementationOnce(async (_n: string, cb: (e: { payload: unknown }) => void) => { cb({ payload: { docId: 1, sent: 2, total: 3 } }); return unlisten; });
  const got: unknown[] = [];
  expect(await onPrintProgress((p) => got.push(p))).toBe(unlisten);
  expect(listenMock.mock.calls.at(-1)![0]).toBe("print-progress");
  expect(got).toEqual([{ docId: 1, sent: 2, total: 3 }]);
});

it("printer settings sends current picks to Windows", async () => {
  invokeMock.mockReset(); invokeMock.mockResolvedValue(true);
  await printerSettings("P", { color: "mono", duplex: "long", paper: 11 });
  expect(invokeMock).toHaveBeenCalledWith("printer_settings", { printer: "P", color: "mono", duplex: "long", paper: 11 });
});

it("pins camelCase argument names of the markdown save commands", async () => {
  invokeMock.mockReset().mockResolvedValue(undefined);
  const stamp = { size: 1, mtimeMs: 2 };
  await mdSave("a.md", "x", "crlf", true, stamp);
  expect(invokeMock).toHaveBeenLastCalledWith("md_save", { path: "a.md", text: "x", lineEnding: "crlf", bom: true, expected: stamp });
  await mdOpen("a.md");
  expect(invokeMock).toHaveBeenLastCalledWith("md_open", { path: "a.md", record: true });
  await mdOpen("a.md", false);
  expect(invokeMock).toHaveBeenLastCalledWith("md_open", { path: "a.md", record: false });
  await mdSavePdf("x", "a.md", "a.pdf", "letter");
  expect(invokeMock).toHaveBeenLastCalledWith("md_save_pdf", { text: "x", mdPath: "a.md", out: "a.pdf", paper: "letter" });
});

it("the real default asks for consent (test setup answers it for window tests)", async () => {
  vi.resetModules();
  expect((await vi.importActual<typeof import("./core")>("./core")).DEFAULT_SETTINGS.updateConsent).toBeNull();
});
