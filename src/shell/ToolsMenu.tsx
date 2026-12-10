import { useEffect, useRef } from "react";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import { BOOK_OFF, TOOLS, UDF_OFF, type ToolId } from "./tools";

interface Props { open: boolean; onClose(): void; pinned: string[]; onPin(id: ToolId): void; onTool(id: ToolId): void; onProperties(): void; propertiesDisabled: boolean; editLocked?: boolean; ocrNoLang?: boolean; book?: boolean; readOnly?: boolean }

/** Araçlar menüsü (layout-3.html .fly). Sabitleme düğmesi ayrı bir menü öğesidir: satır düğmesinin içine düğme konmaz. */
export function ToolsMenu({ open, onClose, pinned, onPin, onTool, onProperties, propertiesDisabled, editLocked, ocrNoLang, book, readOnly }: Props) {
  const menu = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose; // çağıranın her çiziminde yeni işlev gelir: dinleyiciler ve odak yeniden kurulmasın
  useEffect(() => {
    if (!open) return;
    menu.current?.querySelector<HTMLElement>('[role="menuitem"]')?.focus();
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") { e.stopPropagation(); close.current(); } else if (e.key === "Tab") close.current(); }; // Tab'ın doğal odak ilerlemesi korunur
    const down = (e: MouseEvent) => { if (!(e.target as Element).closest("[data-keep]")) close.current(); };
    document.addEventListener("keydown", key);
    document.addEventListener("mousedown", down);
    return () => { document.removeEventListener("keydown", key); document.removeEventListener("mousedown", down); };
  }, [open]);
  if (!open) return null;
  const nav = (e: React.KeyboardEvent) => {
    const items = [...e.currentTarget.querySelectorAll<HTMLElement>('[role^="menuitem"]')];
    const i = items.indexOf(document.activeElement as HTMLElement);
    const to = e.key === "ArrowDown" ? (i + 1) % items.length : e.key === "ArrowUp" ? (i - 1 + items.length) % items.length : -1;
    if (to < 0) return;
    e.preventDefault(); items[to].focus();
  };
  return (
    <div ref={menu} data-keep className="fly glass" role="menu" aria-label={t("tools.title")} onKeyDown={nav}>
      <div className="fly-head" aria-hidden="true">{t("tools.title")}</div>
      {TOOLS.filter((x) => !(readOnly && UDF_OFF.includes(x.id))).map((x) => {
        const on = pinned.includes(x.id);
        const off = !!editLocked || (x.id === "ocr" && !!ocrNoLang) || (!!book && BOOK_OFF.includes(x.id)); // OCR sürerken araçlar soluk ve açılmaz; dil yoksa ya da kitap modunda soluk ama tıklayınca açılır/açıklama çıkar
        return (
          <div key={x.id} className={`frow${on ? " pinned" : ""}`} role="none">
            <button type="button" role="menuitem" className="fmain" data-tool={x.id} aria-disabled={off || undefined} data-tip={!!book && BOOK_OFF.includes(x.id) ? t("book.editOff") : undefined} onClick={() => { if (!editLocked) onTool(x.id); }}>
              <Icon name={x.icon} />
              <span className="nm">{t(x.label)}</span>
            </button>
            <button type="button" role="menuitemcheckbox" aria-checked={on} className="pin" aria-label={t("tools.pin")} data-tip={t("tools.pinTitle")} onClick={() => onPin(x.id)}>
              <Icon name="pin" />
            </button>
          </div>
        );
      })}
      {!readOnly && <div className="fly-sep" role="separator" />}
      <div className="frow fixed" role="none">
        <button type="button" role="menuitem" className="fmain" data-tool="properties" aria-disabled={propertiesDisabled} onClick={() => { if (!propertiesDisabled) onProperties(); }}>
          <Icon name="info" />
          <span className="nm">{t("props.title")}</span>
        </button>
        <span className="fk" aria-hidden="true">{t("props.shortcut")}</span>
      </div>
    </div>
  );
}
