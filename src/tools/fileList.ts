import { open } from "@tauri-apps/plugin-dialog";

/** Liste geçmişi yalnız sıra ve üyeliği tutar (kart verisi kimlikle ayrı durur): geri alma silinen kartı çalışma alanındaki kaynağıyla geri getirir. */
interface Hist { ids: number[]; past: number[][]; future: number[][] }
type HistAction = { t: "add"; ids: number[] } | { t: "set"; ids: number[] } | { t: "undo" } | { t: "redo" } | { t: "purge"; id: number } | { t: "reset" };
const HIST_LIMIT = 100;
export function histReducer(h: Hist, a: HistAction): Hist {
  const push = (ids: number[]): Hist => ({ ids, past: [...h.past, h.ids].slice(-HIST_LIMIT), future: [] });
  switch (a.t) {
    case "reset": return { ids: [], past: [], future: [] };
    case "add": return push([...h.ids, ...a.ids]);
    case "set": return a.ids.length === h.ids.length && a.ids.every((x, i) => x === h.ids[i]) ? h : push(a.ids);
    case "undo": return h.past.length ? { ids: h.past[h.past.length - 1], past: h.past.slice(0, -1), future: [h.ids, ...h.future] } : h;
    case "redo": return h.future.length ? { ids: h.future[0], past: [...h.past, h.ids], future: h.future.slice(1) } : h;
    case "purge": { const f = (l: number[]) => l.filter((x) => x !== a.id); const ids = f(h.ids), same = (l: number[]) => l.length === ids.length && l.every((v, i) => v === ids[i]); // boş adım kalmasın
      return { ids, past: h.past.map(f).filter((l) => !same(l)), future: h.future.map(f).filter((l) => !same(l)) }; }
  }
}
export const inField = (t: EventTarget | null) => t instanceof Element && !!t.closest("input, textarea, select, [contenteditable]");


export async function pickPaths(name: string, extensions: string[]): Promise<string[]> {
  const selected = await open({ multiple: true, filters: [{ name, extensions }] });
  return Array.isArray(selected) ? selected : typeof selected === "string" ? [selected] : [];
}

export function moveFile(ids: number[], index: number, at: number): number[] {
  const next = ids.slice();
  const [id] = next.splice(index, 1);
  next.splice(at > index ? at - 1 : at, 0, id);
  return next;
}
