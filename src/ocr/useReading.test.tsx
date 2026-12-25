import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const readingFocus = vi.fn(async (_d: number | null, _i: number) => {});
const onOcrText = vi.fn(async (): Promise<() => void> => () => {});
vi.mock("../api/core", () => ({ readingFocus: (d: number | null, i: number) => readingFocus(d, i), onOcrText: () => onOcrText() }));

import { useReading } from "./useReading";

beforeEach(() => { vi.useFakeTimers(); readingFocus.mockClear(); });
afterEach(() => vi.useRealTimers());

it.each(["ready", "failed"])("reports the focus only after the listener is %s", async (how) => {
  let settle = () => {};
  onOcrText.mockReturnValueOnce(new Promise((res, rej) => { settle = () => (how === "ready" ? res(() => {}) : rej(new Error("x"))); }));
  renderHook(() => useReading(7, 0));
  await act(async () => {});
  expect(readingFocus).not.toHaveBeenCalled();
  await act(async () => settle());
  expect(readingFocus.mock.calls).toEqual([[7, 0]]);
});
