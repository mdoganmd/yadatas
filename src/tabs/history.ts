import type { ViewPos } from "../viewer/layout";

export interface NavHistory { back: ViewPos[]; forward: ViewPos[] }
export const emptyNav: NavHistory = { back: [], forward: [] };
export const NAV_LIMIT = 50;

/** Atlamadan önceki konumu kaydeder; aynı sayfaya atlama kaydedilmez. */
export function pushJump(h: NavHistory, from: ViewPos, toPage: number): NavHistory {
  if (toPage === from.page) return h;
  return { back: [...h.back, from].slice(-NAV_LIMIT), forward: [] };
}

/** Bir adım geri (-1) ya da ileri (1); hedef sayfa silinmiş sayfalara karşı 1..pageCount'a kırpılır. */
export function step(h: NavHistory, dir: -1 | 1, current: ViewPos, pageCount: number): { nav: NavHistory; to: ViewPos } | null {
  const from = dir === -1 ? h.back : h.forward;
  const target = from[from.length - 1];
  if (!target) return null;
  const to = { ...target, page: Math.min(Math.max(1, pageCount), Math.max(1, target.page)) };
  const rest = from.slice(0, -1), other = [...(dir === -1 ? h.forward : h.back), current];
  return { nav: dir === -1 ? { back: rest, forward: other } : { back: other, forward: rest }, to };
}
