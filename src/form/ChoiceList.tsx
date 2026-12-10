import { useEffect, useRef, type CSSProperties } from "react";
import type { FieldOption } from "../api/core";
import { Icon } from "../icons/Icon";

export const optionId = (idBase: string, i: number) => `${idBase}-opt-${i}`;

// Açılır liste ve liste kutusunun açık listesi (taslak: .ff-drop-list). Fare basışı odağı çalmaz (yazılabilir listede giriş odakta kalır).
// `active`: klavyeyle işaretli seçeneğin sırası (odak alan kutusunda kalır; kutu aria-activedescendant ile bunu gösterir). Anahtar sıra numarasıdır (aynı dışa aktarma değeri iki kez olabilir).
export function ChoiceList({ options, selected, label, style, multi, idBase, active, onPick }: { options: FieldOption[]; selected: string[]; label: string; style?: CSSProperties; multi?: boolean; idBase?: string; active?: number; onPick(exp: string, ctrl: boolean): void }) {
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => { if (active !== undefined) root.current?.querySelector(`[data-i="${active}"]`)?.scrollIntoView?.({ block: "nearest" }); }, [active]);
  return (
    <div ref={root} id={idBase} className="ff-choice objui" role="listbox" aria-label={label} aria-multiselectable={multi || undefined} style={style} onPointerDown={(e) => e.stopPropagation()} onMouseDown={(e) => e.preventDefault()} onClick={(e) => e.stopPropagation()}>
      {options.map((o, i) => {
        const on = selected.includes(o.export);
        return <div key={i} data-i={i} id={idBase ? optionId(idBase, i) : undefined} role="option" className={i === active ? "ff-opt active" : "ff-opt"} aria-selected={on} onClick={(e) => onPick(o.export, e.ctrlKey || e.metaKey)}><span>{o.label}</span>{on && <Icon name="checkMark" />}</div>;
      })}
    </div>
  );
}
