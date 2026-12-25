import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import { formatZoom, parseZoomInput, stepZoom } from "../viewer/zoom";
import { BOOK_OFF, isToolId, TOOLS, UDF_OFF, type ToolId } from "./tools";
const ToolsMenu = lazy(() => import("./ToolsMenu").then((m) => ({ default: m.ToolsMenu })));
const MdTips = lazy(() => import("./MdTips").then((m) => ({ default: m.MdTips })));

interface RailProps {
  fullscreen: boolean;
  onFullscreen(): void;
  zoom: number;
  zoomLimit?: number;
  onZoom(z: number): void;
  page: number;
  pageCount: number;
  onGoToPage(n: number): void;
  onOpen(): void;
  disabled: boolean;
  canCenter: boolean; // yatay kaydırma var: Ortala etkin
  onCenter(): void;
  markOpen: boolean;
  onToggleMark(): void;
  formOpen: boolean;
  onToggleForm(): void;
  toolsOpen: boolean;
  onToggleTools(): void;
  onCloseTools(): void;
  pinned: string[]; // Settings.pinnedTools
  onPin(id: ToolId): void;
  onTool(id: ToolId, opener?: HTMLButtonElement): void;
  redactOpen?: boolean;
  editTextOpen?: boolean;
  onProperties(): void;
  propertiesDisabled: boolean;
  editLocked?: boolean; // OCR sürüyor: düzenleme araçları soluk ve açılmaz
  book?: boolean; // kitap modu açık: düzenleme araçları soluk, tıklayınca App kipten çıkarıp açar
  bookBlocked?: boolean; // düzenleme aracı açık: kitap modu açılmaz
  onBook?(): void;
  readOnly?: boolean; // UDF sekmesi: İşaretle, Form doldur ve belgeyi değiştiren araçlar yok
  udfSigned?: boolean; // readOnly iken: e-imza var mı (yoksa sertifika düğmesi soluk)
  onSignatures?(): void;
  markdown?: { mode: "read" | "edit"; onToggleMode(): void; onSavePdf?(): void; tips?: boolean; onToggleTips?(): void }; // Markdown sekmesi: PDF'e özgü düğmeler ve Tüm araçlar yok
  pageLabel?: string; // kitapta "2–3"; yoksa sayfa numarası
}

function ZoomBox({ zoom, zoomLimit = Infinity, onZoom, disabled }: Pick<RailProps, "zoom" | "zoomLimit" | "onZoom" | "disabled">) {
  const [text, setText] = useState(formatZoom(zoom));
  useEffect(() => setText(formatZoom(zoom)), [zoom]);
  const commit = () => {
    const parsed = parseZoomInput(text);
    if (parsed === null) return setText(formatZoom(zoom));
    const z = Math.min(parsed, zoomLimit);
    setText(formatZoom(z));
    if (z !== zoom) onZoom(z);
  };
  return (
    <input
      className="zv"
      aria-label={t("rail.zoomInput")}
      value={text}
      disabled={disabled}
      onChange={(e) => setText(e.target.value)}
      onFocus={(e) => e.target.select()}
      onBlur={commit}
      onKeyDown={(e) => {
        if (e.key === "Enter") commit();
        else if (e.key === "Escape" && text !== formatZoom(zoom)) { e.preventDefault(); setText(formatZoom(zoom)); }
      }}
    />
  );
}

