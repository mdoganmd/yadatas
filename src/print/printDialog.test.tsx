import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import userEvent from "@testing-library/user-event";
import { useCallback, useState } from "react";
import * as core from "../api/core";
import { PrintDialog } from "./PrintDialog";

vi.mock("../api/core", async (original) => ({
  ...await original<typeof core>(),
  listPrinters: vi.fn(), printerCaps: vi.fn(), printerPaper: vi.fn(), printerSettings: vi.fn(async () => true),
  documentProperties: vi.fn(), renderPage: vi.fn(() => new Promise(() => {})),
  printDocument: vi.fn(), cancelPrint: vi.fn(async () => {}), onPrintProgress: vi.fn(),
}));
const paper = { widthPt: 595, heightPt: 842, printable: { x: 10, y: 10, w: 575, h: 822 } };
const caps: core.PrinterCaps = { color: true, duplex: true, papers: [
  { id: 9, name: "A4", widthMm: 210, heightMm: 297 },
  { id: 11, name: "A5", widthMm: 148, heightMm: 210 },
], current: { color: "color", duplex: "simplex", paper: 9 } };
let progress: (p: core.PrintProgress) => void;
let finish: (r: core.PrintResult) => void;
beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(core.listPrinters).mockResolvedValue({ printers: ["Other", "PDF"], default: "PDF" });
  vi.mocked(core.printerPaper).mockResolvedValue(paper);
  vi.mocked(core.printerCaps).mockResolvedValue(caps);
  vi.mocked(core.printerSettings).mockResolvedValue(true);
  vi.mocked(core.documentProperties).mockResolvedValue({ canPrint: true } as core.DocProperties);
  vi.mocked(core.onPrintProgress).mockImplementation(async (cb) => { progress = cb; return () => {}; });
  vi.mocked(core.printDocument).mockImplementation(() => new Promise((r) => { finish = r; }));
});
async function mount(count = 40) {
  const props = { doc: { docId: 7, pageCount: count, pages: Array.from({ length: count }, () => ({ widthPt: 595, heightPt: 842 })), keys: [], renderKeys: [], fileName: "a.pdf", resume: null, signed: false, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true } }, fileName: "a.pdf", currentPage: 2, onClose: vi.fn(), onNotice: vi.fn(), onBusy: vi.fn() };
  function WithPreferences() {
    const [preferences, setPreferences] = useState<Pick<core.Settings, "printPrinter" | "printColor">>({
      printPrinter: null, printColor: null,
    });
    const onPreferenceChange = useCallback<Parameters<typeof PrintDialog>[0]["onPreferenceChange"]>((patch) => {
      setPreferences((previous) => ({ ...previous, ...patch }));
    }, []);
    return <PrintDialog {...props} {...preferences} onPreferenceChange={onPreferenceChange} />;
  }
  render(<WithPreferences />);
  await waitFor(() => expect(core.printerPaper).toHaveBeenCalled());
  return props;
}
const button = () => screen.getByRole("button", { name: "Yazdır" });
it("print_busy_other_window keeps the selections and allows retrying", async () => {
  vi.mocked(core.printDocument).mockRejectedValueOnce(new core.CoreError("print_busy"));
  const { onNotice, onClose, onBusy } = await mount();
  fireEvent.change(screen.getByRole("textbox", { name: "Sayfa aralığı" }), { target: { value: "2-4" } });
  fireEvent.click(screen.getByRole("button", { name: "Artır" }));
  choose("Yatay");
  fireEvent.click(button());
  await waitFor(() => expect(onNotice).toHaveBeenCalledWith(
    "Başka bir pencerede yazdırma sürüyor; bitince yeniden deneyin.", { kind: "error" },
  ));
  expect(onClose).not.toHaveBeenCalled();
  expect(onBusy).toHaveBeenLastCalledWith(false);
  expect(screen.getByRole("dialog", { name: "Yazdır" })).toBeInTheDocument();
  expect(screen.getByRole("textbox", { name: "Sayfa aralığı" })).toHaveValue("2-4");
  expect(screen.getByRole("spinbutton", { name: "Kopya sayısı" })).toHaveValue(2);
  expect(screen.getByRole("combobox", { name: "Yön" })).toHaveValue("landscape");
  expect(button()).toBeEnabled();
  fireEvent.click(button());
  expect(core.printDocument).toHaveBeenCalledTimes(2);
  expect(core.printDocument).toHaveBeenLastCalledWith(7, expect.objectContaining({
    pages: [1, 2, 3], copies: 2, orientation: "landscape",
  }));
  expect(screen.getByRole("progressbar")).toBeInTheDocument();
  await act(async () => finish({ sent: 6, total: 6, error: null, cancelled: false }));
  expect(onClose).toHaveBeenCalledOnce();
});
const choose = (name: string) => {
  const option = screen.queryByRole("option", { name });
  if (option) fireEvent.change(option.closest("select")!, { target: { value: (option as HTMLOptionElement).value } });
  else fireEvent.click(screen.getByRole("radio", { name }));
};
it("opens with the default printer and all pages", async () => {
  await mount(); expect(screen.getByRole("combobox", { name: "Yazıcı" })).toHaveValue("PDF");
  expect(screen.getByRole("combobox", { name: "Sayfalar" })).toHaveValue("all"); expect(button()).toBeEnabled();
});
it("no printer: message, Yazdır and Yazıcı ayarları disabled", async () => {
  vi.mocked(core.listPrinters).mockResolvedValue({ printers: [], default: null });
  render(<PrintDialog doc={{ docId: 7, pageCount: 0, pages: [] } as unknown as core.DocInfo} fileName="a.pdf" currentPage={1} printPrinter={null} printColor={null} onPreferenceChange={vi.fn()} onClose={vi.fn()} onNotice={vi.fn()} onBusy={vi.fn()} />);
  expect(await screen.findByText("Windows'ta tanımlı bir yazıcı yok.")).toBeInTheDocument();
  expect(screen.getByText("Yazıcı bulunamadı").closest(".field")).toHaveClass("pr-sel", "bad");
  expect(button()).toBeDisabled(); expect(screen.getByRole("button", { name: "Yazıcı ayarları" })).toBeDisabled();
});
it("no permission: note shown, Yazdır enabled", async () => {
  vi.mocked(core.documentProperties).mockResolvedValue({ canPrint: false } as core.DocProperties);
  await mount(); expect(await screen.findByText("Bu belgede yazdırma izni yok · yine de yazdırabilirsiniz")).toBeInTheDocument(); expect(button()).toBeEnabled();
});
it("range box always visible; typing switches Sayfalar to Aralık", async () => {
  await mount(); const input = screen.getByRole("textbox", { name: "Sayfa aralığı" });
  expect(input).toBeEnabled(); expect(input.closest(".field")).toHaveClass("off");
  fireEvent.change(input, { target: { value: "2-4" } });
  expect(screen.getByRole("combobox", { name: "Sayfalar" })).toHaveValue("range");
  expect(input.closest(".field")).not.toHaveClass("off");
  expect(screen.getByText("3 sayfa · 1 kopya")).toBeInTheDocument();
  choose("Yalnız tek"); expect(input).toBeEnabled(); expect(input).toHaveValue("2-4");
});
it("invalid range disables Yazdır and names the bad part", async () => {
  await mount(); choose("Aralık"); fireEvent.change(screen.getByRole("textbox", { name: "Sayfa aralığı" }), { target: { value: "1-3, 41" } });
  expect(button()).toBeDisabled(); expect(screen.getByRole("alert")).toHaveTextContent("41");
});
it("summary shows pages and copies", async () => {
  await mount(); choose("Yalnız çift"); fireEvent.click(screen.getByRole("button", { name: "Artır" }));
  expect(screen.getByText("20 sayfa · 2 kopya")).toBeInTheDocument();
});
it("preview renders only visible pages for 300 pages", async () => {
  await mount(300); await waitFor(() => expect(core.renderPage).toHaveBeenCalled(), { timeout: 4000 }); expect(vi.mocked(core.renderPage).mock.calls.length).toBeLessThanOrEqual(3);
  const before = vi.mocked(core.renderPage).mock.calls.map((x) => x[1]);
  fireEvent.scroll(document.querySelector(".pr-prev")!, { target: { scrollTop: 3000 } });
  await waitFor(() => expect(vi.mocked(core.renderPage).mock.calls.some((x) => !before.includes(x[1]))).toBe(true), { timeout: 4000 });
});
it("orientation and scale change the preview paper", async () => {
  await mount(); const first = document.querySelector<HTMLElement>(".pr-paper")!; const w = first.style.width;
  choose("Yatay"); expect(first.style.width).not.toBe(w);
  choose("Yüzde"); fireEvent.change(screen.getByRole("textbox", { name: "Yüzde" }), { target: { value: "80" } });
  const placed = document.querySelector<HTMLElement>(".pr-printable")!;
  expect(parseFloat(placed.style.left)).toBe(0);
  expect(parseFloat(placed.style.width)).toBeCloseTo(595 * .8 * 440 / 842);
});
it("Yazdır switches to progress and follows events", async () => {
  const p = await mount(); fireEvent.click(button());
  await waitFor(() => expect(core.printDocument).toHaveBeenCalled());
  act(() => progress({ docId: 99, sent: 7, total: 40 })); expect(screen.queryByText("7 / 40 sayfa")).toBeNull();
  act(() => progress({ docId: 7, sent: 12, total: 40 }));
  expect(screen.getByText("12 / 40 sayfa")).toBeInTheDocument(); expect(screen.getByText("%30")).toBeInTheDocument();
  await act(async () => finish({ sent: 40, total: 40, error: null, cancelled: false })); expect(p.onClose).toHaveBeenCalled(); expect(p.onBusy).toHaveBeenLastCalledWith(false);
});
it("İptal calls cancelPrint", async () => {
  await mount(); fireEvent.click(button()); await waitFor(() => expect(core.printDocument).toHaveBeenCalled());
  fireEvent.click(screen.getByRole("button", { name: "İptal" })); await waitFor(() => expect(core.cancelPrint).toHaveBeenCalledWith(7));
});
it("failure shows a sticky error with the sent count", async () => {
  const p = await mount(); fireEvent.click(button()); await waitFor(() => expect(core.printDocument).toHaveBeenCalled());
  await act(async () => finish({ sent: 12, total: 40, error: "print_failed", cancelled: false }));
  expect(p.onNotice).toHaveBeenCalledWith("Yazdırma yarıda kesildi: 12 / 40 sayfa gönderildi.", { kind: "error" });
});
it("printer settings has an accessible icon label and re-reads the paper on click", async () => {
  await mount();
  const settings = screen.getByRole("button", { name: "Yazıcı ayarları" });
  expect(settings).toHaveAttribute("title", "Yazıcı ayarları");
  expect(settings).toHaveAttribute("aria-label", "Yazıcı ayarları");
  const label = settings.querySelector(".pr-settings-label");
  expect(label).toHaveTextContent("Yazıcı ayarları");
  label?.setAttribute("hidden", "");
  expect(settings).toHaveAccessibleName("Yazıcı ayarları");
  vi.mocked(core.printerCaps).mockResolvedValueOnce({ ...caps, current: { ...caps.current, color: "mono" } });
  fireEvent.click(settings);
  await waitFor(() => expect(core.printerPaper).toHaveBeenCalledTimes(2)); expect(core.printerSettings).toHaveBeenCalledWith("PDF", { color: "color", duplex: "simplex", paper: 9 });
  expect(screen.getByRole("radio", { name: "Siyah-beyaz" })).toBeChecked();
});
it("cannot start before the progress listener is ready", async () => {
  let listen!: () => void;
  vi.mocked(core.onPrintProgress).mockImplementation(() => new Promise((r) => { listen = () => r(() => {}); }));
  await mount(); expect(button()).toBeDisabled(); expect(core.printDocument).not.toHaveBeenCalled();
  await act(async () => listen()); expect(button()).toBeEnabled();
});
it("preview clips actual size to the printable area", async () => {
  await mount(); choose("Gerçek boyut");
  const clip = document.querySelector<HTMLElement>(".pr-clip")!;
  expect(clip).not.toBeNull();
  expect(parseFloat(clip.style.width)).toBeCloseTo(575 * 440 / 842);
  expect(parseFloat(clip.style.height)).toBeCloseTo(822 * 440 / 842);
});
it("percent and copies accept ordinary typing after clearing", async () => {
  await mount(); choose("Yüzde");
  const input = screen.getByRole("textbox", { name: "Yüzde" });
  await userEvent.clear(input); await userEvent.type(input, "80"); expect(input).toHaveValue("80");
  const copies = screen.getByRole("spinbutton", { name: "Kopya sayısı" });
  await userEvent.clear(copies); await userEvent.type(copies, "25"); expect(copies).toHaveValue(25);
});

