import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { DEFAULT_SETTINGS, type BatchOfficeOutcome, type BatchOfficeProgress, type BatchOfficeResult, type OfficeApps, type Settings } from "../api/core";
import { setLang } from "../i18n";
import { Icon, type IconName } from "../icons/Icon";
import { ConverterSheet } from "./ConverterSheet";

const ipc = vi.hoisted(() => ({
  office: vi.fn<(job: { inputs: string[]; outDir: string | null }, jobId: string) => Promise<BatchOfficeResult>>(),
  listen: vi.fn<(cb: (event: BatchOfficeProgress) => void, jobId: string) => Promise<() => void>>(),
  apps: vi.fn<() => Promise<OfficeApps>>(),
  langs: vi.fn(async () => ({ tr: true, en: true })),
  cancel: vi.fn(async (_jobId: string) => {}),
  sizes: vi.fn<(paths: string[]) => Promise<(number | null)[]>>(),
  pick: vi.fn(),
}));
vi.mock("../api/core", async (orig) => ({
  ...await orig<typeof import("../api/core")>(),
  batchOfficePdf: ipc.office, onBatchOfficeProgress: ipc.listen, officeApps: ipc.apps,
  cancelConvert: ipc.cancel, fileSizes: ipc.sizes, ocrLanguages: ipc.langs, openOutputFolder: vi.fn(async () => {}),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: ipc.pick }));

const addRef = { current: null as null | ((paths: string[]) => void) };
const settings: Settings = { ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:\\Out" };
const notice = vi.fn();
const show = (onMergeOutputs?: (paths: string[]) => void) => render(<ConverterSheet settings={settings} addRef={addRef} jobGate={{ current: false }} hidden={false} onMergeOutputs={onMergeOutputs}
  onClose={vi.fn()} confirmSignedFiles={vi.fn(async () => true)} onNotice={notice} onResult={vi.fn()} />);
const button = (name: string) => screen.getByRole("button", { name });
const radio = (name: string | RegExp) => screen.getByRole("radio", { name });
const add = async (...paths: string[]) => { await act(async () => addRef.current?.(paths)); };
const row = (name: string) => screen.getByText(name).closest(".cv-row") as HTMLElement;
const written = (path: string): BatchOfficeOutcome => ({ kind: "written", path });
const openOffice = async () => { fireEvent.click(radio("Office → PDF")); await act(async () => {}); };

beforeEach(() => {
  setLang("tr");
  vi.clearAllMocks();
  ipc.office.mockReset();
  ipc.listen.mockReset().mockResolvedValue(vi.fn());
  ipc.apps.mockReset().mockResolvedValue({ word: true, excel: true, powerpoint: true });
  ipc.sizes.mockReset().mockImplementation(async (paths) => paths.map(() => 14336));
});

it("office entry sits under markdown in PDF'E", () => {
  show();
  const names = [...document.querySelectorAll(".cv-types label")].map((l) => l.textContent);
  expect(names.slice(0, 3)).toEqual(["Görsel → PDF", "Markdown → PDF", "Office → PDF"]);
});

it("adds mixed office files with kind icons", async () => {
  show();
  await openOffice();
  await add("C:\\a.docx", "C:\\b.xlsx", "C:\\c.pptx");
  expect(document.querySelectorAll(".cv-row")).toHaveLength(3);
  const d = (name: string) => row(name).querySelector(".cv-th path:last-child")!.getAttribute("d");
  expect(d("a.docx")).toContain("M10 11.5h3.5"); // officeText
  expect(d("b.xlsx")).toContain("M13 11.5v6"); // officeGrid
  expect(d("c.pptx")).toContain("M13 15.5v2.5"); // officeSlide
  await waitFor(() => expect(row("a.docx")).toHaveTextContent("DOCX · 14 KB"));
});

it("drops non-office rows on switch", async () => {
  show();
  fireEvent.click(radio("Markdown → PDF"));
  await add("C:\\n.md");
  expect(screen.getByText("n.md")).toBeVisible();
  await openOffice();
  expect(screen.queryByText("n.md")).toBeNull();
  expect(notice).toHaveBeenCalledWith("Yalnız Word, Excel ve PowerPoint dosyaları eklenir.");
  await add("C:\\a.docx");
  fireEvent.click(radio("Markdown → PDF"));
  expect(screen.queryByText("a.docx")).toBeNull();
});

it("runs batchOfficePdf with outDir; indeterminate bar on start, check on finish", async () => {
  let emit: (event: BatchOfficeProgress) => void = () => {};
  ipc.listen.mockImplementation(async (cb) => { emit = cb; return () => {}; });
  let finish: (r: BatchOfficeResult) => void = () => {};
  ipc.office.mockImplementation(() => new Promise<BatchOfficeResult>((resolve) => { finish = resolve; }));
  show();
  await openOffice();
  await add("C:\\a.docx", "C:\\b.xlsx");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.office).toHaveBeenCalledTimes(1));
  expect(ipc.office.mock.lastCall![0]).toEqual({ inputs: ["C:\\a.docx", "C:\\b.xlsx"], outDir: "D:\\Out" });
  expect(ipc.office.mock.lastCall![1]).toBe(ipc.listen.mock.lastCall![1]);
  act(() => emit({ kind: "started", file: 0 }));
  expect(row("a.docx")).toHaveTextContent("Çevriliyor…");
  const bar = within(row("a.docx")).getByRole("progressbar");
  expect(bar).not.toHaveAttribute("aria-valuenow");
  act(() => emit({ kind: "finished", file: 0, outcome: written("D:\\Out\\a.pdf") }));
  expect(row("a.docx").querySelector(".cv-end.is-ok")).not.toBeNull();
  await act(async () => finish({ cancelled: false, outcomes: [written("D:\\Out\\a.pdf"), written("D:\\Out\\b.pdf")] }));
  await screen.findByText("Tamam");
  expect(row("b.xlsx")).toHaveTextContent("14 KB · b.pdf");
});

