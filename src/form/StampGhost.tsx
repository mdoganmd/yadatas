import type { PageSizePt, PointPt } from "../api/core";
import { currentLang } from "../i18n";
import { checkStrokes, crossStrokes, formatToday, stampRect, STAMP_PT, DATE_BOX, type StampTool } from "./form";

/** Yerleştirmeden önce imleci izleyen ✓/✗/tarih önizlemesi: eklenecek işaretle aynı kutuda (k: piksel / pt). */
export function StampGhost({ tool, at, page, k }: { tool: StampTool; at: PointPt; page: PageSizePt; k: number }) {
  const r = stampRect(tool, at, page);
  const pos = { left: r.x * k, top: r.y * k, width: r.w * k, height: r.h * k };
  if (tool === "date") return <div className="stamp-ghost date" style={{ ...pos, fontSize: DATE_BOX.size * k }}>{formatToday(currentLang())}</div>;
  const s = (tool === "check" ? checkStrokes : crossStrokes)({ x: 0, y: 0, w: STAMP_PT, h: STAMP_PT });
  return (
    <svg className="stamp-ghost" style={pos} viewBox={`0 0 ${STAMP_PT} ${STAMP_PT}`} aria-hidden="true">
      {s.map((l, i) => <path key={i} d={`M${l.map((p) => `${p.x} ${p.y}`).join("L")}`} fill="none" style={{ stroke: "var(--stamp-ink)" }} strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" />)}
    </svg>
  );
}
