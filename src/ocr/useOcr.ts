import { useCallback, useRef, useState } from "react";
import { cancelOcr, CoreError, onOcrProgress, runOcr, hasScannedPages } from "../api/core";
import { t } from "../i18n";
import type { NoticeOpts } from "../shell/NoticeBar";
import type { TabsAction, TabsState } from "../tabs/tabs";
import { errorMessage } from "../tools/output";
import { ocrFinishText, ocrStoppedText } from "./ocrText";

export interface OcrJob { tabId: number; docId: number; requestId: string; done: number; total: number }
const NOTE_RETRY_MS = 1000; // tarama "iptal" dönerse (sayfa listesi değişti) not bir süre sonra yeniden sorulur
const NOTE_RETRIES = 3;
export const READ_NOTE_MS = 8000;

interface Deps {
  get(): TabsState;
  dispatch(a: TabsAction): void;
  notify(docId: number, text: string, opts?: NoticeOpts): void; // belge etkin değilse düşer
  clearNotice(): void;
  refresh(docId: number, fromKeys: string[], toKeys: string[]): void; // metin katmanı değişti: arama/metin önbellekleri yenilenir, sayfa resimleri yeni anahtara taşınır
  isActive(docId: number): boolean;
  prepare(): void; // başlarken açık düzenleme kipleri kapanır
  canStart(): boolean; // not ve menü aynı korumadan geçer (pencere açık, tam ekran…)
  reading(docId: number): "new" | "old" | null; // arka plan okuması: metin geldi / kapalı ya da durdu / henüz bekleniyor
}

