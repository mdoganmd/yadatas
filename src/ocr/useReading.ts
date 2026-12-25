import { useCallback, useEffect, useRef, useState } from "react";
import { onOcrText, readingFocus } from "../api/core";

export interface ReadStatus { done: number; total: number; state: "reading" | "done" | "stopped"; got: boolean /* ilk sayfanın metni geldi */ }
/** `keys` null: belgenin okunmuş metninin tamamı geçersiz (dil ya da anahtar değişti). */
export type TextListener = (docId: number, keys: string[] | null) => void;
export const FOCUS_DEBOUNCE_MS = 200;
const RING_DELAY_MS = 300;

/** Arka plan okuması: etkin belge ve görünen sayfa Rust'a bildirilir, gelen olaylar belge başına tutulur.
 *  `docId` null: okunacak belge yok (ilk sayfası henüz çizilmemiş belge dahil). */
export function useReading(docId: number | null, index: number) {
  const [docs, setDocs] = useState<ReadonlyMap<number, ReadStatus>>(new Map());
  const listeners = useRef(new Set<TextListener>());
  const emit = useCallback<TextListener>((id, keys) => listeners.current.forEach((f) => f(id, keys)), []);
  const subscribe = useCallback((f: TextListener) => { listeners.current.add(f); return () => { listeners.current.delete(f); }; }, []);

  const [ready, setReady] = useState(false); // abonelik kurulmadan odak bildirilmez: küçük belgenin ilk olayları kaçmasın
  useEffect(() => {
    let gone = false, off: (() => void) | undefined;
    // async sarmalayıcı: Tauri dışında abonelik eşzamanlı da hata verebilir.
    (async () => onOcrText(({ docId: id, keys, done, total, state, cleared }) => {
      if (gone) return;
      // Silmede yalnız adı geçen sayfalar değil her şey yeniden istenir: sınır dolunca sonraki sayfalar hiç aranmamıştır.
      if (cleared || keys.length) emit(id, cleared ? null : keys);
      setDocs((m) => {
        const old = m.get(id), got = !cleared && (!!old?.got || keys.length > 0);
        if (old && old.done === done && old.total === total && old.state === state && old.got === got) return m;
        return new Map(m).set(id, { done, total, state, got });
      });
    }))().then((u) => { if (gone) u(); else off = u; }).catch(() => {}).finally(() => { if (!gone) setReady(true); });
    return () => { gone = true; off?.(); };
  }, [emit]);

  const sent = useRef<{ id: number | null; index: number }>({ id: null, index: 0 });
  useEffect(() => {
    if (!ready) return;
    const last = sent.current, next = { id: docId, index: docId === null ? 0 : index };
    if (last.id === next.id && last.index === next.index) return;
    const send = () => { sent.current = next; void readingFocus(next.id, next.index).catch(() => {}); };
    if (last.id !== next.id) { send(); return; }
    const timer = setTimeout(send, FOCUS_DEBOUNCE_MS); // yalnız kaydırma bekletilir
    return () => clearTimeout(timer);
  }, [ready, docId, index]);

  return { get: (id: number) => docs.get(id), subscribe };
}

/** Halka: okuma 300 ms'den uzun sürerse görünür. */
export function useRingDelay(on: boolean, docId: number | null): boolean {
  const [shown, setShown] = useState<number | null>(null);
  useEffect(() => {
    if (!on) { setShown(null); return; }
    const timer = setTimeout(() => setShown(docId), RING_DELAY_MS);
    return () => clearTimeout(timer);
  }, [on, docId]);
  return on && shown === docId;
}
