import { readFileSync } from "node:fs";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { beforeEach, expect, it, vi } from "vitest";
import { CoreError, DEFAULT_SETTINGS, type BatchCompressProgress, type BatchCompressResult } from "../api/core";
import { setLang } from "../i18n";
import { useSave } from "../save/useSave";
import { initialTabs } from "../tabs/tabs";
import { BatchCompressSheet } from "./BatchCompressSheet";

vi.mock("react", async (orig) => {
  const react = await orig<typeof import("react")>();
  return { ...react, useState: vi.fn(react.useState) };
});

const ipc = vi.hoisted(() => ({
  run: vi.fn<typeof import("../api/core").batchCompress>(),
  listen: vi.fn<typeof import("../api/core").onBatchCompressProgress>(),
  cancel: vi.fn(async (_id: string) => {}),
  folder: vi.fn(async (_path: string) => {}),
  open: vi.fn<typeof import("../api/core").openWorkspace>(),
}));
vi.mock("../api/core", async (orig) => ({
  ...await orig<typeof import("../api/core")>(),
  batchCompress: ipc.run, onBatchCompressProgress: ipc.listen, cancelConvert: ipc.cancel, openOutputFolder: ipc.folder,
  openWorkspace: ipc.open, closeDocument: vi.fn(async () => {}), documentProperties: vi.fn(async () => ({ fileSize: 8192 })),
}));

const addRef = { current: null as null | ((paths: string[]) => void) };
const close = vi.fn();
const notice = vi.fn();
function Harness(props: Partial<React.ComponentProps<typeof BatchCompressSheet>>) {
  const save = useSave({
    get: () => initialTabs, dispatch: vi.fn(), setNotice: notice, closeTab: close,
    closeApp: vi.fn(), confirmRedact: async () => null, onHistoryCleared: vi.fn(),
  });
  return <>
    <BatchCompressSheet settings={{ ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "C:\\Out" }}
      addRef={addRef} jobGate={{ current: false }} hidden={false} onClose={close} onNotice={notice}
      confirmSignedFiles={save.confirmSignedFiles} {...props} />
    {save.dialog}
  </>;
}
const show = (props: Partial<React.ComponentProps<typeof BatchCompressSheet>> = {}) => render(<Harness {...props} />);
const button = (name: string) => screen.getByRole("button", { name });

beforeEach(() => {
  vi.clearAllMocks();
  setLang("tr");
  ipc.listen.mockResolvedValue(vi.fn());
  ipc.open.mockImplementation(async (path, password) => {
    if (path.endsWith("locked.pdf") && password !== "secret") throw new CoreError("needs_password");
    if (path.endsWith("broken.pdf")) throw new CoreError("corrupt");
    return { docId: 1, pageCount: 3, signed: path.endsWith("-signed.pdf") } as Awaited<ReturnType<typeof ipc.open>>;
  });
});

it("shows the draft, real page progress and the three finished outcomes", async () => {
  let finish!: (result: BatchCompressResult) => void;
  ipc.run.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
  show();
  expect(screen.getByText("Dosya yok")).toBeVisible();
  expect(button("Sıkıştır")).toBeDisabled();
  expect(screen.getByRole("radio", { name: /^Dengeli/ })).toBeChecked();
  fireEvent.click(screen.getByRole("radio", { name: /^Hafif/ }));
  expect(screen.queryByText("Görseller kalıcı olarak küçülür.")).toBeNull();
  await act(async () => addRef.current?.(["C:/a.pdf", "C:/locked.pdf", "C:/broken.pdf"]));
  const password = screen.getByLabelText("locked.pdf şifresi");
  expect(password).toHaveAttribute("type", "password");
  expect(password.closest(".cv-info > .bb-pw")).toBeVisible();
  expect(readFileSync("src/styles/base.css", "utf8")).toMatch(/^\.cv-info \.bb-pw\{[^}]*width:round\(down,65%,1px\)/m);
  fireEvent.change(password, { target: { value: "secret" } });
  fireEvent.submit(password.closest("form")!);
  await screen.findByText("2 sıkıştırılacak");
  expect(screen.getByRole("list").querySelector(".cv-grip")).toBeNull();
  fireEvent.click(button("Sıkıştır"));
  await waitFor(() => expect(ipc.run).toHaveBeenCalledOnce());
  expect(ipc.run.mock.lastCall![0]).toMatchObject({ outDir: "C:\\Out", inputs: [
    { path: "C:/a.pdf" }, { path: "C:/locked.pdf", password: "secret" }, { path: "C:/broken.pdf" },
  ] });
  await act(async () => {
    const emit = ipc.listen.mock.lastCall![0];
    const event: BatchCompressProgress = { kind: "verifying", file: 0, done: 1, total: 3 };
    emit(event);
  });
  expect(screen.getByRole("progressbar", { name: "a.pdf" })).toHaveAttribute("aria-valuenow", "33");
  await act(async () => ipc.listen.mock.lastCall![0]({ kind: "verifying", file: 0, done: 3, total: 3 }));
  expect(screen.getByRole("progressbar", { name: "a.pdf" })).toHaveAttribute("aria-valuenow", "100");
  const written = { kind: "written", before: 8192, after: 1024, path: "C:\\Out\\a-sikistirilmis.pdf" } as const;
  await act(async () => finish({ cancelled: false, outcomes: [written, { kind: "noGain" }, { kind: "failed", code: "corrupt" }] }));
  expect(screen.queryByLabelText("locked.pdf şifresi")).not.toBeInTheDocument();
  expect(screen.getByText("8 KB → 1 KB")).toBeVisible();
  expect(screen.getByText("yazılmadı")).toBeVisible();
  expect(screen.queryByText("Tamamlandı · özgün dosyalar değişmedi")).toBeNull();
  expect(screen.getByText("1 / 3 dosya").parentElement).toHaveTextContent("1 / 3 dosya sıkıştırıldı · 1 zaten küçük · 1 hata");
  fireEvent.click(button("Klasörü göster"));
  expect(ipc.folder).toHaveBeenCalledWith("C:\\Out");
  fireEvent.click(button("Tamam"));
  expect(close).toHaveBeenCalledOnce();
});

