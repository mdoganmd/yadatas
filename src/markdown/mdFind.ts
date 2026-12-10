import { SEARCH_MAX_HITS, SEARCH_MAX_QUERY } from "../search/search";

/** Küçük harfe indirir; ı/İ/I/i hepsi `i` olur (PDF aramasıyla aynı eşitlik). Uzunluk korunur, konumlar özgün metinle aynı kalır. */
export const foldTr = (s: string): string => s.replace(/[ıİI]/g, "i").toLowerCase();

/** Örtüşmeyen eşleşmeler, en çok `SEARCH_MAX_HITS`; boş/boşluk sorgu eşleşmez, sorgu `SEARCH_MAX_QUERY` ile kesilir. */
export function findInText(text: string, query: string): { from: number; to: number }[] {
  const q = foldTr(query.slice(0, SEARCH_MAX_QUERY));
  if (!q.trim()) return [];
  const hay = foldTr(text), hits: { from: number; to: number }[] = [];
  for (let i = hay.indexOf(q); i >= 0 && hits.length < SEARCH_MAX_HITS; i = hay.indexOf(q, i + q.length)) hits.push({ from: i, to: i + q.length });
  return hits;
}

const BLOCK = "p,li,h1,h2,h3,h4,h5,h6,td,th,pre,dt,dd,blockquote";

/**
 * `root` altındaki eşleşmeler Range olarak, en çok `SEARCH_MAX_HITS`. Her blok kendi metniyle aranır (satır içi işaretler eşleşmeyi bölmez,
 * bloklar arası eşleşme olmaz); `pre` dışında boşluk dizileri (satır sonu, `<br>` dahil) tek boşluk sayılır, sorgu da öyle.
 */
export function findRanges(root: Element, query: string): Range[] {
  const q = query.slice(0, SEARCH_MAX_QUERY), out: Range[] = [];
  if (!q.trim()) return out;
  const blocks = new Map<Element, Node[]>();
  const w = document.createTreeWalker(root, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT, { acceptNode: (n) => (n.nodeType === 3 || (n as Element).tagName === "BR" ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP) });
  for (let n = w.nextNode(); n; n = w.nextNode()) {
    const k = n.parentElement?.closest(BLOCK) ?? root;
    (blocks.get(k) ?? blocks.set(k, []).get(k)!).push(n);
  }
  const flat = q.replace(/\s+/g, " ");
  for (const [blk, nodes] of blocks) {
    const keep = !!blk.closest("pre"), at: ({ n: Text; o: number } | null)[] = [];
    let hay = "";
    for (const n of nodes) {
      if (n.nodeType !== 3) { if (!hay.endsWith(" ")) { hay += " "; at.push(null); } continue; }
      const t = n.nodeValue ?? "";
      for (let o = 0; o < t.length; o++) {
        if (!keep && /\s/.test(t[o])) { if (hay.endsWith(" ")) continue; hay += " "; } else hay += t[o];
        at.push({ n: n as Text, o });
      }
    }
    for (const h of findInText(hay, keep ? q : flat)) {
      if (out.length >= SEARCH_MAX_HITS) return out;
      const a = at[h.from], z = at[h.to - 1];
      if (!a || !z) continue; // <br> boşluğunda başlayan/biten eşleşme atlanır
      const r = document.createRange(); r.setStart(a.n, a.o); r.setEnd(z.n, z.o + 1); out.push(r);
    }
  }
  return out;
}
