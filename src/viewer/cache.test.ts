import { describe, expect, it } from "vitest";
import { CACHE_BUDGET_BYTES, LruCache, pageKey } from "./cache";

describe("LruCache", () => {
  it("evicts the oldest, skips oversize items, overwrites and clears", () => {
    const c = new LruCache<string>(100);
    c.set('a', 'A', 40); c.set('b', 'B', 40); expect(c.totalBytes).toBe(80);
    c.get('a'); c.set('c', 'C', 40);                       // en eski olan 'b' atılır
    expect([c.has('a'), c.has('b'), c.has('c')]).toEqual([true, false, true]);
    c.set('huge', 'H', 500); expect(c.has('huge')).toBe(false); expect(c.totalBytes).toBe(80);
    c.set('a', 'A2', 10); expect(c.get('a')).toBe('A2'); expect(c.totalBytes).toBe(50);   // üzerine yazma
    c.clear(); expect(c.totalBytes).toBe(0);
  });

  it("copyPrefix re-keys exact page entries only and keeps the originals", () => {
    const c = new LruCache<string>(100);
    c.set("1:k0:1", "A", 10); c.set("1:k0:2", "B", 10); c.set("1:k0:m3:1", "M", 10);
    c.copyPrefix("1:k0:", "1:n0:");
    expect([c.get("1:n0:1"), c.get("1:n0:2"), c.has("1:n0:m3:1"), c.has("1:k0:1")]).toEqual(["A", "B", false, true]);
  });

  it("ignores non-finite and negative sizes", () => {
    const c = new LruCache<string>(100);
    c.set('a', 'A', 40);
    c.set('n', 'N', NaN); c.set('m', 'M', -1);
    expect([c.has('n'), c.has('m')]).toEqual([false, false]); expect(c.totalBytes).toBe(40);
  });

  it("drops a stale entry when the same key is set oversize", () => {
    const c = new LruCache<string>(100);
    c.set('a', 'A', 40); c.set('a', 'big', 500);
    expect(c.has('a')).toBe(false); expect(c.totalBytes).toBe(0);
  });

  it("handles a missing key and an exact-fit entry", () => {
    expect(new LruCache<string>(100).get("yok")).toBeUndefined();
    const e = new LruCache<string>(100); e.set("tam", "T", 100); expect(e.has("tam")).toBe(true); expect(e.totalBytes).toBe(100);
  });

  it("rounds the scale in pageKey", () => {
    expect(pageKey(1, 2, 1.33333)).toBe(pageKey(1, 2, 1.33334));
  });

  it("never exceeds the budget while scrolling 1000 pages", () => {
    const big = new LruCache<number>(CACHE_BUDGET_BYTES);
    for (let i = 0; i < 1000; i++) { big.set(pageKey(1, i, 2), i, 8_000_000); expect(big.totalBytes).toBeLessThanOrEqual(CACHE_BUDGET_BYTES); }
  });
});
