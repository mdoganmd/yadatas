import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { DEFAULT_SETTINGS, type BatchExportOutcome, type BatchExportResult, type BatchMarkdownJob, type BatchMarkdownOutcome, type BatchMarkdownProgress, type BatchMarkdownResult,
  type BatchTextProgress, type Settings } from "../api/core";
import { setLang } from "../i18n";
import { en } from "../i18n/en";
import { tr } from "../i18n/tr";
import { ConverterSheet } from "./ConverterSheet";

const ipc = vi.hoisted(() => ({
  exp: vi.fn<(job: { inputs: { path: string }[]; outDir: string | null; kind: "docx" | "txt" | "md"; ocr: boolean; stripHeaders?: boolean; language?: string }, jobId: string) => Promise<BatchExportResult>>(),
  md: vi.fn<(job: BatchMarkdownJob, jobId: string) => Promise<BatchMarkdownResult>>(),
  listenExp: vi.fn<(cb: (event: BatchTextProgress<BatchExportOutcome>) => void, jobId: string) => Promise<() => void>>(),
  listenMd: vi.fn<(cb: (event: BatchMarkdownProgress) => void, jobId: string) => Promise<() => void>>(),
  langs: vi.fn(async () => ({ tr: true, en: true })),
  open: vi.fn<(path: string, password?: string) => Promise<{ docId: number; pageCount: number; signed: boolean; encrypted: boolean }>>(),
  cancel: vi.fn(async (_jobId: string) => {}),
  sizes: vi.fn<(paths: string[]) => Promise<(number | null)[]>>(),
  pick: vi.fn<(options: { filters: { name: string; extensions: string[] }[] }) => Promise<string[]>>(),
}));
vi.mock("../api/core", async (orig) => ({
  ...await orig<typeof import("../api/core")>(),
  batchExport: ipc.exp, batchMarkdownPdf: ipc.md, onBatchExportProgress: ipc.listenExp, onBatchMarkdownProgress: ipc.listenMd,
  cancelConvert: ipc.cancel, fileSizes: ipc.sizes, ocrLanguages: ipc.langs, openWorkspace: ipc.open, closeDocument: vi.fn(async () => {}),
  documentProperties: vi.fn(async () => ({ fileSize: 1024 })), openOutputFolder: vi.fn(async () => {}),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: ipc.pick }));

