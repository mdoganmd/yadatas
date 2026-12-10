import { act, renderHook } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { useSave } from "./useSave";

const loaded = vi.hoisted(() => vi.fn());
vi.mock("./SavePrompt", () => { loaded(); return { SavePrompt: () => null }; });
afterEach(() => { vi.unstubAllGlobals(); vi.useRealTimers(); });

it("warms the SavePrompt import at the first idle moment", async () => {
  vi.useFakeTimers();
  vi.stubGlobal("requestIdleCallback", undefined);
  renderHook(() => useSave({ get: () => ({ tabs: [], activeId: null, nextId: 1 }), dispatch: vi.fn(), setNotice: vi.fn(), closeTab: vi.fn(), closeApp: vi.fn(), onHistoryCleared: vi.fn(), confirmRedact: vi.fn() }));
  expect(loaded).not.toHaveBeenCalled();
  await act(async () => { await vi.runAllTimersAsync(); await vi.dynamicImportSettled(); });
  expect(loaded).toHaveBeenCalledOnce();
});
