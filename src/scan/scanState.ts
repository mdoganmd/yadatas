import type { ScanAdjust, ScanQuad } from "../api/core";
import { moveFile } from "../tools/fileList";

export type { ScanAdjust, ScanQuad };
export const MAX_PHOTOS = 200;
export const DEFAULT_ADJUST: ScanAdjust = { rotation: 0, color: "color", brightness: 0, contrast: 0, shadow: true, size: "own" };

/** UI'nin tuttuğu sayfa: `id` Rust önbelleğindeki kayıt, `key` listedeki kimlik (aynı fotoğraf iki kez eklenirse iki ayrı anahtar ve kayıt). */
export interface ScanPage {
  key: number; id: number; path: string; name: string; w: number; h: number;
  quad: ScanQuad; autoQuad: ScanQuad | null; adjust: ScanAdjust; changed?: boolean;
}
interface Snap { pages: ScanPage[]; selected: number | null }
export interface ScanState extends Snap { past: Snap[]; future: Snap[]; rev: number; tag: string | null; nextKey: number }
export const initialScan: ScanState = { pages: [], selected: null, past: [], future: [], rev: 0, tag: null, nextKey: 1 };
const HIST_LIMIT = 100;

export type ScanAction =
  | { t: "add"; pages: Omit<ScanPage, "key" | "adjust">[] }
  | { t: "remove"; key: number }
  | { t: "resetHistory" } // geri al / yinele geçmişini atar (sayfalar kalır)
  | { t: "clear" } // listeyi boşaltır; geri alınabilir
  | { t: "move"; key: number; at: number } // at: taşımadan önceki listedeki ekleme konumu
  | { t: "select"; key: number }
  | { t: "setQuad"; key: number; quad: ScanQuad; tag?: string }
  | { t: "setAdjust"; key: number; patch: Partial<ScanAdjust>; tag?: string }
  | { t: "applyAll"; key: number }
  | { t: "changed"; key: number } // oluştururken dosyası değişmiş çıktı: geçmişe girmez
  | { t: "clearChanged" }
  | { t: "seal" } // art arda aynı etiketli değişiklikler (kaydırıcı, ok tuşu) bir adımda birleşir; bu birleştirmeyi bitirir
  | { t: "undo" } | { t: "redo" };

/** Yalnız renk, parlaklık, kontrast ve gölge kopyalanır; döndürme ve sayfa boyutu sayfaya özgü kalır. */
const LIGHT = ["color", "brightness", "contrast", "shadow"] as const;

/** `changed` işareti geçmişe girmez: geri al / yinele onu geri getirmez. */
const snap = (s: ScanState): Snap => ({ pages: s.pages.map((p) => (p.changed ? { ...p, changed: undefined } : p)), selected: s.selected });
/** Geçmişe yeni adım ekler; `tag` önceki adımla aynıysa o adım güncellenir. */
function push(s: ScanState, next: Snap, tag: string | null = null): ScanState {
  const merge = tag !== null && tag === s.tag;
  return { ...s, ...next, past: merge ? s.past : [...s.past, snap(s)].slice(-HIST_LIMIT), future: [], rev: s.rev + 1, tag };
}
const pick = (pages: ScanPage[], selected: number | null) => (selected !== null && pages.some((p) => p.key === selected) ? selected : pages[0]?.key ?? null);
const mapPage = (pages: ScanPage[], key: number, f: (p: ScanPage) => ScanPage) => pages.map((p) => (p.key === key ? f(p) : p));

