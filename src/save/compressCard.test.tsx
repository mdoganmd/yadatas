import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { CoreError, type DocInfo, type EstimateSizeResult } from "../api/core";
import { setLang } from "../i18n";
import { CompressCard } from "./CompressCard";

const estimate = vi.hoisted(() => vi.fn<typeof import("../api/core").estimateCompressedSize>());
const cancelEstimate = vi.hoisted(() => vi.fn<(docId: number, requestId: number) => Promise<void>>());
const properties = vi.hoisted(() => vi.fn<(docId: number) => Promise<{ fileSize: number }>>());
vi.mock("../api/core", async (original) => ({
  ...(await original<typeof import("../api/core")>()),
  estimateCompressedSize: estimate,
  cancelEstimate,
  documentProperties: properties,
}));

const doc: DocInfo = {
  docId: 7, fileName: "a.pdf", pageCount: 1, pages: [], keys: [], renderKeys: [], resume: null, signed: false,
  canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0,
  encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true },
};
const tick = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const apply = () => screen.getByRole("button", { name: "Uygula" });
const radio = (name: string) => screen.getByRole("radio", { name });
const status = () => screen.getByRole("status");

beforeEach(() => {
  setLang("tr");
  vi.useFakeTimers();
  properties.mockReset().mockResolvedValue({ fileSize: 5_033_165 });
  estimate.mockReset();
  cancelEstimate.mockReset().mockResolvedValue(undefined);
});
afterEach(() => vi.useRealTimers());

it("compress_card_estimate_states", async () => {
  estimate.mockImplementation(async (_docId, _level, requestId) => ({ requestId, bytes: 1_992_294, plainBytes: 5_033_165 }));
  render(<CompressCard doc={doc} onApply={vi.fn()} onClose={vi.fn()} />);
  await tick(0);
  expect(radio("Dengeli")).toBeChecked();
  expect(status()).toHaveTextContent("4,8 MB → hesaplanıyor…");
  expect(apply()).toBeEnabled();
  await tick(200);
  expect(status()).toHaveTextContent("4,8 MB → yaklaşık 1,9 MB");
  expect(screen.getByText("Görseller kalıcı olarak küçülür.")).toBeInTheDocument();
});

it.each([
  ["tr", "Kaydedene kadar dosyanız değişmez."],
  ["en", "Your file doesn't change until you save."],
] as const)("shows the save note in %s", async (lang, note) => {
  setLang(lang);
  render(<CompressCard doc={doc} onApply={vi.fn()} onClose={vi.fn()} />);
  await tick(0);
  expect(screen.getByText(note)).toBeInTheDocument();
});

it("compress_card_no_level_notice", async () => {
  const onApply = vi.fn();
  render(<CompressCard doc={doc} pending="strong" onApply={onApply} onClose={vi.fn()} />);
  await tick(0);
  expect(radio("Güçlü")).toBeChecked();
  expect(screen.getAllByRole("radio")[0]).toBe(radio("Sıkıştırma yok"));
  expect(screen.queryByText(/düzeyi ayarlı/)).toBeNull();
  fireEvent.click(radio("Sıkıştırma yok"));
  expect(screen.queryByRole("status")).toBeNull();
  fireEvent.click(apply());
  expect(onApply).toHaveBeenCalledExactlyOnceWith(null);
});

it("compress_debounce_and_stale_ignored", async () => {
  let old!: (value: EstimateSizeResult) => void;
  estimate.mockImplementationOnce(() => new Promise((r) => { old = r; }));
  estimate.mockImplementationOnce(async (_docId, _level, requestId) => ({ requestId, bytes: 6_291_456, plainBytes: 6_291_456 }));
  render(<CompressCard doc={doc} onApply={vi.fn()} onClose={vi.fn()} />);
  await tick(200);
  fireEvent.click(radio("Hafif"));
  await tick(199);
  fireEvent.click(radio("Güçlü"));
  await tick(199);
  expect(estimate).toHaveBeenCalledTimes(1);
  await tick(1);
  const [[, first, firstId], [, second, secondId]] = estimate.mock.calls;
  expect([first, second]).toEqual(["balanced", "strong"]);
  expect(secondId).toBeGreaterThan(firstId);
  await act(async () => { old({ requestId: firstId, bytes: 1_992_294, plainBytes: 5_033_165 }); });
  expect(status()).toHaveTextContent("6,0 MB → yaklaşık 6,0 MB");
  estimate.mockRejectedValueOnce(new CoreError("cancelled"));
  fireEvent.click(radio("Hafif"));
  await tick(200);
  expect(status()).toHaveTextContent("6,0 MB → hesaplanıyor…");
  estimate.mockRejectedValueOnce(new CoreError("internal"));
  fireEvent.click(radio("Dengeli"));
  await tick(200);
  expect(status()).toHaveTextContent(/^6,0 MB$/);
});

