import { getCurrentWindow } from "@tauri-apps/api/window";
import { useCallback, useEffect, useRef, useState } from "react";
import brandMark from "../assets/brand/yadatas-isaret.svg";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import { UpdateButton } from "../update/UpdateButton";
import { usePointerReorder } from "./usePointerReorder";

export interface TabView { id: number; title: string; dirty: boolean; saving?: boolean; udf?: boolean; md?: boolean }

interface Props {
  tabs: TabView[]; activeId: number | null;
  onActivate(id: number): void; onMove(tabId: number, to: number): void; onClose(id: number): void; onNew(): void;
  settingsOpen?: boolean; onToggleSettings?: () => void; canSettings?: boolean; // canSettings false: dişli soluk, tıklanmaz; verilmezse dişli çizilmez
  canUndo: boolean; canRedo: boolean; onUndo(): void; onRedo(): void;
  thumbsOpen: boolean; onToggleThumbs(): void; searchOpen: boolean; onToggleSearch(): void; viewDisabled?: boolean; // belge yokken ikisi de soluk
  modalOpen?: boolean;
  mdActive?: boolean; // Markdown sekmesi: Yazdır ve kenar paneli düğmesi yok
  onNewWindow?: () => void;
  canPrint: boolean; onPrint(): void;
  canSave: boolean; canSaveAs: boolean; onSave(): void; onSaveAs(): void; saveAsLabel?: string; // soluk düğme tıklanınca bir şey yapmaz
}

const SCROLL_STEP = 240;

// Sekme/kapat ipucu position:fixed: yatay konumu göstermeden önce gerçek ekran dikdörtgeninden verilir (şerit kaydırılmış olsa da), pencere içinde sıkıştırılır, tam piksel.
function placeTipOf(btn: HTMLElement) {
  const anchor = btn.classList.contains("tabbtn") ? btn.closest(".tab") ?? btn : btn;
  const w = parseFloat(getComputedStyle(btn, "::after").width) || 0;
  const left = Math.max(0, Math.min(Math.round(anchor.getBoundingClientRect().left), window.innerWidth - Math.ceil(w)));
  btn.style.setProperty("--tip-x", `${left}px`);
}
function placeTip(e: React.SyntheticEvent) {
  const btn = (e.target as Element).closest<HTMLElement>(".tabbtn,.x");
  if (btn) placeTipOf(btn);
}
// Şerit kaydığında (tekerlek, ok, odakla kaydırma) imleç/odak altındaki sekmenin ipucu yeniden konumlanır.
const replaceTip = (strip: HTMLElement) => strip.querySelectorAll<HTMLElement>(".tabbtn:hover,.x:hover,.tabbtn:focus-visible").forEach(placeTipOf);

