import { readFileSync } from "node:fs";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { CoreError, DEFAULT_SETTINGS, type ConvertJob, type ConvertProgress, type ConvertResult, type Settings } from "../api/core";
import { setLang } from "../i18n";
import { ResultCard, type ResultInfo } from "../shell/ResultCard";
import { ConverterSheet } from "./ConverterSheet";
import { converters } from "./converters";

const done = { files: [] as string[], failed: [] as ConvertResult["failed"], skipped: [] as string[], cancelled: false };
const ipc = vi.hoisted(() => ({
  convert: vi.fn<(job: ConvertJob, jobId: string) => Promise<ConvertResult>>(),
  cancel: vi.fn(async (_jobId: string) => {}),
  listen: vi.fn<(cb: (events: ConvertProgress[]) => void, jobId: string) => Promise<() => void>>(),
  probe: vi.fn(),
  open: vi.fn<(path: string, password?: string) => Promise<{ docId: number; pageCount: number }>>(),
  close: vi.fn(async (_id: number) => {}),
  folder: vi.fn(async (_path: string) => {}),
  pick: vi.fn(),
}));
vi.mock("../api/core", async (orig) => ({
  ...await orig<typeof import("../api/core")>(),
  convertFiles: ipc.convert, cancelConvert: ipc.cancel, onConvertProgress: ipc.listen,
  probeImages: ipc.probe,
  openWorkspace: ipc.open, closeDocument: ipc.close, documentProperties: vi.fn(async () => ({ fileSize: 1024 })), openOutputFolder: ipc.folder,
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: ipc.pick }));

const addRef = { current: null as null | ((paths: string[]) => void) };
const onResult = vi.fn<(result: ResultInfo) => void>();
const onClose = vi.fn();
const confirmSigned = async () => true;
const settings = { ...DEFAULT_SETTINGS, outputMode: "fixed" as const, outputDir: "D:\\Out" };
const show = (overrides: Partial<Settings> = {}) => render(<ConverterSheet settings={{ ...settings, ...overrides }} addRef={addRef} jobGate={{ current: false }} hidden={false} onClose={onClose} confirmSignedFiles={confirmSigned}
  onNotice={vi.fn()} onResult={onResult} />);
const button = (name: string) => screen.getByRole("button", { name });
const radio = (name: string | RegExp) => screen.getByRole("radio", { name });
const pdfMode = () => fireEvent.click(radio("PDF → Görsel"));
const add = async (...paths: string[]) => { await act(async () => addRef.current?.(paths)); };
const run = () => fireEvent.click(button("Dönüştür"));
const result = () => onResult.mock.lastCall![0];
const showResult = () => render(<ResultCard result={result()} onOpenFile={vi.fn()} onClose={vi.fn()} onError={vi.fn()} />);

beforeEach(() => {
  setLang("tr");
  vi.clearAllMocks();
  ipc.convert.mockReset().mockResolvedValue({ ...done, files: ["D:\\Out\\donusturulen.pdf"] });
  ipc.open.mockReset().mockResolvedValue({ docId: 1, pageCount: 7 });
  ipc.listen.mockResolvedValue(vi.fn());
  ipc.probe.mockReset().mockImplementation(async (paths: string[]) => paths.map((path) => {
    const kind = ({ jpg: "jpeg", png: "png", tif: "tiff", tiff: "tiff" } as Record<string, string>)[path.split(".").pop()!.toLowerCase()];
    return kind ? { path, kind, width: 12, height: 9, frames: 1, bytes: 1024 }
      : { path, code: "image_unsupported", format: path.endsWith(".webp") ? "WebP" : undefined };
  }));
});

