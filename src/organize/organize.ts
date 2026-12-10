import type { PageRef } from "../api/core";

export interface Draft { pages: PageRef[]; selected: Set<number>; past: PageRef[][]; future: PageRef[][] }
export type DraftAction =
  | { type: "move"; from: number[]; to: number }
  | { type: "rotate"; dir: 1 | -1 }
  | { type: "delete" }
  | { type: "insert"; at: number; pages: PageRef[] }
  | { type: "select"; index: number; mode: "single" | "toggle" | "range" }
  | { type: "selectAll" }
  | { type: "selectNone" }
  | { type: "undo" }
  | { type: "redo" };

/** Kart kutusu (piksel); tokens.css'teki --org-sheet-w/--org-sheet-h ile aynı. */
export const ORG_SHEET_W = 96, ORG_SHEET_H = 136;
/** Sayfa seçme penceresindeki kâğıt kutusu; tokens.css'teki --pk-sheet-w/--pk-sheet-h ile aynı. */
export const PK_SHEET_W = 79, PK_SHEET_H = 112;

export const newDraft = (pages: PageRef[]): Draft => ({ pages, selected: new Set(), past: [], future: [] });

/** DocInfo.keys ("kaynak:sayfa:dönüş") → PageRef; çekirdekteki page_key ile aynı biçim. */
export const refsFromKeys = (keys: string[]): PageRef[] =>
  keys.map((k) => { const [source, page, rotation] = k.split(":").map(Number); return { source, page, rotation }; });
export const refKey = (r: PageRef) => `${r.source}:${r.page}:${r.rotation}`;

// Düzenleme: yeni sayfa listesi + seçim; geçmişe eski liste eklenir, ileri adımlar silinir.
const edit = (d: Draft, pages: PageRef[], selected: Set<number>): Draft => ({ pages, selected, past: [...d.past, d.pages], future: [] });
const sorted = (s: Iterable<number>) => [...s].sort((a, b) => a - b);

export function draftReducer(d: Draft, a: DraftAction): Draft {
  switch (a.type) {
    case "move": {
      const from = sorted(new Set(a.from)).filter((i) => i >= 0 && i < d.pages.length);
      if (from.length === 0) return d;
      const to = Math.min(Math.max(a.to, 0), d.pages.length);
      const moved = from.map((i) => d.pages[i]);
      const rest = d.pages.filter((_, i) => !from.includes(i));
      const at = to - from.filter((i) => i < to).length;
      const pages = [...rest.slice(0, at), ...moved, ...rest.slice(at)];
      if (pages.every((p, i) => p === d.pages[i])) return d;
      return edit(d, pages, new Set(moved.map((_, i) => at + i)));
    }
    case "rotate": {
      if (d.selected.size === 0) return d;
      const pages = d.pages.map((p, i) => (d.selected.has(i) ? { ...p, rotation: (((p.rotation + a.dir * 90) % 360) + 360) % 360 } : p));
      return edit(d, pages, d.selected);
    }
    case "delete": {
      if (d.selected.size === 0 || d.selected.size >= d.pages.length) return d;
      return edit(d, d.pages.filter((_, i) => !d.selected.has(i)), new Set());
    }
    case "insert": {
      if (a.pages.length === 0) return d;
      const at = Math.min(Math.max(a.at, 0), d.pages.length);
      return edit(d, [...d.pages.slice(0, at), ...a.pages, ...d.pages.slice(at)], new Set(a.pages.map((_, i) => at + i)));
    }
    case "select": {
      if (a.index < 0 || a.index >= d.pages.length) return d;
      if (a.mode === "single") return { ...d, selected: new Set([a.index]) };
      if (a.mode === "toggle") {
        const s = new Set(d.selected);
        if (!s.delete(a.index)) s.add(a.index);
        return { ...d, selected: s };
      }
      // Aralık: çapa son seçilen sayfadır ve sette son sırada kalır, böylece art arda Shift+tık aynı çapadan sürer.
      const anchor = d.selected.size ? [...d.selected].at(-1)! : 0;
      const lo = Math.min(anchor, a.index), hi = Math.max(anchor, a.index);
      const s = new Set<number>();
      for (let i = lo; i <= hi; i++) if (i !== anchor) s.add(i);
      s.add(anchor);
      return { ...d, selected: s };
    }
    case "selectAll":
      return { ...d, selected: new Set(d.pages.map((_, i) => i)) };
    case "selectNone":
      return d.selected.size ? { ...d, selected: new Set() } : d;
    case "undo": {
      if (d.past.length === 0) return d;
      return { pages: d.past.at(-1)!, selected: new Set(), past: d.past.slice(0, -1), future: [d.pages, ...d.future] };
    }
    case "redo": {
      if (d.future.length === 0) return d;
      return { pages: d.future[0], selected: new Set(), past: [...d.past, d.pages], future: d.future.slice(1) };
    }
  }
}
