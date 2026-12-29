import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { DEFAULT_SETTINGS, type BatchUdfOutcome, type BatchUdfProgress, type BatchUdfResult, type Settings } from "../api/core";
import { setLang } from "../i18n";
import { Icon } from "../icons/Icon";
import { ConverterSheet } from "./ConverterSheet";

const ipc = vi.hoisted(() => ({
  udf: vi.fn<(job: { inputs: string[]; outDir: string | null }, jobId: string) => Promise<BatchUdfResult>>(),
  listen: vi.fn<(cb: (event: BatchUdfProgress) => void, jobId: string) => Promise<() => void>>(),
  cancel: vi.fn(async (_jobId: string) => {}),
  sizes: vi.fn<(paths: string[]) => Promise<(number | null)[]>>(),
  pick: vi.fn(),
}));
vi.mock("../api/core", async (orig) => ({
  ...await orig<typeof import("../api/core")>(),
  batchUdfPdf: ipc.udf, onBatchUdfProgress: ipc.listen,
  cancelConvert: ipc.cancel, fileSizes: ipc.sizes, openOutputFolder: vi.fn(async () => {}),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: ipc.pick }));

const addRef = { current: null as null | ((paths: string[]) => void) };
const settings: Settings = { ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:\\Out" };
const notice = vi.fn();
const show = (onMergeOutputs?: (paths: string[]) => void) => render(<ConverterSheet settings={settings} addRef={addRef} jobGate={{ current: false }} hidden={false} onMergeOutputs={onMergeOutputs}
  onClose={vi.fn()} confirmSignedFiles={vi.fn(async () => true)} onNotice={notice} onResult={vi.fn()} />);
const button = (name: string) => screen.getByRole("button", { name });
const add = async (...paths: string[]) => { await act(async () => addRef.current?.(paths)); };
const row = (name: string) => screen.getByText(name).closest(".cv-row") as HTMLElement;
const written = (path: string, incomplete = false): BatchUdfOutcome => ({ kind: "written", path, incomplete });
const openUdf = async () => { fireEvent.click(screen.getByRole("radio", { name: "UDF → PDF" })); await act(async () => {}); };

beforeEach(() => {
  setLang("tr");
  vi.clearAllMocks();
  ipc.udf.mockReset();
  ipc.listen.mockReset().mockResolvedValue(vi.fn());
  ipc.sizes.mockReset().mockImplementation(async (paths) => paths.map(() => 14336));
});

it("sits right under Office and uses the udfDoc icon", () => {
  show();
  const labels = [...document.querySelectorAll(".cv-types label")];
  const names = labels.map((l) => l.textContent);
  expect(names.indexOf("UDF → PDF")).toBe(names.indexOf("Office → PDF") + 1);
  const { container } = render(<Icon name="udfDoc" />);
  expect(labels[names.indexOf("UDF → PDF")].querySelector("svg")!.innerHTML).toBe(container.querySelector("svg")!.innerHTML);
});

it("empty state texts and the three notes in order", async () => {
  show();
  await openUdf();
  expect(screen.getByText("UDF dosyalarını buraya sürükleyin")).toBeVisible();
  expect(screen.getByText("ya da tıklayıp dosya seçin · her biri <ad>.pdf olur")).toBeVisible();
  await add("C:\\a.udf");
  const notes = [...document.querySelectorAll(".cv-note")].map((p) => p.textContent);
  expect(notes).toEqual(["Belgenin görünüşü korunur; UDF dosyası değişmez.", "E-imza PDF'te geçerli olmaz; imza bilgisi PDF'in özelliklerine yazılır.", "Çıktı: <ad>.pdf"]);
});

it("rejects .pdf with the udf-only notice", async () => {
  show();
  await openUdf();
  await add("C:\\a.udf", "C:\\b.pdf");
  expect(notice).toHaveBeenCalledWith("Bu tür yalnız .udf dosyası kabul eder.");
  expect(document.querySelectorAll(".cv-row")).toHaveLength(1);
});

it("runs batchUdfPdf, offers merge, and shows a short failure text", async () => {
  ipc.udf.mockResolvedValueOnce({ cancelled: false, outcomes: [written("D:\\Out\\a.pdf"), written("D:\\Out\\b.pdf"), { kind: "failed", code: "udf_open_failed" }] });
  show(vi.fn());
  await openUdf();
  await add("C:\\a.udf", "C:\\b.udf", "C:\\c.udf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(ipc.udf.mock.lastCall![0]).toEqual({ inputs: ["C:\\a.udf", "C:\\b.udf", "C:\\c.udf"], outDir: "D:\\Out" });
  expect(button("Birleştir")).toBeVisible();
  expect(row("c.udf")).toHaveTextContent("Açılamadı");
});

it("shows the short failure text live, before the job resolves", async () => {
  let emit: (event: BatchUdfProgress) => void = () => {};
  ipc.listen.mockImplementation(async (cb) => { emit = cb; return () => {}; });
  ipc.udf.mockImplementation(() => new Promise<BatchUdfResult>(() => {}));
  show();
  await openUdf();
  await add("C:\\a.udf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await waitFor(() => expect(ipc.udf).toHaveBeenCalled());
  act(() => emit({ kind: "finished", file: 0, outcome: { kind: "failed", code: "udf_open_failed" } }));
  expect(row("a.udf")).toHaveTextContent("Açılamadı");
  expect(row("a.udf")).not.toHaveTextContent("Bu UDF dosyası");
});

it("notes a partly missing file and only that one", async () => {
  ipc.udf.mockResolvedValueOnce({ cancelled: false, outcomes: [written("D:\\Out\\a.pdf", true), written("D:\\Out\\b.pdf")] });
  show();
  await openUdf();
  await add("C:\\a.udf", "C:\\b.udf");
  await waitFor(() => expect(button("Dönüştür")).toBeEnabled());
  fireEvent.click(button("Dönüştür"));
  await screen.findByText("Tamam");
  expect(row("a.udf")).toHaveTextContent("Bir kısmı eksik.");
  expect(row("b.udf")).not.toHaveTextContent("Bir kısmı eksik.");
});