function PageCounter({ page: shown, pageCount, onGoToPage, disabled: off, pageLabel }: Pick<RailProps, "page" | "pageCount" | "onGoToPage" | "disabled" | "pageLabel">) {
  const empty = pageCount === 0; // boş belgede sayaç 0 / 0 olur ve düzenlenemez
  const page = empty ? 0 : shown, disabled = off || empty;
  const [editing, setEditing] = useState(false);
  const [text, setText] = useState("");
  const [size, setSize] = useState({ width: 0, height: 0 }); // düzenlemeye geçerken düğmenin ölçülen boyutu: ray oynamasın
  const label = t("rail.pageCounter", { current: pageLabel ?? page, total: pageCount });
  if (!editing) {
    return (
      <button type="button" className="pg" aria-label={label} disabled={disabled} onClick={(e) => { const r = e.currentTarget.getBoundingClientRect(); setSize({ width: r.width, height: r.height }); setText(String(page)); setEditing(true); }}>
        <span className="pg-cur">{pageLabel ?? page}</span>
        <span className="pg-tot">{pageCount}</span>
      </button>
    );
  }
  const done = (apply: boolean) => {
    setEditing(false);
    const s = text.trim();
    if (apply && /^\d+$/.test(s)) onGoToPage(Math.min(pageCount, Math.max(1, Number(s))));
  };
  return (
    <input
      className="pg"
      style={size.width > 0 ? size : undefined}
      aria-label={label}
      value={text}
      autoFocus
      onChange={(e) => setText(e.target.value)}
      onFocus={(e) => e.target.select()}
      onBlur={() => done(false)}
      onKeyDown={(e) => {
        if (e.key === "Enter") done(true);
        else if (e.key === "Escape") done(false);
      }}
    />
  );
}