it("failed_row_red_during_run", async () => {
  let finish!: (r: ConvertResult) => void;
  ipc.convert.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
  show();
  fireEvent.click(radio(/^Ayrı PDF/));
  await add("C:\\good.png", "C:\\bad.png", "C:\\running.tif", "C:\\queued.png");
  run();
  await waitFor(() => expect(ipc.convert).toHaveBeenCalled());
  await act(async () => {
    const update = ipc.listen.mock.lastCall![0];
    update([{ file: 0, done: 1, total: 1, outcome: { kind: "done", files: 1 } }]);
    update([{ file: 1, done: 1, total: 1, outcome: { kind: "failed", code: "image_invalid" } }]);
    update([{ file: 2, done: 1, total: 4 }]);
  });
  const row = (name: string) => screen.getByText(name).closest(".cv-row");
  expect(row("bad.png")).toHaveClass("is-fail");
  expect(row("bad.png")).toHaveTextContent("Görsel bozuk, okunamadı");
  expect(row("bad.png")?.querySelector(".is-ok")).toBeNull();
  expect(row("good.png")?.querySelector(".is-ok")).toBeInTheDocument();
  expect(screen.getByText("1 / 4 dosya").parentElement).toHaveTextContent("1 / 4 dosya dönüştürüldü · 1 hata");
  expect(screen.getByRole("progressbar", { name: "running.tif" })).toHaveAttribute("aria-valuenow", "25");
  expect(row("queued.png")).toHaveTextContent("PNG · 12×9 · 1 KB");
  expect(row("queued.png")).not.toHaveTextContent("Sırada");
  expect(within(row("queued.png") as HTMLElement).getByRole("button")).toBeDisabled();
  await act(async () => finish(done));
});

it("matches_probe_paths_and_marks_a_missing_result_failed", async () => {
  ipc.probe.mockResolvedValueOnce([
    { path: "C:\\broken.png", code: "image_invalid" },
    { path: "C:\\dnl.jpg", kind: "jpeg", width: 12, height: null, frames: 1, bytes: 1024 },
  ]);
  show();
  await add("C:\\dnl.jpg", "C:\\missing.png", "C:\\broken.png");
  const row = (name: string) => screen.getByText(name).closest('[role="listitem"]');
  expect(row("dnl.jpg")).toHaveTextContent("JPEG · 1 KB");
  for (const name of ["missing.png", "broken.png"]) {
    expect(row(name)).toHaveTextContent("Görsel bozuk, okunamadı");
    expect(row(name)).toHaveAttribute("aria-busy", "false");
  }
  expect(button("Dönüştür")).toBeEnabled();
});

it("sets the password form including its confirmation button to whole pixels at 65 percent", () => {
  const css = readFileSync("src/styles/base.css", "utf8");
  expect(css.match(/^\.cv-info \.bb-pw\{([^}]+)\}/m)?.[1]).toContain("width:round(down,65%,1px)");
});

it("pins_both_converter_progress_bars_to_six_pixels", () => {
  const css = readFileSync("src/styles/base.css", "utf8");
  const tokens = readFileSync("src/styles/tokens.css", "utf8");
  expect(css.match(/^\.cv-bar\{([^}]+)\}/m)?.[1]).toContain("height:var(--cv-bar-h)");
  const totalBar = css.match(/^\.cv-total \.cv-bar\{([^}]+)\}/m)?.[1];
  expect(totalBar).toBeDefined();
  expect(totalBar).not.toContain("height:");
  const height = tokens.match(/--cv-bar-h:\s*([^;]+)/)?.[1];
  const referenced = height?.match(/^var\((--[\w-]+)\)$/)?.[1];
  expect(referenced ? tokens.match(new RegExp(`(?:^|[\\s;])${referenced}:\\s*([^;]+)`))?.[1] : height).toBe("6px");
});

it.each(["published", "write failed", "cancelled"] as const)("single PDF keeps success pending until publication (%s)", async (ending) => {
  let finish!: (r: ConvertResult) => void;
  ipc.convert.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
  const { container } = show();
  await add("C:\\first.png", "C:\\second.tif");
  run();
  await waitFor(() => expect(ipc.convert).toHaveBeenCalled());
  const update = ipc.listen.mock.lastCall![0];
  await act(async () => {
    update([{ file: 0, done: 1, total: 1 }]);
    update([{ file: 1, done: 1, total: 2 }]);
  });
  expect(screen.getByRole("progressbar", { name: "first.png" })).toHaveAttribute("aria-valuenow", "100");
  expect(screen.getByRole("progressbar", { name: "second.tif" })).toHaveAttribute("aria-valuenow", "50");
  expect(container.querySelectorAll(".cv-end.is-ok")).toHaveLength(0);
  expect(screen.getByRole("progressbar", { name: "Toplam" })).toBeInTheDocument();
  await act(async () => update([{ file: 1, done: 2, total: 2 }]));
  expect(screen.getByRole("status")).toHaveTextContent("PDF yazılıyor…");
  expect(screen.queryByRole("progressbar", { name: "Toplam" })).toBeNull();
  expect(container.querySelectorAll(".cv-end.is-ok")).toHaveLength(0);
  const completed: ConvertProgress[] = [1, 2].map((total, file) => ({ file, done: total, total, outcome: { kind: "done", files: 0 } }));
  if (ending === "published") {
    await act(async () => update(completed));
    expect(container.querySelectorAll(".cv-end.is-ok")).toHaveLength(2);
    expect(screen.getByRole("status")).toHaveTextContent("PDF yazılıyor…");
  } else if (ending === "cancelled") {
    fireEvent.click(button("İptal"));
    expect(ipc.cancel).toHaveBeenCalledWith(ipc.convert.mock.lastCall![1]);
    await act(async () => update(completed));
    expect(container.querySelectorAll(".cv-end.is-ok")).toHaveLength(0);
  }
  await act(async () => finish({
    ...done,
    files: ending === "published" ? ["D:\\Out\\combined.pdf"] : [],
    failed: ending === "write failed" ? [{ path: "D:\\Out\\combined.pdf", code: "disk_full" }] : [],
    cancelled: ending === "cancelled",
  }));
  expect(result()).toMatchObject({ output: "singlePdf", cancelled: ending === "cancelled" });
});

