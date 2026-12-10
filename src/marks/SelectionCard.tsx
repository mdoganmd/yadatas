import { useLayoutEffect, useRef, useState } from "react";
import type { MarkupKind, Rgb } from "../api/core";
import { t } from "../i18n";
import { Icon, type IconName } from "../icons/Icon";
import { ColorDots } from "./ColorDots";
import { ColorPicker } from "./ColorPicker";
import { colorAt, HIGHLIGHT_RGB } from "./marks";

// Sayfa içi piksel; left/top/bottom seçim kutusunundur.
export interface Anchor { left: number; top: number; bottom: number; pageW: number; pageH: number }
interface Props { anchor: Anchor; color: number; onColor(i: number): void; onCopy(): void; onMark(kind: MarkupKind): void; custom?: Rgb | null; onCustom?(c: Rgb): void; copyOnly?: boolean }

const BUTTONS: { icon: IconName; key: "sel.copy" | "sel.highlight" | "sel.underline" | "sel.strike"; kind?: MarkupKind }[] = [
  { icon: "copy", key: "sel.copy" },
  { icon: "highlighter", key: "sel.highlight", kind: "highlight" },
  { icon: "underline", key: "sel.underline", kind: "underline" },
  { icon: "strikethrough", key: "sel.strike", kind: "strikeOut" },
];

export function SelectionCard({ anchor, color, onColor, onCopy, onMark, custom, onCustom, copyOnly = false }: Props) {
  const [picker, setPicker] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  // Seçimin altına, sığmazsa üstüne; yatayda sayfa içinde kalır.
  useLayoutEffect(() => {
    const e = ref.current;
    if (!e) return;
    const w = e.offsetWidth, h = e.offsetHeight;
    e.style.left = `${Math.max(0, Math.min(anchor.left, anchor.pageW - w))}px`;
    const up = anchor.bottom + h > anchor.pageH && anchor.top - h > 0;
    e.classList.toggle("up", up);
    e.style.top = `${up ? anchor.top : anchor.bottom}px`;
  });
  return (
    <div ref={ref} className="selcard glass" role="toolbar" aria-label={t("sel.toolbar")}>
      {BUTTONS.filter((b) => !copyOnly || !b.kind).map((b) => (
        <button key={b.icon} type="button" className="sel-ib" aria-label={t(b.key)} title={t(b.key)} onClick={() => (b.kind ? onMark(b.kind) : onCopy())}><Icon name={b.icon} /></button>
      ))}
      {!copyOnly && <div className="sel-vsep" />}
      {!copyOnly && <ColorDots value={color} onChange={onColor} custom={custom} moreOpen={picker} onMore={() => setPicker((o) => !o)} />}
      {picker && <ColorPicker className="sel-picker" initial={colorAt(HIGHLIGHT_RGB, color, custom ?? null)} onClose={() => setPicker(false)} onApply={(c) => { onCustom?.(c); onColor(4); setPicker(false); }} />}
    </div>
  );
}