export function Rail(p: RailProps) {
  const nav = useRef<HTMLElement>(null);
  const toolsBtn = useRef<HTMLButtonElement>(null);
  // Sayfa alanı geniş rayın altına girmesin: gerçek genişlik --rail-w-live'a yazılır (ResizeObserver yoksa --rail-w kalır).
  useEffect(() => {
    const e = nav.current;
    if (!e || typeof ResizeObserver === "undefined") return;
    const root = document.documentElement;
    const parent = e.offsetParent;
    // Dikey ortalama cihaz pikseline yuvarlanır (tam piksel kuralı): `margin:auto` pencere yüksekliğine göre yarım piksele düşebilir.
    const center = () => {
      if (!parent) return;
      const dpr = window.devicePixelRatio || 1;
      e.style.margin = "0"; e.style.bottom = "auto";
      e.style.top = `${Math.floor(((parent.clientHeight - e.getBoundingClientRect().height) / 2) * dpr) / dpr}px`;
    };
    const ro = new ResizeObserver(() => { root.style.setProperty("--rail-w-live", `${e.offsetWidth}px`); center(); });
    ro.observe(e);
    if (parent) ro.observe(parent);
    return () => { ro.disconnect(); root.style.removeProperty("--rail-w-live"); };
  }, []);
  return (
    <nav className="rail" ref={nav}>
      <div className="railwrap">
      <div className="railbox glass">
        <button type="button" className="ib" aria-label={t("rail.open")} data-tip={t("rail.open")} onClick={p.onOpen}>
          <Icon name="open" />
        </button>
        <button type="button" className="ib" aria-label={t("rail.fullscreen")} data-tip={t("rail.fullscreenTip")} aria-pressed={p.fullscreen} disabled={p.disabled} onClick={p.onFullscreen}>
          <Icon name="fullscreen" />
        </button>
        {p.markdown && (
          <button type="button" className="ib" aria-label={t(p.markdown.mode === "read" ? "md.edit" : "md.read")} data-tip={t(p.markdown.mode === "read" ? "md.edit" : "md.read")} onClick={p.markdown.onToggleMode}>
            <Icon name={p.markdown.mode === "read" ? "code" : "eye"} />
          </button>
        )}
        {p.markdown && (
          <button type="button" className="ib" aria-label={t("md.savePdf")} data-tip={t("md.savePdf")} onClick={p.markdown.onSavePdf}>
            <Icon name="doc" />
          </button>
        )}
        {p.markdown?.mode === "edit" && ( // düğme odağı ve seçimi editörden almaz
          <button type="button" className="ib md-tips-btn" aria-label={t("md.tips")} data-tip={t("md.tips")} aria-expanded={!!p.markdown.tips} onMouseDown={(e) => e.preventDefault()} onClick={p.markdown.onToggleTips}>
            <Icon name="help" />
          </button>
        )}
        {!p.markdown && (<>
        <button type="button" className="ib" aria-label={t("rail.center")} data-tip={t("rail.center")} disabled={p.disabled || !p.canCenter} onClick={p.onCenter}>
          <Icon name="center" />
        </button>
        <button type="button" className={p.bookBlocked ? "ib bookdim" : "ib"} aria-label={t("book.mode")} data-tip={p.bookBlocked ? t("book.blocked") : t("book.mode")} aria-pressed={!!p.book} aria-disabled={p.bookBlocked || undefined} disabled={p.disabled} onClick={() => { if (!p.bookBlocked) p.onBook?.(); }}>
          <Icon name="book" />
        </button>
        {p.readOnly && (
          <button type="button" className={p.udfSigned ? "ib" : "ib bookdim"} aria-label={t("udf.signTip")} data-tip={p.udfSigned ? t("udf.signTip") : t("udf.noSign")} aria-disabled={p.udfSigned ? undefined : true} disabled={p.disabled} onClick={() => { if (p.udfSigned) p.onSignatures?.(); }}>
            <Icon name="certificate" />
          </button>
        )}
        {!p.readOnly && (<>
        <button type="button" className={p.book ? "ib bookdim" : "ib"} aria-label={t("mark.open")} data-tip={p.book ? t("book.editOff") : t("mark.open")} aria-pressed={p.markOpen} aria-disabled={p.book || undefined} disabled={p.disabled || p.editLocked} onClick={p.onToggleMark}>
          <Icon name="annotate" />
        </button>
        <button type="button" className={p.book ? "ib bookdim" : "ib"} aria-label={t("form.open")} data-tip={p.book ? t("book.editOff") : t("form.open")} aria-pressed={p.formOpen} aria-disabled={p.book || undefined} disabled={p.disabled || p.editLocked} onClick={p.onToggleForm}>
          <Icon name="formFill" />
        </button>
        </>)}
        </>)}
        <div className="sep" />
        <button type="button" className="ib" aria-label={t("rail.zoomIn")} data-tip={t("rail.zoomIn")} disabled={p.disabled} onClick={() => p.onZoom(stepZoom(p.zoom, 1))}>
          <Icon name="plus" />
        </button>
        <ZoomBox zoom={p.zoom} zoomLimit={p.zoomLimit} onZoom={p.onZoom} disabled={p.disabled} />
        <button type="button" className="ib" aria-label={t("rail.zoomOut")} data-tip={t("rail.zoomOut")} disabled={p.disabled} onClick={() => p.onZoom(stepZoom(p.zoom, -1))}>
          <Icon name="minus" />
        </button>
        {!p.markdown && <div className="sep" />}
        {!p.markdown && <div className="pins">
          {TOOLS.filter((x) => p.pinned.includes(x.id) && !(p.readOnly && UDF_OFF.includes(x.id))).map((x) => {
            const bookOff = !!p.book && BOOK_OFF.includes(x.id);
            return (
            <button key={x.id} type="button" className={bookOff ? "ib bookdim" : "ib"} aria-label={t(x.label)} data-tip={bookOff ? t("book.editOff") : t(x.label)} aria-pressed={x.id === "redact" ? p.redactOpen : x.id === "editText" ? p.editTextOpen : undefined} aria-disabled={bookOff || undefined} disabled={p.disabled || p.editLocked} onClick={(e) => p.onTool(x.id, e.currentTarget)}>
              <Icon name={x.icon} />
            </button>
            );
          })}
        </div>}
        {!p.markdown && <button type="button" ref={toolsBtn} data-keep className="ib tools-btn" aria-label={t("rail.tools")} data-tip={t("rail.tools")} aria-haspopup="menu" aria-expanded={p.toolsOpen} onClick={p.onToggleTools}>
          <Icon name="tools" />
        </button>}
      </div>
      {p.toolsOpen && !p.markdown && <Suspense fallback={null}><ToolsMenu open={p.toolsOpen} onClose={() => { p.onCloseTools(); toolsBtn.current?.focus(); }} pinned={p.pinned.filter(isToolId)} onPin={p.onPin} onTool={p.onTool} onProperties={p.onProperties} propertiesDisabled={p.propertiesDisabled} editLocked={p.editLocked} book={p.book} readOnly={p.readOnly} /></Suspense>}
      {p.markdown?.mode === "edit" && p.markdown.tips && <Suspense fallback={null}><MdTips /></Suspense>}
      </div>
      {!p.markdown && <div className="pagebox glass">
        <PageCounter page={p.page} pageCount={p.pageCount} onGoToPage={p.onGoToPage} disabled={p.disabled} pageLabel={p.pageLabel} />
      </div>}
    </nav>
  );
}
