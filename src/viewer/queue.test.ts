import { describe, expect, it } from "vitest";
import { limiter, runLimited } from "./queue";

describe("runLimited", () => {
  it("starts in order and never exceeds the limit", async () => {
    let running = 0, peak = 0; const started: number[] = [];
    await runLimited([1, 2, 3, 4, 5, 6, 7], 3, async (n) => { started.push(n); running++; peak = Math.max(peak, running); await new Promise((r) => setTimeout(r, 5)); running--; }, () => false);
    expect(started).toEqual([1, 2, 3, 4, 5, 6, 7]); expect(peak).toBe(3);
  });
  it("stops starting new work once stopped", async () => {
    const started: number[] = []; let stop = false;
    await runLimited([1, 2, 3, 4, 5], 2, async (n) => { started.push(n); if (n === 2) stop = true; }, () => stop);
    expect(started).toEqual([1, 2]);
  });
  it("one failing item does not stop the others", async () => {
    const done: number[] = [];
    await runLimited([1, 2, 3], 2, async (n) => { if (n === 1) throw new Error("x"); done.push(n); }, () => false);
    expect(done).toEqual([2, 3]);
  });
});

describe("limiter", () => {
  it("shares the limit between runs, including a stopped run's in-flight work", async () => {
    const run = limiter(2);
    let running = 0, peak = 0; const release: (() => void)[] = [];
    const work = () => new Promise<void>((res) => { running++; peak = Math.max(peak, running); release.push(() => { running--; res(); }); });
    let stop1 = false;
    const a = run([1, 2, 3], work, () => stop1);
    await new Promise((r) => setTimeout(r, 0));
    stop1 = true; // etki yeniden başlar: eski turun uçuştaki işleri sayılmaya devam eder
    const b = run([4, 5, 6], work, () => false);
    await new Promise((r) => setTimeout(r, 0));
    expect(running).toBe(2);
    while (release.length) { release.shift()!(); await new Promise((r) => setTimeout(r, 0)); }
    await Promise.all([a, b]);
    expect(peak).toBe(2);
  });
});