it("shows_header_metadata_and_rejects_a_renamed_non_image", async () => {
  ipc.probe.mockResolvedValueOnce([
    { path: "C:\\camera.jpg", kind: "jpeg", width: 4032, height: 3024, frames: 1, bytes: 3250586 },
    { path: "C:\\scan.tif", kind: "tiff", width: 10, height: 20, frames: 12, bytes: 8808038 },
    { path: "C:\\renamed.jpg", code: "image_unsupported" },
    { path: "C:\\camera-ls.jpg", code: "image_unsupported", format: "JPEG-LS" },
  ]);
  show();
  await add("C:\\camera.jpg", "C:\\scan.tif", "C:\\renamed.jpg", "C:\\camera-ls.jpg");
  expect(screen.getByText("JPEG · 4032×3024 · 3,1 MB")).toBeInTheDocument();
  expect(screen.getByText("TIFF · 12 sayfa · 8,4 MB")).toBeInTheDocument();
  expect(within(screen.getByText("renamed.jpg").closest(".cv-row") as HTMLElement).getByText("desteklenmiyor")).toBeInTheDocument();
  expect(screen.getByText("JPG biçimi")).toBeInTheDocument();
  expect(screen.getByText("JPEG-LS biçimi")).toBeInTheDocument();
  run();
  await waitFor(() => expect(ipc.convert).toHaveBeenCalledWith(expect.objectContaining({ inputs: ["C:\\camera.jpg", "C:\\scan.tif"] }), expect.any(String)));
});

it("types_grouped_and_extensible", () => {
  const extra = { ...converters[0], id: "more", label: "convert.fromPdf" as const };
  converters.push(extra);
  try {
    show();
    const nav = within(screen.getByRole("radiogroup", { name: "Dönüşüm türü" }));
    expect(nav.getByText("PDF'E")).toBeInTheDocument();
    expect(nav.getByText("PDF'TEN")).toBeInTheDocument();
    expect(nav.getAllByRole("radio")).toHaveLength(10);
  } finally { converters.pop(); }
});

it("output_section_only_for_pdf_and_tiff", () => {
  show();
  expect(radio(/^Tek PDF/)).toBeChecked();
  fireEvent.click(radio(/^Ayrı PDF/));
  expect(screen.queryByLabelText("Çıktı dosya adı")).toBeNull();
  pdfMode();
  expect(screen.queryByRole("radiogroup", { name: "Çıktı" })).toBeNull();
  fireEvent.click(radio("JPEG"));
  expect(screen.queryByRole("radiogroup", { name: "Çıktı" })).toBeNull();
  fireEvent.click(radio("TIFF"));
  expect(radio(/^Tek TIFF/)).toBeChecked();
});

it.each([["tr", "donusturulen.pdf"], ["en", "converted.pdf"]] as const)("uses the %s converter default filename", (language, name) => {
  setLang(language);
  show();
  expect(screen.getByDisplayValue(name)).toBeInTheDocument();
});

it("unsupported_files_marked_and_skipped", async () => {
  show();
  await add("C:\\pic.JPG", "C:\\other.webp", "C:\\extra.heic", "C:\\file.xyz");
  expect(screen.getAllByText("desteklenmiyor")).toHaveLength(3);
  expect(screen.getByText("WebP biçimi")).toBeInTheDocument();
  expect(screen.getByText("HEIC biçimi")).toBeInTheDocument();
  expect(screen.getByText("XYZ biçimi")).toBeInTheDocument();
  expect(screen.getByText(/3 atlanacak/)).toBeInTheDocument();
  run();
  await waitFor(() => expect(ipc.convert).toHaveBeenCalledWith({
    kind: "imagesToPdf", inputs: ["C:\\pic.JPG"], size: "a4", outDir: "D:\\Out", separate: false, outStem: "donusturulen",
  }, expect.any(String)));
  await waitFor(() => expect(onResult).toHaveBeenCalled());
});

