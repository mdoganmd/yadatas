import { useEffect, useRef, useState } from "react";
import { type MarkOp, type PageBitmap, type PageSizePt, type PointPt, type Rgb, pageMarks } from "../api/core";
import { fitRect, HL_OPACITY, inkHit, SIGNATURE_HEIGHT_PT, SIGNATURE_WIDTH_PT, type MarkTool } from "./marks";

export interface InkSpec { color: Rgb; width: number; highlighter: boolean }
interface Pending extends InkSpec { d: string; startKey: string }
interface Props {
  tool: MarkTool; docId: number; index: number; size: PageSizePt; k: number; // k: piksel / pt
  ink: InkSpec | null; pageKey: string; bitmap: PageBitmap | null;
  onOp(op: MarkOp): Promise<boolean>; // eklemeyi çekirdeğe gönderir; başarıyı bildirir
  onPlace?(tool: "note" | "text", p: PointPt): void; // not ve metin araçları: tıklanan yer
  stamp?: Stamp | null; onStamp?(p: PointPt): void; // imza aracı: imleci izleyen imza (boyut pt) ve tıklanan yer
}
export interface Stamp { src: string; w: number; h: number } // w, h: doğal boyut (pt); gösterilen boyut fitRect ile bulunur
const MIN_STEP_PT = 0.3;
const style = (c: InkSpec) => ({ stroke: `rgb(${c.color.join(",")})`, strokeWidth: c.width, opacity: c.highlighter ? HL_OPACITY : 1, mixBlendMode: c.highlighter ? ("multiply" as const) : undefined });

// Çizim araçlarında sayfanın üstündeki şeffaf katman: fare yalnız o aracı çalıştırır (metin seçilmez, bağlantı tıklanmaz).
export function MarkLayer({ tool, docId, index, size, k, ink, pageKey, bitmap, onOp, onPlace, stamp, onStamp }: Props) {
  const el = useRef<HTMLDivElement>(null), live = useRef<SVGPathElement>(null), off = useRef<(() => void) | null>(null), id = useRef(-1);
  const [pending, setPending] = useState<Pending[]>([]);
  const [cursor, setCursor] = useState<PointPt | null>(null); // imza izi için imleç (pt)
  useEffect(() => () => off.current?.(), []);
  // Kalem çizgisi, sayfa yeni ekleme ile yeniden çizilip yeni görüntü gelince kalkar.
  const seen = useRef({ key: pageKey, bmp: bitmap });
  useEffect(() => {
    if (seen.current.key !== pageKey) { seen.current = { key: pageKey, bmp: bitmap }; return; }
    if (seen.current.bmp !== bitmap) { seen.current.bmp = bitmap; setPending((p) => p.filter((x) => x.startKey === pageKey)); }
  }, [pageKey, bitmap]);
  const pt = (ev: { clientX: number; clientY: number }): PointPt => {
    const r = el.current!.getBoundingClientRect();
    return { x: (ev.clientX - r.left) / k, y: (ev.clientY - r.top) / k };
  };
  const erasing = useRef(false); // silme sürerken yeni tıklama yok sayılır
  const erase = async (p: PointPt) => {
    if (erasing.current) return;
    erasing.current = true;
    try {
      const { marks } = await pageMarks(docId, index);
      const hit = [...marks].reverse().find((m) => m.mark.kind === "ink" && inkHit(m.mark.strokes, p, m.mark.width));
      if (hit) await onOp({ kind: "delete", id: hit.id });
    } catch { /* ekleme okunamadı: silinmez */ } finally { erasing.current = false; }
  };
  const onDown = (e: React.PointerEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const p0 = pt(e);
    if (tool === "eraser") { void erase(p0); return; }
    if (tool === "note" || tool === "text") { onPlace?.(tool, p0); return; }
    if (tool === "signature") { if (stamp) onStamp?.(p0); return; }
    if (!ink) return; // görsel: dosya seçici Viewer'da açılır: davranışları sonraki görevde
    if (off.current && e.pointerId !== id.current) return; // çizgi sürerken başka işaretçi yok sayılır
    off.current?.();
    id.current = e.pointerId;
    el.current?.setPointerCapture?.(e.pointerId);
    const spec = ink, pts = [p0], path = live.current!;
    let d = `M${p0.x} ${p0.y}`;
    path.setAttribute("d", `${d}L${p0.x} ${p0.y}`);
    path.style.cssText = "";
    Object.assign(path.style, style(spec));
    const pushPoint = (ev: PointerEvent) => {
      const p = pt(ev), l = pts[pts.length - 1];
      if (Math.hypot(p.x - l.x, p.y - l.y) < MIN_STEP_PT) return;
      pts.push(p);
      d += `L${p.x} ${p.y}`;
      path.setAttribute("d", d);
    };
    const move = (ev: PointerEvent) => {
      if (ev.pointerId !== id.current) return;
      if (ev.buttons === 0) { up(ev); return; } // bırakma olayı kaçtı: çizgi biter
      pushPoint(ev);
    };
    const stop = () => { window.removeEventListener("pointermove", move); window.removeEventListener("pointerup", up); window.removeEventListener("pointercancel", cancel); off.current = null; path.setAttribute("d", ""); };
    const cancel = (ev: PointerEvent) => { if (ev.pointerId === id.current) stop(); };
    const up = (ev: PointerEvent) => {
      if (ev.pointerId !== id.current) return;
      pushPoint(ev);
      const dd = pts.length === 1 ? `${d}L${p0.x} ${p0.y}` : d;
      stop();
      const entry: Pending = { ...spec, d: dd, startKey: pageKey };
      setPending((l) => [...l, entry]);
      void onOp({ kind: "add", mark: { kind: "ink", strokes: [pts.length === 1 ? [p0, p0] : pts], color: spec.color, width: spec.width, highlighter: spec.highlighter } })
        .then((ok) => { if (!ok) setPending((l) => l.filter((x) => x !== entry)); });
    };
    off.current = stop;
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", cancel);
  };
  return (
    <div ref={el} className={`marklayer tool-${tool}`} onPointerDown={onDown} onPointerMove={stamp ? (e) => setCursor(pt(e)) : undefined} onPointerLeave={stamp ? () => setCursor(null) : undefined} onDoubleClick={(e) => e.stopPropagation()}>
      <svg viewBox={`0 0 ${size.widthPt} ${size.heightPt}`} preserveAspectRatio="none" aria-hidden="true">
        {pending.map((x, i) => <path key={i} d={x.d} fill="none" strokeLinecap="round" strokeLinejoin="round" style={style(x)} />)}
        <path ref={live} fill="none" strokeLinecap="round" strokeLinejoin="round" />
      </svg>
      {stamp && cursor && (() => { const g = fitRect(stamp, size, cursor, SIGNATURE_WIDTH_PT, SIGNATURE_HEIGHT_PT); return (
        <div className="sig-ghost" style={{ left: g.x * k, top: g.y * k, width: g.w * k, height: g.h * k }}>
          <span className="sig-corner tl" /><span className="sig-corner tr" /><span className="sig-corner bl" /><span className="sig-corner br" />
          <span className="sig-base-line" />
          <img src={stamp.src} alt="" />
        </div>
      ); })()}
    </div>
  );
}
