import { useLayoutEffect, useRef, useState, type PointerEvent } from "react";
import type { DraftOp, DraftView, Fill, PageSizePt, PointPt, RectPt, TextLine } from "../api/core";
import { t } from "../i18n";
import type { Corner } from "../marks/marks";
import { quadBox, selectRange } from "../marks/textSelect";
import type { DraftCancelRef, RedactState } from "./redact";

interface Props {
  index: number;
  size: PageSizePt;
  k: number;
  state: RedactState;
  drafts: DraftView[];
  selected?: number;
  locked: boolean;
  zooming?(): boolean;
  cancelRef: DraftCancelRef;
  readText(): Promise<TextLine[]>;
  onSelect(draft: DraftView): void;
  onOp(op: DraftOp): void;
}

type Action =
  | { kind: "area"; fill: Fill }
  | { kind: "text"; fill: Fill }
  | { kind: "edit"; draft: DraftView; corner?: Corner };

interface Drag {
  pointer: number;
  action: Action;
  start: PointPt;
  end: PointPt;
  clientStart: PointPt;
  dragged: boolean;
  released?: boolean;
  lines?: TextLine[];
  text?: Promise<void>;
}

const CORNERS: Corner[] = ["tl", "tr", "bl", "br"];
// Pt'ye dönüşüm, tam 3 CSS piksellik bir sürüklemeyi kayan nokta artığıyla eşiğin altına indirmesin.
const MIN_DRAG_PX = 3 - 1e-6;
const clamp = (v: number, max: number) => Math.max(0, Math.min(v, max));
const fromBox = ({ x0, y0, x1, y1 }: ReturnType<typeof quadBox>): RectPt => ({ x: x0, y: y0, w: x1 - x0, h: y1 - y0 });
const moved = (g: Drag) => g.start.x !== g.end.x || g.start.y !== g.end.y;

function dragRects(g: Drag, size: PageSizePt): RectPt[] {
  const { action, start: a, end: b } = g;
  if (action.kind === "text") {
    return g.lines && moved(g) ? selectRange(g.lines, a, b).quads.map((q) => fromBox(quadBox(q))) : [];
  }
  if (action.kind === "area") {
    const x0 = clamp(Math.min(a.x, b.x), size.widthPt), x1 = clamp(Math.max(a.x, b.x), size.widthPt);
    const y0 = clamp(Math.min(a.y, b.y), size.heightPt), y1 = clamp(Math.max(a.y, b.y), size.heightPt);
    return [fromBox({ x0, y0, x1, y1 })];
  }
  const { draft: { rect: r }, corner } = action;
  if (!g.dragged) return [r];
  const dx = b.x - a.x, dy = b.y - a.y;
  if (!corner) return [{ ...r, x: clamp(r.x + dx, size.widthPt - r.w), y: clamp(r.y + dy, size.heightPt - r.h) }];
  const left = corner.endsWith("l"), top = corner.startsWith("t");
  const w = Math.max(Math.min(1, r.w), Math.min(r.w + (left ? -dx : dx), left ? r.x + r.w : size.widthPt - r.x));
  const h = Math.max(Math.min(1, r.h), Math.min(r.h + (top ? -dy : dy), top ? r.y + r.h : size.heightPt - r.y));
  return [{ x: left ? r.x + r.w - w : r.x, y: top ? r.y + r.h - h : r.y, w, h }];
}

function pixelRect(r: RectPt, k: number) {
  const left = Math.round(r.x * k), top = Math.round(r.y * k);
  return { left, top, width: Math.max(1, Math.round((r.x + r.w) * k) - left), height: Math.max(1, Math.round((r.y + r.h) * k) - top) };
}