it("type_switch_remarks_rows", async () => {
  show();
  await add("C:\\pic.png", "C:\\doc.pdf");
  expect(within(screen.getByText("doc.pdf").closest('[role="listitem"]') as HTMLElement).getByText("desteklenmiyor")).toBeInTheDocument();
  await act(async () => pdfMode());
  expect(within(screen.getByText("pic.png").closest('[role="listitem"]') as HTMLElement).getByText("desteklenmiyor")).toBeInTheDocument();
  expect(button("Dönüştür")).toBeEnabled();
});

it("progress_and_cancel", async () => {
  let finish!: (r: ConvertResult) => void;
  const off = vi.fn();
  ipc.listen.mockResolvedValueOnce(off);
  ipc.convert.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
  show();
  pdfMode();
  await add("C:\\doc.pdf", "C:\\other.pdf", "C:\\skip.png");
  run();
  await waitFor(() => expect(ipc.convert).toHaveBeenCalled());
  await act(async () => {
    const update = ipc.listen.mock.lastCall![0];
    update([{ file: 0, done: 7, total: 7, outcome: { kind: "done", files: 7 } }]);
    update([{ file: 1, done: 7, total: 20 }]);
  });
  expect(screen.getByText("%35")).toBeInTheDocument();
  expect(screen.getByText("1 / 2 dosya").parentElement).toHaveTextContent("1 / 2 dosya dönüştürüldü");
  expect(screen.getByText("atlanacak")).toBeInTheDocument();
  expect(button("Dosya ekle")).toBeDisabled();
  expect(button("Dönüştür")).toBeDisabled();
  await add("C:\\late.pdf");
  expect(screen.queryByText("late.pdf")).toBeNull();
  fireEvent.click(button("İptal"));
  expect(ipc.cancel).toHaveBeenCalledTimes(1);
  expect(ipc.listen.mock.lastCall![1]).toBe(ipc.convert.mock.lastCall![1]);
  expect(ipc.cancel).toHaveBeenCalledWith(ipc.convert.mock.lastCall![1]);
  await act(async () => finish({ ...done, files: ["D:\\Out\\doc\\doc-sayfa-01.png"], cancelled: true }));
  expect(onResult).toHaveBeenCalled();
  expect(off).toHaveBeenCalledTimes(1);
});

it("one_failure_does_not_stop_others", async () => {
  ipc.convert.mockResolvedValueOnce({ ...done, files: ["D:\\Out\\good.pdf"], failed: [{ path: "C:\\bad.png", code: "image_invalid" }] });
  show();
  await add("C:\\bad.png", "C:\\good.png");
  run();
  await waitFor(() => expect(onResult).toHaveBeenCalled());
  expect(ipc.convert.mock.lastCall![0]).toMatchObject({ inputs: ["C:\\bad.png", "C:\\good.png"] });
  showResult();
  expect(screen.getByText("good.pdf")).toBeInTheDocument();
  expect(screen.getByText(/bad.png.*Görsel bozuk, okunamadı/)).toBeInTheDocument();
});

it("result_card_convert_lists_files", async () => {
  ipc.convert.mockResolvedValueOnce({ ...done, files: [
    "D:\\Out\\doc\\doc-sayfa-01.png", "D:\\Out\\doc\\doc-sayfa-02.png", "D:\\Out\\other\\other-sayfa-01.png",
  ] });
  show();
  pdfMode();
  await add("C:\\doc.pdf");
  run();
  await waitFor(() => expect(onResult).toHaveBeenCalled());
  showResult();
  expect(screen.getByRole("alertdialog", { name: "Dönüştürme tamamlandı" })).toBeInTheDocument();
  expect(screen.getByText("2 klasör · 3 görsel · D:\\Out")).toBeInTheDocument();
  expect(screen.getByText("doc")).toBeInTheDocument();
  expect(screen.getByText("other")).toBeInTheDocument();
  expect(screen.queryByText(/sayfa-01\.png/)).toBeNull();
  fireEvent.click(button("Klasörü göster"));
  expect(ipc.folder).toHaveBeenCalledWith("D:\\Out");
});

