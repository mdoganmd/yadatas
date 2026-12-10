import { describe, expect, it } from "vitest";
import { emptyNav, NAV_LIMIT, pushJump, step } from "./history";

const p = (page: number) => ({ page, offsetFrac: 0 });

describe("nav history", () => {
  it("push clears forward", () => {
    const h = pushJump({ back: [p(1)], forward: [p(9)] }, p(2), 5);
    expect(h).toEqual({ back: [p(1), p(2)], forward: [] });
  });
  it("jump to the same page is not recorded", () => {
    expect(pushJump(emptyNav, p(3), 3)).toBe(emptyNav);
  });
  it("limit 50 drops the oldest", () => {
    let h = emptyNav;
    for (let i = 1; i <= NAV_LIMIT + 5; i++) h = pushJump(h, p(i), i + 1000);
    expect(h.back).toHaveLength(NAV_LIMIT);
    expect(h.back[0].page).toBe(6);
  });
  it("back then forward round-trips", () => {
    const h = pushJump(emptyNav, p(2), 7);
    const b = step(h, -1, p(7), 10)!;
    expect(b.to).toEqual(p(2));
    const f = step(b.nav, 1, p(2), 10)!;
    expect(f.to).toEqual(p(7));
    expect(f.nav).toEqual({ back: [p(2)], forward: [] });
    expect(step(emptyNav, -1, p(1), 10)).toBeNull();
    expect(step(emptyNav, 1, p(1), 10)).toBeNull();
  });
  it("target beyond page count goes to the last page", () => {
    const h = pushJump(emptyNav, p(9), 2);
    expect(step(h, -1, p(2), 4)!.to.page).toBe(4);
  });
});