export function scanReducer(s: ScanState, a: ScanAction): ScanState {
  switch (a.t) {
    case "add": {
      const room = Math.max(0, MAX_PHOTOS - s.pages.length); // son güvence: sıradaki eklemeler listeyi 200'ün üstüne çıkaramaz
      const incoming = a.pages.slice(0, room);
      if (!incoming.length) return s;
      const fresh = incoming.map((p, i): ScanPage => ({ ...p, key: s.nextKey + i, adjust: { ...DEFAULT_ADJUST } }));
      return { ...push(s, { pages: [...s.pages, ...fresh], selected: s.selected ?? fresh[0].key }), nextKey: s.nextKey + fresh.length };
    }
    case "remove": {
      const i = s.pages.findIndex((p) => p.key === a.key);
      if (i < 0) return s;
      const pages = s.pages.filter((p) => p.key !== a.key);
      const selected = s.selected !== a.key ? s.selected : (pages[i] ?? pages[i - 1])?.key ?? null; // sonraki, yoksa önceki
      return push(s, { pages, selected });
    }
    case "resetHistory": return { ...s, past: [], future: [], tag: null };
    case "clear": return s.pages.length === 0 ? s : push(s, { pages: [], selected: null });
    case "move": {
      const keys = s.pages.map((p) => p.key), i = keys.indexOf(a.key);
      if (i < 0) return s;
      const to = Math.max(0, Math.min(a.at, keys.length)), next = moveFile(keys, i, to);
      if (next.every((k, j) => k === keys[j])) return s;
      return push(s, { pages: next.map((k) => s.pages.find((p) => p.key === k)!), selected: s.selected });
    }
    case "select":
      return s.pages.some((p) => p.key === a.key) && s.selected !== a.key ? { ...s, selected: a.key } : s;
    case "setQuad": {
      const page = s.pages.find((p) => p.key === a.key);
      if (!page || page.quad.every((pt, i) => pt[0] === a.quad[i][0] && pt[1] === a.quad[i][1])) return s; // değişmeyen köşe geçmişe girmez, taslağı kirletmez
      return push(s, { pages: mapPage(s.pages, a.key, (p) => ({ ...p, quad: a.quad })), selected: s.selected }, a.tag ?? null);
    }
    case "setAdjust": {
      const page = s.pages.find((p) => p.key === a.key);
      if (!page || (Object.keys(a.patch) as (keyof ScanAdjust)[]).every((k) => page.adjust[k] === a.patch[k])) return s;
      return push(s, { pages: mapPage(s.pages, a.key, (p) => ({ ...p, adjust: { ...p.adjust, ...a.patch } })), selected: s.selected }, a.tag ?? null);
    }
    case "applyAll": {
      const from = s.pages.find((p) => p.key === a.key);
      if (!from) return s;
      const copy = Object.fromEntries(LIGHT.map((k) => [k, from.adjust[k]]));
      const pages = s.pages.map((p) => (LIGHT.every((k) => p.adjust[k] === from.adjust[k]) ? p : { ...p, adjust: { ...p.adjust, ...copy } }));
      return pages.every((p, i) => p === s.pages[i]) ? s : push(s, { pages, selected: s.selected });
    }
    case "changed":
      return { ...s, pages: mapPage(s.pages, a.key, (p) => ({ ...p, changed: true })) };
    case "clearChanged":
      return s.pages.some((p) => p.changed) ? { ...s, pages: s.pages.map((p) => (p.changed ? { ...p, changed: undefined } : p)) } : s;
    case "seal":
      return s.tag === null ? s : { ...s, tag: null };
    case "undo": {
      const prev = s.past[s.past.length - 1];
      return prev ? { ...s, pages: prev.pages, selected: pick(prev.pages, prev.selected), past: s.past.slice(0, -1), future: [snap(s), ...s.future], rev: s.rev + 1, tag: null } : s;
    }
    case "redo": {
      const next = s.future[0];
      return next ? { ...s, pages: next.pages, selected: pick(next.pages, next.selected), past: [...s.past, snap(s)], future: s.future.slice(1), rev: s.rev + 1, tag: null } : s;
    }
  }
}

export const fullQuad = (w: number, h: number): ScanQuad => [[0, 0], [w, 0], [w, h], [0, h]];

/** Rust'taki `quad_valid`'in eşi: fotoğraf içinde, saat yönünde dışbükey (kendini kesmeyen) ve alanı > %5. */
export function quadValid(q: ScanQuad, w: number, h: number): boolean {
  if (q.some(([x, y]) => !Number.isFinite(x) || !Number.isFinite(y) || x < 0 || y < 0 || x > w || y > h)) return false;
  for (let i = 0; i < 4; i++) {
    const a = q[i], b = q[(i + 1) % 4], c = q[(i + 2) % 4];
    if ((b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]) <= 0) return false; // y aşağı: saat yönü pozitif
  }
  let twice = 0;
  for (let i = 0; i < 4; i++) twice += q[i][0] * q[(i + 1) % 4][1] - q[(i + 1) % 4][0] * q[i][1];
  return Math.abs(twice) / 2 > 0.05 * w * h;
}
