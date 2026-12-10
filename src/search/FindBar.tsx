import { useEffect, useRef, useState } from "react";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import { SEARCH_MAX_QUERY } from "./search";

interface Props {
  query: string; onQuery(q: string): void; current: number; total: number; done: boolean; capped?: boolean;
  onPrev(): void; onNext(): void; onClose(): void;
  open?: boolean; focusTick?: number;
}

export function FindBar({ query, onQuery, current, total, done, capped = false, onPrev, onNext, onClose, open = true, focusTick = 0 }: Props) {
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => { if (open) { input.current?.focus(); input.current?.select(); } }, [open, focusTick]);
  const none = done && total === 0 && query.trim() !== "";
  const count = total > 0 ? t(capped ? "search.countCapped" : "search.count", { current: current + 1, total }) : none ? t("search.none") : "";
  const [announcement, setAnnouncement] = useState("");
  const [stepTick, setStepTick] = useState(0);
  useEffect(() => { setAnnouncement(done ? count : ""); }, [done, query]);
  useEffect(() => {
    if (done) setAnnouncement(count);
  }, [current]);
  // Üst bileşen geçerli sonucu değiştirdikten sonra, yeni sayaç tek seferde okunur.
  useEffect(() => { if (stepTick) setAnnouncement(count); }, [stepTick]);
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
        <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">{announcement}</span>
        <button type="button" className="ib nav prev" aria-label={t("search.prev")} title={t("search.prev")} disabled={total === 0} onClick={() => step(onPrev)}><Icon name="chevronDown" /></button>
        <button type="button" className="ib nav" aria-label={t("search.next")} title={t("search.next")} disabled={total === 0} onClick={() => step(onNext)}><Icon name="chevronDown" /></button>
        <button type="button" className="ib" aria-label={t("search.close")} title={t("search.close")} onClick={onClose}><Icon name="x" /></button>
      </div>
    </div>
  );
}
