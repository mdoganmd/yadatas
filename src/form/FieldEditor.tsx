import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import type { FieldView } from "../api/core";
import { t } from "../i18n";
import { clipInsert, fieldFontPt, scrollClear } from "./form";

export type EditEnd = "enter" | "tab" | "shiftTab" | "esc" | "blur";
const ALIGN = ["left", "center", "right"] as const;

// Yazı alanı (ve yazılabilir açılır liste) düzenleyicisi: 2A TextBoxEditor gibi alanın üstünde açılır.
// Enter (tek satırda), Tab, Esc ya da odak kaybı yazıyı bir kez işler; Esc yazılanı korur.
export function FieldEditor({ field, label, k, initial, maxLen, comb, multiline, password, onChange, onDone, reg, handle, combo }: {
  field: FieldView; label: string; k: number; initial: string; maxLen: number | null; comb: boolean; multiline: boolean; password: boolean;
  combo?: { expanded: boolean; listId: string; activeId?: string; onClick(): void; onKeyDown(e: KeyboardEvent): boolean };
  onChange?(value: string): void; onDone(value: string, how: EditEnd, changed: boolean): void; reg?(f: () => void): () => void; handle?: React.MutableRefObject<{ cancel(): void } | null>; // cancel: düzenleyici taslağı işlemeden biter (listeden seçim)
}) {
  const [typed, setTyped] = useState<string | null>(null); // kullanıcı yazana dek taslak `initial`i izler (arada yenilenen değer geri yazılmaz)
  const value = typed ?? initial;
  const el = useRef<HTMLInputElement & HTMLTextAreaElement>(null), done = useRef(false);
  const wrap = useRef<HTMLDivElement>(null);
  useEffect(() => { const e = el.current; if (e) { e.focus({ preventScroll: true }); e.setSelectionRange(e.value.length, e.value.length); scrollClear(wrap.current); } }, []);
  const set = (v: string, caret: number | null) => { const c = clipInsert(value, multiline ? v : v.replace(/[\r\n]/g, ""), caret, maxLen); setTyped(c); onChange?.(c); };
  const finish = (how: EditEnd) => { if (done.current) return; done.current = true; onDone(value, how, typed !== null && typed !== initial); };
  useEffect(() => { if (handle) handle.current = { cancel: () => { done.current = true; } }; return () => { if (handle) handle.current = null; }; }, []);
  const live = useRef(finish);
  live.current = finish;
  useEffect(() => reg?.(() => live.current("blur")), []); // kaydetme/kapatma açık düzenleyiciyi bitirir
  // Alan blur olmadan sökülürse (sayfa çizim aralığından çıktı) yazılan kaybolmaz; microtask: StrictMode'un sahte sökümünde canlı kalır.
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; queueMicrotask(() => { if (!alive.current) live.current("blur"); }); }; }, []);
  const r = field.rect, px = fieldFontPt(field) * k;
  const key = (e: KeyboardEvent) => {
    if (combo?.onKeyDown(e)) { e.preventDefault(); e.stopPropagation(); return; }
    if (e.key === "Escape") { e.stopPropagation(); e.preventDefault(); finish("esc"); }
    else if (e.key === "Tab") { e.stopPropagation(); e.preventDefault(); finish(e.shiftKey ? "shiftTab" : "tab"); }
    else if (e.key === "Enter" && !multiline) { e.stopPropagation(); e.preventDefault(); finish("enter"); }
  };
  const box = { left: r.x * k, top: r.y * k, width: r.w * k, height: r.h * k, fontSize: px, textAlign: ALIGN[field.align] ?? "left" } as const;
  const common = { ref: el, "aria-label": label, role: combo ? "combobox" : undefined,
    "aria-expanded": combo?.expanded, "aria-controls": combo?.expanded ? combo.listId : undefined, "aria-activedescendant": combo?.activeId, "aria-autocomplete": combo ? "list" as const : undefined, value, spellCheck: false, onBlur: () => finish("blur"), onKeyDown: key }; // maxLength yok: yerel sınır UTF-16 birimi sayar, çekirdek Unicode karakter; sınır set() içinde
  if (comb && maxLen) {
    const chars = Array.from(value);
    return (
      <div ref={wrap} className="ff-edit ff-edit-comb objui" data-obj={field.obj} style={{ ...box, gridTemplateColumns: `repeat(${maxLen}, 1fr)` }}>
        {Array.from({ length: maxLen }, (_, i) => <span key={i} className={i === Math.min(chars.length, maxLen - 1) ? "cur" : undefined} aria-hidden="true">{chars[i] ?? ""}</span>)}
        <input {...common} type="text" autoComplete="off" onChange={(e) => set(e.target.value, e.target.selectionStart)} />
      </div>
    );
  }
  return (
    <div ref={wrap} className="ff-edit objui" data-obj={field.obj} style={box} onClick={combo?.onClick}>
      {multiline
        ? <textarea {...common} placeholder={undefined} onChange={(e) => set(e.target.value, e.target.selectionStart)} />
        : <input {...common} type={password ? "password" : "text"} autoComplete="off" onChange={(e) => set(e.target.value, e.target.selectionStart)} />}
    </div>
  );
}
export const readonlyLabel = (name: string) => `${name} (${t("form.readonly")})`;
