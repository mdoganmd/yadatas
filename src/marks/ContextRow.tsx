import { useEffect, useRef, useState, type RefObject } from "react";
import type { FontName, Mark, Rgb } from "../api/core";
import { currentLang, t, type MessageKey } from "../i18n";
import { Icon } from "../icons/Icon";
import { ColorDots, HIGHLIGHT_COLORS, LINE_COLORS, LINE_SWATCHES } from "./ColorDots";
import { ColorPicker } from "./ColorPicker";
import { usePopFocus } from "./popFocus";
import { colorAt, HIGHLIGHT_RGB, HL_WIDTHS, inkSpec, type MarkState, PEN_WIDTHS } from "./marks";
import { boxFontFamily, FONT_FAMILY } from "./TextBoxEditor";

const PEN_NAMES: MessageKey[] = ["width.thin", "width.medium", "width.thick"];
const HL_NAMES: MessageKey[] = ["width.narrow", "width.medium", "width.wide"];
const pt = (v: number) => `${currentLang() === "tr" ? String(v).replace(".", ",") : v} pt`;

// Açılır listede odak seçili seçeneğe girer; Esc listeyi kapatır.
export function OptionList({ onClose, children, label, cls }: { onClose(): void; children: React.ReactNode; label: string; cls?: string }) {
  const box = useRef<HTMLDivElement>(null);
  usePopFocus(box, "[aria-selected=true]");
  const key = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") { e.stopPropagation(); onClose(); return; }
    const d = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (!d) return;
    e.preventDefault();
    const o = [...box.current!.querySelectorAll<HTMLElement>("[role=option]")], i = o.indexOf(document.activeElement as HTMLElement);
    o[(i + d + o.length) % o.length]?.focus();
  };
  return <div ref={box} className={`k-pop thk-pop${cls ? ` ${cls}` : ""}`} role="listbox" aria-label={label} onKeyDown={key}>{children}</div>;
}

// Etkin aracın ayarları: renk noktaları (+ özel renk), kalınlık açılır listesi (K: kalinlik.html B).
export function ContextRow({ s, onChange }: { s: MarkState; onChange(p: Partial<MarkState>): void }) {
  const hl = s.tool === "highlighter";
  const [picker, setPicker] = useState(false), [list, setList] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => { setPicker(false); setList(false); }, [s.tool]);
  // Dışarı tıklamak açılır kutuyu kapatır.
  useEffect(() => {
    if (!picker && !list) return;
    const down = (e: PointerEvent) => { if (!box.current?.contains(e.target as Node)) { setPicker(false); setList(false); } };
    window.addEventListener("pointerdown", down);
    return () => window.removeEventListener("pointerdown", down);
  }, [picker, list]);
  const spec = inkSpec(s);
  if (!spec) return null;
  const idx = hl ? s.hlColor : s.penColor, widths = hl ? HL_WIDTHS : PEN_WIDTHS, wi = hl ? s.hlWidth : s.penWidth, names = hl ? HL_NAMES : PEN_NAMES;
  const pick = (i: number) => onChange(hl ? { hlColor: i } : { penColor: i });
  return (
    <div className="ctx-row" ref={box}>
      <ColorDots colors={hl ? HIGHLIGHT_COLORS : LINE_SWATCHES} value={idx} onChange={pick} custom={s.custom} moreOpen={picker} onMore={() => { setList(false); setPicker((o) => !o); }} />
      <button type="button" className="thk-btn" aria-label={`${t("mark.width")}: ${t(names[wi])}`} aria-haspopup="listbox" aria-expanded={list} onClick={() => { setPicker(false); setList((o) => !o); }}>
        <span className={`thk-sample ${hl ? "hl" : "pen"}`} style={{ height: hl ? 7 : widths[wi] }} />
        <span>{t(names[wi])}</span><Icon name="chevronDown" />
      </button>
      {list && (
        <OptionList label={t("mark.width")} onClose={() => setList(false)}>
          {widths.map((w, i) => (
            <button key={w} type="button" role="option" aria-selected={i === wi} className={`thk-opt${hl ? " is-hl" : ""}${i === wi ? " on" : ""}`} onClick={() => { onChange(hl ? { hlWidth: i } : { penWidth: i }); setList(false); }}>
              <span className="thk-line-wrap"><span className="thk-line" style={{ height: hl ? 6 + i * 4.5 : w, background: hl ? undefined : `rgb(${spec.color.join(",")})` }} /></span>
              <span>{t(names[i])}</span><span className="thk-pt">{pt(w)}</span>
            </button>
          ))}
        </OptionList>
      )}
      {picker && <ColorPicker className="ctx-picker" initial={colorAt(hl ? HIGHLIGHT_RGB : LINE_COLORS, idx, s.custom)} onClose={() => setPicker(false)} onApply={(c) => { onChange({ custom: c, ...(hl ? { hlColor: 4 } : { penColor: 4 }) }); setPicker(false); }} />}
    </div>
  );
}

