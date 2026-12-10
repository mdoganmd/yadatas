import { useRef, useState } from "react";
import type { Rgb } from "../api/core";
import { t } from "../i18n";
import { hexToRgb, hsvToRgb, rgbToHex, rgbToHsv } from "./marks";
import { usePopFocus } from "./popFocus";

// "+" renk seçici (K, renk.html B): ton/parlaklık alanı, ton şeridi, renk kodu, Tamam.
const clamp01 = (v: number) => Math.max(0, Math.min(1, v));
function drag(e: React.PointerEvent<HTMLElement>, on: (fx: number, fy: number) => void) {
  const el = e.currentTarget, move = (ev: { clientX: number; clientY: number }) => {
    const r = el.getBoundingClientRect();
    on(clamp01((ev.clientX - r.left) / (r.width || 1)), clamp01((ev.clientY - r.top) / (r.height || 1)));
  };
  el.setPointerCapture?.(e.pointerId);
  move(e);
  const mv = (ev: PointerEvent) => move(ev), up = () => { el.removeEventListener("pointermove", mv); el.removeEventListener("pointerup", up); };
  el.addEventListener("pointermove", mv);
  el.addEventListener("pointerup", up);
}

export function ColorPicker({ initial, onApply, onClose, className = "" }: { initial: Rgb; onApply(c: Rgb): void; onClose(): void; className?: string }) {
  const [hsv, setHsv] = useState(() => rgbToHsv(initial));
  const rgb = hsvToRgb(hsv.h, hsv.s, hsv.v), hex = rgbToHex(rgb);
  const [typed, setTyped] = useState<string | null>(null);
  const box = useRef<HTMLDivElement>(null);
  usePopFocus(box, ".cp-sv-box");
  const valid = typed === null || hexToRgb(typed) !== null;
  const set = (p: Partial<typeof hsv>) => { setTyped(null); setHsv((o) => ({ ...o, ...p })); };
  return (
    <div ref={box} tabIndex={-1} className={`k-pop cp-pop ${className}`} role="dialog" aria-label={t("picker.title")} onKeyDown={(e) => { if (e.key === "Escape") { e.stopPropagation(); onClose(); } }}>
      <div className="cp-head"><h4>{t("picker.title")}</h4></div>
      <div className="cp-sv-box" role="slider" aria-label={t("picker.sv")} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(hsv.s * 100)} aria-valuetext={`${Math.round(hsv.s * 100)}%, ${Math.round(hsv.v * 100)}%`} tabIndex={0} onKeyDown={(e) => {
        const d = (e.shiftKey ? 0.1 : 0.02) * ({ ArrowRight: 1, ArrowLeft: -1, ArrowUp: 1, ArrowDown: -1 }[e.key] ?? 0);
        if (!d) return;
        e.preventDefault();
        if (e.key === "ArrowLeft" || e.key === "ArrowRight") set({ s: clamp01(hsv.s + d) }); else set({ v: clamp01(hsv.v + d) });
      }} style={{ backgroundColor: `rgb(${hsvToRgb(hsv.h, 1, 1).join(",")})` }} onPointerDown={(e) => drag(e, (x, y) => set({ s: x, v: 1 - y }))}>
        <span className="cp-sv-knob" style={{ left: `${hsv.s * 100}%`, top: `${(1 - hsv.v) * 100}%`, background: `rgb(${rgb.join(",")})` }} />
      </div>
      <div className="cp-hue-bar" role="slider" aria-label={t("picker.hue")} aria-valuemin={0} aria-valuemax={360} aria-valuenow={Math.round(hsv.h)} tabIndex={0} onKeyDown={(e) => {
        const d = (e.shiftKey ? 30 : 5) * ({ ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1 }[e.key] ?? 0);
        if (!d) return;
        e.preventDefault();
        set({ h: Math.max(0, Math.min(360, hsv.h + d)) });
      }} onPointerDown={(e) => drag(e, (x) => set({ h: x * 360 }))}>
        <span className="cp-hue-knob" style={{ left: `${(hsv.h / 360) * 100}%`, borderColor: `rgb(${hsvToRgb(hsv.h, 1, 1).join(",")})` }} />
      </div>
      <div className="cp-hex-row">
        <span className="cp-dot-prev" style={{ background: `rgb(${rgb.join(",")})` }} aria-hidden="true" />
        <label className="cp-hex-field"><span>#</span>
          <input aria-label={t("picker.hex")} value={typed ?? hex} spellCheck={false} aria-invalid={!valid}
            onKeyDown={(e) => { if (e.key === "Enter" && valid) { e.preventDefault(); onApply(rgb); } }}
            onChange={(e) => { const v = e.target.value.replace(/^#/, "").slice(0, 6); setTyped(v); const c = hexToRgb(v); if (c) setHsv(rgbToHsv(c)); }} />
        </label>
        <button type="button" className="cp-btn-sm" disabled={!valid} onClick={() => onApply(rgb)}>{t("picker.ok")}</button>
      </div>
    </div>
  );
}
