import type { PageSizePt } from "../api/core";

export type RowAlign = "left" | "right" | "center" | "pair";
const isWide = (p: PageSizePt) => p.widthPt > p.heightPt;

/** Sayfa dizinlerini (0 tabanlı) satırlara böler: kapak ve yatay sayfalar tek, kalanlar ikişer; yatay sayfa eşlemeyi yeniden başlatır. */
export function bookRows(pages: PageSizePt[], coverAlone: boolean): number[][] {
  const rows: number[][] = [];
  let pending = -1;
  pages.forEach((p, i) => {
    if (i === 0 && coverAlone) { rows.push([0]); return; }
    if (isWide(p)) { if (pending >= 0) rows.push([pending]); pending = -1; rows.push([i]); return; }
    if (pending >= 0) { rows.push([pending, i]); pending = -1; } else pending = i;
  });
  if (pending >= 0) rows.push([pending]);
  return rows;
}

export function rowAlign(row: number[], _rowIndex: number, pages: PageSizePt[], coverAlone: boolean): RowAlign {
  if (row.length === 2) return "pair";
  if (isWide(pages[row[0]])) return "center";
  return coverAlone && row[0] === 0 ? "right" : "left";
}

/** 1 tabanlı `page`'in satırı için "2–3" ya da "1" (en dash). */
export function rowLabel(rows: number[][], page: number): string {
  const r = rows.find((row) => row.includes(page - 1));
  if (!r) return String(page);
  return r.length === 2 ? `${r[0] + 1}–${r[1] + 1}` : String(r[0] + 1);
}
