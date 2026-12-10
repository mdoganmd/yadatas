import { type ReactNode, useId } from "react";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import type { ScanAdjust } from "./scanState";

interface Props {
  adjust: ScanAdjust;
  /** tag: art arda gelen aynı etiketli değişiklikler (kaydırıcı sürükleme) geçmişte tek adım olur. */
  onChange(patch: Partial<ScanAdjust>, tag?: string): void;
  onSeal(): void;
  onApplyAll(): void;
  onClear(): void;
}

const signed = (v: number) => (v > 0 ? `+${v}` : String(v));

function Seg<T extends string>({ label, value, items, onPick }: { label: string; value: T; items: [T, string][]; onPick(v: T): void }) {
  const name = useId();
  return <div className="sc-seg" role="radiogroup" aria-label={label}>
    {items.map(([v, text]) => <label key={v}><input type="radio" name={name} checked={value === v} onChange={() => onPick(v)} /><span>{text}</span></label>)}
  </div>;
}

function Slider({ label, value, field, onChange, onSeal }: { label: string; value: number; field: "brightness" | "contrast"; onChange: Props["onChange"]; onSeal(): void }) {
  const id = useId();
  return <div className="sc-slider">
    <div className="sc-row"><span className="sc-lbl" id={id}>{label}</span><span className="sc-slider-val">{signed(value)}</span></div>
    <input type="range" className="sig-zoom-range" min={-50} max={50} step={1} value={value} aria-labelledby={id} style={{ "--pct": `${value + 50}%` } as React.CSSProperties}
      onChange={(e) => onChange({ [field]: Math.round(Number(e.target.value)) }, `adj:${field}`)} onPointerDown={onSeal} onPointerUp={onSeal} onKeyUp={onSeal} onBlur={onSeal} />
  </div>;
}

function Group({ title, children }: { title: string; children: ReactNode }) {
  return <section className="sc-og"><h3 className="sc-og-h">{title}</h3>{children}</section>;
}

/** Sağ panel: seçili sayfanın ayarları; taslak A (mockups/3c3/tara-a.html). */
export function ScanPanel({ adjust, onChange, onSeal, onApplyAll, onClear }: Props) {
  return <aside className="sc-opts" aria-label={t("scan.groupPage")}>
    <Group title={t("scan.groupPage")}>
      <div className="sc-row">
        <span className="sc-lbl">{t("scan.rotate")}</span>
        <div className="sc-rot" role="group" aria-label={t("scan.rotate")}>
          <button type="button" aria-label={t("organize.rotateLeft")} title={t("organize.rotateLeft")} onClick={() => onChange({ rotation: ((adjust.rotation + 270) % 360) as ScanAdjust["rotation"] })}><Icon name="rotateLeft" /></button>
          <button type="button" aria-label={t("organize.rotateRight")} title={t("organize.rotateRight")} onClick={() => onChange({ rotation: ((adjust.rotation + 90) % 360) as ScanAdjust["rotation"] })}><Icon name="rotateRight" /></button>
        </div>
      </div>
      <span className="sc-lbl">{t("scan.pageSize")}</span>
      <Seg label={t("scan.pageSize")} value={adjust.size} items={[["own", t("scan.ownSize")], ["a4", t("scan.a4")]]} onPick={(size) => onChange({ size })} />
    </Group>
    <Group title={t("scan.groupLight")}>
      <span className="sc-lbl">{t("print.color")}</span>
      <Seg label={t("print.color")} value={adjust.color} items={[["color", t("print.colorOn")], ["gray", t("color.gray")], ["bw", t("print.mono")]]} onPick={(color) => onChange({ color })} />
      <Slider label={t("scan.brightness")} value={adjust.brightness} field="brightness" onChange={onChange} onSeal={onSeal} />
      <Slider label={t("scan.contrast")} value={adjust.contrast} field="contrast" onChange={onChange} onSeal={onSeal} />
      <div className="sc-row">
        <span className="sc-lbl">{t("scan.shadow")}</span>
        <button type="button" className="sw" role="switch" aria-checked={adjust.shadow} aria-label={t("scan.shadow")} onClick={() => onChange({ shadow: !adjust.shadow })} />
      </div>
    </Group>
    <div className="sc-apply"><button type="button" className="btn sec" onClick={onApplyAll}><Icon name="copy" />{t("scan.applyAll")}</button>
      <button type="button" className="sc-clear" onClick={onClear}><Icon name="trash" />{t("scan.clearAll")}</button></div>
  </aside>;
}
