import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SearchHit } from "../api/core";

const searchPages = vi.fn(async (_d: number, _q: string, from: number, _to: number, _max: number): Promise<SearchHit[]> => [{ page: from, rects: [] }]);
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  searchPages: (...a: [number, string, number, number, number]) => searchPages(...a),
}));

import { SEARCH_DEBOUNCE_MS, SEARCH_MAX_HITS } from "./search";
import { useSearch } from "./useSearch";

const flushAll = () => act(async () => { for (let i = 0; i < 100; i++) await Promise.resolve(); });

beforeEach(() => {
  vi.useFakeTimers();
  searchPages.mockReset();
  searchPages.mockImplementation(async (_d, _q, from) => [{ page: from, rects: [] }]);
});
afterEach(() => vi.useRealTimers());

describe("useSearch", () => {
  it("searches in chunks of 20 pages after the debounce", async () => {
    const { result } = renderHook(() => useSearch(1, 45, "sayfa"));
    expect(searchPages).not.toHaveBeenCalled();
    await act(async () => { vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS); }); await flushAll();
    expect(searchPages.mock.calls.map((c) => [c[2], c[3]])).toEqual([[0, 20], [20, 40], [40, 45]]);
    expect(result.current).toEqual({ hits: [{ page: 0, rects: [] }, { page: 20, rects: [] }, { page: 40, rects: [] }], done: true, busy: false, research: expect.any(Function) });
  });
  it("blank query does not search", () => {
    const { result } = renderHook(() => useSearch(1, 45, "  ")); expect(result.current).toEqual({ hits: [], done: true, busy: false, research: expect.any(Function) });
  });
  it("a new query cancels the previous run and drops its hits", async () => {
    searchPages.mockImplementation(async (_d, q, from) => { await new Promise((r) => setTimeout(r, 1)); return [{ page: q === "a" ? from + 1 : from, rects: [] }]; }); // her çağrı bir zamanlayıcı bekler
    const { result, rerender } = renderHook(({ q }) => useSearch(1, 1000, q), { initialProps: { q: "a" } });
    await act(async () => { vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS); }); rerender({ q: "b" });
    await act(async () => { await vi.runAllTimersAsync(); });
    expect(searchPages.mock.calls.filter((c) => c[1] === "a").length).toBeLessThanOrEqual(1);
    expect(result.current.hits.length).toBeGreaterThan(0);
    expect(result.current.hits.every((h) => h.page % 20 === 0)).toBe(true); expect(result.current.done).toBe(true);
  });
  it("stops at the hit cap", async () => {
    searchPages.mockImplementation(async (_d, _q, from, _to, max) => Array.from({ length: Math.min(max, 6000) }, () => ({ page: from, rects: [] })));
    const { result } = renderHook(() => useSearch(1, 1000, "x"));
    await act(async () => { vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS); }); await flushAll();
    expect(result.current.hits).toHaveLength(SEARCH_MAX_HITS); expect(searchPages).toHaveBeenCalledTimes(2);
  });
});

it("reload drops old hits even when document id, page count and query stay the same", async () => {
  const { result, rerender } = renderHook(({ generation }) => useSearch(1, 2, "x", generation), { initialProps: { generation: 0 } });
  await act(async () => { vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS); }); await flushAll();
  expect(result.current.hits).toEqual([{ page: 0, rects: [] }]);
  searchPages.mockResolvedValue([{ page: 1, rects: [] }]);
  rerender({ generation: 1 });
  expect(result.current).toEqual({ hits: [], done: false, busy: false, research: expect.any(Function) });
  await act(async () => { vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS); }); await flushAll();
  expect(result.current).toEqual({ hits: [{ page: 1, rects: [] }], done: true, busy: false, research: expect.any(Function) });
});

describe("research", () => {
  const start = async (pages: number) => {
    const hook = renderHook(() => useSearch(1, pages, "sayfa"));
    await act(async () => { vi.advanceTimersByTime(SEARCH_DEBOUNCE_MS); }); await flushAll();
    return hook;
  };

  it("asks the pages a full hit limit had left out", async () => {
    searchPages.mockImplementation(async (_d, _q, _from, _to, max) => Array.from({ length: max }, () => ({ page: 0, rects: [] })));
    const { result } = await start(45);
    expect(searchPages).toHaveBeenCalledTimes(1);
    searchPages.mockClear();
    searchPages.mockImplementation(async (_d, _q, from) => [{ page: from, rects: [] }]);
    act(() => result.current.research()); await flushAll();
    expect(searchPages.mock.calls.map((c) => [c[2], c[3]])).toEqual([[0, 20], [20, 40], [40, 45]]);
    expect(result.current.hits.map((h) => h.page)).toEqual([0, 20, 40]);
    expect(result.current.busy).toBe(false);
  });

  it("keeps what it has and stops being busy when a page fails", async () => {
    const { result } = await start(45);
    const before = result.current.hits;
    searchPages.mockClear();
    searchPages.mockRejectedValue(new Error("x"));
    act(() => result.current.research()); await flushAll();
    expect(searchPages).toHaveBeenCalledTimes(1);
    expect(result.current).toEqual({ hits: before, done: true, busy: false, research: expect.any(Function) });
  });
});