export function TitleBar({ tabs, activeId, onActivate, onMove, onClose, onNew, onNewWindow, settingsOpen, onToggleSettings, canSettings = true, canUndo, canRedo, onUndo, onRedo, canSave, canSaveAs, onSave, onSaveAs, saveAsLabel, canPrint, onPrint, modalOpen, thumbsOpen, onToggleThumbs, searchOpen, onToggleSearch, viewDisabled, mdActive }: Props) {
  const strip = useRef<HTMLDivElement>(null);
  const [overflow, setOverflow] = useState(false);
  const [atStart, setAtStart] = useState(true);
  const [atEnd, setAtEnd] = useState(true);
  const [listOpen, setListOpen] = useState(false);
  const listBtn = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  // Sekmeler fare olaylarıyla sürüklenir (HTML5 sürükle-bırak Tauri'de çalışmaz); × düğmesi sürüklemez. Durum değişimi (kaydediliyor…) sürüklemeyi iptal etmesin diye liste kimliklerden türer.
  const { dragging, dropAt, bind } = usePointerReorder({
    enabled: true, list: tabs.map((x) => x.id).join(), cardSel: ".tab:not(.slot)", skip: ".x",
    onDrop: (i, at) => onMove(tabs[i].id, at),
    clean: (g) => { g.classList.remove("on", "mod"); g.removeAttribute("data-tab"); g.removeAttribute("aria-selected"); g.querySelectorAll("[data-tip],[aria-label]").forEach((e) => { e.removeAttribute("data-tip"); e.removeAttribute("aria-label"); }); },
  });
  const [kept, setKept] = useState(false); // kapanış geçişi bitene kadar öğeler çizilir

  const measure = useCallback(() => {
    const el = strip.current;
    if (!el) return;
    setOverflow(el.scrollWidth > el.clientWidth + 1);
    setAtStart(el.scrollLeft <= 1);
    setAtEnd(el.scrollLeft + el.clientWidth >= el.scrollWidth - 1);
  }, []);

  useEffect(() => {
    const el = strip.current;
    if (!el) return;
    const on = el.querySelector<HTMLElement>(".tab.on");
    if (on) {
      const l = on.offsetLeft, r = l + on.offsetWidth;
      if (l < el.scrollLeft) el.scrollLeft = l - 4;
      else if (r > el.scrollLeft + el.clientWidth) el.scrollLeft = r - el.clientWidth + 4;
    }
    measure();
  }, [tabs, activeId, measure]);

  useEffect(() => {
    const el = strip.current;
    if (!el) return;
    window.addEventListener("resize", measure);
    const ro = typeof ResizeObserver !== "undefined" ? new ResizeObserver(measure) : null;
    ro?.observe(el);
    // Dikey tekerlek yatay kaydırır; React'in wheel olayı pasif olduğundan yerel dinleyici gerekir.
    const wheel = (e: WheelEvent) => {
      if (el.scrollWidth > el.clientWidth + 1) { el.scrollLeft += e.deltaY + e.deltaX; e.preventDefault(); }
    };
    el.addEventListener("wheel", wheel, { passive: false });
    return () => { window.removeEventListener("resize", measure); ro?.disconnect(); el.removeEventListener("wheel", wheel); };
  }, [measure]);

  // Menü açılınca odak etkin öğeye gider; seçim ya da Escape sonrası düğmeye döner (dışarı tıklamada odak çalınmaz).
  useEffect(() => {
    if (!listOpen) return;
    const items = menu.current?.querySelectorAll<HTMLElement>('[role="menuitemradio"], [role="menuitem"]');
    (menu.current?.querySelector<HTMLElement>('[aria-checked="true"]') ?? items?.[0])?.focus();
  }, [listOpen]);
  const closeList = () => { setListOpen(false); listBtn.current?.focus(); };
  const menuKey = (e: React.KeyboardEvent) => {
    const items = [...e.currentTarget.querySelectorAll<HTMLElement>('[role="menuitemradio"], [role="menuitem"]')];
    const i = items.indexOf(document.activeElement as HTMLElement);
    const to = e.key === "ArrowDown" ? (i + 1) % items.length : e.key === "ArrowUp" ? (i - 1 + items.length) % items.length : e.key === "Home" ? 0 : e.key === "End" ? items.length - 1 : -1;
    if (to < 0 || items.length === 0) return;
    e.preventDefault(); items[to].focus();
  };

  useEffect(() => {
    if (!listOpen) return;
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") { e.stopPropagation(); closeList(); } else if (e.key === "Tab") closeList(); }; // Tab'ın doğal odak ilerlemesi korunur
    const down = (e: MouseEvent) => { if (!(e.target as Element).closest("[data-keep]")) setListOpen(false); };
    document.addEventListener("keydown", key);
    document.addEventListener("mousedown", down);
    return () => { document.removeEventListener("keydown", key); document.removeEventListener("mousedown", down); };
  }, [listOpen]);

  const scrollBy = (left: number) => {
    const el = strip.current;
    if (el && typeof el.scrollBy === "function") el.scrollBy({ left, behavior: "smooth" });
  };

  // "deep": sürükleme ve çift tıklamayla büyütme, düğmeler dışında çubuğun her yerinde çalışır.
  return (
    <>
    <header onClickCapture={(e) => { if (modalOpen && !(e.target as Element).closest(".wc")) { e.preventDefault(); e.stopPropagation(); } }} onPointerDownCapture={(e) => { if (modalOpen && !(e.target as Element).closest(".wc")) { e.preventDefault(); e.stopPropagation(); } }} onKeyDownCapture={(e) => { if (modalOpen && !(e.target as Element).closest(".wc")) { e.preventDefault(); e.stopPropagation(); } }} className="titlebar" data-tauri-drag-region="deep">
      <span className="tb-brand"><img src={brandMark} alt={t("brand.name")} draggable={false} /></span>
      <button type="button" className="ib tbk" data-tip={t("file.saveTip")} aria-label={t("file.save")} aria-disabled={canSave ? undefined : "true"} onClick={() => canSave && onSave()}>
        <Icon name="save" />
      </button>
      <button type="button" className="ib tbk" data-tip={saveAsLabel ?? t("file.saveAsTip")} aria-label={saveAsLabel ?? t("file.saveAs")} aria-disabled={canSaveAs ? undefined : "true"} onClick={() => canSaveAs && onSaveAs()}>
        <Icon name="saveAs" />
      </button>
      {!mdActive && <button type="button" className="ib tbk" data-tip={t("print.tip")} aria-label={t("print.title")} aria-disabled={canPrint ? undefined : "true"} onClick={() => canPrint && onPrint()}>
        <Icon name="print" />
      </button>}
      <button type="button" ref={listBtn} data-keep className={`ib tlist${listOpen ? " on" : ""}`} aria-label={t("tabs.all")} data-tip={t("tabs.all")}
        aria-haspopup="menu" aria-expanded={listOpen} onClick={() => { setKept(true); setListOpen((o) => !o); }}>
        <Icon name="chevronDown" />
      </button>
      <div className="tabwrap">
        <button type="button" className="arr" hidden={!overflow} disabled={atStart} aria-label={t("tabs.scrollLeft")} data-tip={t("tabs.scrollLeft")} onClick={() => scrollBy(-SCROLL_STEP)}>
          <Icon name="chevronLeft" />
        </button>
        <div className="tabs" ref={strip} role="tablist" aria-label={t("tabs.strip")} onScroll={(e) => { measure(); replaceTip(e.currentTarget); }}>
          {[...tabs.map((tab, i) => (
            <div key={tab.id} data-tab={tab.id} className={`tab${tab.id === activeId ? " on" : ""}${tab.dirty || tab.saving ? " mod" : ""}${dragging === i ? " is-ghost" : ""}`} role="presentation" {...bind(i)}
              onPointerOver={placeTip} onFocus={placeTip}
              onClick={(e) => { if (!(e.target as Element).closest(".x")) onActivate(tab.id); }}>
              <button type="button" className="tabbtn" role="tab" aria-keyshortcuts="Control+W" aria-selected={tab.id === activeId} data-tip={tab.title}>
                {tab.udf && <Icon name="certificate" className="tab-udf" />}
                {tab.md && <Icon name="mdMark" className="tab-md" />}
                <span className="nm">{tab.title}</span>
              </button>
              {/* Kaydedilmemiş nokta / kaydediliyor simgesi × yerinde durur; üzerine gelince × onun yerini alır (mockups/1c/kaydet/sekme.html?v=b) */}
              <button type="button" className="x" tabIndex={-1} aria-label={t("tabs.close")} data-tip={t("tabs.close")} onClick={() => onClose(tab.id)}>
                {tab.saving ? <span className="ring" role="img" aria-label={t("save.saving")}><Icon name="ring" /></span> : tab.dirty && <i className="dot" role="img" aria-label={t("tabs.unsaved")} />}
                <Icon name="x" />
              </button>
            </div>
          ))].flatMap((el, i) => (dragging !== null && dropAt === i ? [<div key="slot" className="tab slot" aria-hidden="true" />, el] : [el])).concat(dragging !== null && dropAt === tabs.length ? [<div key="slot" className="tab slot" aria-hidden="true" />] : [])}
        </div>
        <button type="button" className="arr" hidden={!overflow} disabled={atEnd} aria-label={t("tabs.scrollRight")} data-tip={t("tabs.scrollRight")} onClick={() => scrollBy(SCROLL_STEP)}>
          <Icon name="chevronRight" />
        </button>
      </div>
      <button type="button" className="ib plus" aria-label={t("tabs.new")} data-tip={t("tabs.new")} onClick={onNew}>
        <Icon name="plus" />
      </button>
      <div className="drag" />
      <div className="gi">
        <button type="button" className="gb" data-nav-keys data-tip={t("edit.undoTip")} aria-label={t("edit.undo")} aria-disabled={canUndo ? undefined : "true"} onClick={() => canUndo && onUndo()}>
          <Icon name="undo" />
        </button>
        <button type="button" className="gb" data-nav-keys data-tip={t("edit.redoTip")} aria-label={t("edit.redo")} aria-disabled={canRedo ? undefined : "true"} onClick={() => canRedo && onRedo()}>
          <Icon name="redo" />
        </button>
      </div>
      <button type="button" className="ib tbgear tbview" data-nav-keys aria-label={t("rail.search")} data-tip={t("rail.search")} aria-pressed={searchOpen} aria-disabled={viewDisabled ? "true" : undefined} onClick={() => !viewDisabled && onToggleSearch()}>
        <Icon name="search" />
      </button>
      {onToggleSettings && (
        <button type="button" className="ib tbgear" data-nav-keys aria-label={t("settings.open")} data-tip={t("settings.open")} aria-pressed={!!settingsOpen} aria-disabled={canSettings ? undefined : "true"} onClick={() => canSettings && onToggleSettings()}>
          <Icon name="gear" />
        </button>
      )}
      <UpdateButton blocked={modalOpen} />
      {!mdActive && <button type="button" className="ib tbgear tbview" data-nav-keys aria-label={t("rail.thumbs")} data-tip={t("rail.thumbs")} aria-pressed={thumbsOpen} aria-disabled={viewDisabled ? "true" : undefined} onClick={() => !viewDisabled && onToggleThumbs()}>
        <Icon name="thumbs" />
      </button>}
      <div className="wc">
        <button type="button" aria-label={t("win.minimize")} onClick={() => void getCurrentWindow().minimize()}>
          <Icon name="minimize" />
        </button>
        <button type="button" aria-label={t("win.maximize")} onClick={() => void getCurrentWindow().toggleMaximize()}>
          <Icon name="maximize" />
        </button>
        <button type="button" aria-label={t("win.close")} onClick={() => void getCurrentWindow().close()}>
          <Icon name="close" />
        </button>
      </div>
    </header>
    <div role="status" className="sr-only">{tabs.some((tab) => tab.saving) ? t("save.saving") : null}</div>
    {/* Başlığın dışında: sürükleme bölgesi menüde pencereyi sürüklemesin. */}
    <div ref={menu} data-keep className={`pop tl glass${listOpen ? " open" : ""}`} role="menu" onKeyDown={menuKey} aria-hidden={!listOpen}
      aria-label={t("tabs.listTitle", { count: tabs.length })}
      onTransitionEnd={(e) => { if (!listOpen && e.target === e.currentTarget && e.propertyName === "opacity") setKept(false); }}>
      {(listOpen || kept) && (
        <>
          <div className="pop-h" aria-hidden="true">{t("tabs.listTitle", { count: tabs.length })}</div>
          {tabs.map((tab) => (
            <button key={tab.id} type="button" role="menuitemradio" aria-checked={tab.id === activeId}
              className={`mi${tab.id === activeId ? " on" : ""}`}
              onClick={() => { onActivate(tab.id); closeList(); }}>
              {tab.udf && <Icon name="certificate" className="tab-udf" />}
              {tab.md && <Icon name="mdMark" className="tab-md" />}
              <span className="nm">{tab.title}</span>
              {tab.dirty && <i className="dot" role="img" aria-label={t("tabs.unsaved")} />}
              {tab.id === activeId && <Icon name="check" className="ck" />}
            </button>
          ))}
          {!modalOpen && onNewWindow && <>
            <div className="tl-sep" role="separator" />
            <button type="button" className="mi tl-new" role="menuitem" aria-keyshortcuts="Control+N"
              onClick={() => { closeList(); onNewWindow(); }}>
              <Icon name="newWindow" />
              <span className="nm">{t("window.new")}</span>
              <span className="tl-shortcut" aria-hidden="true">Ctrl+N</span>
            </button>
          </>}
        </>
      )}
    </div>
    </>
  );
}