it("failed reasons shown", async () => {
  ipc.office.mockResolvedValueOnce({ cancelled: false, outcomes: [{ kind: "failed", code: "office_encrypted" }, { kind: "failed", code: "office_timeout" }] });
  show();
  await openOffice();
  await add("C:\\a.docx", "C:\\b.docx");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(row("a.docx")).toHaveTextContent("Şifreli — açılamadı");
  expect(row("b.docx")).toHaveTextContent("Zaman aşımı — Office yanıt vermedi");
});

it("convert_busy rejection shows the existing busy message", async () => {
  const { CoreError } = await import("../api/core");
  ipc.office.mockRejectedValueOnce(new CoreError("convert_busy"));
  show();
  await openOffice();
  await add("C:\\a.docx");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(notice).toHaveBeenCalledWith("Başka bir işlem sürüyor. Bitince yeniden deneyin.", { kind: "error" }));
});

it("cancel sends the job id and puts the sheet in the stopping state", async () => {
  ipc.office.mockImplementation(() => new Promise<BatchOfficeResult>(() => {}));
  show();
  await openOffice();
  await add("C:\\a.docx");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.office).toHaveBeenCalled());
  fireEvent.click(button("İptal"));
  await waitFor(() => expect(ipc.cancel).toHaveBeenCalledWith(ipc.office.mock.lastCall![1]));
  expect(button("İptal")).toBeDisabled();
});

it("office missing: dimmed but selectable entry with tip, body text, add and run disabled", async () => {
  ipc.apps.mockResolvedValue({ word: false, excel: false, powerpoint: false });
  show();
  const input = radio("Office → PDF");
  await waitFor(() => expect(input).toHaveAttribute("aria-disabled", "true"));
  expect(input).not.toBeDisabled();
  expect(input).toHaveAccessibleDescription("Microsoft Office gerekir");
  expect(document.querySelector(".cv-tip")).toBeNull();
  fireEvent.mouseEnter(input.closest("label")!);
  expect(document.querySelector(".cv-tip")).toHaveTextContent("Microsoft Office gerekir");
  fireEvent.mouseLeave(input.closest("label")!);
  expect(document.querySelector(".cv-tip")).toBeNull();
  expect(document.querySelector(".cv-type-warn")).toBeNull();
  fireEvent.click(input);
  expect(radio("Office → PDF")).toBeChecked();
  expect(screen.getByText("Office belgelerini PDF'e çevirmek için bu bilgisayarda Microsoft Office kurulu olmalı.")).toBeVisible();
  expect(button("Dosya ekle")).toBeDisabled();
  expect(button("Dönüştür")).toBeDisabled();
  await add("C:\\a.docx");
  expect(document.querySelectorAll(".cv-row")).toHaveLength(0);
});

it("partial office ok: entry stays enabled", async () => {
  ipc.apps.mockResolvedValue({ word: true, excel: false, powerpoint: false });
  show();
  await act(async () => {});
  expect(radio("Office → PDF")).not.toHaveAttribute("aria-disabled");
  expect(radio("Office → PDF")).not.toHaveAccessibleDescription("Microsoft Office gerekir");
  fireEvent.click(radio("Office → PDF"));
  expect(button("Dosya ekle")).toBeEnabled();
});

it("ocr noLang unchanged: OCR stays disabled with its inline warning, office is not dimmed by it", async () => {
  ipc.langs.mockResolvedValueOnce({ tr: false, en: false });
  show();
  await screen.findByText("Kurulu OCR dili yok; Windows Ayarlar'dan dil ekleyin.");
  expect(radio("PDF → aranabilir PDF (OCR)")).toBeDisabled();
  expect(radio("Office → PDF")).toBeEnabled();
});