it("shows the English title, draft text, output name and signed row", async () => {
  setLang("en");
  show();
  const dialog = screen.getByRole("dialog", { name: "Batch compress" });
  expect(within(dialog).queryByText(/Draft · /)).toBeNull();
  expect(within(dialog).getByText("<name>-compressed.pdf")).toHaveStyle({ whiteSpace: "nowrap" });
  await act(async () => addRef.current?.(["C:/a-signed.pdf"]));
  expect(within(dialog).getByText("Signed · the signature won't be valid in the compressed copy")).toBeVisible();
});

it("clears a verified password from the finished sheet state", async () => {
  ipc.run.mockResolvedValueOnce({ cancelled: false, outcomes: [{ kind: "noGain" }] });
  show();
  await act(async () => addRef.current?.(["C:/locked.pdf"]));
  const password = screen.getByLabelText("locked.pdf şifresi");
  fireEvent.change(password, { target: { value: "secret" } });
  fireEvent.submit(password.closest("form")!);
  await screen.findByText("1 sıkıştırılacak");
  vi.mocked(useState).mockClear();

  await act(async () => fireEvent.click(button("Sıkıştır")));

  expect(ipc.run.mock.lastCall![0].inputs[0].password).toBe("secret");
  expect(button("Tamam")).toBeEnabled();
  const renderedChecks = vi.mocked(useState).mock.results
    .map(({ value }) => value?.[0]?.[1])
    .filter((check) => check?.kind === "ready");
  expect(renderedChecks.at(-1)).toMatchObject({ kind: "ready", pages: 3, bytes: 8192, password: undefined });
});

it("cancels by request ID and shows the file that finished before cancellation", async () => {
  let finish!: (result: BatchCompressResult) => void;
  ipc.run.mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
  show();
  await act(async () => addRef.current?.(["C:/a.pdf", "C:/b.pdf", "C:/c.pdf"]));
  fireEvent.click(button("Sıkıştır"));
  await waitFor(() => expect(ipc.run).toHaveBeenCalledOnce());
  await act(async () => ipc.listen.mock.lastCall![0]({ kind: "verifying", file: 1, done: 1, total: 3 }));
  fireEvent.click(button("İptal"));
  expect(ipc.cancel).toHaveBeenCalledExactlyOnceWith(ipc.run.mock.lastCall![1]);
  expect(button("İptal")).toBeDisabled();
  await act(async () => finish({ cancelled: true, outcomes: [
    { kind: "written", before: 8192, after: 1024, path: "C:\\Out\\a-sikistirilmis.pdf" },
  ] }));
  expect(screen.getByText("8 KB → 1 KB")).toBeVisible();
  expect(screen.getByText("Sıkıştırma durduruldu")).toBeVisible();
  const stoppedRow = screen.getByText("b.pdf").closest('[role="listitem"]') as HTMLElement;
  expect(within(stoppedRow).getByText(/Sıkıştırma durduruldu/)).toBeVisible();
  expect(stoppedRow).not.toHaveTextContent("Sırada");
  const pendingRow = screen.getByText("c.pdf").closest('[role="listitem"]') as HTMLElement;
  expect(within(pendingRow).getByText(/Sırada/)).toBeVisible();
  expect(button("Tamam")).toBeEnabled();
});