it("ignores a response with the wrong requestId while the estimate is active", async () => {
  estimate.mockImplementation(async (_docId, _level, requestId) => ({ requestId: requestId - 1, bytes: 1_992_294, plainBytes: 5_033_165 }));
  render(<CompressCard doc={doc} onApply={vi.fn()} onClose={vi.fn()} />);
  await tick(200);
  expect(estimate).toHaveBeenCalledTimes(1);
  expect(status()).toHaveTextContent("4,8 MB → hesaplanıyor…");
});

it("cancels a pending estimate when the card unmounts and ignores its response", async () => {
  let resolve!: (value: EstimateSizeResult) => void;
  estimate.mockImplementationOnce(() => new Promise((done) => { resolve = done; }));
  const { unmount } = render(<CompressCard doc={doc} onApply={vi.fn()} onClose={() => unmount()} />);
  await tick(200);
  const [[, , requestId]] = estimate.mock.calls;
  const response = { requestId, bytes: 1_992_294, plainBytes: 5_033_165 };
  const readId = vi.spyOn(response, "requestId", "get");
  expect(cancelEstimate).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Vazgeç" }));
  expect(cancelEstimate).toHaveBeenCalledExactlyOnceWith(doc.docId, requestId);
  await act(async () => { resolve(response); });
  expect(readId).not.toHaveBeenCalled();
  expect(screen.queryByRole("status")).toBeNull();
});

it.each(["light", "balanced", "strong"] as const)("shows no-gain text for %s when the estimate equals a plain save", async (pending) => {
  estimate.mockImplementation(async (_docId, _level, requestId) => ({ requestId, bytes: 4_000_000, plainBytes: 4_000_000 }));
  render(<CompressCard doc={doc} pending={pending} onApply={vi.fn()} onClose={vi.fn()} />);
  await tick(200);
  expect(screen.getByText("Dosya zaten küçük; sıkıştırma boyutu küçültmedi.")).toBeInTheDocument();
});

it("omits the no-gain note when an edited document compresses below its plain save", async () => {
  estimate.mockImplementation(async (_docId, _level, requestId) => ({ requestId, bytes: 6_000_000, plainBytes: 8_000_000 }));
  render(<CompressCard doc={{ ...doc, canUndo: true }} onApply={vi.fn()} onClose={vi.fn()} />);
  await tick(0);
  expect(status()).toHaveTextContent("4,8 MB → hesaplanıyor…");
  await tick(200);
  expect(status()).toHaveTextContent("7,6 MB → yaklaşık 5,7 MB");
  expect(screen.queryByText("Dosya zaten küçük; sıkıştırma boyutu küçültmedi.")).toBeNull();
});

it("keeps the current estimate when the same document is refreshed", async () => {
  estimate.mockImplementation(async (_docId, _level, requestId) => ({ requestId, bytes: 1_992_294, plainBytes: 5_033_165 }));
  const props = { onApply: vi.fn(), onClose: vi.fn() };
  const { rerender } = render(<CompressCard doc={doc} {...props} />);
  await tick(200);
  rerender(<CompressCard doc={{ ...doc, canUndo: true }} {...props} />);
  await tick(200);
  expect(properties).toHaveBeenCalledTimes(1);
  expect(estimate).toHaveBeenCalledTimes(1);
  expect(status()).toHaveTextContent("4,8 MB → yaklaşık 1,9 MB");
});
