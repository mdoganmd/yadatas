/** Yalnız canlı önizleme için (üzerinde Range olmayan kart): `target`ın çocuklarını `source`unkilerle aynı yapar: baştan ve sondan eşit düğümlere dokunmaz, yalnız ortadaki farkı değiştirir. */
export function patchChildren(target: Node, source: Node): void {
  const a = [...target.childNodes], b = [...source.childNodes];
  let start = 0, end = 0;
  while (start < a.length && start < b.length && a[start].isEqualNode(b[start])) start++;
  while (end < a.length - start && end < b.length - start && a[a.length - 1 - end].isEqualNode(b[b.length - 1 - end])) end++;
  const after = a[a.length - end] ?? null;
  for (const n of a.slice(start, a.length - end)) target.removeChild(n);
  for (const n of b.slice(start, b.length - end)) target.insertBefore(n, after);
}