it("scale radios keep roving focus and arrow keyboard handling", async () => {
  await mount();
  const fit = screen.getByRole("radio", { name: "Sayfaya sığdır" });
  fireEvent.keyDown(fit, { key: "ArrowRight" }); expect(screen.getByRole("radio", { name: "Gerçek boyut" })).toHaveFocus();
});
it("percent field appears only for percent scale", async () => {
  await mount(); expect(screen.queryByRole("textbox", { name: "Yüzde" })).toBeNull();
  choose("Yüzde"); expect(screen.getByRole("textbox", { name: "Yüzde" })).toBeEnabled();
  choose("Gerçek boyut"); expect(screen.queryByRole("textbox", { name: "Yüzde" })).toBeNull();
});
it("a page that does not fill the paper gets the dashed .part outline", async () => {
  await mount(); choose("Yüzde"); fireEvent.change(screen.getByRole("textbox", { name: "Yüzde" }), { target: { value: "50" } });
  expect(document.querySelector(".pr-pg")).toHaveClass("part");
  choose("Gerçek boyut"); expect(document.querySelector(".pr-pg")).not.toHaveClass("part");
});

it("layout B: printer row, paper+copies, pages+range, per sheet+orientation, scale, colour+duplex", async () => {
  await mount();
  const printer = screen.getByRole("combobox", { name: "Yazıcı" });
  expect(printer.closest(".pr-printer-row")).toContainElement(screen.getByRole("button", { name: "Yazıcı ayarları" }));
  expect([...document.querySelectorAll(".pr-grid > .pr-f")].map(el => el.firstElementChild?.textContent)).toEqual([
    "Kâğıt boyutu", "Kopya sayısı", "Sayfalar", "Sayfa aralığı", "Kâğıt başına sayfa", "Yön", "Ölçek", "Renk", "Çift taraflı",
  ]);
  expect(screen.getByRole("option", { name: "A4 (210 × 297 mm)" })).toBeInTheDocument();
  expect(screen.getByRole("option", { name: "Tümü (40 sayfa)" })).toBeInTheDocument();
  expect(screen.getByRole("option", { name: "Şu anki sayfa (Sayfa 2)" })).toBeInTheDocument();
});
it("mono-only printer disables colour with hint", async () => {
  vi.mocked(core.printerCaps).mockResolvedValue({ ...caps, color: false });
  await mount(); expect(screen.getByRole("radio", { name: "Siyah-beyaz" })).toBeChecked();
  expect(screen.getByRole("radio", { name: "Renkli" })).toBeDisabled();
  expect(screen.getByRole("radio", { name: "Siyah-beyaz" })).toBeDisabled();
  expect(screen.getByText("Yalnızca siyah-beyaz")).toBeInTheDocument();
});
it("no duplex disables two-sided with hint", async () => {
  vi.mocked(core.printerCaps).mockResolvedValue({ ...caps, duplex: false, current: { ...caps.current, duplex: "long" } });
  await mount(); expect(screen.getByRole("combobox", { name: "Çift taraflı" })).toHaveValue("simplex");
  expect(screen.getByRole("combobox", { name: "Çift taraflı" })).toBeDisabled();
  expect(screen.getByText("Çift taraflı destek yok")).toBeInTheDocument();
});
it("printer settings OK re-reads caps and updates choices", async () => {
  await mount(); vi.mocked(core.printerCaps).mockResolvedValue({ ...caps, current: { color: "mono", duplex: "short", paper: 11 } });
  fireEvent.click(screen.getByRole("button", { name: "Yazıcı ayarları" }));
  await waitFor(() => expect(screen.getByRole("combobox", { name: "Kâğıt boyutu" })).toHaveValue("11"));
  expect(screen.getByRole("radio", { name: "Siyah-beyaz" })).toBeChecked();
  expect(screen.getByRole("combobox", { name: "Çift taraflı" })).toHaveValue("short");
  await waitFor(() => expect(core.printerPaper).toHaveBeenLastCalledWith("PDF", 11));
  expect(core.printerCaps).toHaveBeenCalledTimes(2);
});
it("paper change re-reads paper and redraws preview", async () => {
  await mount(); const height = document.querySelector<HTMLElement>(".pr-printable")!.style.height;
  vi.mocked(core.printerPaper).mockResolvedValue({ widthPt: 420, heightPt: 595, printable: { x: 10, y: 10, w: 400, h: 575 } });
  fireEvent.change(screen.getByRole("combobox", { name: "Kâğıt boyutu" }), { target: { value: "11" } });
  await waitFor(() => expect(core.printerPaper).toHaveBeenLastCalledWith("PDF", 11));
  await waitFor(() => expect(document.querySelector<HTMLElement>(".pr-printable")!.style.height).not.toBe(height));
  expect(button()).toBeEnabled();
});
it("print request carries colour, duplex, paper", async () => {
  await mount(); choose("Siyah-beyaz");
  fireEvent.change(screen.getByRole("combobox", { name: "Çift taraflı" }), { target: { value: "long" } });
  fireEvent.change(screen.getByRole("combobox", { name: "Kâğıt boyutu" }), { target: { value: "11" } });
  await waitFor(() => expect(button()).toBeEnabled()); fireEvent.click(button());
  expect(core.printDocument).toHaveBeenCalledWith(7, expect.objectContaining({ color: "mono", duplex: "long", paper: 11 }));
});