const addRef = { current: null as null | ((paths: string[]) => void) };
const settings: Settings = { ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:\\Out" };
const prefs = vi.fn();
const notice = vi.fn();
const show = (over: Partial<Settings> = {}, onMergeOutputs?: (paths: string[]) => void) => render(<ConverterSheet settings={{ ...settings, ...over }} addRef={addRef} jobGate={{ current: false }} hidden={false} onMergeOutputs={onMergeOutputs}
  onClose={vi.fn()} confirmSignedFiles={vi.fn(async () => true)} onNotice={notice} onPreferenceChange={prefs} onResult={vi.fn()} />);
const button = (name: string) => screen.getByRole("button", { name });
const radio = (name: string | RegExp) => screen.getByRole("radio", { name });
const add = async (...paths: string[]) => { await act(async () => addRef.current?.(paths)); };
const row = (name: string) => screen.getByText(name).closest(".cv-row") as HTMLElement;
const mdWritten = (path: string, over: Partial<Extract<BatchMarkdownOutcome, { kind: "written" }>> = {}): BatchMarkdownOutcome =>
  ({ kind: "written", path, failedImages: 0, webImages: 0, decoded1254: false, empty: false, overflowedTables: 0, ...over });
const expWritten = (path: string, over: Partial<Extract<BatchExportOutcome, { kind: "written" }>> = {}): BatchExportOutcome =>
  ({ kind: "written", path, ocrPages: 0, ocrFailed: 0, empty: false, failedImages: 0, ...over });
const runAll = async () => {
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
};

beforeEach(() => {
  setLang("tr");
  vi.clearAllMocks();
  ipc.exp.mockReset();
  ipc.md.mockReset();
  ipc.pick.mockReset();
  ipc.sizes.mockReset().mockImplementation(async (paths) => paths.map(() => 14336));
  ipc.listenExp.mockReset().mockResolvedValue(vi.fn());
  ipc.listenMd.mockReset().mockResolvedValue(vi.fn());
  ipc.open.mockReset().mockResolvedValue({ docId: 1, pageCount: 4, signed: false, encrypted: false });
});

it("lists Markdown → PDF under Görsel → PDF and PDF → Markdown last in the PDF group", () => {
  show();
  const names = [...document.querySelectorAll(".cv-types label")].map((l) => l.textContent);
  expect(names).toEqual(["Görsel → PDF", "Markdown → PDF", "Office → PDF", "UDF → PDF", "PDF → Görsel", "PDF → aranabilir PDF (OCR)", "PDF → Word", "PDF → metin", "PDF → Markdown"]);
});

it("PDF → Markdown: two switches on by default, drop hint, output note and the export call", async () => {
  show();
  fireEvent.click(radio("PDF → Markdown"));
  expect(screen.getByRole("switch", { name: "Taranmış sayfaları OCR ile tanı" })).toHaveAttribute("aria-checked", "true");
  expect(screen.getByRole("switch", { name: "Üst/alt bilgileri kaldır" })).toHaveAttribute("aria-checked", "true");
  expect(screen.getByText("Tekrarlayan üst bilgi, alt bilgi ve sayfa numaralarını atlar.")).toBeVisible();
  expect(screen.getByText("Çıktı: <ad>.md · görseller varsa <ad>_gorseller klasörüne konur.")).toBeVisible();
  expect(screen.getByText("ya da tıklayıp dosya seçin · her PDF, <ad>.md dosyasına dönüştürülür")).toBeVisible();
  ipc.exp.mockResolvedValueOnce({ cancelled: false, missingLangs: [], outcomes: [expWritten("D:\\Out\\a.md")] });
  await add("C:\\a.pdf");
  await runAll();
  expect(ipc.exp.mock.lastCall![0]).toEqual({ inputs: [{ path: "C:\\a.pdf", password: undefined }], outDir: "D:\\Out", kind: "md", ocr: true, stripHeaders: true, language: "tr" });
  expect(ipc.md).not.toHaveBeenCalled();
});

it("PDF → Markdown: the strip switch reaches the call and is remembered; English UI sends language en", async () => {
  setLang("en");
  show({ markdown: { stripHeaders: true } });
  fireEvent.click(radio("PDF → Markdown"));
  fireEvent.click(screen.getByRole("switch", { name: "Remove headers and footers" }));
  expect(prefs).toHaveBeenLastCalledWith({ markdown: { stripHeaders: false } });
  ipc.exp.mockResolvedValueOnce({ cancelled: false, missingLangs: [], outcomes: [expWritten("D:\\Out\\a.md")] });
  await add("C:\\a.pdf");
  await waitFor(() => expect(screen.getByRole("button", { name: "Convert" })).toBeEnabled());
  fireEvent.click(screen.getByRole("button", { name: "Convert" }));
  await screen.findByText("OK");
  expect(ipc.exp.mock.lastCall![0]).toMatchObject({ kind: "md", stripHeaders: false, language: "en" });
});

it("PDF → Markdown finished notes: OCR, no password, empty, failed images", async () => {
  ipc.exp.mockResolvedValueOnce({ cancelled: false, missingLangs: [], outcomes: [
    expWritten("D:\\Out\\scan.md", { ocrPages: 2 }), expWritten("D:\\Out\\enc.md"), expWritten("D:\\Out\\img.md", { failedImages: 3 }), expWritten("D:\\Out\\void.md", { empty: true }),
  ] });
  ipc.open.mockImplementation(async (path) => ({ docId: 1, pageCount: 4, signed: false, encrypted: /enc/.test(path) }));
  show();
  fireEvent.click(radio("PDF → Markdown"));
  await add("C:\\scan.pdf", "C:\\enc.pdf", "C:\\img.pdf", "C:\\void.pdf");
  await runAll();
  expect(row("scan.pdf")).toHaveTextContent("Taranmış sayfalar OCR ile tanındı.");
  expect(row("enc.pdf")).toHaveTextContent("Çıktıda şifre yok; Markdown dosyası şifresiz kaydedildi.");
  expect(row("img.pdf")).toHaveTextContent("3 resim çıkarılamadı.");
  expect(row("void.pdf")).toHaveTextContent("Metin bulunamadı.");
  expect(row("scan.pdf")).not.toHaveTextContent("resim çıkarılamadı");
});

it("Markdown → PDF: options, default paper by UI language, no PDF probe, call and remembered choices", async () => {
  const { unmount } = show();
  fireEvent.click(radio("Markdown → PDF"));
  expect(radio(/A4/)).toBeChecked();
  expect(screen.getByText("Kâğıt")).toBeVisible();
  expect(screen.getByText("Kenar boşluğu")).toBeVisible();
  expect(screen.getByText("Yazı boyutu")).toBeVisible();
  expect(screen.getByText("Çıktı: <ad>.pdf · başlıklar yer imi olarak eklenir.")).toBeVisible();
  expect(screen.getByText("Markdown dosyalarını buraya sürükleyin")).toBeVisible();
  expect(screen.getByText("ya da tıklayıp dosya seçin · her .md dosyası <ad>.pdf olur")).toBeVisible();
  expect(screen.queryByRole("switch")).toBeNull();
  fireEvent.click(radio(/Letter/));
  fireEvent.click(radio("Geniş"));
  fireEvent.click(radio("Büyük"));
  expect(prefs.mock.calls.map((c) => c[0])).toEqual([{ markdown: { paper: "letter" } }, { markdown: { margin: "wide" } }, { markdown: { size: "large" } }]);
  ipc.md.mockResolvedValueOnce({ cancelled: false, outcomes: [mdWritten("D:\\Out\\a.pdf"), mdWritten("D:\\Out\\b.pdf")] });
  await add("C:\\a.md", "C:\\b.markdown");
  await runAll();
  expect(ipc.md.mock.lastCall![0]).toEqual({ inputs: ["C:\\a.md", "C:\\b.markdown"], outDir: "D:\\Out", paper: "letter", margin: "wide", size: "large" });
  expect(ipc.open).not.toHaveBeenCalled();
  expect(ipc.exp).not.toHaveBeenCalled();
  unmount();

  show({ markdown: { paper: "letter", margin: "narrow", size: "small", stripHeaders: false } });
  fireEvent.click(radio("Markdown → PDF"));
  expect(radio(/Letter/)).toBeChecked();
  expect(radio("Dar")).toBeChecked();
  expect(radio("Küçük")).toBeChecked();
});

it("Markdown → PDF: default paper follows the UI language and bad stored values fall back", () => {
  setLang("en");
  show({ markdown: { margin: "bogus", size: null } });
  fireEvent.click(radio("Markdown → PDF"));
  expect(radio(/Letter/)).toBeChecked();
  expect(screen.getAllByRole("radio", { name: "Normal", checked: true })).toHaveLength(2);
});

it("Markdown → PDF finished notes: the five notes with their counts, and rows without notes", async () => {
  ipc.md.mockResolvedValueOnce({ cancelled: false, outcomes: [
    mdWritten("D:\\Out\\ok.pdf"),
    mdWritten("D:\\Out\\img.pdf", { failedImages: 2, webImages: 1 }),
    mdWritten("D:\\Out\\old.pdf", { decoded1254: true }),
    mdWritten("D:\\Out\\void.pdf", { empty: true }),
    mdWritten("D:\\Out\\wide.pdf", { overflowedTables: 4 }),
  ] });
  show();
  fireEvent.click(radio("Markdown → PDF"));
  await add("C:\\ok.md", "C:\\img.md", "C:\\old.md", "C:\\void.md", "C:\\wide.md");
  await runAll();
  expect(row("ok.md")).toHaveTextContent("ok.pdf");
  expect(row("ok.md").querySelector(".cv-subnote")).toBeNull();
  expect(row("img.md")).toHaveTextContent("2 resim eklenemedi.");
  expect(row("img.md")).toHaveTextContent("1 web resmi eklenmedi; uygulama internete bağlanmaz.");
  expect(row("old.md")).toHaveTextContent("Dosya UTF-8 değil; Türkçe Windows kodlamasıyla okundu.");
  expect(row("void.md")).toHaveTextContent("Dosya boş.");
  expect(row("wide.md")).toHaveTextContent("4 tablo sayfaya sığmadı.");
});

it("Markdown → PDF: only .md and .markdown files are converted; the file dialog filter is named", async () => {
  ipc.md.mockResolvedValueOnce({ cancelled: false, outcomes: [mdWritten("D:\\Out\\a.pdf")] });
  show();
  fireEvent.click(radio("Markdown → PDF"));
  await add("C:\\a.md", "C:\\notes.txt", "C:\\doc.pdf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  expect(screen.queryByText("notes.txt")).toBeNull();
  expect(screen.queryByText("doc.pdf")).toBeNull();
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(ipc.md.mock.lastCall![0].inputs).toEqual(["C:\\a.md"]);
});

it("Markdown → PDF: filtered-out files give one floating notice, also when all are filtered", async () => {
  show();
  fireEvent.click(radio("Markdown → PDF"));
  await add("C:/a.md", "C:/notes.txt", "C:/doc.pdf");
  expect(notice).toHaveBeenCalledTimes(1);
  expect(notice).toHaveBeenCalledWith("Yalnız .md ve .markdown dosyaları eklenebilir.");
  notice.mockClear();
  await add("C:/b.md");
  expect(notice).not.toHaveBeenCalled();
  await add("C:/x.txt");
  expect(notice).toHaveBeenCalledTimes(1);
});

it("Markdown → PDF row errors: 50 MB text for too-large files, unreadable text for corrupt ones", async () => {
  ipc.md.mockResolvedValueOnce({ cancelled: false, outcomes: [{ kind: "failed", code: "file_too_large" }, { kind: "failed", code: "corrupt" }] });
  show();
  fireEvent.click(radio("Markdown → PDF"));
  await add("C:/big.md", "C:/bad.md");
  await runAll();
  expect(row("big.md")).toHaveTextContent("Dosya çok büyük (en fazla 50 MB).");
  expect(row("bad.md")).toHaveTextContent("Bu Markdown dosyası okunamadı.");
});

it("file dialog for Markdown → PDF uses the Markdown filter (md, markdown)", async () => {
  ipc.pick.mockResolvedValueOnce(null as never);
  show();
  fireEvent.click(radio("Markdown → PDF"));
  fireEvent.click(button("Dosya ekle"));
  await waitFor(() => expect(ipc.pick).toHaveBeenCalled());
  expect(ipc.pick.mock.lastCall![0].filters).toEqual([{ name: "Markdown dosyaları", extensions: ["md", "markdown"] }]);
});

it("'Yeni dönüştürme' keeps the type and the Markdown options", async () => {
  ipc.md.mockResolvedValueOnce({ cancelled: false, outcomes: [mdWritten("D:\\Out\\a.pdf")] });
  show();
  fireEvent.click(radio("Markdown → PDF"));
  fireEvent.click(radio(/Letter/));
  fireEvent.click(radio("Geniş"));
  await add("C:\\a.md");
  await runAll();
  fireEvent.click(button("Yeni dönüştürme"));
  expect(radio("Markdown → PDF")).toBeChecked();
  expect(radio(/Letter/)).toBeChecked();
  expect(radio("Geniş")).toBeChecked();
  expect(screen.getByText("Markdown dosyalarını buraya sürükleyin")).toBeVisible();
});

it("Word and text exports keep their calls (no Markdown fields) and their notes (I10)", async () => {
  ipc.exp.mockResolvedValueOnce({ cancelled: false, missingLangs: [], outcomes: [expWritten("D:\\Out\\enc.docx", { failedImages: 5 })] });
  ipc.open.mockResolvedValue({ docId: 1, pageCount: 4, signed: false, encrypted: true });
  const { unmount } = show();
  fireEvent.click(radio("PDF → Word"));
  expect(screen.getByText("Asıl dosya değişmez.")).toBeVisible();
  expect(screen.getByText("Çıktı: <ad>.docx")).toBeVisible();
  expect(screen.queryByRole("switch", { name: "Üst/alt bilgileri kaldır" })).toBeNull();
  await add("C:\\enc.pdf");
  await runAll();
  expect(ipc.exp.mock.lastCall![0]).toEqual({ inputs: [{ path: "C:\\enc.pdf", password: undefined }], outDir: "D:\\Out", kind: "docx", ocr: true });
  expect(row("enc.pdf")).toHaveTextContent("Çıktıda şifre yok; Word dosyası şifresiz kaydedildi.");
  expect(row("enc.pdf")).not.toHaveTextContent("resim çıkarılamadı");
  unmount();

  ipc.exp.mockResolvedValueOnce({ cancelled: false, missingLangs: [], outcomes: [expWritten("D:\\Out\\enc.txt")] });
  show();
  fireEvent.click(radio("PDF → metin"));
  expect(screen.getByText("Taranmış sayfalar da metne dökülür.")).toBeVisible();
  expect(screen.getByText("Çıktı: <ad>.txt (UTF-8) · sayfa araları boş satırla ayrılır.")).toBeVisible();
  await add("C:\\enc.pdf");
  await runAll();
  expect(ipc.exp.mock.lastCall![0]).toEqual({ inputs: [{ path: "C:\\enc.pdf", password: undefined }], outDir: "D:\\Out", kind: "txt", ocr: true });
  expect(row("enc.pdf")).toHaveTextContent("Çıktıda şifre yok; metin dosyası şifresiz kaydedildi.");
});

it("every new Markdown message exists in Turkish and English, with the approved wording", () => {
  const keys = ["convert.toMarkdown", "convert.mdToPdf", "convert.stripHeaders", "convert.stripHeadersHint", "convert.outMd", "convert.noPasswordMd", "convert.paper", "convert.margin",
    "convert.textSize", "convert.narrow", "convert.wide", "convert.small", "convert.large", "convert.outPdfFromMd", "convert.mdFailedImages", "convert.mdWebImages", "convert.mdDecoded1254",
    "convert.mdEmpty", "convert.mdOverflowedTables", "convert.pdfFailedImages", "convert.mdDrop", "convert.mdDropHint", "convert.markdownDropHint", "convert.mdFilter", "convert.mdFileTooLarge", "convert.mdUnreadable", "convert.mdOnlyMd"] as const;
  for (const key of keys) {
    expect(tr[key], key).toBeTruthy();
    expect(en[key], key).toBeTruthy();
  }
  const approved: Record<(typeof keys)[number], [string, string]> = {
    "convert.toMarkdown": ["PDF → Markdown", "PDF → Markdown"],
    "convert.mdToPdf": ["Markdown → PDF", "Markdown → PDF"],
    "convert.stripHeaders": ["Üst/alt bilgileri kaldır", "Remove headers and footers"],
    "convert.stripHeadersHint": ["Tekrarlayan üst bilgi, alt bilgi ve sayfa numaralarını atlar.", "Skips repeating page headers, footers and page numbers."],
    "convert.outMd": ["Çıktı: <ad>.md · görseller varsa <ad>_gorseller klasörüne konur.", "Output: <name>.md · images, if any, go into the <name>_images folder."],
    "convert.noPasswordMd": ["Çıktıda şifre yok; Markdown dosyası şifresiz kaydedildi.", "The output has no password; the Markdown file was saved without one."],
    "convert.paper": ["Kâğıt", "Paper"], "convert.margin": ["Kenar boşluğu", "Margins"], "convert.textSize": ["Yazı boyutu", "Text size"],
    "convert.narrow": ["Dar", "Narrow"], "convert.wide": ["Geniş", "Wide"], "convert.small": ["Küçük", "Small"], "convert.large": ["Büyük", "Large"],
    "convert.outPdfFromMd": ["Çıktı: <ad>.pdf · başlıklar yer imi olarak eklenir.", "Output: <name>.pdf · headings become bookmarks."],
    "convert.mdFailedImages": ["{n} resim eklenemedi.", "{n} image(s) could not be added."],
    "convert.mdWebImages": ["{n} web resmi eklenmedi; uygulama internete bağlanmaz.", "{n} web image(s) not added; the app does not connect to the internet."],
    "convert.mdDecoded1254": ["Dosya UTF-8 değil; Türkçe Windows kodlamasıyla okundu.", "The file is not UTF-8; it was read with the Turkish Windows encoding."],
    "convert.mdEmpty": ["Dosya boş.", "The file is empty."],
    "convert.mdOverflowedTables": ["{n} tablo sayfaya sığmadı.", "{n} table(s) did not fit on the page."],
    "convert.pdfFailedImages": ["{n} resim çıkarılamadı.", "{n} image(s) could not be extracted."],
    "convert.mdDrop": ["Markdown dosyalarını buraya sürükleyin", "Drag Markdown files here"],
    "convert.mdDropHint": ["ya da tıklayıp dosya seçin · her .md dosyası <ad>.pdf olur", "or click to choose files · each .md file becomes <name>.pdf"],
    "convert.markdownDropHint": ["ya da tıklayıp dosya seçin · her PDF, <ad>.md dosyasına dönüştürülür", "or click to choose files · each PDF becomes a <name>.md file"],
    "convert.mdFilter": ["Markdown dosyaları", "Markdown files"],
    "convert.mdFileTooLarge": ["Dosya çok büyük (en fazla 50 MB).", "File is too large (50 MB maximum)."],
    "convert.mdUnreadable": ["Bu Markdown dosyası okunamadı.", "This Markdown file could not be read."],
    "convert.mdOnlyMd": ["Yalnız .md ve .markdown dosyaları eklenebilir.", "Only .md and .markdown files can be added."],
  };
  for (const key of keys) {
    expect(tr[key], key).toBe(approved[key][0]);
    expect(en[key], key).toBe(approved[key][1]);
  }
});

it("failed-image notes use the warning icon and style; the other notes keep the info icon", async () => {
  ipc.md.mockResolvedValueOnce({ cancelled: false, outcomes: [mdWritten("D:\\Out\\a.pdf", { failedImages: 1, decoded1254: true })] });
  show();
  fireEvent.click(radio("Markdown → PDF"));
  await add("C:\\a.md");
  await runAll();
  const notes = [...row("a.md").querySelectorAll(".cv-subnote")];
  expect(notes).toHaveLength(2);
  expect(notes[0]).toHaveClass("is-warn");
  expect(notes[0].querySelector("path")!.getAttribute("d")).toContain("M12 7.5v5"); // alert
  expect(notes[1].querySelector("path")!.getAttribute("d")).not.toContain("M12 7.5v5"); // info
});

it("switching type drops rows the new mode cannot take, both ways", async () => {
  show();
  await add("C:\\a.pdf", "C:\\b.pdf");
  fireEvent.click(radio("Markdown → PDF"));
  expect(screen.queryByText("a.pdf")).toBeNull();
  expect(screen.getByText("Markdown dosyalarını buraya sürükleyin")).toBeVisible();
  await add("C:\\n.md");
  fireEvent.click(radio("PDF → Markdown"));
  expect(screen.queryByText("n.md")).toBeNull();
  await add("C:\\c.pdf", "C:\\d.md");
  expect(screen.getByText("c.pdf")).toBeVisible();
  fireEvent.click(radio("Markdown → PDF"));
  expect(screen.queryByText("c.pdf")).toBeNull();
});

it("shows the .md file size before conversion and next to the output name afterwards", async () => {
  ipc.sizes.mockImplementation(async (paths) => paths.map(() => 14336));
  ipc.md.mockResolvedValueOnce({ cancelled: false, outcomes: [mdWritten("D:\\Out\\a.pdf")] });
  show();
  fireEvent.click(radio("Markdown → PDF"));
  await add("C:\\a.md");
  await waitFor(() => expect(row("a.md")).toHaveTextContent("14 KB"));
  await runAll();
  expect(row("a.md")).toHaveTextContent("14 KB · a.pdf");
});

it("the header-removal switch is described by its help text", () => {
  show();
  fireEvent.click(radio("PDF → Markdown"));
  const sw = screen.getByRole("switch", { name: "Üst/alt bilgileri kaldır" });
  expect(sw).toHaveAccessibleDescription("Tekrarlayan üst bilgi, alt bilgi ve sayfa numaralarını atlar.");
});

it("Markdown progress: listener gets the job id, events reach the row, it is removed after the run and late events are ignored", async () => {
  let emit: (event: BatchMarkdownProgress) => void = () => {};
  const unlisten = vi.fn();
  ipc.listenMd.mockImplementation(async (cb) => { emit = cb; return unlisten; });
  const jobs: ((r: BatchMarkdownResult) => void)[] = [];
  ipc.md.mockImplementation(() => new Promise<BatchMarkdownResult>((resolve) => { jobs.push(resolve); }));
  show();
  fireEvent.click(radio("Markdown → PDF"));
  await add("C:\\a.md");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.md).toHaveBeenCalledTimes(1));
  const firstEmit = emit;
  const id = ipc.listenMd.mock.lastCall![1];
  expect(ipc.md.mock.lastCall![1]).toBe(id);
  act(() => emit({ kind: "started", file: 0 }));
  expect(within(row("a.md")).getByRole("progressbar")).toBeInTheDocument();
  act(() => emit({ kind: "finished", file: 0, outcome: mdWritten("D:\\Out\\a.pdf") }));
  expect(row("a.md").querySelector(".cv-end.is-ok")).not.toBeNull();
  await act(async () => jobs[0]({ cancelled: false, outcomes: [mdWritten("D:\\Out\\a.pdf")] }));
  await screen.findByText("Tamam");
  expect(unlisten).toHaveBeenCalledTimes(1);

  fireEvent.click(button("Yeni dönüştürme"));
  await add("C:\\b.md");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.md).toHaveBeenCalledTimes(2));
  act(() => firstEmit({ kind: "finished", file: 0, outcome: mdWritten("D:\\Out\\old.pdf") }));
  expect(row("b.md").querySelector(".cv-end.is-ok")).toBeNull();
  expect(ipc.listenMd.mock.lastCall![1]).not.toBe(id);
  await act(async () => jobs[1]({ cancelled: false, outcomes: [mdWritten("D:\\Out\\b.pdf")] }));
});

it("Markdown cancel sends the job id to cancelConvert", async () => {
  ipc.md.mockImplementation(() => new Promise<BatchMarkdownResult>(() => {}));
  show();
  fireEvent.click(radio("Markdown → PDF"));
  await add("C:\\a.md");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.md).toHaveBeenCalled());
  fireEvent.click(button("İptal"));
  await waitFor(() => expect(ipc.cancel).toHaveBeenCalledWith(ipc.md.mock.lastCall![1]));
});

it("Markdown → PDF finish has no merge button even with two written outputs and onMergeOutputs set", async () => {
  ipc.md.mockResolvedValueOnce({ cancelled: false, outcomes: [mdWritten("D:\\Out\\a.pdf"), mdWritten("D:\\Out\\b.pdf")] });
  show({}, vi.fn());
  fireEvent.click(radio("Markdown → PDF"));
  await add("C:\\a.md", "C:\\b.md");
  await runAll();
  expect(screen.queryByRole("button", { name: "Birleştir" })).toBeNull();
});
