import { bookRows, rowAlign, rowLabel } from "./book";

const P = { widthPt: 595, heightPt: 842 }, L = { widthPt: 842, heightPt: 595 };

describe("bookRows", () => {
  it("splits pages into rows", () => {
    const five = Array(5).fill(P);
    expect(bookRows(five, true)).toEqual([[0], [1, 2], [3, 4]]);
    expect(bookRows(five, false)).toEqual([[0, 1], [2, 3], [4]]);
    expect(bookRows([P, P, P, L, P, P], true)).toEqual([[0], [1, 2], [3], [4, 5]]);
    expect(bookRows([P, P, L, P, P, P], true)).toEqual([[0], [1], [2], [3, 4], [5]]);
    expect(bookRows([P], true)).toEqual([[0]]);
    expect(bookRows([], true)).toEqual([]);
  });
});

describe("rowAlign", () => {
  it("aligns cover right, last single left, wide centre, pair pair", () => {
    const pages = [P, P, P, L, P], rows = bookRows(pages, true); // [[0],[1,2],[3],[4]]
    expect(rows.map((r, i) => rowAlign(r, i, pages, true))).toEqual(["right", "pair", "center", "left"]);
    expect(rowAlign([2], 1, [P, P, P], false)).toBe("left");
    expect(rowAlign([0], 0, [P, P, P], false)).toBe("left");
  });
});

describe("rowLabel", () => {
  it("labels a page's row", () => {
    const rows = bookRows(Array(5).fill(P), true);
    expect(rowLabel(rows, 3)).toBe("2–3");
    expect(rowLabel(rows, 1)).toBe("1");
  });
});
