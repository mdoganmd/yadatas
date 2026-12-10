import { currentLang, t } from "../i18n";
import { useSnapCenter } from "../shell/useSnapCenter";
import { Icon, type IconName } from "../icons/Icon";
import { FORM_TOOLS, formatToday, type FormState, type FormTool } from "./form";

const ICON: Record<Exclude<FormTool, "fields">, IconName> = { check: "checkMark", cross: "crossMark", date: "calendar", text: "textBox", signature: "signature" };
const LABEL = { check: "form.check", cross: "form.cross", date: "form.date", text: "form.textBox", signature: "form.signature" } as const;

// Form doldur çubuğu (K: cubuk.html A): ✓, ✗, Tarih | Metin kutusu, İmza | Formu sabitleyerek kaydet | Kapat.
export function FormToolbar({ s, onChange, onFlatten, onClose }: { s: FormState; onChange(p: Partial<FormState>): void; onFlatten(): void; onClose(): void }) {
  const snap = useSnapCenter<HTMLDivElement>();
  const btn = (k: Exclude<FormTool, "fields">) => {
    const name = t(LABEL[k], { date: formatToday(currentLang()) });
    return <button key={k} type="button" className="ann-tbtn" aria-label={name} title={name} aria-pressed={s.tool === k} onClick={() => onChange({ tool: k })}><Icon name={ICON[k]} /></button>;
  };
  const [a, b, c, d, e] = FORM_TOOLS as readonly Exclude<FormTool, "fields">[];
  return (
    <div className="mark-stage">
     <div className="ann-stack" ref={snap}>
      <div className="ann-bar glass formtoolbar" role="toolbar" aria-label={t("form.toolbar")}>
        {btn(a)}{btn(b)}{btn(c)}
        <div className="ann-vsep" />
        {btn(d)}{btn(e)}
        <div className="ann-vsep" />
        <button type="button" className="ann-tbtn" aria-label={t("form.flatten")} title={t("form.flatten")} onClick={onFlatten}><Icon name="flattenSave" /></button>
        <div className="ann-vsep" />
        <button type="button" className="ann-tbtn" aria-label={t("form.close")} title={`${t("form.close")} (Esc)`} onClick={onClose}><Icon name="x" /></button>
      </div>
      <div className="ann-ctx-slot" />
     </div>
    </div>
  );
}
