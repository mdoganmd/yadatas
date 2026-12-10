import { afterEach, describe, expect, it, vi } from "vitest";
import { needsSettle, registerFlush, settle, SETTLE_LIMIT_MS, trackEdit } from "./editEpoch";

afterEach(() => vi.useRealTimers());

describe("settle", () => {
  it("returns false after the limit when a core call hangs", async () => {
    vi.useFakeTimers();
    const done = trackEdit(77);
    const finished = vi.fn();
    void settle(77).then(finished);
    try {
      await vi.advanceTimersByTimeAsync(SETTLE_LIMIT_MS - 1);
      expect(finished).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(1);
      expect(finished).toHaveBeenCalledWith(false);
    } finally {
      done();
    }
  });

  it("returns true after running edits and open editors finish", async () => {
    vi.useFakeTimers();
    const done = trackEdit(78);
    const flush = vi.fn();
    const off = registerFlush(78, flush);
    const finished = vi.fn();
    void settle(78).then(finished);
    try {
      expect(needsSettle(78)).toBe(true);
      await vi.advanceTimersByTimeAsync(1);
      expect(flush).toHaveBeenCalledOnce();
      expect(finished).not.toHaveBeenCalled();
    } finally {
      done();
      off();
    }
    await vi.advanceTimersByTimeAsync(0);
    expect(finished).toHaveBeenCalledWith(true);
    expect(needsSettle(78)).toBe(false);
  });
});
