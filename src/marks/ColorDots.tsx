import type { Rgb } from "../api/core";
import { t, type MessageKey } from "../i18n";
import { Icon } from "../icons/Icon";

export interface Swatch { cls: string; rgb: Rgb; label: MessageKey }
// Vurgu renkleri (K): gri, mavi, kırmızı, sarı. Aynı renkler tokens.css'te `--hl-*` olarak da vardır.
export const HIGHLIGHT_COLORS: readonly Swatch[] = [
  { cls: "sw-gray", rgb: [160, 165, 175], label: "color.gray" },
  { cls: "sw-blue", rgb: [77, 163, 255], label: "color.blue" },
  { cls: "sw-red", rgb: [255, 92, 108], label: "color.red" },
  { cls: "sw-yellow", rgb: [255, 223, 56], label: "color.yellow" },
];
// Altını/üstünü çizme paleti (K): aynı konumda gri yerine siyah. Nokta konumu seçer; vurgu HIGHLIGHT_COLORS, çizgiler LINE_COLORS kullanır.
export const LINE_SWATCHES: readonly Swatch[] = [
  { cls: "sw-black", rgb: [29, 34, 44], label: "color.black" },
  ...HIGHLIGHT_COLORS.slice(1),
];
export const LINE_COLORS: readonly Rgb[] = [[29, 34, 44], [77, 163, 255], [255, 92, 108], [255, 223, 56]];

interface Props { colors?: readonly Swatch[]; value: number; onChange(i: number): void; onMore?(): void; custom?: Rgb | null; moreOpen?: boolean }

export function ColorDots({ colors = HIGHLIGHT_COLORS, value, onChange, onMore, custom, moreOpen }: Props) {
  return (
    <div className="swatches" role="radiogroup" aria-label={t("sel.color")}>
      {colors.map((c, i) => (
        <button key={c.cls} type="button" role="radio" aria-checked={i === value} className={`swatch ${c.cls}${i === value ? " on" : ""}`} aria-label={t(c.label)} title={t(c.label)} onClick={() => onChange(i)} />
      ))}
      {custom && <button type="button" role="radio" aria-checked={value === colors.length} className={`swatch${value === colors.length ? " on" : ""}`} style={{ background: `rgb(${custom.join(",")})` }} aria-label={t("color.custom")} title={t("color.custom")} onClick={() => onChange(colors.length)} />}
      <button type="button" className="swatch sw-more" aria-label={t("sel.moreColor")} title={t("sel.moreColor")} aria-haspopup="dialog" aria-expanded={moreOpen ?? false} onClick={onMore}><Icon name="plus" /></button>
    </div>
  );
}
