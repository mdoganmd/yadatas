import { describe, expect, it } from "vitest";
import { COARSE_FACTOR, planRequests } from "./plan";

const none = () => false;

describe("planRequests", () => {
  it("keeps COARSE_FACTOR in sync with src-tauri/src/prefetch.rs", () => expect(COARSE_FACTOR).toBe(0.25));
  it("orders coarse visible, sharp visible, next, previous", () => {
    expect(planRequests({ first: 3, last: 4 }, 10, () => 2, none)).toEqual([
      { index: 3, scale: 0.5, coarse: true }, { index: 4, scale: 0.5, coarse: true },
      { index: 3, scale: 2, coarse: false }, { index: 4, scale: 2, coarse: false },
      { index: 5, scale: 2, coarse: false }, { index: 2, scale: 2, coarse: false },
    ]);
  });
  it("has no neighbours at the edges", () => {
    expect(planRequests({ first: 0, last: 0 }, 1, () => 2, none).map(r => r.index)).toEqual([0, 0]);      // komşu yok
    expect(planRequests({ first: 9, last: 9 }, 10, () => 2, none).map(r => r.index)).toEqual([9, 9, 8]);
  });
  it("skips coarse too when the sharp version is cached", () => {
    expect(planRequests({ first: 3, last: 3 }, 10, () => 2, (i, s) => i === 3 && s === 2)).toEqual([      // net hali önbellekteyse kaba hali de istenmez
      { index: 4, scale: 2, coarse: false }, { index: 2, scale: 2, coarse: false },
    ]);
  });
  it("skips only coarse when only the coarse version is cached", () => {
    expect(planRequests({ first: 3, last: 3 }, 10, () => 2, (i, s) => i === 3 && s === 0.5).map(r => r.coarse)).toEqual([false, false, false]);
  });
  it("puts the anchor page first among the sharp requests; coarse order unchanged", () => {
    expect(planRequests({ first: 3, last: 5 }, 10, () => 2, none, 5).map((r) => `${r.index}${r.coarse ? "c" : ""}`)).toEqual(["3c", "4c", "5c", "5", "3", "4", "6", "2"]);
  });
  it("ignores an anchor page that is not among the pending pages", () => {
    expect(planRequests({ first: 3, last: 4 }, 10, () => 2, none, 9).map((r) => r.index)).toEqual([3, 4, 3, 4, 5, 2]);
  });
  it("returns nothing for an empty range", () => {
    expect(planRequests({ first: 0, last: -1 }, 0, () => 2, none)).toEqual([]);
  });
});
