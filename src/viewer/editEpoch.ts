// Belge başına "düzenleme dönemi": apply/undo/redo başlarken ve bitince (başarıyla ya da hatayla) artar.
// Çekirdek çizim ve bağlantı isteklerini istek anındaki sıra numarasına göre, düzenlemelerle aynı kuyrukta işler;
// bu yüzden bir istek gönderilirken ve cevap gelirken dönem aynı değilse sonuç başka içeriğe ait olabilir ve atılır.
const epochs = new Map<number, number>();

export const epochOf = (docId: number): number => epochs.get(docId) ?? 0;
const bump = (docId: number) => epochs.set(docId, epochOf(docId) + 1);

export async function withEdit<T>(docId: number, run: () => Promise<T>): Promise<T> {
  bump(docId);
  const done = trackEdit(docId);
  try {
    return await run();
  } finally {
    bump(docId);
    done();
  }
}

// Kapatma/kaydetme öncesi: açık yazı alanını bitirir ve belgenin süren düzenlemelerinin bitmesini bekler.
const busy = new Map<number, number>();
const waiters = new Map<number, (() => void)[]>();
type Flusher = () => Promise<unknown> | void;
const flushers = new Map<number, Set<Flusher>>();

export function trackEdit(docId: number): () => void {
  busy.set(docId, (busy.get(docId) ?? 0) + 1);
  return () => {
    const n = (busy.get(docId) ?? 1) - 1;
    if (n > 0) { busy.set(docId, n); return; }
    busy.delete(docId);
    for (const w of waiters.get(docId) ?? []) w();
    waiters.delete(docId);
  };
}

/** Açık yazı alanını bitiren işlevi kaydeder; işlev, tetiklenen işlemlerin bitişini bekleyen söz döndürebilir. */
export function registerFlush(docId: number, fn: Flusher): () => void {
  const s = flushers.get(docId) ?? new Set();
  s.add(fn); flushers.set(docId, s);
  return () => { s.delete(fn); };
}

/** Eşzamanlı: açık yazı alanı ya da süren düzenleme var mı (yoksa kapatma/kaydetme beklemeden sürer). */
export const needsSettle = (docId: number, except?: Flusher): boolean => {
  const registered = flushers.get(docId);
  return (registered?.size ?? 0) > (except && registered?.has(except) ? 1 : 0) || (busy.get(docId) ?? 0) > 0;
};

export const SETTLE_LIMIT_MS = 4000;

// Süre dolarsa kapanışta henüz işlenmemiş düzenlemeler için de kayıt sorusu gösterilebilsin.
export async function settle(docId: number, limitMs: number | null = SETTLE_LIMIT_MS, { allowTimeout = false } = {}): Promise<boolean> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let refused = false;
  const work = (async () => {
    await Promise.all([...(flushers.get(docId) ?? [])].map(async (f) => {
      if (await f() === false) refused = true;
    }));
    await new Promise((r) => setTimeout(r, 0)); // sökümde başlayan bitirmeler de işleme girsin
    while ((busy.get(docId) ?? 0) > 0) await new Promise<void>((r) => waiters.set(docId, [...(waiters.get(docId) ?? []), r]));
    return !refused;
  })();
  if (limitMs === null) return work;
  try {
    return await Promise.race([work, new Promise<boolean>((r) => { timer = setTimeout(() => r(allowTimeout && !refused), limitMs); })]);
  } finally {
    clearTimeout(timer);
  }
}