export function DraftLayer({ index, size, k, state, drafts, selected, locked, zooming, cancelRef, readText, onSelect, onOp }: Props) {
  const layer = useRef<HTMLDivElement>(null);
  const gesture = useRef<Drag | null>(null);
  const [preview, setPreview] = useState<Drag | null>(null);

  function cancel() {
    const g = gesture.current;
    if (!g) return false;
    gesture.current = null;
    if (cancelRef.current === cancel) cancelRef.current = null;
    if (layer.current?.hasPointerCapture?.(g.pointer)) layer.current.releasePointerCapture(g.pointer);
    setPreview(null);
    return true;
  }

  useLayoutEffect(() => () => {
    // İstek geç dönerse kaldırılan ya da kilitlenen katman taslak yazmaz.
    if (gesture.current) cancelRef.current?.();
  }, [locked, k, index, state.tool, state.fill, cancelRef]);

  useLayoutEffect(() => {
    const el = layer.current;
    if (locked && el?.contains(document.activeElement)) el.focus({ preventScroll: true });
  }, [locked]);

  const point = (e: PointerEvent<HTMLDivElement>) => {
    const box = e.currentTarget.getBoundingClientRect();
    return { x: (e.clientX - box.left) / k, y: (e.clientY - box.top) / k };
  };
  const updatePoint = (e: PointerEvent<HTMLDivElement>, g: Drag) => {
    g.end = point(e);
    g.dragged = Math.hypot(e.clientX - g.clientStart.x, e.clientY - g.clientStart.y) >= MIN_DRAG_PX;
  };

  const start = (e: PointerEvent<HTMLDivElement>) => {
    e.stopPropagation();
    if (locked || zooming?.() || e.button !== 0 || gesture.current) return;
    const target = e.target as Element;
    const draft = drafts.find((d) => String(d.id) === target.closest<HTMLElement>("[data-draft-id]")?.dataset.draftId);
    const corner = target.closest<HTMLElement>("[data-corner]")?.dataset.corner as Corner | undefined;
    if (!draft && state.tool === "find") return;
    cancelRef.current?.();
    if (draft) {
      target.closest<HTMLButtonElement>("button")?.focus({ preventScroll: true });
      onSelect(draft);
    }
    e.preventDefault();
    const from = point(e);
    const action: Action = draft ? { kind: "edit", draft, corner } : { kind: state.tool === "text" ? "text" : "area", fill: state.fill };
    const g: Drag = { pointer: e.pointerId, action, start: from, end: from, clientStart: { x: e.clientX, y: e.clientY }, dragged: false };
    gesture.current = g;
    cancelRef.current = cancel;
    e.currentTarget.setPointerCapture?.(e.pointerId);
    if (action.kind === "text") g.text = readText().then((lines) => {
      g.lines = lines;
      if (gesture.current === g) setPreview({ ...g });
    }, () => {});
  };

  const move = (e: PointerEvent<HTMLDivElement>) => {
    const g = gesture.current;
    if (!g || g.pointer !== e.pointerId || g.released || locked) return;
    if (zooming?.()) { cancelRef.current?.(); return; }
    updatePoint(e, g);
    setPreview({ ...g });
  };

  const finish = async (e: PointerEvent<HTMLDivElement>) => {
    const g = gesture.current;
    if (!g || g.pointer !== e.pointerId || g.released || locked) return;
    if (zooming?.()) { cancelRef.current?.(); return; }
    updatePoint(e, g);
    g.released = true;
    if (g.text) await g.text;
    if (gesture.current !== g) return;
    cancelRef.current?.();
    const { action } = g;
    const rects = dragRects(g, size);
    if (action.kind === "edit") {
      if (g.dragged) onOp({ update: { ...action.draft, rect: rects[0] } });
    } else {
      const add = rects.filter((r) => action.kind === "text" || (r.w * k >= MIN_DRAG_PX && r.h * k >= MIN_DRAG_PX))
        .map((rect) => ({ page: index, rect, fill: action.fill }));
      if (add.length) onOp({ add });
    }
  };

  const rects = preview ? dragRects(preview, size) : [];
  const action = preview?.action;
  const cancelPointer = (e: PointerEvent<HTMLDivElement>) => {
    const g = gesture.current;
    if (g?.pointer === e.pointerId && !g.released) cancelRef.current?.();
  };
  return (
    <div ref={layer} className={`draft-layer${locked ? " locked" : ""}`} data-tool={state.tool} tabIndex={-1}
      onPointerDown={start} onPointerMove={move} onPointerUp={(e) => void finish(e)}
      onPointerCancel={cancelPointer} onLostPointerCapture={cancelPointer}
      onDoubleClick={(e) => e.stopPropagation()}>
      {drafts.map((d) => {
        const active = selected === d.id;
        const rect = action?.kind === "edit" && action.draft.id === d.id ? rects[0] : d.rect;
        return <button key={d.id} type="button" className={`draft-box ${d.fill}`} data-draft-id={d.id}
          style={pixelRect(rect, k)} aria-label={t("redact.draftLabel")} aria-pressed={active}
          aria-disabled={locked || undefined} tabIndex={locked ? -1 : undefined}
          onClick={() => { if (!locked) onSelect(d); }}>
          {d.fill === "textOnly" && <span className="draft-strike" aria-hidden="true" />}
          {active && CORNERS.map((corner) => <span key={corner} className="draft-handle" data-corner={corner} aria-hidden="true" />)}
        </button>;
      })}
      {action && action.kind !== "edit" && rects.map((r, i) => r.w > 0 && r.h > 0 &&
        <div key={i} className={`draft-box draft-preview ${action.fill}`} style={pixelRect(r, k)} aria-hidden="true">
          {action.fill === "textOnly" && <span className="draft-strike" />}
        </div>)}
    </div>
  );
}