it("result_card_none_produced_and_cancelled", async () => {
  ipc.convert.mockResolvedValueOnce({ ...done, failed: [{ path: "C:\\bad.png", code: "image_invalid" }] })
    .mockResolvedValueOnce({ ...done, files: ["D:\\Out\\good.pdf"], cancelled: true });
  show();
  await add("C:\\bad.png");
  run();
  await waitFor(() => expect(onResult).toHaveBeenCalledTimes(1));
  const card = showResult();
  expect(screen.getByRole("alertdialog", { name: "Dönüştürülemedi" })).toBeInTheDocument();
  expect(screen.getByText(/Görsel bozuk, okunamadı/)).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Klasörü göster" })).toBeNull();
  card.unmount();
  run();
  await waitFor(() => expect(onResult).toHaveBeenCalledTimes(2));
  showResult();
  expect(screen.getByRole("alertdialog", { name: "Dönüştürme durduruldu" })).toBeInTheDocument();
  expect(screen.getByText("good.pdf")).toBeInTheDocument();
});

it.each(["completed", "failed", "cancelled"] as const)("result card lists both kinds of skipped inputs (%s)", (ending) => {
  render(<ResultCard result={{
    kind: "convert", output: "images", dir: "D:\\Out", warnings: [],
    files: ending === "completed" ? ["a", "b", "c", "d"].map((name) => `D:\\Out\\${name}\\page.png`) : [],
    errors: [], skipped: ["unsupported.webp"], locked: ["locked.pdf"], cancelled: ending === "cancelled",
  }} onOpenFile={vi.fn()} onClose={vi.fn()} onError={vi.fn()} />);
  expect(screen.getByText("unsupported.webp desteklenmiyor, atlandı.").closest(".rk-warn")).toBeInTheDocument();
  expect(screen.getByText("locked.pdf şifre girilmediği için atlandı.").closest(".rk-warn")).toBeInTheDocument();
  if (ending === "completed") {
    expect(screen.getByText("+1 daha")).toBeInTheDocument();
    expect(screen.queryByText("d")).toBeNull();
  }
});

it("result_card_caps_pdf_names_and_joins_unsupported_names", async () => {
  ipc.convert.mockResolvedValueOnce({ ...done, files: ["a", "b", "c", "d", "e"].map((name) => `D:\\Out\\${name}.pdf`) });
  show();
  fireEvent.click(radio(/^Ayrı PDF/));
  await add("C:\\good.png", "C:\\first.heic", "C:\\second.webp");
  run();
  await waitFor(() => expect(onResult).toHaveBeenCalled());
  showResult();
  expect(screen.getByText("5 dosya · D:\\Out")).toBeInTheDocument();
  expect(screen.getByText("+2 dosya daha")).toBeInTheDocument();
  expect(screen.queryByText("d.pdf")).toBeNull();
  expect(screen.getByText("first.heic ve second.webp desteklenmiyor, atlandı.")).toBeInTheDocument();
});

it("password_row_for_encrypted_pdf", async () => {
  ipc.open.mockRejectedValueOnce(new CoreError("needs_password")).mockRejectedValueOnce(new CoreError("wrong_password"));
  show();
  pdfMode();
  await add("C:\\locked.pdf");
  const field = () => screen.getByLabelText("locked.pdf şifresi");
  const submit = (password: string) => {
    fireEvent.change(field(), { target: { value: password } });
    fireEvent.submit(field().closest("form")!);
  };
  expect(button("Dönüştür")).toBeDisabled();
  await act(async () => submit("wrong"));
  expect(screen.getByText("Şifre yanlış.")).toBeInTheDocument();
  await act(async () => submit("right"));
  run();
  await waitFor(() => expect(ipc.convert).toHaveBeenCalledWith(expect.objectContaining({ inputs: [{ path: "C:\\locked.pdf", password: "right" }] }), expect.any(String)));
  expect(ipc.close).toHaveBeenCalledExactlyOnceWith(1);
});

it("skips_a_locked_pdf_and_keeps_a_pdf_whose_workspace_close_failed", async () => {
  ipc.open.mockRejectedValueOnce(new CoreError("needs_password"));
  ipc.close.mockRejectedValueOnce(new Error("close"));
  show();
  pdfMode();
  await add("C:\\locked.pdf", "C:\\ready.pdf");
  expect(screen.getByText("Şifreli · şifre gerekli")).toBeInTheDocument();
  expect(screen.getByText(/1 atlanacak/)).toBeInTheDocument();
  run();
  await waitFor(() => expect(onResult).toHaveBeenCalled());
  expect(ipc.convert.mock.lastCall![0]).toMatchObject({ inputs: [{ path: "C:\\ready.pdf" }] });
  expect(ipc.close).toHaveBeenCalledExactlyOnceWith(1);
  showResult();
  expect(screen.getByText("locked.pdf şifre girilmediği için atlandı.")).toBeInTheDocument();
});

