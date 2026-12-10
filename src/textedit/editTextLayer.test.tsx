import { useRef, useState } from "react";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { CoreError, type ApplyMarkResult, type EditLines, type LineInfo, type Mark, type MarkView } from "../api/core";
import { setLang } from "../i18n";
import { EditTextLayer, type CorrectionTarget, type FinishCorrection } from "./EditTextLayer";

const { editLines, editLine, pageMarks, applyMark } = vi.hoisted(() => ({
  editLines: vi.fn<typeof import("../api/core").editLines>(),
  editLine: vi.fn<typeof import("../api/core").editLine>(),
  pageMarks: vi.fn<typeof import("../api/core").pageMarks>(),
  applyMark: vi.fn<typeof import("../api/core").applyMark>(),
}));
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()), editLines, editLine, pageMarks, applyMark,
}));

const line: LineInfo = {
  rect: { x: 10.25, y: 20, w: 40, h: 10 }, baseline: 28, text: "Ada",
  size: 12, color: [0, 0, 0], bold: false, italic: false,
  font: "Garamond", nearest: "timesNewRoman", original: "Garamond", status: "editable",
};
const result: ApplyMarkResult = {
  info: { docId: 1, canUndo: true } as ApplyMarkResult["info"],
  marks: [], droppedHistory: false,
};
const notice = vi.fn(), applied = vi.fn();

async function setup(data: EditLines = { lines: [line], scanned: false }) {
  editLines.mockResolvedValue(data);
  const cache = new Map();
  function Harness({ pageKey }: { pageKey: string }) {
    const activeEditor = useRef<FinishCorrection | null>(null);
    const [nextCorrection, setNextCorrection] = useState<CorrectionTarget>();
    return <EditTextLayer key={pageKey} docId={1} index={0} pageKey={pageKey}
      size={{ widthPt: 200, heightPt: 200 }} k={2} cache={cache} current locked={false}
      activeEditor={activeEditor} nextCorrection={nextCorrection} onSwitch={setNextCorrection}
      toolbarSlot={document.body} onNotice={notice} onApplied={applied} />;
  }
  const makeLayer = (pageKey = "k") => <Harness pageKey={pageKey} />;
  const view = await act(async () => render(makeLayer()));
  const layer = view.container.querySelector(".edit-text-layer")!;
  return { view, layer, makeLayer };
}
const clickLine = (layer: Element) => fireEvent.click(layer, { clientX: 24, clientY: 48 });
const input = () => screen.getByRole<HTMLTextAreaElement>("textbox");
const finish = () => fireEvent.keyDown(input(), { key: "Escape" });
const typeText = (value: string) => fireEvent.change(input(), { target: { value } });

beforeEach(() => {
  setLang("tr");
  vi.resetAllMocks();
  pageMarks.mockResolvedValue({ marks: [], skipped: false });
  editLine.mockResolvedValue(result);
  applyMark.mockResolvedValue(result);
});

