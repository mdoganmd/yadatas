import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import { SEARCH_MAX_QUERY } from "./search";

/** Halka odaktayken kaybolursa odak arama kutusuna geçer (başka yerden odak alınmaz). */
function ReadingRing({ tip, onFocusLost }: { tip: string; onFocusLost(): void }) {
  const ring = useRef<HTMLSpanElement>(null);
  // Silinen bileşenin temizliği öğe DOM'dan çıkmadan çalışır.
  useLayoutEffect(() => { const el = ring.current; return () => { if (document.activeElement === el) onFocusLost(); }; }, []);
  return <><span ref={ring} className="find-ring" tabIndex={0} role="img" aria-label={tip}><Icon name="ring" /></span><span className="find-tip" aria-hidden="true">{tip}</span></>;
}

interface Props {
  query: string; onQuery(q: string): void; current: number; total: number; done: boolean; capped?: boolean;
  onPrev(): void; onNext(): void; onClose(): void;
  open?: boolean; focusTick?: number;
  /** Taranmış sayfalar hâlâ okunuyor; `ring`: 300 ms geçti, halka gösterilir. */
  reading?: { done: number; total: number; ring: boolean } | null;
}

export function FindBar({ query, onQuery, current, total, done, capped = false, onPrev, onNext, onClose, open = true, focusTick = 0, reading = null }: Props) {
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => { if (open) { input.current?.focus(); input.current?.select(); } }, [open, focusTick]);
  const none = done && total === 0 && query.trim() !== "";
  const count = total > 0 ? t(capped ? "search.countCapped" : "search.count", { current: current + 1, total }) : none && !reading ? t("search.none") : "";
  const ring = !!reading?.ring;
  const tip = ring ? t(total === 0 && query.trim() !== "" ? "search.readingNone" : "search.reading", { done: reading!.done, total: reading!.total }) : "";
  const [announcement, setAnnouncement] = useState("");
  const [stepTick, setStepTick] = useState(0);
  useEffect(() => { setAnnouncement(done ? count : ""); }, [done, query]);
  useEffect(() => {
    if (done) setAnnouncement(count);
  }, [current]);
  // Üst bileşen geçerli sonucu değiştirdikten sonra, yeni sayaç tek seferde okunur.
  useEffect(() => { if (stepTick) setAnnouncement(count); }, [stepTick]);
  // Okuma başlarken ve biterken birer kez okunur; sayfa başına yinelenmez. Halkasız biten kısa okumanın "bulunamadı"sı da okunur.
  useEffect(() => {
    if (ring) setAnnouncement(tip);
    else if (!reading) setAnnouncement(done ? count : "");
  }, [ring, !!reading]);
  // Okuma sürerken yazılan sonuçsuz sorgu bir kez okunur.
  const noneYet = ring && none;
  useEffect(() => { if (noneYet) setAnnouncement(tip); }, [noneYet, query]);
  const step = (fn: () => void) => { fn(); setStepTick((n) => n + 1); };
  return (
    <div className={`finder glass${open ? " open" : ""}${none ? " none" : ""}`} aria-hidden={!open} inert={!open}>
      <div className="frow">
        <label className="field">
          <Icon name="search" />
          <input
            ref={input}
            type="search"
            aria-label={t("rail.search")}
            value={query}
            maxLength={SEARCH_MAX_QUERY}
            spellCheck={false}
            onChange={(e) => onQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") { e.preventDefault(); step(e.shiftKey ? onPrev : onNext); }
              else if (e.key === "Escape") { e.stopPropagation(); onClose(); }
            }}
          />
        </label>
        <span className="cnt" aria-hidden="true">{count}</span>
        {ring && <ReadingRing tip={tip} onFocusLost={() => input.current?.focus()} />}
        <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</span>
        <button type="button" className="ib nav prev" aria-label={t("search.prev")} title={t("search.prev")} disabled={total === 0} onClick={() => step(onPrev)}><Icon name="chevronDown" /></button>
        <button type="button" className="ib nav" aria-label={t("search.next")} title={t("search.next")} disabled={total === 0} onClick={() => step(onNext)}><Icon name="chevronDown" /></button>
        <button type="button" className="ib" aria-label={t("search.close")} title={t("search.close")} onClick={onClose}><Icon name="x" /></button>
      </div>
    </div>
  );
}