it("printer settings cancel preserves choices without re-reading caps or paper", async () => {
  await mount(); choose("Siyah-beyaz"); vi.mocked(core.printerSettings).mockResolvedValue(false);
  fireEvent.click(screen.getByRole("button", { name: "Yazıcı ayarları" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Yazıcı ayarları" })).toBeEnabled());
  expect(core.printerCaps).toHaveBeenCalledTimes(1); expect(core.printerPaper).toHaveBeenCalledTimes(1);
  expect(screen.getByRole("radio", { name: "Siyah-beyaz" })).toBeChecked();
});
it("printer change loads current settings and ignores a late paper response", async () => {
  await mount(); let oldPaper!: (p: core.PaperInfo) => void;
  vi.mocked(core.printerPaper).mockImplementationOnce(() => new Promise(r => { oldPaper = r; }));
  fireEvent.change(screen.getByRole("combobox", { name: "Kâğıt boyutu" }), { target: { value: "11" } });
  await waitFor(() => expect(core.printerPaper).toHaveBeenLastCalledWith("PDF", 11));
  vi.mocked(core.printerCaps).mockResolvedValue({ ...caps, current: { color: "mono", duplex: "short", paper: 9 } });
  fireEvent.change(screen.getByRole("combobox", { name: "Yazıcı" }), { target: { value: "Other" } });
  await waitFor(() => expect(button()).toBeEnabled());
  expect(core.printerCaps).toHaveBeenLastCalledWith("Other");
  expect(core.printerPaper).toHaveBeenLastCalledWith("Other", 9);
  expect(screen.getByRole("radio", { name: "Siyah-beyaz" })).toBeChecked();
  expect(screen.getByRole("combobox", { name: "Çift taraflı" })).toHaveValue("short");
  const width = document.querySelector<HTMLElement>(".pr-paper")!.style.width;
  await act(async () => oldPaper({ widthPt: 300, heightPt: 300, printable: { x: 0, y: 0, w: 300, h: 300 } }));
  expect(document.querySelector<HTMLElement>(".pr-paper")!.style.width).toBe(width);
});
it("failed paper lookup keeps printing disabled and reports the error", async () => {
  const props = await mount(); vi.mocked(core.printerPaper).mockRejectedValueOnce(new core.CoreError("internal"));
  fireEvent.change(screen.getByRole("combobox", { name: "Kâğıt boyutu" }), { target: { value: "11" } });
  await waitFor(() => expect(props.onNotice).toHaveBeenCalled()); expect(button()).toBeDisabled();
});

it.each([null, 999])("missing current paper %s shows measured size and permits choosing first listed paper", async (id) => {
  vi.mocked(core.printerCaps).mockResolvedValue({ ...caps, current: { ...caps.current, paper: id } });
  await mount();
  const select = screen.getByRole("combobox", { name: "Kâğıt boyutu" });
  expect(select).toHaveValue("");
  expect(select.querySelector("option")).toHaveTextContent(/^210 × 297 mm$/);
  expect(core.printerPaper).toHaveBeenLastCalledWith("PDF", undefined);
  fireEvent.change(select, { target: { value: "9" } });
  await waitFor(() => expect(button()).toBeEnabled()); fireEvent.click(button());
  expect(core.printDocument).toHaveBeenCalledWith(7, expect.objectContaining({ paper: 9 }));
});
it.each([null, 999])("missing current paper %s stays blank until measurement resolves", async (id) => {
  vi.mocked(core.printerCaps).mockResolvedValue({ ...caps, current: { ...caps.current, paper: id } });
  let resolve!: (p: core.PaperInfo) => void;
  vi.mocked(core.printerPaper).mockImplementationOnce(() => new Promise(r => { resolve = r; }));
  await mount();
  const select = screen.getByRole("combobox", { name: "Kâğıt boyutu" }) as HTMLSelectElement;
  expect(select).toHaveValue("");
  expect(select.selectedOptions[0]).toHaveTextContent(/^$/);
  expect(button()).toBeDisabled();
  await act(async () => resolve(paper));
  expect(select).toHaveValue("");
  expect(select.selectedOptions[0]).toHaveTextContent(/^210 × 297 mm$/);
  expect(button()).toBeEnabled();
});
it("missing current paper stays blank when measurement rejects", async () => {
  vi.mocked(core.printerCaps).mockResolvedValue({ ...caps, current: { ...caps.current, paper: null } });
  vi.mocked(core.printerPaper).mockRejectedValueOnce(new core.CoreError("internal"));
  const props = await mount();
  await waitFor(() => expect(props.onNotice).toHaveBeenCalled());
  const select = screen.getByRole("combobox", { name: "Kâğıt boyutu" }) as HTMLSelectElement;
  expect(select).toHaveValue("");
  expect(select.selectedOptions[0]).toHaveTextContent(/^$/);
  expect(button()).toBeDisabled();
});
it("measured paper option remains available after choosing a listed paper", async () => {
  vi.mocked(core.printerCaps).mockResolvedValue({ ...caps, current: { ...caps.current, paper: null } });
  await mount(); const select = screen.getByRole("combobox", { name: "Kâğıt boyutu" });
  vi.mocked(core.printerPaper).mockResolvedValue({ ...paper, widthPt: 420, heightPt: 595 });
  fireEvent.change(select, { target: { value: "11" } });
  await waitFor(() => expect(button()).toBeEnabled());
  expect(select.querySelector("option")).toHaveTextContent(/^210 × 297 mm$/);
  fireEvent.change(select, { target: { value: "" } });
  await waitFor(() => expect(button()).toBeEnabled());
  expect(select).toHaveValue("");
  expect(core.printerPaper).toHaveBeenLastCalledWith("PDF", undefined);
});
it.each([[[]], [caps.papers]])("unlisted current paper is omitted from print request (%j)", async (papers) => {
  vi.mocked(core.printerCaps).mockResolvedValue({ ...caps, papers, current: { ...caps.current, paper: 999 } });
  await mount();
  if (!papers.length) expect(screen.getByRole("combobox", { name: "Kâğıt boyutu" })).toBeDisabled();
  expect(button()).toBeEnabled(); fireEvent.click(button());
  expect(core.printDocument).toHaveBeenCalledWith(7, expect.objectContaining({ paper: undefined }));
});
it("printer settings receives current picks", async () => {
  await mount(); choose("Siyah-beyaz");
  fireEvent.change(screen.getByRole("combobox", { name: "Çift taraflı" }), { target: { value: "long" } });
  fireEvent.change(screen.getByRole("combobox", { name: "Kâğıt boyutu" }), { target: { value: "11" } });
  await waitFor(() => expect(button()).toBeEnabled());
  fireEvent.click(screen.getByRole("button", { name: "Yazıcı ayarları" }));
  await waitFor(() => expect(core.printerSettings).toHaveBeenCalledWith("PDF", { color: "mono", duplex: "long", paper: 11 }));
});
it("late caps response after fast printer change is ignored", async () => {
  let late!: (c: core.PrinterCaps) => void;
  vi.mocked(core.printerCaps).mockImplementationOnce(() => new Promise(r => { late = r; }));
  const mounted = mount();
  await waitFor(() => expect(core.printerCaps).toHaveBeenCalledWith("PDF"));
  fireEvent.change(screen.getByRole("combobox", { name: "Yazıcı" }), { target: { value: "Other" } });
  await mounted; await waitFor(() => expect(button()).toBeEnabled());
  await act(async () => late({ ...caps, current: { color: "mono", duplex: "long", paper: 11 } }));
  expect(screen.getByRole("combobox", { name: "Kâğıt boyutu" })).toHaveValue("9");
  expect(screen.getByRole("radio", { name: "Renkli" })).toBeChecked();
  expect(core.printerPaper).toHaveBeenCalledTimes(1);
  expect(core.printerPaper).toHaveBeenLastCalledWith("Other", 9);
});
it("printerCaps rejection reports error and keeps printing disabled", async () => {
  const props = await mount(); vi.mocked(core.printerCaps).mockRejectedValueOnce(new core.CoreError("internal"));
  fireEvent.change(screen.getByRole("combobox", { name: "Yazıcı" }), { target: { value: "Other" } });
  await waitFor(() => expect(props.onNotice).toHaveBeenCalledWith(expect.any(String), { kind: "error" }));
  expect(button()).toBeDisabled(); expect(screen.getByRole("dialog")).toBeInTheDocument();
  expect(core.printerPaper).toHaveBeenCalledTimes(1);
});

const orientation = () => screen.getByRole("combobox", { name: "Yön" });
const perSheet = (n: number) => fireEvent.change(screen.getByRole("combobox", { name: "Kâğıt başına sayfa" }), { target: { value: String(n) } });
const HINT = "Yazıcı ayarlarında da kâğıt başına sayfa seçiliyse ikisi birleşir.";
it("orientation is a dropdown with Otomatik, Dikey, Yatay beside pages per sheet", async () => {
  await mount(); expect(orientation()).toHaveValue("auto");
  expect([...orientation().querySelectorAll("option")].map((o) => o.textContent)).toEqual(["Otomatik", "Dikey", "Yatay"]);
  expect(orientation().closest(".pr-f")).toBe(screen.getByRole("combobox", { name: "Kâğıt başına sayfa" }).closest(".pr-f")!.nextElementSibling);
});
it("pages per sheet offers 1, 2, 4, 6 and sets the default orientation; the user may change it afterwards", async () => {
  await mount(); const sel = screen.getByRole("combobox", { name: "Kâğıt başına sayfa" });
  expect([...sel.querySelectorAll("option")].map((o) => o.textContent)).toEqual(["1", "2", "4", "6"]);
  expect(screen.queryByText(HINT)).toBeNull();
  perSheet(2); expect(orientation()).toHaveValue("landscape"); expect(screen.getByText(HINT)).toBeInTheDocument();
  choose("Dikey"); expect(orientation()).toHaveValue("portrait");
  perSheet(4); expect(orientation()).toHaveValue("portrait");
  perSheet(6); expect(orientation()).toHaveValue("landscape");
  perSheet(1); expect(orientation()).toHaveValue("auto"); expect(screen.queryByText(HINT)).toBeNull();
});
it("scale is disabled while more than one page goes on a sheet", async () => {
  await mount(); expect(screen.getByRole("radio", { name: "Gerçek boyut" })).toBeEnabled();
  perSheet(4); for (const n of ["Sayfaya sığdır", "Gerçek boyut", "Yüzde"]) expect(screen.getByRole("radio", { name: n })).toBeDisabled();
  perSheet(1); expect(screen.getByRole("radio", { name: "Gerçek boyut" })).toBeEnabled();
});
it("preview shows sheets: pages per paper, labels, counter and footer text", async () => {
  await mount(); perSheet(4);
  expect(document.querySelectorAll(".pr-sh:first-child .pr-pg")).toHaveLength(4);
  expect(document.querySelector(".pr-pg.part")).toBeNull();
  expect(screen.getByText("Kâğıt 1 · Sayfa 1-4")).toBeInTheDocument();
  expect(screen.getByText("Kâğıt 1 / 10")).toBeInTheDocument();
  expect(screen.getByText("40 sayfa · 10 kâğıt · 1 kopya")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Artır" })); expect(screen.getByText("40 sayfa · 10 kâğıt · 2 kopya")).toBeInTheDocument();
  const paperEl = document.querySelector<HTMLElement>(".pr-paper")!;
  expect(parseFloat(paperEl.style.width)).toBeLessThan(parseFloat(paperEl.style.height)); // 4 pages: portrait sheet
  perSheet(2); expect(parseFloat(paperEl.style.width)).toBeGreaterThan(parseFloat(paperEl.style.height)); // 2 pages: landscape sheet
  expect(document.querySelectorAll(".pr-sh:first-child .pr-pg")).toHaveLength(2);
});
it("2 on a portrait sheet sit at the top with the lower half empty", async () => {
  await mount(); perSheet(2); choose("Dikey");
  const pg = document.querySelectorAll<HTMLElement>(".pr-sh:first-child .pr-printable"); expect(pg).toHaveLength(2);
  const paperH = parseFloat(document.querySelector<HTMLElement>(".pr-paper")!.style.height);
  expect(parseFloat(pg[0].style.top)).toBeLessThan(paperH * .05);
  expect(parseFloat(pg[0].style.top) + parseFloat(pg[0].style.height)).toBeLessThan(paperH * .6);
});
it("print request carries pagesPerSheet and fits the scale", async () => {
  await mount(); choose("Yüzde"); perSheet(4); fireEvent.click(button());
  expect(core.printDocument).toHaveBeenCalledWith(7, expect.objectContaining({ pagesPerSheet: 4, scale: "fit", orientation: "portrait" }));
});
it("sheet label lists the actual pages compactly", async () => {
  await mount(); perSheet(4); choose("Aralık"); fireEvent.change(screen.getByRole("textbox", { name: "Sayfa aralığı" }), { target: { value: "1-3, 7, 9-12, 20" } });
  expect(screen.getByText("Kâğıt 1 · Sayfa 1-3, 7")).toBeInTheDocument();
  fireEvent.change(screen.getByRole("textbox", { name: "Sayfa aralığı" }), { target: { value: "5-9" } });
  expect(screen.getByText("Kâğıt 1 · Sayfa 5-8")).toBeInTheDocument();
  fireEvent.change(screen.getByRole("textbox", { name: "Sayfa aralığı" }), { target: { value: "7" } });
  expect(screen.getByText("Kâğıt 1 · Sayfa 7")).toBeInTheDocument();
});
