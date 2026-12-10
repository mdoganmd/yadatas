import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { CoreError, DEFAULT_SETTINGS, type Settings, type BatchExportOutcome, type BatchExportResult, type BatchOcrOutcome, type BatchOcrResult, type BatchTextProgress, type OcrLanguages } from "../api/core";
import { setLang } from "../i18n";
import { ConverterSheet } from "./ConverterSheet";

const ipc = vi.hoisted(() => ({
  ocr: vi.fn<(job: { inputs: { path: string }[]; outDir: string | null }, jobId: string) => Promise<BatchOcrResult>>(),
  exp: vi.fn<(job: { inputs: { path: string }[]; outDir: string | null; kind: "docx" | "txt"; ocr: boolean }, jobId: string) => Promise<BatchExportResult>>(),
  listenOcr: vi.fn<(cb: (event: BatchTextProgress<BatchOcrOutcome>) => void, jobId: string) => Promise<() => void>>(),
  listenExp: vi.fn<(cb: (event: BatchTextProgress<BatchExportOutcome>) => void, jobId: string) => Promise<() => void>>(),
  cancel: vi.fn(async (_jobId: string) => {}),
  langs: vi.fn<() => Promise<OcrLanguages>>(),
  open: vi.fn<(path: string, password?: string) => Promise<{ docId: number; pageCount: number; signed: boolean; encrypted: boolean }>>(),
  confirm: vi.fn<(names: string[]) => Promise<boolean>>(),
  folder: vi.fn(async (_path: string) => {}),
}));
vi.mock("../api/core", async (orig) => ({
  ...await orig<typeof import("../api/core")>(),
  batchOcr: ipc.ocr, batchExport: ipc.exp, onBatchOcrProgress: ipc.listenOcr, onBatchExportProgress: ipc.listenExp,
  cancelConvert: ipc.cancel, ocrLanguages: ipc.langs, openWorkspace: ipc.open, closeDocument: vi.fn(async () => {}),
  documentProperties: vi.fn(async () => ({ fileSize: 1024 })), openOutputFolder: ipc.folder,
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

const addRef = { current: null as null | ((paths: string[]) => void) };
const settings = { ...DEFAULT_SETTINGS, outputMode: "fixed" as const, outputDir: "D:\\Out" };
const notice = vi.fn();
const show = (over: Partial<Settings> = {}, jobGate = { current: false }) => render(<ConverterSheet settings={{ ...settings, ...over }} addRef={addRef} jobGate={jobGate} hidden={false} onClose={vi.fn()}
  confirmSignedFiles={ipc.confirm} onNotice={notice} onResult={vi.fn()} />);
const button = (name: string) => screen.getByRole("button", { name });
const radio = (name: string | RegExp) => screen.getByRole("radio", { name });
const add = async (...paths: string[]) => { await act(async () => addRef.current?.(paths)); };
const row = (name: string) => screen.getByText(name).closest(".cv-row") as HTMLElement;
const ocrSwitch = () => screen.getByRole("switch", { name: "Taranmış sayfaları OCR ile tanı" });
const WORD_NOTE = "Word çıktısı düzenlenebilir metindir; sayfa görünümü birebir korunmaz.";
const ocrDone = { cancelled: false, missingLangs: [] as BatchOcrResult["missingLangs"] };
const written = (path: string, ocrPages = 0, ocrFailed = 0, empty = false): BatchExportOutcome => ({ kind: "written", path, ocrPages, ocrFailed, empty, failedImages: 0 });

beforeEach(() => {
  setLang("tr");
  vi.clearAllMocks();
  ipc.exp.mockReset();
  ipc.ocr.mockReset();
  ipc.langs.mockReset().mockResolvedValue({ tr: true, en: true });
  ipc.listenOcr.mockReset().mockResolvedValue(vi.fn());
  ipc.listenExp.mockReset().mockResolvedValue(vi.fn());
  ipc.confirm.mockReset().mockResolvedValue(true);
  ipc.open.mockReset().mockImplementation(async (path, password) => {
    if (/locked/.test(path) && password !== "right") throw new CoreError(password ? "wrong_password" : "needs_password");
    return {
    docId: 1, pageCount: 4, signed: /signed/.test(path), encrypted: /enc|locked/.test(path),
  }; });
});

it("lists the three new converters and their option column", async () => {
  show();
  await waitFor(() => expect(ipc.langs).toHaveBeenCalled());
  expect(radio("PDF → aranabilir PDF (OCR)")).toBeEnabled();
  expect(radio("PDF → Word")).toBeInTheDocument();
  expect(radio("PDF → metin")).toBeInTheDocument();
  fireEvent.click(radio("PDF → aranabilir PDF (OCR)"));
  expect(screen.getByText("Ek seçenek yok")).toBeVisible();
  expect(screen.getByText("Taranmış sayfalara görünmez metin eklenir; özgün dosya değişmez (<ad>-ocr.pdf).")).toBeVisible();
  expect(screen.queryByRole("switch")).toBeNull();
  fireEvent.click(radio("PDF → Word"));
  expect(ocrSwitch()).toHaveAttribute("aria-checked", "true");
  expect(screen.getByText("Asıl dosya değişmez.")).toBeVisible();
  expect(screen.getByText("Çıktı: <ad>.docx")).toBeVisible();
  fireEvent.click(radio("PDF → metin"));
  expect(screen.getByText("Taranmış sayfalar da metne dökülür.")).toBeVisible();
  expect(screen.getByText("Çıktı: <ad>.txt (UTF-8) · sayfa araları boş satırla ayrılır.")).toBeVisible();
  expect(screen.queryByText(WORD_NOTE)).toBeNull();
  expect(screen.getByText(/UTF-8 metin \(\.txt\) dosyasına dönüştürülür/)).toBeVisible();
});

it("shows the Word note once in the option column, not in the rows", async () => {
  ipc.exp.mockResolvedValueOnce({ cancelled: false, missingLangs: [], outcomes: [written("D:\\Out\\a.docx"), written("D:\\Out\\b.docx")] });
  show();
  fireEvent.click(radio("PDF → Word"));
  await add("C:\\a.pdf", "C:\\b.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  expect(screen.getAllByText(WORD_NOTE)).toHaveLength(1);
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(screen.getAllByText(WORD_NOTE)).toHaveLength(1);
  expect(screen.getByText(WORD_NOTE).closest(".cv-opts")).not.toBeNull();
  expect(row("a.pdf")).toHaveTextContent("4 sayfa · a.docx");
});

it("reports OCR results, no-password notes and a note for pages that were not recognized (Word)", async () => {
  ipc.exp.mockResolvedValueOnce({ cancelled: false, missingLangs: ["en"], outcomes: [
    written("D:\\Out\\scan.docx", 3, 2), written("D:\\Out\\enc.docx"), { kind: "failed", code: "corrupt" },
  ] });
  show();
  fireEvent.click(radio("PDF → Word"));
  await add("C:\\scan.pdf", "C:\\enc.pdf", "C:\\bad.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(ipc.exp.mock.lastCall![0]).toMatchObject({ kind: "docx", ocr: true, outDir: "D:\\Out" });
  expect(row("scan.pdf")).toHaveTextContent("Taranmış sayfalar OCR ile tanındı.");
  expect(row("scan.pdf")).toHaveTextContent("2 sayfa tanınamadı");
  expect(row("enc.pdf")).toHaveTextContent("Çıktıda şifre yok; Word dosyası şifresiz kaydedildi.");
  expect(row("scan.pdf")).not.toHaveTextContent("Çıktıda şifre yok");
  expect(row("bad.pdf")).toHaveClass("is-fail");
  expect(screen.getByText("İngilizce OCR paketi Windows'ta kurulu değil; Ayarlar → Saat ve dil → Dil bölümünden ekleyebilirsiniz.")).toBeVisible();
  expect(screen.queryByText("Tamamlandı · özgün dosyalar değişmedi")).toBeNull();
  expect(screen.getByText("2 / 3 dosya").parentElement).toHaveTextContent("2 / 3 dosya dönüştürüldü · 1 hata");
});

it("says the text file has no password and shows the empty-output text for both OCR settings", async () => {
  ipc.exp.mockResolvedValueOnce({ cancelled: false, missingLangs: [], outcomes: [written("D:\\Out\\enc.txt", 0, 0, true)] });
  const { unmount } = show();
  fireEvent.click(radio("PDF → metin"));
  await add("C:\\enc.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(ocrSwitch());
  expect(ocrSwitch()).toHaveAttribute("aria-checked", "false");
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(ipc.exp.mock.lastCall![0]).toMatchObject({ kind: "txt", ocr: false });
  expect(row("enc.pdf")).toHaveTextContent("Çıktıda şifre yok; metin dosyası şifresiz kaydedildi.");
  expect(row("enc.pdf")).toHaveTextContent("Metin bulunamadı; taranmış sayfalar için 'Taranmış sayfaları OCR ile tanı'yı açın.");
  unmount();

  ipc.exp.mockResolvedValueOnce({ cancelled: false, missingLangs: [], outcomes: [written("D:\\Out\\scan.docx", 0, 0, true)] });
  show();
  fireEvent.click(radio("PDF → Word"));
  await add("C:\\scan.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(ipc.exp.mock.lastCall![0].ocr).toBe(true);
  expect(row("scan.pdf")).toHaveTextContent(/Metin bulunamadı\.$/);
  expect(row("scan.pdf")).not.toHaveTextContent("açın");
});

it("shows 'pages not recognized' on a file where no page could be recognized", async () => {
  ipc.ocr.mockResolvedValueOnce({ ...ocrDone, outcomes: [{ kind: "failed", code: "internal", pages: 3 }] });
  show();
  fireEvent.click(radio("PDF → aranabilir PDF (OCR)"));
  await add("C:\\scan.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(row("scan.pdf")).toHaveClass("is-fail");
  expect(row("scan.pdf")).toHaveTextContent("3 sayfa tanınamadı");
  expect(row("scan.pdf")).not.toHaveTextContent("Beklenmeyen");
});

it("shows 'pages not recognized' on a failed row while the batch is still running", async () => {
  ipc.ocr.mockReturnValueOnce(new Promise(() => {}));
  show();
  fireEvent.click(radio("PDF → aranabilir PDF (OCR)"));
  await add("C:\\a.pdf", "C:\\b.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.ocr).toHaveBeenCalled());
  const emit = ipc.listenOcr.mock.lastCall![0];
  await act(async () => emit({ kind: "started", file: 0 }));
  await act(async () => emit({ kind: "finished", file: 0, outcome: { kind: "failed", code: "internal", pages: 2 } }));
  expect(row("a.pdf")).toHaveTextContent("2 sayfa tanınamadı");
  expect(row("a.pdf")).not.toHaveTextContent("Beklenmeyen");
});

it("shows scanned and not-scanned OCR results with the missing-language line", async () => {
  ipc.ocr.mockResolvedValueOnce({ ...ocrDone, missingLangs: ["tr"], outcomes: [
    { kind: "written", path: "D:\\Out\\scan-ocr.pdf", recognized: 2, failed: 1 }, { kind: "noScannedPages" }, { kind: "noScannedPages" },
  ] });
  show();
  fireEvent.click(radio("PDF → aranabilir PDF (OCR)"));
  await add("C:\\scan.pdf", "C:\\text.pdf", "C:\\text2.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(ipc.ocr.mock.lastCall![0]).toMatchObject({ outDir: "D:\\Out" });
  expect(row("scan.pdf")).toHaveTextContent("4 sayfa · scan-ocr.pdf");
  expect(row("scan.pdf")).toHaveTextContent("Taranmış sayfalar OCR ile tanındı.");
  expect(row("scan.pdf")).toHaveTextContent("1 sayfa tanınamadı");
  expect(row("text.pdf")).toHaveTextContent("Bu dosyada taranmış sayfa yok.");
  expect(within(row("text.pdf")).getByText("yazılmadı")).toBeVisible();
  expect(screen.getByText("1 / 3 dosya").parentElement).toHaveTextContent("1 / 3 dosya dönüştürüldü · 2 taranmış sayfa yok");
  expect(screen.getByText(/^Türkçe OCR paketi Windows'ta kurulu değil/)).toBeVisible();
  fireEvent.click(button("Klasörü göster"));
  expect(ipc.folder).toHaveBeenCalledWith("D:\\Out");
});

it("asks about signed sources once for the whole OCR batch and never for Word or text", async () => {
  ipc.ocr.mockResolvedValue({ ...ocrDone, outcomes: [] });
  ipc.confirm.mockResolvedValueOnce(false);
  show();
  fireEvent.click(radio("PDF → aranabilir PDF (OCR)"));
  await add("C:\\a-signed.pdf", "C:\\b.pdf", "C:\\c-signed.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.confirm).toHaveBeenCalledTimes(1));
  expect(ipc.confirm).toHaveBeenLastCalledWith(["a-signed.pdf", "c-signed.pdf"]);
  expect(ipc.ocr).not.toHaveBeenCalled();
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.ocr).toHaveBeenCalledOnce());
  expect(ipc.confirm).toHaveBeenCalledTimes(2);
  expect(ipc.ocr.mock.lastCall![0].inputs.map(({ path }) => path)).toEqual(["C:\\a-signed.pdf", "C:\\b.pdf", "C:\\c-signed.pdf"]);
});

it("does not ask about signed sources for Word output", async () => {
  ipc.exp.mockResolvedValueOnce({ cancelled: false, missingLangs: [], outcomes: [written("D:\\Out\\a-signed.docx")] });
  show();
  fireEvent.click(radio("PDF → Word"));
  await add("C:\\a-signed.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(ipc.confirm).not.toHaveBeenCalled();
});

it("dims the OCR row and disables the OCR switch when no OCR language is installed", async () => {
  ipc.langs.mockResolvedValue({ tr: false, en: false });
  ipc.exp.mockResolvedValueOnce({ cancelled: false, missingLangs: [], outcomes: [written("D:\\Out\\a.docx")] });
  show();
  expect(await screen.findByText("Kurulu OCR dili yok; Windows Ayarlar'dan dil ekleyin.")).toBeVisible();
  expect(radio("PDF → aranabilir PDF (OCR)")).toBeDisabled();
  fireEvent.click(radio("PDF → Word"));
  expect(ocrSwitch()).toBeDisabled();
  expect(ocrSwitch()).toHaveAttribute("aria-checked", "false");
  expect(screen.getByText("Kurulu OCR dili olmadığı için kapalı.")).toBeVisible();
  await add("C:\\a.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(ipc.exp.mock.lastCall![0].ocr).toBe(false);
});

it("uses English texts and output names", async () => {
  setLang("en");
  ipc.ocr.mockResolvedValueOnce({ ...ocrDone, outcomes: [{ kind: "written", path: "D:\\Out\\scan-ocr.pdf", recognized: 1, failed: 0 }] });
  show();
  fireEvent.click(radio("PDF → searchable PDF (OCR)"));
  expect(screen.getByText("Invisible text is added to scanned pages; the original file stays unchanged (<name>-ocr.pdf).")).toBeVisible();
  expect(screen.getByText(/the output is <name>-ocr\.pdf/)).toBeVisible();
  fireEvent.click(radio("PDF → Word"));
  expect(screen.getByText("Output: <name>.docx")).toBeVisible();
  expect(screen.getByText(/each PDF becomes an editable <name>\.docx file/)).toBeVisible();
  fireEvent.click(radio("PDF → text"));
  expect(screen.getByText("Output: <name>.txt (UTF-8) · pages are separated by a blank line.")).toBeVisible();
  fireEvent.click(radio("PDF → searchable PDF (OCR)"));
  await add("C:\\scan.pdf");
  await waitFor(() => expect(screen.getByRole("button", { name: "Convert" })).toBeEnabled());
  fireEvent.click(screen.getByRole("button", { name: "Convert" }));
  await screen.findByText("OK");
  expect(row("scan.pdf")).toHaveTextContent("scan-ocr.pdf");
  expect(row("scan.pdf")).toHaveTextContent("Scanned pages were recognized with OCR.");
});

it("shows OCR preparing and page progress, and cancels the running job", async () => {
  let finish!: (result: BatchOcrResult) => void;
  ipc.ocr.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
  show();
  fireEvent.click(radio("PDF → aranabilir PDF (OCR)"));
  await add("C:\\a.pdf", "C:\\b.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.ocr).toHaveBeenCalled());
  const jobId = ipc.ocr.mock.lastCall![1];
  const emit = ipc.listenOcr.mock.lastCall![0];
  await act(async () => emit({ kind: "started", file: 0 }));
  expect(row("a.pdf")).toHaveTextContent("OCR hazırlanıyor…");
  await act(async () => emit({ kind: "page", file: 0, done: 1, total: 3 }));
  expect(row("a.pdf")).toHaveTextContent("1 / 3 sayfa");
  expect(screen.getByRole("progressbar", { name: "a.pdf" })).toHaveAttribute("aria-valuenow", "33");
  fireEvent.click(button("İptal"));
  await waitFor(() => expect(ipc.cancel).toHaveBeenCalledWith(jobId));
  await act(async () => finish({ ...ocrDone, cancelled: true, outcomes: [{ kind: "written", path: "D:\\Out\\a-ocr.pdf", recognized: 3, failed: 0 }] }));
  expect(await screen.findByText("Dönüştürme durduruldu")).toBeVisible();
  expect(row("a.pdf")).toHaveTextContent("a-ocr.pdf");
  expect(row("b.pdf")).not.toHaveTextContent("a-ocr.pdf");
});

it("shows a job error as a notice and keeps the files", async () => {
  ipc.ocr.mockRejectedValueOnce(new CoreError("ocr_unavailable"));
  const onNotice = vi.fn();
  render(<ConverterSheet settings={settings} addRef={addRef} jobGate={{ current: false }} hidden={false} onClose={vi.fn()}
    confirmSignedFiles={ipc.confirm} onNotice={onNotice} onResult={vi.fn()} />);
  fireEvent.click(radio("PDF → aranabilir PDF (OCR)"));
  await add("C:\\a.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(onNotice).toHaveBeenCalledWith(expect.stringContaining("OCR dili yok"), { kind: "error" }));
  expect(button("Dönüştür")).toBeEnabled();
});

const emitOf = <T,>(listen: { mock: { lastCall?: [(event: T) => void, string] } }) => listen.mock.lastCall!;

it("filters progress by the same job id that is passed to the OCR job", async () => {
  ipc.ocr.mockReturnValueOnce(new Promise(() => {}));
  show();
  fireEvent.click(radio("PDF → aranabilir PDF (OCR)"));
  await add("C:\\a.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.ocr).toHaveBeenCalled());
  expect(emitOf(ipc.listenOcr)[1]).toBe(ipc.ocr.mock.lastCall![1]);
});

it("shows Word export progress and uses the export job id for the listener", async () => {
  ipc.exp.mockReturnValueOnce(new Promise(() => {}));
  show();
  fireEvent.click(radio("PDF → Word"));
  await add("C:\\a.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.exp).toHaveBeenCalled());
  const [emit, jobId] = emitOf(ipc.listenExp);
  expect(jobId).toBe(ipc.exp.mock.lastCall![1]);
  await act(async () => emit({ kind: "page", file: 0, done: 2, total: 4 }));
  expect(row("a.pdf")).toHaveTextContent("2 / 4 sayfa");
  expect(screen.getByRole("progressbar", { name: "a.pdf" })).toHaveAttribute("aria-valuenow", "50");
});

it("shows an indeterminate row bar and a file-count total while no page events arrive (OCR off)", async () => {
  ipc.exp.mockReturnValueOnce(new Promise(() => {}));
  show();
  fireEvent.click(radio("PDF → Word"));
  fireEvent.click(ocrSwitch());
  await add("C:\\a.pdf", "C:\\b.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.exp).toHaveBeenCalled());
  const [emit] = emitOf(ipc.listenExp);
  const total = () => screen.getByRole("progressbar", { name: "Toplam" });
  await act(async () => emit({ kind: "started", file: 0 }));
  const bar = screen.getByRole("progressbar", { name: "a.pdf" });
  expect(bar).not.toHaveAttribute("aria-valuenow");
  expect(bar.querySelector(".cv-bar")).toHaveClass("is-indet");
  expect(bar).not.toHaveTextContent("%");
  expect(total()).toHaveAttribute("aria-valuenow", "0");
  await act(async () => emit({ kind: "finished", file: 0, outcome: written("D:\\Out\\a.docx") }));
  await act(async () => emit({ kind: "started", file: 1 }));
  expect(total()).toHaveAttribute("aria-valuenow", "50");
  expect(total()).toHaveTextContent("50");
});

it("makes the total bar indeterminate for a single file without page events", async () => {
  ipc.exp.mockReturnValueOnce(new Promise(() => {}));
  show();
  fireEvent.click(radio("PDF → Word"));
  fireEvent.click(ocrSwitch());
  await add("C:\\a.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.exp).toHaveBeenCalled());
  await act(async () => emitOf(ipc.listenExp)[0]({ kind: "started", file: 0 }));
  const total = screen.getByRole("progressbar", { name: "Toplam" });
  expect(total).not.toHaveAttribute("aria-valuenow");
  expect(total.querySelector(".cv-bar")).toHaveClass("is-indet");
  expect(total).not.toHaveTextContent("%");
});

it("shows no row bar while OCR is preparing; the info line stays and the bar appears with the page count", async () => {
  ipc.ocr.mockReturnValueOnce(new Promise(() => {}));
  show();
  fireEvent.click(radio("PDF → aranabilir PDF (OCR)"));
  await add("C:\\a.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.ocr).toHaveBeenCalled());
  const emit = ipc.listenOcr.mock.lastCall![0];
  await act(async () => emit({ kind: "started", file: 0 }));
  expect(row("a.pdf")).toHaveTextContent("OCR hazırlanıyor…");
  expect(screen.queryByRole("progressbar", { name: "a.pdf" })).toBeNull();
  expect(row("a.pdf").querySelector(".cv-info .cv-meta")).toBeInTheDocument(); // olağan bilgi satırı (sol sütun)
  expect(row("a.pdf").querySelector(".cv-info .cv-meta")).not.toHaveTextContent("OCR hazırlanıyor");
  await act(async () => emit({ kind: "page", file: 0, done: 1, total: 3 }));
  expect(screen.getByRole("progressbar", { name: "a.pdf" })).toHaveAttribute("aria-valuenow", "33");
});

it("drops OCR preparing and shows the sliding segment when a text PDF has no OCR targets (Word, OCR on)", async () => {
  ipc.exp.mockReturnValueOnce(new Promise(() => {}));
  show();
  fireEvent.click(radio("PDF → Word"));
  await add("C:\\a.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.exp).toHaveBeenCalled());
  const [emit] = emitOf(ipc.listenExp);
  await act(async () => emit({ kind: "started", file: 0 }));
  expect(row("a.pdf")).toHaveTextContent("OCR hazırlanıyor…");
  await act(async () => emit({ kind: "noOcrTargets", file: 0 }));
  expect(row("a.pdf")).not.toHaveTextContent("OCR hazırlanıyor");
  const bar = screen.getByRole("progressbar", { name: "a.pdf" });
  expect(bar).not.toHaveAttribute("aria-valuenow");
  expect(bar.querySelector(".cv-bar")).toHaveClass("is-indet");
  const total = screen.getByRole("progressbar", { name: "Toplam" });
  expect(total).not.toHaveAttribute("aria-valuenow");
});

it("the single-file total is indeterminate before the first file starts", async () => {
  ipc.exp.mockReturnValueOnce(new Promise(() => {}));
  show();
  fireEvent.click(radio("PDF → Word"));
  await add("C:\\a.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.exp).toHaveBeenCalled());
  const total = screen.getByRole("progressbar", { name: "Toplam" });
  expect(total).not.toHaveAttribute("aria-valuenow");
  expect(total).not.toHaveTextContent("%");
});

it("sends the password of an unlocked encrypted PDF to the Word export job", async () => {
  ipc.exp.mockResolvedValueOnce({ cancelled: false, missingLangs: [], outcomes: [written("D:\\Out\\ok.docx")] });
  show();
  fireEvent.click(radio("PDF → Word"));
  await add("C:\\locked.pdf", "C:\\ok.pdf", "C:\\locked2.pdf");
  const field = () => screen.getByLabelText("locked.pdf şifresi");
  await act(async () => {
    fireEvent.change(field(), { target: { value: "right" } });
    fireEvent.submit(field().closest("form")!);
  });
  await waitFor(() => expect(screen.queryByLabelText("locked.pdf şifresi")).toBeNull());
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(ipc.exp.mock.lastCall![0].inputs).toEqual([{ path: "C:\\locked.pdf", password: "right" }, { path: "C:\\ok.pdf", password: undefined }]);
});

it("no longer offers a password form on a locked row once the job is finished", async () => {
  ipc.exp.mockResolvedValueOnce({ cancelled: false, missingLangs: [], outcomes: [written("D:\\Out\\ok.docx")] });
  show();
  fireEvent.click(radio("PDF → Word"));
  await add("C:\\ok.pdf", "C:\\locked.pdf");
  await waitFor(() => expect(screen.getByLabelText("locked.pdf şifresi")).toBeInTheDocument());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(screen.queryByLabelText("locked.pdf şifresi")).toBeNull();
  expect(screen.getByText("Şifreli · şifre gerekli")).toBeInTheDocument();
});

it("does not show a file without scanned pages as converted while the job runs", async () => {
  ipc.ocr.mockReturnValueOnce(new Promise(() => {}));
  show();
  fireEvent.click(radio("PDF → aranabilir PDF (OCR)"));
  await add("C:\\a.pdf", "C:\\b.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.ocr).toHaveBeenCalled());
  await act(async () => ipc.listenOcr.mock.lastCall![0]({ kind: "finished", file: 0, outcome: { kind: "noScannedPages" } }));
  expect(row("a.pdf")).toHaveTextContent("Bu dosyada taranmış sayfa yok.");
  expect(within(row("a.pdf")).getByText("yazılmadı")).toBeVisible();
  expect(row("a.pdf").querySelector(".is-ok")).toBeNull();
  expect(screen.getByText("0 / 2 dosya").parentElement).toHaveTextContent("0 / 2 dosya dönüştürüldü");
});

it("keeps the empty-output line short when no OCR language is installed", async () => {
  ipc.langs.mockResolvedValue({ tr: false, en: false });
  ipc.exp.mockResolvedValueOnce({ cancelled: false, missingLangs: [], outcomes: [written("D:\\Out\\a.docx", 0, 0, true)] });
  show();
  await screen.findByText("Kurulu OCR dili yok; Windows Ayarlar'dan dil ekleyin.");
  fireEvent.click(radio("PDF → Word"));
  await add("C:\\a.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(row("a.pdf")).toHaveTextContent(/Metin bulunamadı\.$/);
  expect(row("a.pdf")).not.toHaveTextContent("açın");
});

it("links the faint OCR row to its explanation", async () => {
  ipc.langs.mockResolvedValue({ tr: false, en: false });
  show();
  const warn = await screen.findByText("Kurulu OCR dili yok; Windows Ayarlar'dan dil ekleyin.");
  expect(radio("PDF → aranabilir PDF (OCR)")).toHaveAccessibleDescription("Kurulu OCR dili yok; Windows Ayarlar'dan dil ekleyin.");
  expect(warn.closest(".cv-type-warn")).not.toBeNull();
});

it("reports the busy notice for a busy gate and for a busy backend", async () => {
  const gate = { current: true };
  show({}, gate);
  fireEvent.click(radio("PDF → Word"));
  await add("C:\\a.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  expect(notice).toHaveBeenLastCalledWith("Başka bir işlem sürüyor. Bitince yeniden deneyin.", { kind: "error" });
  expect(ipc.exp).not.toHaveBeenCalled();
  gate.current = false;
  ipc.exp.mockRejectedValueOnce(new CoreError("convert_busy"));
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.exp).toHaveBeenCalled());
  await waitFor(() => expect(notice).toHaveBeenCalledTimes(2));
  expect(gate.current).toBe(false);
});

it("writes next to the source (no output folder) in source-folder mode", async () => {
  ipc.exp.mockResolvedValue({ cancelled: false, missingLangs: [], outcomes: [written("C:\\src\\a.docx")] });
  ipc.ocr.mockResolvedValue({ ...ocrDone, outcomes: [] });
  const { unmount } = show({ outputMode: "source" });
  fireEvent.click(radio("PDF → Word"));
  await add("C:\\src\\a.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(ipc.exp.mock.lastCall![0].outDir).toBeNull();
  fireEvent.click(button("Klasörü göster"));
  expect(ipc.folder).toHaveBeenCalledWith("C:\\src");
  unmount();
  show({ outputMode: "source" });
  fireEvent.click(radio("PDF → aranabilir PDF (OCR)"));
  await add("C:\\src\\a.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.ocr).toHaveBeenCalled());
  expect(ipc.ocr.mock.lastCall![0].outDir).toBeNull();
});

it("locks the type list, Dosya ekle and row reordering after finishing", async () => {
  ipc.exp.mockResolvedValueOnce({ cancelled: false, missingLangs: [], outcomes: [written("D:\\Out\\a.docx"), written("D:\\Out\\b.docx")] });
  show();
  fireEvent.click(radio("PDF → Word"));
  await add("C:\\a.pdf", "C:\\b.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(ocrSwitch());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  for (const name of ["PDF → Word", "PDF → metin", "PDF → aranabilir PDF (OCR)"]) expect(radio(name)).toBeDisabled();
  expect(button("Dosya ekle")).toBeDisabled();
  const first = row("a.pdf");
  first.focus();
  fireEvent.keyDown(first, { key: "ArrowDown", ctrlKey: true });
  expect([...document.querySelectorAll(".cv-name")].map((n) => n.textContent)).toEqual(["a.pdf", "b.pdf"]);
});

it("shows one success mark per finished row and no icon on the OCR-recognised note", async () => {
  ipc.ocr.mockResolvedValueOnce({ ...ocrDone, outcomes: [{ kind: "written", path: "D:\\Out\\scan-ocr.pdf", recognized: 2, failed: 0 }] });
  show();
  fireEvent.click(radio("PDF → aranabilir PDF (OCR)"));
  await add("C:\\scan.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  const r = row("scan.pdf");
  expect(r.querySelectorAll(".cv-end.is-ok")).toHaveLength(1);
  expect(r.querySelectorAll(".ic")).toHaveLength(r.querySelectorAll(".cv-end .ic, .cv-grip .ic, .cv-rm .ic").length);
  expect(within(r).getByText("Taranmış sayfalar OCR ile tanındı.").closest(".cv-subnote")!.querySelector("svg")).toBeNull();
});

it("hides the draft note before a run", async () => {
  show();
  await add("C:\\a.pdf");
  expect(screen.queryByText(/Taslak · /)).toBeNull();
  expect(document.querySelector(".org-hint-pill")).toBeNull();
});

it("'Yeni dönüştürme' empties the list, keeps type, options and folder, and a second run works", async () => {
  ipc.exp.mockResolvedValue({ cancelled: false, missingLangs: [], outcomes: [written("D:\\Out\\a.txt")] });
  show();
  fireEvent.click(radio("PDF → metin"));
  await add("C:\\a.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(ocrSwitch());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  fireEvent.click(button("Yeni dönüştürme"));
  expect(screen.queryByRole("button", { name: "Yeni dönüştürme" })).toBeNull();
  expect(screen.queryByText("a.pdf")).toBeNull();
  expect(screen.queryByText("Tamam")).toBeNull();
  expect(radio("PDF → metin")).toBeChecked();
  expect(radio("PDF → metin")).toBeEnabled();
  expect(ocrSwitch()).toHaveAttribute("aria-checked", "false");
  expect(screen.getByText(/D:\\Out/)).toBeVisible();
  expect(button("Dönüştür")).toBeDisabled();
  await waitFor(() => expect(document.activeElement).toBe(document.querySelector(".bb-empty")));
  fireEvent.keyDown(document, { key: "z", ctrlKey: true });
  expect(screen.queryByText("a.pdf")).toBeNull();
  await add("C:\\b.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(ipc.exp).toHaveBeenCalledTimes(2);
  expect(ipc.exp.mock.lastCall![0]).toMatchObject({ kind: "txt", ocr: false, inputs: [{ path: "C:\\b.pdf" }] });
});