it("shows cancellation even if the request never started", async () => {
  let listening!: (unlisten: () => void) => void;
  ipc.listen.mockReturnValueOnce(new Promise((resolve) => { listening = resolve; }));
  show();
  await act(async () => addRef.current?.(["C:/a.pdf"]));
  fireEvent.click(button("Sıkıştır"));
  await waitFor(() => expect(ipc.listen).toHaveBeenCalledOnce());
  fireEvent.click(button("İptal"));
  const unlisten = vi.fn();
  await act(async () => listening(unlisten));
  expect(ipc.run).not.toHaveBeenCalled();
  expect(unlisten).toHaveBeenCalledOnce();
  expect(screen.getByText("Sıkıştırma durduruldu")).toBeVisible();
  expect(screen.getByText(/Sırada/)).toBeVisible();
});

it("asks once for the signed files and runs the whole list only after confirmation", async () => {
  ipc.run.mockResolvedValueOnce({ cancelled: false, outcomes: [] });
  show();
  await act(async () => addRef.current?.(["C:/a-signed.pdf", "C:/b.pdf", "C:/c-signed.pdf"]));
  expect(screen.getAllByText("İmzalı · sıkıştırılmış kopyada imza geçersiz olur")).toHaveLength(2);
  fireEvent.click(button("Sıkıştır"));
  const prompt = await screen.findByRole("alertdialog", { name: "İmza geçersiz olacak, kaydedilsin mi?" });
  expect(prompt).toHaveTextContent("a-signed.pdf, c-signed.pdf");
  expect(ipc.listen).not.toHaveBeenCalled();
  await act(async () => fireEvent.click(within(prompt).getByRole("button", { name: "Vazgeç" })));
  expect(ipc.run).not.toHaveBeenCalled();

  fireEvent.click(button("Sıkıştır"));
  await act(async () => fireEvent.click(await screen.findByRole("button", { name: "Kaydet" })));
  expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  expect(ipc.run).toHaveBeenCalledOnce();
  expect(ipc.run.mock.lastCall![0].inputs.map(({ path }) => path)).toEqual(["C:/a-signed.pdf", "C:/b.pdf", "C:/c-signed.pdf"]);
});

it("shows the shared busy notice for both a busy gate and a busy backend", async () => {
  const jobGate = { current: true };
  ipc.run.mockRejectedValueOnce(new CoreError("convert_busy"));
  show({ jobGate });
  await act(async () => addRef.current?.(["C:/a.pdf"]));
  fireEvent.click(button("Sıkıştır"));
  expect(notice).toHaveBeenLastCalledWith("Başka bir işlem sürüyor. Bitince yeniden deneyin.", { kind: "error" });
  expect(ipc.run).not.toHaveBeenCalled();

  jobGate.current = false;
  await act(async () => fireEvent.click(button("Sıkıştır")));
  expect(ipc.run).toHaveBeenCalledOnce();
  expect(notice).toHaveBeenCalledTimes(2);
  expect(notice).toHaveBeenLastCalledWith("Başka bir işlem sürüyor. Bitince yeniden deneyin.", { kind: "error" });
});

it("requests source-relative output and opens the first folder with a written copy", async () => {
  ipc.run.mockResolvedValueOnce({ cancelled: false, outcomes: [
    { kind: "noGain" },
    { kind: "written", before: 8192, after: 1024, path: "D:/second/b-sikistirilmis.pdf" },
    { kind: "written", before: 8192, after: 1024, path: "E:/third/c-sikistirilmis.pdf" },
  ] });
  show({ settings: { ...DEFAULT_SETTINGS, outputMode: "source" } });
  await act(async () => addRef.current?.(["C:/first/a.pdf", "D:/second/b.pdf", "E:/third/c.pdf"]));
  await act(async () => fireEvent.click(button("Sıkıştır")));
  expect(ipc.run.mock.lastCall![0]).toMatchObject({
    outDir: null,
    inputs: [{ path: "C:/first/a.pdf" }, { path: "D:/second/b.pdf" }, { path: "E:/third/c.pdf" }],
  });
  fireEvent.click(button("Klasörü göster"));
  expect(ipc.folder).toHaveBeenCalledExactlyOnceWith("D:/second");
});

it("omits the folder action when source-relative output writes nothing", async () => {
  ipc.run.mockResolvedValueOnce({ cancelled: false, outcomes: [{ kind: "noGain" }] });
  show({ settings: { ...DEFAULT_SETTINGS, outputMode: "source" } });
  await act(async () => addRef.current?.(["C:/first/a.pdf"]));
  await act(async () => fireEvent.click(button("Sıkıştır")));
  expect(button("Tamam")).toBeEnabled();
  expect(screen.queryByRole("button", { name: "Klasörü göster" })).toBeNull();
});
