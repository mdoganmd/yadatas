import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { currentLang, t } from "../i18n";
import { Icon } from "../icons/Icon";
import { PT_TO_PX } from "../viewer/layout";

/** PDF tarihi "D:20261118142000+03'00'" → "18 Kasım 2026 · 14:20"; okunamazsa boş. */
export function noteDate(pdf: string): string {
  const m = /^D:(\d{4})(\d{2})(\d{2})(\d{2})?(\d{2})?/.exec(pdf);
  if (!m) return "";
  const [y, mo, d, h = "00", mi = "00"] = m.slice(1);
  const date = new Date(Number(y), Number(mo) - 1, Number(d));
  const day = new Intl.DateTimeFormat(currentLang() === "tr" ? "tr-TR" : "en-GB", { day: "numeric", month: "long", year: "numeric" }).format(date);
  return `${day} · ${h}:${mi}`;
}

/** Rozet boyu (piksel): %100'de --note-pin (24 px), yakınlaştırmayla orantılı, en az 12 px (K); k = piksel/pt. */
export function pinSize(k: number): number {
  const v = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--note-pin")), base = Number.isFinite(v) ? v : 24;
  return Math.max(NOTE_PIN_MIN, base * k / PT_TO_PX);
}
const NOTE_PIN_MIN = 12;

// Not işareti (K, not-2 A 4. tur): sayfa sayacı yapısında cam düğme (boyu yakınlaştırmayla orantılı); simgenin sol üst köşesine oturur; üzerine gelince ilk satır.
export function NoteBadge({ id, at, k, text, open, inert, onToggle }: { id: string; at: { x: number; y: number }; k: number; text: string; open: boolean; inert: boolean; onToggle(): void }) {
  const first = text.split("\n", 1)[0], size = pinSize(k);
  return (
    <div className={`note-wrap objui${inert ? " inert" : ""}`} style={{ left: at.x * k, top: at.y * k }}>
      <button type="button" data-note={id} className={`note-pin${open ? " is-open" : ""}`} style={{ width: size, height: size, "--pin-px": `${size}px` } as React.CSSProperties} aria-label={t("note.title")} aria-expanded={open} onClick={onToggle}><Icon name="note" /></button>
      {first && !open && <span className="not-tip" role="tooltip">{first}</span>}
    </div>
  );
}

interface CardProps {
  anchor: { left: number; top: number; size: number; pageW: number; pageH: number }; // rozetin sol üstü, boyu ve sayfa boyu (piksel)
  text: string; created: string;
  onClose(text: string): void; onDelete(): void;
  readOnly?: boolean; // kitap modu: yazılamaz, Sil yok
  reg?(f: () => void): () => void; // açık kartı kapatma/kaydetme öncesi bitirmek için
}

// Açık not kartı: rozetin sağında (sığmazsa solunda), 236 px; Sil ve Kapat aynı boyda.
export function NoteCard({ anchor, text, created, onClose, onDelete, reg, readOnly }: CardProps) {
  const [value, setValue] = useState(text);
  const box = useRef<HTMLDivElement>(null), area = useRef<HTMLTextAreaElement>(null);
  const done = useRef(false);
  const close = () => { if (done.current) return; done.current = true; onClose(value); };
  const live = useRef(close);
  live.current = close;
  useEffect(() => reg?.(() => live.current()), []);
  useEffect(() => { area.current?.focus(); }, []);
  // Kart blur olmadan sökülürse (başka rozete basış, pencere açılması) yazılan kaybolmaz. Microtask: StrictMode'un sahte sökümünde canlı kalır.
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; queueMicrotask(() => { if (!alive.current) live.current(); }); }; }, []);
  // Kart dışına basmak kartı kapatır (metin korunur). Sayfadaki işaret düğmesi kendi açıp kapatır.
  useEffect(() => {
    const down = (e: PointerEvent) => { if (!(e.target as Element).closest(".not-card, .note-wrap")) live.current(); };
    window.addEventListener("pointerdown", down);
    return () => window.removeEventListener("pointerdown", down);
  }, []);
  useLayoutEffect(() => {
    const e = box.current;
    if (!e) return;
    const w = e.offsetWidth, h = e.offsetHeight, pin = anchor.size, gap = parseFloat(getComputedStyle(e).getPropertyValue("--note-gap")) || 4;
    const right = anchor.left + pin + gap, left = right + w <= anchor.pageW || anchor.left - gap - w < 0 ? right : anchor.left - gap - w;
    e.style.left = `${left}px`;
    e.style.top = `${Math.max(0, Math.min(anchor.top, anchor.pageH - h))}px`;
  });
  return (
    <div ref={box} className="not-card k-pop objui" role="dialog" aria-label={t("note.title")}>
      <div className="not-head">
        <span className="not-badge"><Icon name="note" /></span>
        <div className="not-ht"><h2 className="dlg-t">{t("note.title")}</h2><span className="not-date">{noteDate(created)}</span></div>
      </div>
      <textarea ref={area} className="not-editor" aria-label={t("note.title")} value={value} readOnly={readOnly} maxLength={10000} onChange={(e) => setValue(e.target.value)}
        onKeyDown={(e) => { if (e.key === "Escape") { e.stopPropagation(); e.preventDefault(); close(); } }} />
      <div className="not-btns">
        {!readOnly && <button type="button" className="btn dng" aria-label={t("note.delete")} onClick={() => { done.current = true; onDelete(); }}>{t("note.delete")}</button>}
        <button type="button" className="btn" aria-label={t("note.close")} onClick={close}>{t("note.close")}</button>
      </div>
    </div>
  );
}
