export const CACHE_BUDGET_BYTES = 256 * 1024 * 1024;

export class LruCache<V> {
  private map = new Map<string, { value: V; bytes: number }>();
  private total = 0;

  constructor(private budgetBytes: number) {}

  get totalBytes(): number {
    return this.total;
  }

  has(key: string): boolean {
    return this.map.has(key);
  }

  get(key: string): V | undefined {
    const e = this.map.get(key);
    if (!e) return undefined;
    this.map.delete(key);
    this.map.set(key, e);
    return e.value;
  }

  getByPrefix(prefix: string): V | undefined {
    let found: string | undefined;
    for (const key of this.map.keys()) if (key.startsWith(prefix)) found = key;
    return found === undefined ? undefined : this.get(found);
  }

  set(key: string, value: V, bytes: number): void {
    this.drop(key);
    if (!Number.isFinite(bytes) || bytes < 0 || bytes > this.budgetBytes) return;
    while (this.total + bytes > this.budgetBytes && this.map.size > 0) {
      this.drop(this.map.keys().next().value as string);
    }
    this.map.set(key, { value, bytes });
    this.total += bytes;
  }

  clear(): void {
    this.map.clear();
    this.total = 0;
  }

  /** Bayt bütçesi kopya başına sayılır (eski kayıt da yerinde kaldığı için aynı resim iki kez); LRU eskiyi atar. `from` ile başlayan (kalan kısmı ":" içermeyen) kayıtları `to` altına da koyar; eski kayıtlar kalır. */
  copyPrefix(from: string, to: string): void {
    for (const [key, e] of [...this.map]) if (key.startsWith(from) && !key.slice(from.length).includes(":")) this.set(to + key.slice(from.length), e.value, e.bytes);
  }

  deleteByPrefix(prefix: string): void {
    for (const key of this.map.keys()) if (key.startsWith(prefix)) this.drop(key);
  }

  private drop(key: string): void {
    const e = this.map.get(key);
    if (!e) return;
    this.total -= e.bytes;
    this.map.delete(key);
  }
}

/** Page key without the marks revision suffix (":m<n>"): stable across mark edits; for caches that do not depend on marks (links, text) and the stale-bitmap fallback. */
export const baseKey = (key: string): string => key.split(":", 3).join(":");
export function pageKey(docId: number, page: number | string, scale: number): string {
  return `${docId}:${page}:${Math.round(scale * 1000) / 1000}`;
}
