export type RangeResult =
  | { ok: true; parts: number[][] }
  | { ok: false; error: "empty" | "syntax" | "outOfRange" | "overlap" | "reversed"; at: string };

const seq = (a: number, b: number) => Array.from({ length: Math.max(0, b - a + 1) }, (_, i) => a + i);

/** "1-3, 5, 9-" → 0 tabanlı parçalar; sayfa numaraları 1 tabanlı yazılır, `at` hatalı öğedir. */
export function parseRanges(text: string, pageCount: number, clip = false): RangeResult {
  if (!text.trim()) return { ok: false, error: "empty", at: "" };
  const used = new Set<number>();
  const parts: number[][] = [];
  const items = text.split(",");
  if (items.length > 1 && !items[items.length - 1].trim()) items.pop(); // tek sondaki virgül yok sayılır
  for (const raw of items) {
    const at = raw.trim(), m = /^(\d+)(?:\s*-\s*(\d*))?$/.exec(at.replace(/[–—]/g, "-"));
    if (!m) return { ok: false, error: "syntax", at };
    const a = Number(m[1]), b = m[2] === undefined ? a : m[2] === "" ? pageCount : Number(m[2]);
    if (a < 1 || (!clip && (b < 1 || a > pageCount || b > pageCount)) || (b < 1 && m[2] !== "")) return { ok: false, error: "outOfRange", at };
    if (b < a && (!clip || m[2] !== "")) return { ok: false, error: "reversed", at };
    if (clip && a > pageCount) continue;
    const part = seq(a - 1, Math.min(b, pageCount) - 1);
    if (part.some((p) => used.has(p))) return { ok: false, error: "overlap", at };
    part.forEach((p) => used.add(p));
    parts.push(part);
  }
  return { ok: true, parts };
}

export const splitEvery = (n: number, pageCount: number): number[][] =>
  Number.isInteger(n) && n >= 1 ? Array.from({ length: Math.ceil(pageCount / n) }, (_, i) => seq(i * n, Math.min(pageCount, (i + 1) * n) - 1)) : [];

export const splitEach = (pageCount: number): number[][] => splitEvery(1, pageCount);

/** markers: arkasından bölünen 0 tabanlı sayfalar (son sayfadan sonra işaret olmaz). */
export function markersToParts(markers: number[], pageCount: number): number[][] {
  const cuts = [...new Set(markers)].filter((p) => p >= 0 && p < pageCount - 1).sort((a, b) => a - b);
  const parts: number[][] = [];
  let start = 0;
  for (const c of [...cuts, pageCount - 1]) { parts.push(seq(start, c)); start = c + 1; }
  return parts;
}

/** Sayfa p'den sonraki işareti parçalar içinde değiştirir: parçanın içindeyse böler, bir parça p'de bitip bir başkası p+1'de başlıyorsa birleştirir; dışarıda bırakılan sayfalar ve yazı sırası korunur. */
export function toggleCut(parts: number[][], p: number): number[][] {
  const i = parts.findIndex((x) => x.includes(p));
  if (i < 0) return parts;
  const k = parts[i].indexOf(p);
  if (k < parts[i].length - 1) return parts.flatMap((x, n) => (n === i ? [x.slice(0, k + 1), x.slice(k + 1)] : [x]));
  const j = parts.findIndex((x) => x[0] === p + 1);
  if (j < 0) return parts;
  return parts.flatMap((x, n) => (n === i ? [[...x, ...parts[j]]] : n === j ? [] : [x]));
}

/** Her ardışık sayfa dizisi "a-b" (ya da "a"), 1 tabanlı. */
export function partsToText(parts: number[][]): string {
  return parts.flatMap((part) => {
    const runs: [number, number][] = [];
    for (const p of part) { const r = runs[runs.length - 1]; if (r && r[1] === p - 1) r[1] = p; else runs.push([p, p]); }
    return runs.map(([a, b]) => (a === b ? `${a + 1}` : `${a + 1}-${b + 1}`));
  }).join(", ");
}

/** crates/core/src/names.rs `part_stem` ile aynı kural; pages 1 tabanlı. */
export function previewStem(base: string, pages: number[], language: "tr" | "en" = "tr"): string {
  const p = [...new Set(pages)].sort((a, b) => a - b);
  const selected = `${base}_${language === "en" ? "selected" : "secili"}`;
  if (p.length === 0) return selected;
  const first = p[0], last = p[p.length - 1];
  if (p.length === 1) return `${base}_${first}`;
  if (last - first === p.length - 1) return `${base}_${first}-${last}`;
  if (p.length > 5) return selected;
  return `${base}_${p.join("-")}`;
}
