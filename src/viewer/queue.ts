export const VIEW_INFLIGHT = 3, THUMB_INFLIGHT = 2;

/** Aynı sayacı paylaşan turlar: her tur kendi sırasını korur, toplamda en çok limit iş sürer. */
export function limiter(limit: number) {
  let running = 0;
  let waiting: (() => void)[] = [];
  const wake = () => { const w = waiting; waiting = []; w.forEach((f) => f()); };
  return async function run<T>(items: T[], work: (item: T) => Promise<void>, stopped: () => boolean): Promise<void> {
    const all: Promise<void>[] = [];
    for (const item of items) {
      while (running >= limit && !stopped()) await new Promise<void>((r) => waiting.push(r));
      if (stopped()) break;
      running++;
      all.push(work(item).catch(() => {}).finally(() => { running--; wake(); }));
    }
    await Promise.all(all);
  };
}

/** items sırasıyla başlatılır, aynı anda en çok limit tanesi sürer; stopped() true olunca yeni iş başlatılmaz. */
export function runLimited<T>(items: T[], limit: number, work: (item: T) => Promise<void>, stopped: () => boolean): Promise<void> {
  return limiter(limit)(items, work, stopped);
}
