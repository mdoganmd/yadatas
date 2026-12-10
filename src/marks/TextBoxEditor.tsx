import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import type { FontName, Mark } from "../api/core";
import { t } from "../i18n";

export const FONT_FAMILY: Record<FontName, string> = { arial: "Arial, sans-serif", calibri: "Calibri, 'Segoe UI', sans-serif", timesNewRoman: "'Times New Roman', serif", segoeUi: "'Segoe UI', sans-serif", courierNew: "'Courier New', monospace" };
type Box = Extract<Mark, { kind: "textBox" }>;
export const boxFontFamily = (font: FontName, original?: string) =>
  original ? `${JSON.stringify(original)}, ${FONT_FAMILY[font]}` : FONT_FAMILY[font];

interface Correction {
  canvas: HTMLCanvasElement | null;
  background: string;
  pageWidth: number;
  baseline?: number;
  locked: boolean;
}

// Metin kutusunu yerinde düzenler: üst kenar sabit, yazı uzadıkça aşağı büyür. Bitirince (odak çıkınca ya da Esc) metin döner.
export function TextBoxEditor({ mark, k, onDone, reg, correction, toolbar, inputRef, rotation = 0, fallback, initialText, onChange }: {
  mark: Box; k: number; rotation?: number; fallback?: boolean;
  onDone(text: string, escaped: boolean): void | Promise<boolean>;
  initialText?: string;
  onChange?(text: string): void;
  reg?(f: (text?: string, escaped?: boolean) => void | Promise<boolean>): () => void; correction?: Correction;
  toolbar?: RefObject<HTMLDivElement | null>;
  inputRef?: RefObject<HTMLTextAreaElement | null>;
}) {
  const [value, setValue] = useState(initialText ?? mark.text);
  const localInput = useRef<HTMLTextAreaElement>(null), done = useRef(false);
  const pending = useRef<Promise<boolean> | undefined>(undefined);
  const [finishing, setFinishing] = useState(false);
  const el = inputRef ?? localInput;
  useEffect(() => { const e = el.current; if (e) { e.focus(); e.setSelectionRange(e.value.length, e.value.length); } }, []);
  const fontFamily = boxFontFamily(mark.font, correction && !fallback ? mark.original : undefined);
  const fontSize = mark.size * k, fontWeight = mark.bold ? 700 : 400, fontStyle = mark.italic ? "italic" : "normal";
  const lineHeight = Math.ceil(fontSize * 1.2);
  const rect = mark.rect;
  const left = Math.round(rect.x * k), top = Math.round(rect.y * k);
  const right = Math.round((rect.x + rect.w) * k), bottom = Math.round((rect.y + rect.h) * k);
  const sideways = rotation === 90 || rotation === 270;
  const width = sideways ? bottom - top : right - left;
  const height = sideways ? right - left : bottom - top;
  useLayoutEffect(() => {
    const e = el.current;
    if (!e) return;
    if (correction) {
      const ctx = correction.canvas?.getContext("2d");
      let ascent = fontSize;
      let textWidth = 0;
      if (ctx) {
        ctx.save();
        ctx.font = `${fontStyle} ${fontWeight} ${fontSize}px ${fontFamily}`;
        const m = ctx.measureText("M");
        ascent = m.fontBoundingBoxAscent + (lineHeight - m.fontBoundingBoxAscent - m.fontBoundingBoxDescent) / 2;
        for (const line of value.split("\n")) textWidth = Math.max(textWidth, ctx.measureText(line).width);
        ctx.restore();
      }
      // Kenarlık ve iç boşluk, harfin taban çizgisini eski satırın hizasında tutar.
      const css = getComputedStyle(e);
      const px = (v: string) => parseFloat(v) || 0;
      const insetX = px(css.borderLeftWidth) + px(css.paddingLeft);
      const insetY = px(css.borderTopWidth) + px(css.paddingTop);
      const left = Math.max(0, Math.round(mark.rect.x * k) - insetX);
      const width = Math.ceil(Math.max(mark.rect.w * k, textWidth)) + insetX + px(css.borderRightWidth) + px(css.paddingRight);
      e.style.left = `${left}px`;
      e.style.width = `${Math.min(width, Math.round(correction.pageWidth * k) - left)}px`;
      if (correction.baseline !== undefined) {
        e.style.top = `${Math.round(correction.baseline * k - ascent - insetY)}px`;
      }
    }
    // Otomatik yükseklik textarea'nın varsayılan iki satırını da ölçer.
    e.style.height = correction ? "0px" : "auto";
    const border = correction ? e.offsetHeight - e.clientHeight : 0;
    e.style.height = `${Math.max(e.scrollHeight + border, correction ? Math.round(mark.rect.h * k) : height)}px`;
  }, [value, k, mark.rect, correction, fontFamily, fontSize, fontWeight, fontStyle, lineHeight, height]);
  const finish = (text = value, escaped = false) => {
    if (done.current) return pending.current;
    done.current = true;
    pending.current = onDone(text, escaped)?.then((accepted) => {
      pending.current = undefined;
      if (!correction) setFinishing(false);
      if (!accepted) done.current = false;
      return accepted;
    });
    if (pending.current && !correction) setFinishing(true);
    return pending.current;
  };
  // Odak çizim katmanında kalabildiği için (işaretçi basışı iptal edilir) dışarı basmak da yazmayı bitirir.
  const live = useRef(finish);
  live.current = finish;
  useEffect(() => reg?.((text, escaped) => live.current(text, escaped)), []);
  // Yazı alanı blur olmadan sökülürse (sayfa çizim aralığından çıktı, sekme değişti) yazılan kaybolmaz. Microtask: StrictMode'un sahte sökümünde canlı kalır.
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; queueMicrotask(() => { if (!alive.current && !inputRef?.current) live.current(); }); }; }, []);
  useEffect(() => {
    let armed = false; // kutuyu açan basış bu dinleyiciye de ulaşabilir: bir sonraki turdan itibaren dinlenir
    const arm = setTimeout(() => { armed = true; }, 0);
    const outside = (target: EventTarget | null) => target !== el.current
      && !(target instanceof Node && toolbar?.current?.contains(target));
    const down = (e: PointerEvent) => {
      if (correction && e.target instanceof Element && e.target.closest(".edit-text-layer") === e.target) return;
      if (armed && outside(e.target)) live.current();
    };
    const focus = (e: FocusEvent) => { if (armed && outside(e.target)) live.current(); };
    window.addEventListener("pointerdown", down);
    if (toolbar) window.addEventListener("focusin", focus);
    return () => { clearTimeout(arm); window.removeEventListener("pointerdown", down); window.removeEventListener("focusin", focus); };
  }, []);
  const boxStyle = correction ? {
    top: Math.round(mark.rect.y * k), background: correction.background, lineHeight: `${lineHeight}px`,
  } : {
    left: rotation === 90 || rotation === 180 ? right : left,
    top: rotation === 180 || rotation === 270 ? bottom : top,
    width, height, transformOrigin: rotation ? "top left" : undefined,
    transform: rotation ? "rotate(" + rotation + "deg)" : undefined,
  };
  return (
    <textarea ref={el} className={`tb-editor objui${correction ? " correction-editor" : ""}`} aria-label={t("mark.text")} value={value} spellCheck={false} maxLength={10000} readOnly={correction?.locked || finishing}
      style={{ ...boxStyle, fontFamily, fontSize, fontWeight, fontStyle, color: `rgb(${mark.color.join(",")})` }}
      onChange={(e) => { setValue(e.target.value); onChange?.(e.target.value); }} onBlur={(e) => { if (!toolbar?.current?.contains(e.relatedTarget)) void finish(); }}
      onKeyDown={(e) => { if (e.key === "Escape") { e.stopPropagation(); e.preventDefault(); finish(undefined, true); } }} />
  );
}
