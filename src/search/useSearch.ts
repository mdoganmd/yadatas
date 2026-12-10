import { useEffect, useState } from "react";
import { type SearchHit, searchPages } from "../api/core";
import { SEARCH_CHUNK, SEARCH_DEBOUNCE_MS, SEARCH_MAX_HITS } from "./search";

const IDLE = { hits: [] as SearchHit[], done: true };

export function useSearch(docId: number | null, pageCount: number, query: string, generation = 0): { hits: SearchHit[]; done: boolean } {
  const [state, setState] = useState<{ key: string; hits: SearchHit[]; done: boolean }>({ key: "", ...IDLE });
  const q = query.trim();
  const key = docId === null || q === "" ? "" : `${docId}\n${pageCount}\n${q}\n${generation}`;
  useEffect(() => {
    if (key === "") { setState({ key, ...IDLE }); return; }
    setState({ key, hits: [], done: false });
    let stop = false;
    const timer = setTimeout(async () => {
      let all: SearchHit[] = [];
      try {
        for (let from = 0; from < pageCount && all.length < SEARCH_MAX_HITS; from += SEARCH_CHUNK) {
          const found = await searchPages(docId!, q, from, Math.min(pageCount, from + SEARCH_CHUNK), SEARCH_MAX_HITS - all.length);
          if (stop) return;
          all = all.concat(found);
          setState({ key, hits: all, done: false });
        }
      } catch { /* arama hatası: bulunanlarla biter */ }
      if (!stop) setState({ key, hits: all, done: true });
    }, SEARCH_DEBOUNCE_MS);
    return () => { stop = true; clearTimeout(timer); };
  }, [key]);
  // Anahtar değiştiği çizimde eski sonuçlar gösterilmez.
  return state.key === key ? { hits: state.hits, done: state.done } : { hits: [], done: key === "" };
}
