import { t, type MessageKey } from "../i18n";
import { useSnapCenter } from "../shell/useSnapCenter";
import { Icon, type IconName } from "../icons/Icon";
import { ContextRow } from "./ContextRow";
import { MARK_TOOLS, type MarkState, type MarkTool } from "./marks";

const ICON: Record<MarkTool, IconName> = { select: "select", pen: "pen", highlighter: "highlighter", eraser: "eraser", note: "note", text: "textBox", image: "image", signature: "signature" };

// İşaretle araç çubuğu (K: arac-cubugu.html A): belgenin üstünde ortalı tek satır cam hap.
export function MarkToolbar({ s, onChange, onClose }: { s: MarkState; onChange(p: Partial<MarkState>): void; onClose(): void }) {
  const snap = useSnapCenter<HTMLDivElement>();
  const ctx = s.tool === "pen" || s.tool === "highlighter";
  return (
    <div className="mark-stage">
     <div className="ann-stack" ref={snap}>
      <div className="ann-bar glass marktoolbar" role="toolbar" aria-label={t("mark.toolbar")}>
        {MARK_TOOLS.map((k) => {
          const name = t(`mark.${k}` as MessageKey);
          return <button key={k} type="button" className="ann-tbtn" aria-label={name} title={name} aria-pressed={s.tool === k} onClick={() => onChange({ tool: k })}><Icon name={ICON[k]} /></button>;
        })}
        {ctx && <><div className="ann-vsep" /><ContextRow s={s} onChange={onChange} /></>}
        <div className="ann-vsep" />
        <button type="button" className="ann-tbtn" aria-label={t("mark.close")} title={`${t("mark.close")} (Esc)`} onClick={onClose}><Icon name="x" /></button>
      </div>
      <div className="ann-ctx-slot" />
     </div>
    </div>
  );
}
