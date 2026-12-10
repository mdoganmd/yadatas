import { type ReactNode, useEffect, useId, useRef } from "react";

interface Props {
  title: string;
  summary?: ReactNode;
  summaryBadge?: boolean; // özet başlığa dikey ortalı bir rozet olur (varsayılan: taban çizgisine hizalı düz yazı)
  note?: string;
  headerRight?: ReactNode;
  footerLeft?: ReactNode;
  footerRight: ReactNode;
  hidden?: boolean; // başka sekmede bekler: görünmez, Escape/odak yok; durum korunur
  overlay?: ReactNode; // pencerenin üstünde, kaydırmayan katman (ör. şifre kartı)
  onClose(): void;
  children: ReactNode;
}

const FOCUSABLE = 'button:not(:disabled), input:not(:disabled), [href], [tabindex]:not([tabindex="-1"])';

/** Büyük cam katman (mockups/1c/sayfalari-duzenle/c.html): belge arkada soluk, Escape kapatır, odak pencerede kalır. */
export function Sheet({ title, summary, summaryBadge, note, headerRight, footerLeft, footerRight, overlay, hidden = false, onClose, children }: Props) {
  const box = useRef<HTMLElement>(null);
  const ov = useRef<HTMLDivElement>(null);
  const hadOverlay = useRef(false);
  useEffect(() => { if (hadOverlay.current && !overlay) box.current?.focus(); hadOverlay.current = !!overlay; }, [overlay]); // kart kapanınca odak pencereye döner
  const close = useRef(onClose);
  close.current = onClose; // çağıranın her çiziminde yeni işlev gelir: dinleyici yeniden kurulmasın
  const id = useId();
  useEffect(() => {
    if (hidden) return;
    const before = document.activeElement as HTMLElement | null;
    box.current?.focus();
    // Belge düzeyinde: odak düşüp gövdeye geçse de Escape çalışır. İç içe kart (şifre) kendi Escape'ini durdurur.
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") { e.stopPropagation(); close.current(); } };
    document.addEventListener("keydown", key);
    return () => { document.removeEventListener("keydown", key); before?.focus?.(); };
  }, [hidden]);
  const trap = (e: React.KeyboardEvent) => {
    if (e.key !== "Tab") return;
    const scope = ov.current ?? e.currentTarget; // kart açıkken odak yalnız kartın içinde döner
    const items = [...scope.querySelectorAll<HTMLElement>(FOCUSABLE)];
    if (items.length === 0) return;
    const first = items[0], last = items[items.length - 1], at = document.activeElement;
    const out = !scope.contains(at) || at === e.currentTarget; // odak kapsamın dışındaysa içeri alınır
    if (e.shiftKey && (at === first || out)) { e.preventDefault(); last.focus(); }
    else if (!e.shiftKey && (at === last || out)) { e.preventDefault(); first.focus(); }
  };
  return (
    <div className="org-scrim" role="presentation" hidden={hidden} inert={hidden}>
      <section ref={box} className="org-modal glass" role="dialog" aria-modal="true" aria-labelledby={id} tabIndex={-1} onKeyDown={trap}>
        <header className="org-mhead" inert={!!overlay}>
          <div className="org-mhead-info">
            <h2 id={id}>{title}</h2>
            {summary && <span className={summaryBadge ? "org-sum org-sum-badge" : "org-sum"}>{summary}</span>}
            {note && <span className="org-hint-pill">{note}</span>}
          </div>
          {headerRight && <div className="org-mhead-acts">{headerRight}</div>}
        </header>
        <div className="org-mbody" inert={!!overlay}>{children}</div>
        <footer className="org-mfoot" role="toolbar" inert={!!overlay}>
          <div className="org-mfoot-grp">{footerLeft}</div>
          <div className="org-mfoot-grp">{footerRight}</div>
        </footer>
        {overlay && <div ref={ov} className="org-pw">{overlay}</div>}
      </section>
    </div>
  );
}
