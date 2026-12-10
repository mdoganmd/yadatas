import { describe, expect, it } from "vitest";
import { SEARCH_MAX_HITS } from "../search/search";
import { findInText, foldTr } from "./mdFind";

describe("mdFind", () => {
  it("fold_tr_dotless_i", () => {
    expect(foldTr("ıİIi")).toBe("iiii");
    expect(foldTr("ÇAĞ")).toBe("çağ");
    expect(foldTr("İİ").length).toBe(2); // uzunluk korunur: konumlar özgün metne denk gelir
  });
  it("find_counts_case_insensitive", () => {
    expect(findInText("Isık ısık İSİK isik", "ISIK")).toEqual([{ from: 0, to: 4 }, { from: 5, to: 9 }, { from: 10, to: 14 }, { from: 15, to: 19 }]);
    expect(findInText("aaa", "aa")).toEqual([{ from: 0, to: 2 }]); // örtüşmeyen
    expect(findInText("abc", "")).toEqual([]);
    expect(findInText("abc", "  ")).toEqual([]);
    expect(findInText("a".repeat(SEARCH_MAX_HITS + 50), "a")).toHaveLength(SEARCH_MAX_HITS);
  });
});