describe("Metni düzenle", () => {
  it("reuses the page read on remount and reloads when its revision changes", async () => {
    const { view, makeLayer } = await setup();
    expect(editLines).toHaveBeenCalledExactlyOnceWith(1, 0);
    view.rerender(null);
    await act(async () => view.rerender(makeLayer()));
    expect(editLines).toHaveBeenCalledTimes(1);
    await act(async () => view.rerender(makeLayer("next")));
    expect(editLines).toHaveBeenCalledTimes(2);
  });

  it("leaves the core and history untouched when finishing an unchanged line", async () => {
    const { layer } = await setup();
    clickLine(layer);
    expect(input().value).toBe("Ada");
    expect(input().selectionStart).toBe(3);
    finish();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(editLine).not.toHaveBeenCalled();
    expect(applied).not.toHaveBeenCalled();
  });

  it("commits once using the exact line rectangle", async () => {
    const { layer } = await setup();
    clickLine(layer);
    typeText("Ada Yılmaz");
    finish();
    fireEvent.blur(input());
    await waitFor(() => expect(applied).toHaveBeenCalledExactlyOnceWith(result));
    expect(editLine).toHaveBeenCalledTimes(1);
    expect(editLine.mock.calls[0][2].line).toBe(line.rect);
    expect(editLine.mock.calls[0][2].text).toBe("Ada Yılmaz");
  });

  it("sends an empty replacement when the text is cleared", async () => {
    const { layer } = await setup();
    clickLine(layer);
    typeText("");
    finish();
    await waitFor(() => expect(editLine).toHaveBeenCalledWith(1, 0, expect.objectContaining({ text: "" })));
  });

  it.each(["source", "pending"] as const)("deletes a changed %s box with one call", async (source) => {
    const mark: Mark = { kind: "textBox", rect: line.rect, text: "Ada", font: line.nearest,
      bold: false, italic: false, size: 12, color: line.color, bake: true };
    if (source === "pending") {
      pageMarks.mockResolvedValue({ marks: [{ id: 8, mark, origin: { kind: "new" } }], skipped: false });
    }
    const { layer } = await setup({ lines: source === "source" ? [line] : [], scanned: false });
    clickLine(layer);
    typeText("Ada Yılmaz");
    await userEvent.click(screen.getByRole("button", { name: "Sil" }));
    await waitFor(() => expect(screen.queryByRole("textbox")).toBeNull());
    if (source === "source") {
      expect(editLine).toHaveBeenCalledExactlyOnceWith(1, 0, expect.objectContaining({ text: "" }));
      expect(applyMark).not.toHaveBeenCalled();
    } else {
      expect(applyMark).toHaveBeenCalledExactlyOnceWith(1, 0, {
        kind: "update", id: 8, mark: { ...mark, text: "" },
      });
      expect(editLine).not.toHaveBeenCalled();
    }
    expect(applied).toHaveBeenCalledOnce();
    expect(notice).not.toHaveBeenCalled();
  });

  it("flushes a changed line exactly once when the layer unmounts", async () => {
    const { layer, view } = await setup();
    clickLine(layer);
    typeText("Ada Yılmaz");
    view.unmount();
    await waitFor(() => expect(applied).toHaveBeenCalledOnce());
    expect(editLine).toHaveBeenCalledExactlyOnceWith(1, 0, expect.objectContaining({ text: "Ada Yılmaz" }));
  });

  it("reopens a pending box and updates it in one mark operation", async () => {
    const mark: Mark = { kind: "textBox", rect: line.rect, text: "Düzeltilmiş", font: line.nearest, original: line.original,
      bold: false, italic: false, size: 12, color: line.color, bake: true };
    pageMarks.mockResolvedValue({ marks: [{ id: 8, mark, origin: { kind: "new" } }], skipped: false });
    const { layer } = await setup({ lines: [], scanned: false });
    clickLine(layer);
    expect(input().value).toBe(mark.text);
    typeText("Yeniden");
    finish();
    await waitFor(() => expect(applyMark).toHaveBeenCalledExactlyOnceWith(1, 0, {
      kind: "update", id: 8, mark: { ...mark, text: "Yeniden" },
    }));
    expect(editLine).not.toHaveBeenCalled();
  });

  it.each(["source", "pending"] as const)("announces a missing style when committing a %s box", async (source) => {
    const mark: Mark = { kind: "textBox", rect: line.rect, text: "Düzeltilmiş", font: line.nearest, original: line.original,
      bold: false, italic: false, size: 12, color: line.color, bake: true };
    if (source === "pending") {
      pageMarks.mockResolvedValue({ marks: [{ id: 8, mark, origin: { kind: "new" } }], skipped: false });
    }
    const save = source === "source" ? editLine : applyMark;
    save.mockResolvedValue({ ...result, fontWarning: "styleMissing" });
    const { layer } = await setup({ lines: source === "source" ? [line] : [], scanned: false });
    clickLine(layer);
    await userEvent.click(screen.getByRole("button", { name: "Kalın" }));
    expect(notice).not.toHaveBeenCalled();
    finish();
    await waitFor(() => expect(notice).toHaveBeenCalledExactlyOnceWith(
      "Özgün yazı tipi bulunamadı; Times New Roman kullanıldı.",
    ));
    expect(save).toHaveBeenCalledTimes(1);
    if (source === "source") {
      expect(editLine.mock.calls[0][2]).toMatchObject({ bold: true, original: "Garamond" });
    } else {
      expect(applyMark.mock.calls[0][2]).toMatchObject({ mark: { bold: true, original: "Garamond" } });
    }
  });

  it("does not repeat a font notice when only the pending box text changes", async () => {
    const mark: Mark = { kind: "textBox", rect: line.rect, text: "Düzeltilmiş", font: line.nearest, original: line.original,
      bold: true, italic: false, size: 12, color: line.color, bake: true };
    pageMarks.mockResolvedValue({ marks: [{ id: 8, mark, origin: { kind: "new" } }], skipped: false });
    applyMark.mockResolvedValue({ ...result, fontWarning: "styleMissing" });
    const { layer } = await setup({ lines: [], scanned: false });
    clickLine(layer);
    typeText("Yeniden");
    finish();
    await waitFor(() => expect(applied).toHaveBeenCalledTimes(1));
    expect(notice).not.toHaveBeenCalled();
  });

  it("puts the original above the five fonts and keeps focus changes inside the editor", async () => {
    const { layer } = await setup();
    clickLine(layer);
    typeText("Yeni");
    await userEvent.click(screen.getByRole("button", { name: "Yazı tipi: Özgün: Garamond" }));
    const list = screen.getByRole("listbox");
    expect(within(list).getAllByRole("option").map((option) => option.textContent)).toEqual([
      "Özgün: Garamond", "Arial", "Calibri", "Times New Roman", "Segoe UI", "Courier New",
    ]);
    expect(within(list).getByRole("separator")).toBeInTheDocument();
    expect(editLine).not.toHaveBeenCalled();
    await userEvent.click(within(list).getByRole("option", { name: "Arial" }));
    await userEvent.click(document.body);
    await waitFor(() => expect(editLine).toHaveBeenCalledWith(1, 0, expect.objectContaining({ font: "arial", original: undefined })));
  });

  it("announces a scanned page and keeps that notice on an empty hit", async () => {
    const { layer } = await setup({ lines: [], scanned: true });
    expect(notice).toHaveBeenCalledWith("Bu sayfadaki yazı bir görüntü; düzenlenemez.");
    clickLine(layer);
    expect(notice).toHaveBeenCalledExactlyOnceWith("Bu sayfadaki yazı bir görüntü; düzenlenemez.");
  });

  it.each([
    ["skewed", "Eğik satırlar düzenlenemez."],
    ["unreadable", "Bu satırın metni okunamıyor."],
    ["sizeOutOfRange", "Bu boyuttaki yazı düzenlenemez."],
    ["complexScript", "Bu yazı türü düzenlenemez."],
    ["clipText", "Bu alandaki metin bir görselin biçimini oluşturuyor; düzenlenemez."],
    ["inField", "Form alanlarını Form doldur ile düzenleyin."],
  ] as const)("shows the hint for %s before opening an editor", async (status, message) => {
    const { layer } = await setup({ lines: [{ ...line, status }], scanned: false });
    clickLine(layer);
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(notice).toHaveBeenCalledWith(message);
  });

  it.each([
    ["noText", "Burada düzenlenecek metin yok."],
    ["skewed", "Eğik satırlar düzenlenemez."],
    ["unreadable", "Bu satırın metni okunamıyor."],
    ["sizeOutOfRange", "Bu boyuttaki yazı düzenlenemez."],
    ["complexScript", "Bu yazı türü düzenlenemez."],
    ["clipText", "Bu alandaki metin bir görselin biçimini oluşturuyor; düzenlenemez."],
    ["inField", "Form alanlarını Form doldur ile düzenleyin."],
    ["neighbourGlyphs", "Bu satır komşu metne çok yakın; düzenlenemez."],
    ["redactedArea", "Bu alan kalıcı silindi; buraya yazılamaz."],
    ["redactedString", "Bu metin bu sayfada kalıcı silindi; yeniden yazılamaz."],
    ["noRoom", "Metin bu satıra sığmıyor."],
  ] as const)("shows the edit-refused message for %s", async (reason, message) => {
    editLine.mockRejectedValueOnce(new CoreError("edit_refused", undefined, undefined, undefined, reason));
    const { layer } = await setup();
    clickLine(layer);
    typeText("Yeni");
    finish();
    await waitFor(() => expect(notice).toHaveBeenCalledWith(message));
    if (reason === "noRoom" || reason === "complexScript" || reason === "redactedString") {
      expect(input()).toHaveValue("Yeni");
      expect(input()).toHaveFocus();
    } else {
      expect(screen.queryByRole("textbox")).toBeNull();
    }
  });

  it("keeps the typed text after a missing glyph refusal and allows retry", async () => {
    editLine.mockRejectedValueOnce(new CoreError("edit_refused", undefined, undefined, undefined, "missingGlyph"));
    const { layer } = await setup();
    clickLine(layer);
    typeText("Yeni");
    finish();
    await waitFor(() => expect(notice).toHaveBeenCalledWith("Bu yazı tipinde bazı harfler yok; başka bir yazı tipi seçin."));
    expect(input().value).toBe("Yeni");
    expect(input()).toHaveFocus();
    await userEvent.click(screen.getByRole("button", { name: "Yazı tipi: Özgün: Garamond" }));
    await userEvent.click(screen.getByRole("option", { name: "Arial" }));
    await userEvent.keyboard("{Escape}");
    await waitFor(() => expect(applied).toHaveBeenCalledTimes(1));
    expect(editLine).toHaveBeenCalledTimes(2);
    expect(editLine.mock.lastCall?.[2]).toMatchObject({ font: "arial", original: undefined, text: "Yeni" });
  });

  it.each([
    ["notInstalled", "Özgün yazı tipi bulunamadı; Times New Roman kullanıldı."],
    ["styleMissing", "Özgün yazı tipi bulunamadı; Times New Roman kullanıldı."],
    ["unloadable", "Özgün yazı tipi bulunamadı; Times New Roman kullanıldı."],
    ["licenseForbids", "Özgün yazı tipinin lisansı gömmeye izin vermiyor; Times New Roman kullanıldı."],
  ] as const)("shows the font warning for %s", async (fontWarning, message) => {
    const { layer } = await setup({ lines: [{ ...line, original: undefined, fontWarning }], scanned: false });
    clickLine(layer);
    expect(notice).toHaveBeenCalledWith(message);
  });

  it.each([
    ["noText", "Bu alanda silinecek metin yok."],
    ["clipText", "Bu alandaki metin bir görselin biçimini oluşturuyor; yalnız metin silinemez."],
    ["unreachableText", "Bu alandaki metin silinemeyen bir katmanda."],
  ] as const)("preserves the redaction message for %s", async (reason, message) => {
    editLine.mockRejectedValueOnce(new CoreError("redact_refused", undefined, undefined, undefined, reason));
    const { layer } = await setup();
    clickLine(layer);
    typeText("Yeni");
    finish();
    await waitFor(() => expect(notice).toHaveBeenCalledWith(message));
  });

  it("finishes the first correction before opening the next line with one click", async () => {
    const next = { ...line, text: "İkinci", rect: { ...line.rect, y: 50 } };
    const { layer } = await setup({ lines: [line, next], scanned: false });
    clickLine(layer);
    typeText("Yeni");
    fireEvent.click(layer, { clientX: 24, clientY: 108 });
    await waitFor(() => expect(input().value).toBe("İkinci"));
    expect(editLine).toHaveBeenCalledExactlyOnceWith(1, 0, expect.objectContaining({ text: "Yeni" }));
  });

  it("drops the next line when finishing the current correction fails", async () => {
    const next = { ...line, text: "İkinci", rect: { ...line.rect, y: 50 } };
    editLine.mockRejectedValueOnce(new CoreError("edit_refused", undefined, undefined, undefined, "annotsChanged"));
    const { layer } = await setup({ lines: [line, next], scanned: false });
    clickLine(layer);
    typeText("Yeni");
    await act(async () => { fireEvent.click(layer, { clientX: 24, clientY: 108 }); });
    expect(notice).toHaveBeenCalledOnce();
    expect(screen.queryByRole("textbox")).toBeNull();
    await act(async () => { fireEvent.click(layer, { clientX: 24, clientY: 108 }); });
    expect(input()).toHaveValue("İkinci");
  });

  it("keeps focus outside after refusal and does not resubmit the untouched draft", async () => {
    const failure = new CoreError("edit_refused", undefined, undefined, undefined, "noRoom");
    editLine.mockRejectedValue(failure);
    const outside = document.createElement("button");
    document.body.appendChild(outside);
    const { layer, view } = await setup();
    try {
      clickLine(layer);
      typeText("Yeni");
      await userEvent.click(outside);
      await waitFor(() => expect(notice).toHaveBeenCalledOnce());
      expect(outside).toHaveFocus();
      await userEvent.click(outside);
      await act(async () => view.unmount());
      expect(notice).toHaveBeenCalledOnce();
      expect(editLine).toHaveBeenCalledOnce();
    } finally { outside.remove(); }
  });

  it("shows the fallback family for an unavailable correction style before applying", async () => {
    const styled = { ...line, correctionFont: { name: "Garamond", nearest: "timesNewRoman", refusals: [null, "styleMissing", null, "styleMissing"] } } satisfies LineInfo;
    const { layer } = await setup({ lines: [styled], scanned: false });
    clickLine(layer);
    await userEvent.click(screen.getByRole("button", { name: "Kalın" }));
    expect(screen.getByRole("button", { name: "Yazı tipi: Times New Roman" })).toBeInTheDocument();
    expect(input().style.fontFamily).not.toContain("Garamond");
    expect(editLine).not.toHaveBeenCalled();
  });

  it("offers the source font when reopening a correction saved with a standard font", async () => {
    const mark: Mark = { kind: "textBox", rect: line.rect, text: "Yeni", font: "arial", bold: false, italic: false, size: 12, color: line.color, bake: true };
    const box: MarkView = { id: 8, mark, origin: { kind: "new" },
      correctionFont: { name: "Garamond", nearest: "timesNewRoman", refusals: [null, null, null, null] } };
    pageMarks.mockResolvedValue({ marks: [box], skipped: false });
    const { layer } = await setup({ lines: [], scanned: false });
    clickLine(layer);
    await userEvent.click(screen.getByRole("button", { name: "Yazı tipi: Arial" }));
    await userEvent.click(screen.getByRole("option", { name: "Özgün: Garamond" }));
    expect(input().style.fontFamily).toContain("Garamond");
    finish();
    await waitFor(() => expect(applyMark).toHaveBeenCalledWith(1, 0, expect.objectContaining({ mark: expect.objectContaining({ original: "Garamond", font: "timesNewRoman" }) })));
  });

  it("explains that annotations changed when the correction is refused", async () => {
    editLine.mockRejectedValueOnce(new CoreError("edit_refused", undefined, undefined, undefined, "annotsChanged"));
    const { layer } = await setup();
    clickLine(layer);
    typeText("Yeni");
    finish();
    await waitFor(() => expect(notice).toHaveBeenCalledWith("Sayfadaki notlar değişti, yeniden deneyin."));
  });
});