// --- Seçili nesnenin ikinci satırı (K: nesne.html A): metin kutusunda yazı tipi, boyut, kalın, italik, renk; hepsinde öne getir, arkaya gönder, sil.
const FONTS: { id: FontName; name: string }[] = [{ id: "arial", name: "Arial" }, { id: "calibri", name: "Calibri" }, { id: "timesNewRoman", name: "Times New Roman" }, { id: "segoeUi", name: "Segoe UI" }, { id: "courierNew", name: "Courier New" }];
export const fontLabel = (id: FontName) => FONTS.find((f) => f.id === id)?.name ?? "";
const SIZES = [8, 9, 10, 11, 12, 14, 16, 18, 20, 24, 28, 32, 36, 48, 72];
const sameRgb = (a: Rgb, b: Rgb | null) => !!b && a[0] === b[0] && a[1] === b[1] && a[2] === b[2];

interface RowProps { mark: Mark; custom: Rgb | null; onCustom?(c: Rgb): void; onChange(p: Partial<Extract<Mark, { kind: "textBox" }>> & { color?: Rgb }): void; onRaise?(): void; onLower?(): void; onDelete(): void; behind?: boolean; original?: string; fallback?: boolean; stackingDisabled?: boolean; rowRef?: RefObject<HTMLDivElement | null>; onResume?(): void; onEscape?(): void }
export function ObjectRow({ mark: m, custom, onCustom, onChange, onRaise, onLower, onDelete, behind, original, fallback, stackingDisabled, rowRef, onResume, onEscape }: RowProps) {
  const [pop, setPop] = useState<"font" | "size" | "color" | null>(null);
  const localBox = useRef<HTMLDivElement>(null);
  const box = rowRef ?? localBox;
  useEffect(() => {
    if (!pop) return;
    const down = (e: PointerEvent) => { if (!box.current?.contains(e.target as Node)) setPop(null); };
    window.addEventListener("pointerdown", down);
    return () => window.removeEventListener("pointerdown", down);
  }, [box, pop]);
  const box_ = m.kind === "textBox" ? m : null;
  const hl = m.kind === "ink" ? m.highlighter : m.kind === "textMarkup" ? m.markup === "highlight" : false;
  const colored = m.kind === "textBox" || m.kind === "ink" || m.kind === "textMarkup" ? m : null;
  const rgbs = hl ? HIGHLIGHT_RGB : LINE_COLORS, swatches = hl ? HIGHLIGHT_COLORS : LINE_SWATCHES;
  const idx = colored ? (rgbs.findIndex((c) => sameRgb(colored.color, c)) >= 0 ? rgbs.findIndex((c) => sameRgb(colored.color, c)) : sameRgb(colored.color, custom) ? rgbs.length : -1) : -1;
  const setColor = (c: Rgb) => colored && onChange({ color: c });
  const originalLabel = original ? t("editText.original", { font: original }) : undefined;
  const fontName = box_?.original && originalLabel && !fallback ? originalLabel : box_ ? fontLabel(box_.font) : "";
  const closePop = () => { setPop(null); onResume?.(); };
  const toggle = (p: "font" | "size" | "color") => { if (pop === p) closePop(); else setPop(p); };
  const change = (p: Parameters<RowProps["onChange"]>[0]) => { onChange(p); closePop(); };
  return (
    <div className="ctx-obj glass" ref={box} role="toolbar" aria-label={t("mark.objectTools")} onMouseDown={(e) => {
      // Liste geçici olarak odağı alır, çubuk ve boşlukları yazı odağını korur.
      if (onResume && !(e.target as Element).closest(".k-pop")) e.preventDefault();
    }} onKeyDown={(e) => {
      if (e.key !== "Escape" || !onEscape) return;
      e.stopPropagation();
      e.preventDefault();
      if (pop) closePop(); else onEscape();
    }}>
      {box_ && (
        <>
          <div className="ctx-dropdown">
            <button type="button" className="ctx-select" aria-label={`${t("mark.font")}: ${fontName}`} aria-haspopup="listbox" aria-expanded={pop === "font"} onClick={() => toggle("font")}><span>{fontName}</span><Icon name="chevronDown" /></button>
            {pop === "font" && (
              <OptionList label={t("mark.font")} cls="font-pop" onClose={closePop}>
                {original && <><button type="button" role="option" aria-selected={!!box_.original}
                  className={`thk-opt${box_.original ? " on" : ""}`} style={{ fontFamily: boxFontFamily(box_.font, original) }}
                  onClick={() => change({ original })}>{originalLabel}</button><div className="font-sep" role="separator" /></>}
                {FONTS.map((f) => {
                  const selected = f.id === box_.font && (!original || !box_.original);
                  return <button key={f.id} type="button" role="option" data-font={f.id} aria-selected={selected} className={`thk-opt${selected ? " on" : ""}`} style={{ fontFamily: FONT_FAMILY[f.id] }}
                    onClick={() => change(original ? { font: f.id, original: undefined } : { font: f.id })}>{f.name}</button>;
                })}
              </OptionList>
            )}
          </div>
          <div className="ctx-dropdown">
            <button type="button" className="ctx-select" aria-label={`${t("mark.size")}: ${box_.size}`} aria-haspopup="listbox" aria-expanded={pop === "size"} onClick={() => toggle("size")}><span>{box_.size}</span><Icon name="chevronDown" /></button>
            {pop === "size" && (
              <OptionList label={t("mark.size")} cls="size-pop" onClose={closePop}>
                {[...new Set([...SIZES, box_.size])].sort((a, b) => a - b).map((n) => <button key={n} type="button" role="option" data-size={n} aria-selected={n === box_.size} className={`thk-opt${n === box_.size ? " on" : ""}`} onClick={() => change({ size: n })}>{n}</button>)}
              </OptionList>
            )}
          </div>
          <button type="button" className="ctx-ib" aria-label={t("mark.bold")} title={t("mark.bold")} aria-pressed={box_.bold} onClick={() => { onChange({ bold: !box_.bold }); onResume?.(); }}><Icon name="bold" /></button>
          <button type="button" className="ctx-ib" aria-label={t("mark.italic")} title={t("mark.italic")} aria-pressed={box_.italic} onClick={() => { onChange({ italic: !box_.italic }); onResume?.(); }}><Icon name="italic" /></button>
        </>
      )}
      {colored && <ColorDots colors={swatches} value={idx} custom={custom} moreOpen={pop === "color"} onMore={() => toggle("color")} onChange={(i) => { setColor(colorAt(rgbs, i, custom)); closePop(); }} />}
      {pop === "color" && colored && <ColorPicker className="ctx-picker" initial={colored.color} onClose={closePop} onApply={(c) => { onCustom?.(c); setColor(c); closePop(); }} />}
      {(box_ || colored) && <div className="ann-vsep" />}
      {(onRaise || stackingDisabled) && <button type="button" className="ctx-ib" aria-label={t("mark.front")} title={t("mark.front")} disabled={stackingDisabled} onClick={() => { onRaise?.(); onResume?.(); }}><Icon name="bringForward" /></button>}
      {(onLower || stackingDisabled) && <button type="button" className="ctx-ib" aria-label={t("mark.back")} title={t("mark.back")} disabled={behind || stackingDisabled} onClick={() => { onLower?.(); onResume?.(); }}><Icon name="sendBackward" /></button>}
      <button type="button" className="ctx-ib danger" aria-label={t("mark.delete")} title={t("mark.delete")} onClick={onDelete}><Icon name="trash" /></button>
    </div>
  );
}
