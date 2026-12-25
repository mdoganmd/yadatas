import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { type SearchHit, searchPages } from "../api/core";
import { baseKey } from "../viewer/cache";
import { SEARCH_CHUNK, SEARCH_DEBOUNCE_MS, SEARCH_MAX_HITS } from "./search";

const NONE: SearchHit[] = [];
const sameHit = (a: SearchHit, b: SearchHit) => a.page === b.page && a.rects.length === b.rects.length
  && a.rects.every((r, i) => r.x === b.rects[i].x && r.y === b.rects[i].y && r.w === b.rects[i].w && r.h === b.rects[i].h);

/** `from..to` sayfalarının sonuçlarını `found` ile değiştirir. Değişmeyen sonuç aynı nesne kalır (geçerli sonuç ve görünüm yerinde durur). */
function replaceRange(hits: SearchHit[], from: number, to: number, found: SearchHit[]): SearchHit[] {
  const old = hits.filter((h) => h.page >= from && h.page < to);
  const next = found.map((h) => old.find((o) => sameHit(o, h)) ?? h);
  if (next.length === old.length && next.every((h, i) => h === old[i])) return hits;
  return [...hits.filter((h) => h.page < from), ...next, ...hits.filter((h) => h.page >= to)].slice(0, SEARCH_MAX_HITS);
}

/** `keys`: belgenin sayfa anahtarları; sayfa sırası değişince eski yanıtlar atılır.
 *  `research`: okunan metni değişen sayfaları (verilmezse hepsini) yeniden arar; liste boşalmadan sayfa sayfa güncellenir. */
export function useSearch(docId: number | null, pageCount: number, query: string, generation = 0, keys?: string[]) {
  const [state, setState] = useState({ key: "", hits: NONE, done: true, busy: false });
  const q = query.trim();
  const order = useMemo(() => keys?.map(baseKey).join(), [keys]);
  const key = docId === null || q === "" ? "" : `${docId}\n${pageCount}\n${q}\n${generation}\n${order}`;
  const enqueue = useRef<(pages?: number[]) => void>(() => {});
  useEffect(() => {
    if (key === "") { setState({ key, hits: NONE, done: true, busy: false }); return; }
    setState({ key, hits: NONE, done: false, busy: false });
    const chunks = () => Array.from({ length: Math.ceil(pageCount / SEARCH_CHUNK) }, (_, i): [number, number] => [i * SEARCH_CHUNK, Math.min(pageCount, (i + 1) * SEARCH_CHUNK)]);
    const queue = chunks();
    let first = queue.length, all = NONE, stop = false, running = false, started = false;
    const pump = async () => {
      running = true;
      while (queue.length) {
        const [from, to] = queue.shift()!;
        // Sınır dolduysa son sonuçtan sonraki sayfalar sorulmaz.
        if (all.length < SEARCH_MAX_HITS || from <= all[all.length - 1].page) {
          try {
            const before = all.reduce((n, h) => n + (h.page < from ? 1 : 0), 0);
            const found = await searchPages(docId!, q, from, to, SEARCH_MAX_HITS - before, true);
            if (stop) return;
            all = replaceRange(all, from, to, found);
          } catch { // arama hatası: bulunanlarla biter
            if (stop) return;
            queue.length = first = 0;
          }
        }
        if (first) first--;
        const next = { key, hits: all, done: !first, busy: queue.length > 0 };
        setState((s) => (s.key === key && s.hits === next.hits && s.done === next.done && s.busy === next.busy ? s : next));
      }
      running = false;
    };
    enqueue.current = (pages) => {
      const add = pages ? pages.map((p): [number, number] => [p, p + 1]) : chunks();
      // Tur başlamadıysa zaten her sayfayı görecek.
      if (!started || !add.length) return;
      queue.push(...add.filter(([a, b]) => !queue.some(([c, d]) => a === c && b === d)));
      setState((s) => (s.key === key && !s.busy ? { ...s, busy: true } : s));
      if (!running) void pump();
    };
    const timer = setTimeout(() => {
      started = true;
      if (queue.length) void pump();
      else setState({ key, hits: NONE, done: true, busy: false });
    }, SEARCH_DEBOUNCE_MS);
    return () => { stop = true; clearTimeout(timer); enqueue.current = () => {}; };
  }, [key]);
  const research = useCallback((pages?: number[]) => enqueue.current(pages), []);
  // Anahtar değiştiği çizimde eski sonuçlar gösterilmez.
  return state.key === key ? { hits: state.hits, done: state.done, busy: state.busy, research } : { hits: NONE, done: key === "", busy: false, research };
}