/** Belgede OCR: not, araç, ilerleme, iptal ve bitiş bildirimi. */
export function useOcr(deps: Deps) {
  const dep = useRef(deps);
  dep.current = deps; // çağıranın her çiziminde yeni işlevler gelir: geri çağrılar kararlı kalsın
  const [job, setJob] = useState<OcrJob | null>(null);
  const live = useRef<{ job: OcrJob; finished: Promise<void> } | null>(null);
  const seq = useRef(0);
  // "done": not bir kez gösterildi (süresi dolsa da, sekme değişse de) ya da OCR başlatıldı; bir daha çıkmaz.
  const noteState = useRef(new Map<number, "asking" | "found" | "none" | "done">());
  const [scans, setScans] = useState<ReadonlyMap<number, boolean>>(new Map()); // taranmış sayfa sorgusunun yanıtı; arama halkası da kullanır
  const retry = useRef(new Map<number, ReturnType<typeof setTimeout>>());
  const pending = useRef(new Map<number, { text: string; opts?: NoticeOpts }>()); // belge etkin değilken biten işin bildirimi

  /** Bildirim belge etkinse hemen, değilse belge etkin olunca (flush) gösterilir. */
  const say = (docId: number, text: string, opts?: NoticeOpts) => {
    if (dep.current.isActive(docId)) dep.current.notify(docId, text, opts);
    else pending.current.set(docId, { text, opts });
  };
  const flush = useCallback((docId: number) => {
    const p = pending.current.get(docId);
    if (!p) return;
    pending.current.delete(docId);
    dep.current.notify(docId, p.text, p.opts);
  }, []);

  const start = useCallback(async (tabId: number, docId: number) => {
    if (live.current) { dep.current.notify(docId, t("error.convert_busy"), { kind: "error" }); return; } // başka sekmede OCR sürüyor
    if (!dep.current.isActive(docId) || !dep.current.canStart()) return; // pencere açık, tam ekran…
    const requestId = `ocr-${++seq.current}`;
    const mine: OcrJob = { tabId, docId, requestId, done: 0, total: 0 };
    noteState.current.set(docId, "done");
    pending.current.delete(docId);
    dep.current.prepare();
    dep.current.clearNotice();
    setJob(mine);
    let off = () => {};
    const finished = (async () => {
      try {
        off = await onOcrProgress((p) => {
          if (p.requestId === requestId) setJob((j) => (j?.requestId === requestId ? { ...j, done: p.done, total: p.total } : j));
        });
        const outcome = await runOcr(docId, requestId);
        if (dep.current.get().tabs.find((x) => x.id === tabId)?.doc?.docId !== docId) return;
        if (outcome.recognized > 0) { // yalnız iptal edilen ve hiçbir sayfası tanınmayan koşu belgeyi değiştirmez
          const before = dep.current.get().tabs.find((x) => x.id === tabId)?.doc;
          dep.current.dispatch({ type: "edited", tabId, doc: outcome.doc });
          dep.current.refresh(docId, before?.renderKeys ?? [], outcome.doc.renderKeys);
        }
        if (outcome.cancelled) { if (outcome.recognized > 0) say(docId, ocrStoppedText(outcome), outcome.droppedHistory ? { alert: true, sticky: true, closable: true, sub: [t("mark.historyDropped")] } : undefined); return; }
        if (outcome.total === 0) { say(docId, t("ocr.noScannedDoc")); return; }
        const sub = outcome.droppedHistory ? [t("mark.historyDropped")] : [];
        const bad = outcome.failed > 0 || sub.length > 0;
        say(docId, ocrFinishText(outcome), bad ? { alert: true, sticky: true, closable: true, sub, lead: outcome.failed > 0 } : { kind: "ok" });
      } catch (e) {
        if (e instanceof CoreError && e.code === "cancelled") return;
        say(docId, errorMessage(e), { kind: "error" });
      } finally {
        off();
        live.current = null;
        setJob(null);
      }
    })();
    live.current = { job: mine, finished };
    await finished;
  }, []);

  const cancel = useCallback(() => { const j = live.current?.job; if (j) void cancelOcr(j.requestId).catch(() => {}); }, []);

  /** Sekme ya da pencere kapanmadan önce: iş iptal edilir ve bitmesi beklenir (yoksa kaydet sorusu `ocr_busy` alır). */
  const cancelAndWait = useCallback((tabId?: number): Promise<void> | undefined => {
    const l = live.current;
    if (!l || (tabId !== undefined && l.job.tabId !== tabId)) return; // iş yoksa eşzamanlı döner: kapatma akışına fazladan bekleme girmez
    cancel();
    return l.finished;
  }, [cancel]);

  /** Taranmış belge notu: belge başına bir kez, süreli. Okuma açıkken ilk sayfanın metni gelince; kapalıysa ya da durduysa eski metinle. */
  const askNote = useCallback(async (docId: number, tries = NOTE_RETRIES): Promise<void> => {
    const states = noteState.current;
    if (states.get(docId) === "done" || states.get(docId) === "asking") return;
    if (!states.has(docId)) {
      states.set(docId, "asking");
      try {
        const found = await hasScannedPages(docId);
        setScans((m) => new Map(m).set(docId, found));
        if (states.get(docId) === "asking") states.set(docId, found ? "found" : "none"); // sorgu sürerken OCR başladıysa "done" kalır
      } catch (e) {
        const cancelled = e instanceof CoreError && e.code === "cancelled";
        if (!cancelled) states.set(docId, "none"); // başka hata: sessiz geç, her çizimde yeniden denenmesin
        else { states.delete(docId); if (tries > 0) retry.current.set(docId, setTimeout(() => { retry.current.delete(docId); void askNote(docId, tries - 1); }, NOTE_RETRY_MS)); }
        return;
      }
    }
    if (states.get(docId) !== "found" || !dep.current.isActive(docId) || live.current) return; // etkin olunca yeniden denenir
    const tabId = dep.current.get().tabs.find((x) => x.doc?.docId === docId)?.id;
    const read = dep.current.reading(docId);
    if (tabId === undefined || !read) return;
    states.set(docId, "done");
    const action = { label: t("ocr.noteAction"), accent: true, run: () => { void start(tabId, docId); } };
    dep.current.notify(docId, t(read === "new" ? "ocr.readNote" : "ocr.note"), read === "new" ? { closable: true, fit: true, ms: READ_NOTE_MS, action } : { closable: true, action });
  }, [start]);

  const forget = useCallback((docId: number) => {
    noteState.current.delete(docId);
    pending.current.delete(docId);
    clearTimeout(retry.current.get(docId));
    retry.current.delete(docId);
  }, []);

  const scanned = (docId: number) => scans.get(docId);
  /** Sayfa eklendi: "taranmış sayfa yok" yanıtı atılır ve yeniden sorulur. */
  const rescan = (docId: number) => {
    if (scans.get(docId) !== false) return;
    setScans((m) => { const next = new Map(m); next.delete(docId); return next; });
    if (noteState.current.get(docId) === "none") { noteState.current.delete(docId); void askNote(docId); }
    else void hasScannedPages(docId).then((found) => setScans((m) => new Map(m).set(docId, found)), () => {}); // not bitmiş: yalnız halka için
  };
  return { job, start, cancel, cancelAndWait, askNote, forget, flush, scanned, rescan };
}
