import { useEffect, useMemo, useReducer, useRef } from "react";
import type { PageBitmap, SourceInfo } from "../api/core";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import { LruCache } from "../viewer/cache";
import { limiter, THUMB_INFLIGHT } from "../viewer/queue";
import { THUMB_CACHE_BYTES } from "../viewer/thumbs";
import { draftReducer, newDraft, PK_SHEET_H, PK_SHEET_W } from "./organize";
import { fit, Thumb } from "./OrganizeSheet";

interface Props { docId: number; source: SourceInfo; onAdd(pages: number[]): void; onCancel(): void }
const FOCUSABLE = 'button:not(:disabled), [tabindex]:not([tabindex="-1"])';

/** "Dosyadan ekle": eklenecek dosyanın sayfalarını seçtirir (mockups/1c2/a/sayfa-sec.html, Seçenek A). Seçim Sayfaları düzenle ile aynı indirgeyicidir. */
export function PagePickDialog({ docId, source, onAdd, onCancel }: Props) {
  const [draft, dispatch] = useReducer(draftReducer, source, (s) => newDraft(s.pages.map((_, page) => ({ source: s.source, page, rotation: 0 }))));
  const cache = useMemo(() => new LruCache<PageBitmap>(THUMB_CACHE_BYTES), []);
  const run = useMemo(() => limiter(THUMB_INFLIGHT), []);
  const box = useRef<HTMLDivElement>(null);
  const n = draft.pages.length, sel = draft.selected.size, all = sel === n;
  const add = () => { if (sel) onAdd([...draft.selected].sort((a, b) => a - b)); };
  const cb = useRef({ onCancel, n, all });
  cb.current = { onCancel, n, all };
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    box.current?.focus();
    // Pencere düzeyinde, yakalama aşamasında: Sayfaları düzenle'nin Escape'inden ve kısayollarından önce çalışır; yalnız seçiciyi kapatır.
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") { e.preventDefault(); e.stopImmediatePropagation(); cb.current.onCancel(); }
      else if (e.ctrlKey && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "a") { e.preventDefault(); dispatch({ type: "selectAll" }); }
    };
    window.addEventListener("keydown", key, true);
    return () => { window.removeEventListener("keydown", key, true); before?.focus?.(); };
  }, []);
  const trap = (e: React.KeyboardEvent) => {
    if (e.key !== "Tab") return;
    const items = [...e.currentTarget.querySelectorAll<HTMLElement>(FOCUSABLE)];
    if (items.length === 0) return;
    const first = items[0], last = items[items.length - 1], at = document.activeElement;
    const out = !e.currentTarget.contains(at) || at === e.currentTarget;
    if (e.shiftKey && (at === first || out)) { e.preventDefault(); last.focus(); }
    else if (!e.shiftKey && (at === last || out)) { e.preventDefault(); first.focus(); }
  };
  return (
    <div className="dlg-scrim" role="presentation">
      <section ref={box} className="pk-dlg glass" role="dialog" aria-modal="true" aria-label={t("pick.title")} tabIndex={-1} onKeyDown={trap}>
        <header className="pk-head">
          <div className="pk-file"><Icon name="doc" /><b>{source.fileName}</b><span>{t("pick.pages", { count: n })}</span></div>
          <div className="pk-head-acts">
            <span className="pk-cnt" aria-live="polite">{sel ? <strong>{t("pick.selected", { count: sel })}</strong> : t("pick.none")}</span>
            <button type="button" className="btn sec" onClick={() => dispatch({ type: all ? "selectNone" : "selectAll" })}>{t(all ? "pick.clear" : "pick.selectAll")}</button>
          </div>
        </header>
        <div className="pk-body">
          <div className="pk-grid" role="listbox" aria-label={t("organize.list")} aria-multiselectable="true">
            {draft.pages.map((p, i) => {
              const base = source.pages[i], f = fit(base.widthPt, base.heightPt, PK_SHEET_W, PK_SHEET_H), on = draft.selected.has(i);
              return (
                <div
                  key={i} role="option" aria-selected={on} aria-label={t("thumbs.page", { n: i + 1 })} tabIndex={0} className={`org-card${on ? " is-selected" : ""}`}
                  onClick={(e) => dispatch({ type: "select", index: i, mode: e.shiftKey ? "range" : "toggle" })}
                  onKeyDown={(e) => {
                    if (e.key === " " || e.key === "Enter") { e.preventDefault(); dispatch({ type: "select", index: i, mode: "toggle" }); }
                    else if (e.key === "ArrowRight" || e.key === "ArrowLeft") (e.currentTarget.parentElement?.children[i + (e.key === "ArrowRight" ? 1 : -1)] as HTMLElement | undefined)?.focus();
                  }}
                >
                  <div className="org-stage">
                    {on && <span className="org-chk" aria-hidden="true"><Icon name="check" /></span>}
                    <Thumb docId={docId} page={p} w={f.w} h={f.h} scale={f.scale} cache={cache} run={run} />
                  </div>
                  <div className="org-meta"><span className="org-num">{i + 1}</span></div>
                </div>
              );
            })}
          </div>
        </div>
        <footer className="pk-foot">
          <span className="pk-info"><Icon name="info" />{t("pick.info")}</span>
          <div className="pk-foot-btns">
            <button type="button" className="btn sec" onClick={onCancel}>{t("pick.cancel")}</button>
            <button type="button" className="btn primary" disabled={sel === 0} onClick={add}>{t(sel ? "pick.add" : "pick.addNone", { count: sel })}</button>
          </div>
        </footer>
      </section>
    </div>
  );
}