it("options column texts: four info lines and the output note, no switch", async () => {
  show();
  await openOffice();
  for (const text of ["Word: son hâl, açıklamasız; başlıklar yer imi olur.", "Excel: görünür sayfalar, kendi yazdırma ayarlarıyla.",
    "PowerPoint: yalnız slaytlar.", "Makrolar çalıştırılmaz.", "Çıktı: <ad>.pdf"]) expect(screen.getByText(text)).toBeVisible();
  expect(screen.queryByRole("switch")).toBeNull();
  const notes = ["Word: son", "Excel: görünür", "PowerPoint: yalnız", "Makrolar"].map((s) => screen.getByText((c) => c.startsWith(s)).closest("p")!);
  expect(notes.map((p) => p.className)).toEqual(["cv-note is-word", "cv-note is-excel", "cv-note is-ppt", "cv-note"]);
  const ref = (name: IconName) => render(<Icon name={name} />).container.querySelector("svg")!.innerHTML;
  ["officeText", "officeGrid", "officeSlide", "info"].forEach((name, i) => expect(notes[i].querySelector("svg")!.innerHTML).toBe(ref(name as IconName)));
});

it("office missing: the explanation shows even when a carried-over .docx row exists", async () => {
  ipc.apps.mockResolvedValue({ word: false, excel: false, powerpoint: false });
  show();
  await add("C:\a.docx"); // Görsel türünde "desteklenmiyor" satırı olarak durur
  await act(async () => {});
  fireEvent.click(radio("Office → PDF"));
  expect(screen.getByText("Office belgelerini PDF'e çevirmek için bu bilgisayarda Microsoft Office kurulu olmalı.")).toBeVisible();
});

it("English texts for the working state and the missing tip", async () => {
  setLang("en");
  ipc.apps.mockResolvedValue({ word: false, excel: false, powerpoint: false });
  show();
  const input = screen.getByRole("radio", { name: "Office → PDF" });
  await waitFor(() => expect(input).toHaveAccessibleDescription("Microsoft Office required"));
});

it("tip is centred on the row in whole pixels and hides on scroll", async () => {
  ipc.apps.mockResolvedValue({ word: false, excel: false, powerpoint: false });
  show();
  const label = (await waitFor(() => { const l = radio("Office → PDF").closest("label")!; expect(radio("Office → PDF")).toHaveAttribute("aria-disabled"); return l; }));
  document.documentElement.style.setProperty("--tip-h", "26px");
  label.getBoundingClientRect = () => ({ left: 0, right: 252, top: 100, bottom: 132, width: 252, height: 32, x: 0, y: 100, toJSON() {} });
  fireEvent.mouseEnter(label);
  expect((document.querySelector(".cv-tip") as HTMLElement).style.top).toBe("103px"); // (32 - 26) / 2 = 3
  fireEvent.scroll(document.querySelector(".cv-types")!);
  expect(document.querySelector(".cv-tip")).toBeNull();
});

const runOffice = async (outcomes: BatchOfficeOutcome[], onMerge = vi.fn()) => {
  ipc.office.mockResolvedValueOnce({ cancelled: false, outcomes });
  show(onMerge);
  await openOffice();
  await add(...outcomes.map((_, i) => `C:\\f${i}.docx`));
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  return onMerge;
};

it("merge shown only with two outputs", async () => {
  await runOffice([written("D:\\Out\\a.pdf"), written("D:\\Out\\b.pdf")]);
  expect(button("Birleştir")).toBeVisible();
});

it("merge hidden with a single output", async () => {
  await runOffice([written("D:\\Out\\a.pdf"), { kind: "failed", code: "office_timeout" }]);
  expect(screen.queryByRole("button", { name: "Birleştir" })).toBeNull();
});

it("merge hands outputs in order", async () => {
  const onMerge = await runOffice([written("D:\\Out\\a.pdf"), { kind: "failed", code: "office_timeout" }, written("D:\\Out\\c.pdf")]);
  fireEvent.click(button("Birleştir"));
  expect(onMerge).toHaveBeenCalledWith(["D:\\Out\\a.pdf", "D:\\Out\\c.pdf"]);
});

it("office missing does not block other types (Görsel → PDF, Markdown → PDF)", async () => {
  ipc.apps.mockResolvedValue({ word: false, excel: false, powerpoint: false });
  show();
  await act(async () => {});
  fireEvent.click(radio("Görsel → PDF"));
  expect(button("Dosya ekle")).toBeEnabled();
  fireEvent.click(radio("Markdown → PDF"));
  expect(button("Dosya ekle")).toBeEnabled();
  await add("C:\n.md");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
});