it("range_with_no_matching_pages_does_not_start", async () => {
  show();
  pdfMode();
  await add("C:\\doc.pdf");
  fireEvent.click(radio("Aralık"));
  fireEvent.change(screen.getByLabelText("Sayfa aralığı"), { target: { value: "8-12" } });
  expect(screen.getByRole("alert")).toHaveTextContent('"8-12" belgede yok (1-7)');
  expect(button("Dönüştür")).toBeDisabled();
  run();
  expect(ipc.convert).not.toHaveBeenCalled();
});

it("closing_the_running_sheet_cancels_and_keeps_the_core_result", async () => {
  let finish!: (r: ConvertResult) => void;
  ipc.convert.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
  show();
  await add("C:\\pic.png");
  run();
  await waitFor(() => expect(ipc.convert).toHaveBeenCalled());
  fireEvent.keyDown(document, { key: "Escape" });
  expect(ipc.cancel).toHaveBeenCalledTimes(1);
  await act(async () => finish({ ...done, files: ["D:\\Out\\donusturulen.pdf"] }));
  expect(result()).toMatchObject({ cancelled: true, files: ["D:\\Out\\donusturulen.pdf"] });
  expect(onClose).toHaveBeenCalledTimes(1);
});

it("invalid_pdf_name_blocks_single_output_only", async () => {
  show();
  await add("C:\\pic.png");
  fireEvent.change(screen.getByLabelText("Çıktı dosya adı"), { target: { value: "CON.pdf" } });
  expect(button("Dönüştür")).toBeDisabled();
  expect(screen.getByRole("alert")).toHaveTextContent("Geçersiz dosya adı.");
  fireEvent.click(radio(/^Ayrı PDF/));
  expect(button("Dönüştür")).toBeEnabled();
});

it("source_folder_keeps_the_drive_root", async () => {
  show({ outputMode: "source" });
  await add("C:\\pic.png");
  run();
  await waitFor(() => expect(ipc.convert).toHaveBeenCalledWith(expect.objectContaining({ outDir: "C:\\" }), expect.any(String)));
});

it("range_applies_per_pdf", async () => {
  ipc.open.mockResolvedValueOnce({ docId: 1, pageCount: 7 }).mockResolvedValueOnce({ docId: 2, pageCount: 4 })
    .mockResolvedValueOnce({ docId: 3, pageCount: 2 });
  show();
  pdfMode();
  await add("C:\\long.pdf", "C:\\short.pdf", "C:\\tiny.pdf");
  fireEvent.click(radio("Aralık"));
  fireEvent.change(screen.getByLabelText("Sayfa aralığı"), { target: { value: "3-8" } });
  expect(screen.getByText('"3-8" belgede yok (1-2)')).toBeInTheDocument();
  run();
  await waitFor(() => expect(ipc.convert).toHaveBeenCalledWith(expect.objectContaining({
    inputs: [{ path: "C:\\long.pdf", pages: [2, 3, 4, 5, 6] }, { path: "C:\\short.pdf", pages: [2, 3] }],
  }), expect.any(String)));
});

it("row_error_texts", async () => {
  ipc.convert.mockResolvedValueOnce({ ...done, failed: [
    { path: "C:\\a.png", code: "image_invalid" },
    { path: "C:\\b.png", code: "file_too_large" },
    { path: "C:\\c.tiff", code: "page_too_large", page: 3 },
    { path: "C:\\d.png", code: "not_found" },
    { path: "C:\\e.png", code: "invalid_pages" },
  ] });
  show();
  await add("C:\\a.png", "C:\\b.png", "C:\\c.tiff", "C:\\d.png", "C:\\e.png");
  run();
  await waitFor(() => expect(onResult).toHaveBeenCalled());
  showResult();
  for (const reason of ["Görsel bozuk, okunamadı", "Dosya çok büyük (en fazla 500 MB).", "3. sayfa çok büyük, atlandı.", "Dosya bulunamadı.", "Beklenmeyen bir hata oluştu."]) {
    expect(screen.getByText((text) => text.endsWith(reason))).toBeInTheDocument();
  }
});
