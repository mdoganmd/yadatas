import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type Dispatch, type RefObject, type SetStateAction } from "react";
import { createPortal } from "react-dom";
import { applyMark, CoreError, editLine, editLines, pageMarks, type ApplyMarkResult, type CorrectionFont, type EditLines, type FontRefusal, type LineInfo, type Mark, type MarkView, type PageSizePt, type RectPt } from "../api/core";
import { t } from "../i18n";
import { fontLabel, ObjectRow } from "../marks/ContextRow";
import { TextBoxEditor } from "../marks/TextBoxEditor";
import { errorMessage } from "../tools/output";
import { needsSettle, registerFlush, withEdit } from "../viewer/editEpoch";
import { lineAt, samplePageColor } from "./editText";

type Box = Extract<Mark, { kind: "textBox" }>;
type Source = { line: LineInfo } | { id: number };
type PendingBox = { id: number; mark: Box; correctionFont?: CorrectionFont };
type PageTargets = EditLines & { boxes: PendingBox[] };
export type EditTextCache = Map<string, Promise<PageTargets>>;
export type FinishCorrection = (text?: string) => void | Promise<boolean>;
export type CorrectionTarget = { page: number; x: number; y: number; ready: boolean };

interface Props {
  docId: number;
  index: number;
  pageKey: string;
  size: PageSizePt;
  k: number;
  current: boolean;
  locked: boolean;
  cache: EditTextCache;
  toolbarSlot: Element | null;
  activeEditor: RefObject<FinishCorrection | null>;
  nextCorrection?: CorrectionTarget;
  cancelSwitch?(): void;
  onSwitch: Dispatch<SetStateAction<CorrectionTarget | undefined>>;
  onEmptyHit?(): void;
  onEditorChange?(delta: 1 | -1): void;
  onNotice(message: string): void;
  onApplied(result: ApplyMarkResult): void;
}

function boxAt(boxes: PendingBox[], x: number, y: number) {
  for (let i = boxes.length - 1; i >= 0; i--) {
    const { rect } = boxes[i].mark;
    if (x >= rect.x && x <= rect.x + rect.w && y >= rect.y && y <= rect.y + rect.h) return boxes[i];
  }
}

const pendingBoxes = (marks: MarkView[]) => marks.flatMap(({ id, mark, correctionFont }) =>
  mark.kind === "textBox" && mark.bake ? [{ id, mark, correctionFont }] : []);

function fontNotice(reason: FontRefusal, font: Box["font"]) {
  return t(reason === "licenseForbids" ? "editText.fontLicense" : "editText.fontUnavailable", { font: fontLabel(font) });
}

function rectStyle(r: RectPt, k: number): CSSProperties {
  const left = Math.round(r.x * k), top = Math.round(r.y * k);
  return {
    left, top, "--edit-w": `${Math.round((r.x + r.w) * k) - left}px`,
    "--edit-h": `${Math.round((r.y + r.h) * k) - top}px`,
  } as CSSProperties;
}

export function EditTextLayer({ docId, index, pageKey, size, k, current, locked, cache, toolbarSlot, activeEditor, nextCorrection, cancelSwitch, onSwitch, onEmptyHit, onEditorChange, onNotice, onApplied }: Props) {
  const [targets, setTargets] = useState<PageTargets>();
  const [hover, setHover] = useState<RectPt | null>(null);
  const [editor, setEditor] = useState<{ source: Source; initial: Box; mark: Box; correctionFont?: CorrectionFont; background: string; canvas: HTMLCanvasElement | null }>();
  const [busy, setBusy] = useState(false);
  const writing = useRef(false);
  const toolbar = useRef<HTMLDivElement>(null);
  const refused = useRef<{ mark: Box; text: string; kept: boolean } | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const hint = useRef(onNotice);
  hint.current = onNotice;

  const editorOpen = !!editor;
  useLayoutEffect(() => {
    if (!editorOpen || !onEditorChange) return;
    onEditorChange(1);
    return () => onEditorChange(-1);
  }, [editorOpen, onEditorChange]);

  useEffect(() => {
    let active = true;
    const key = `${index}:${pageKey}`;
    let read = cache.get(key);
    if (!read) {
      read = Promise.all([editLines(docId, index), pageMarks(docId, index)]).then(([lines, marks]) => ({
        ...lines, boxes: pendingBoxes(marks.marks),
      }));
      cache.set(key, read);
      void read.catch(() => cache.delete(key));
    }
    void read.then((data) => { if (active) setTargets(data); }, (e) => {
      if (!active) return;
      onSwitch((target) => target?.page === index ? undefined : target);
      hint.current(errorMessage(e));
    });
    return () => { active = false; };
  }, [cache, docId, index, pageKey]);

  useEffect(() => {
    if (current && targets?.scanned) hint.current(t("editText.scanned"));
  }, [current, targets]);

  const point = (e: React.MouseEvent) => {
    const r = e.currentTarget.getBoundingClientRect();
    return { x: (e.clientX - r.left) / k, y: (e.clientY - r.top) / k };
  };
  const hit = ({ x, y }: { x: number; y: number }) => ({
    pending: targets && boxAt(targets.boxes, x, y),
    line: targets && lineAt(targets.lines, x, y),
  });

  const openAt = (at: { x: number; y: number }) => {
    if (!targets || locked || needsSettle(docId, cancelSwitch)) return;
    const { pending, line } = hit(at);
    if (!pending && (!line || line.status !== "editable")) {
      const status = line?.status;
      if (status && status !== "editable") onNotice(t(`editText.${status}`));
      else onEmptyHit?.();
      return;
    }
    const canvas = root.current?.parentElement?.querySelector("canvas") ?? null;
    const mark: Box = pending?.mark ?? {
      kind: "textBox", rect: line!.rect, text: line!.text, font: line!.nearest, original: line!.original,
      size: line!.size, bold: line!.bold, italic: line!.italic, color: line!.color, bake: true,
    };
    const source = pending ? { id: pending.id } : { line: line! };
    const background = canvas ? samplePageColor(canvas, mark.rect, canvas.width / size.widthPt) : "var(--page)";
    setHover(null);
    refused.current = null;
    setEditor({ source, initial: mark, mark, correctionFont: pending ? pending.correctionFont : line?.correctionFont, background, canvas });
    if (!pending && line?.fontWarning) onNotice(fontNotice(line.fontWarning, mark.font));
  };

  useEffect(() => {
    if (nextCorrection?.page !== index || !nextCorrection.ready || !targets || locked) return;
    onSwitch((target) => target === nextCorrection ? undefined : target);
    if (!editor) openAt(nextCorrection);
  }, [nextCorrection, targets, editor, locked]);

  const open = async (e: React.MouseEvent<HTMLDivElement>) => {
    if (e.target !== e.currentTarget || !targets || locked) return;
    const at = point(e);
    const previous = activeEditor.current;
    if (!previous) { openAt(at); return; }
    const { pending, line } = hit(at);
    const target = { page: index, ...at, ready: false };
    const editable = pending || line?.status === "editable";
    onSwitch(editable ? target : undefined);
    root.current?.closest<HTMLElement>(".canvas")?.focus({ preventScroll: true });
    const accepted = await previous();
    if (editable) onSwitch((queued) => queued === target ? (accepted ? { ...target, ready: true } : undefined) : queued);
  };

  const finish = async (text: string): Promise<boolean> => {
    if (!editor || writing.current) return false;
    const { source, initial, mark } = editor;
    if (refused.current?.mark === mark && refused.current.text === text) return false;
    refused.current = null;
    const { font, original, size, bold, italic, color } = mark;
    const sameFont = font === initial.font && original === initial.original && bold === initial.bold && italic === initial.italic;
    if (text === initial.text && sameFont && size === initial.size && color.every((c, i) => c === initial.color[i])) {
      setEditor(undefined);
      return true;
    }
    writing.current = true;
    setBusy(true);
    try {
      const result = await withEdit(docId, () => "line" in source
        ? editLine(docId, index, { line: source.line.rect, text, font, original, size, bold, italic, color })
        : applyMark(docId, index, { kind: "update", id: source.id, mark: { ...mark, text } }));
      setEditor(undefined);
      onApplied(result);
      if (result.fontWarning && ("line" in source || !sameFont)) {
        onNotice(fontNotice(result.fontWarning, font));
      }
      return true;
    } catch (e) {
      onNotice(errorMessage(e));
      const kept = e instanceof CoreError && e.code === "edit_refused"
        && (e.reason === "noRoom" || e.reason === "missingGlyph" || e.reason === "complexScript" || e.reason === "redactedString");
      refused.current = { mark, text, kept };
      if (!kept) setEditor(undefined);
      return false;
    } finally {
      writing.current = false;
      setBusy(false);
    }
  };

  const sourceFont = editor?.correctionFont;
  const style = (editor?.mark.bold ? 1 : 0) + (editor?.mark.italic ? 2 : 0);
  const fallback = !!editor?.mark.original && !!sourceFont?.refusals[style];
  const original = sourceFont?.refusals.some((reason) => reason === null)
    ? sourceFont.name : editor?.initial.original;

  return (
    <div ref={root} className="edit-text-layer" data-ready={targets && !locked ? index : undefined}
      onClick={open}
      onMouseDown={(e) => { if (e.target === e.currentTarget && activeEditor.current) e.preventDefault(); }}
      onMouseLeave={() => setHover(null)}
      onMouseMove={(e) => {
        if (locked || editor) return;
        const { pending, line } = hit(point(e));
        setHover(pending?.mark.rect ?? line?.rect ?? null);
      }}>
      {!locked && hover && <div className="edit-text-hover" style={rectStyle(hover, k)} />}
      {editor && <>
        <div className="edit-text-cover" style={{ ...rectStyle(editor.initial.rect, k), background: editor.background }} />
        <TextBoxEditor key={"id" in editor.source ? editor.source.id : editor.source.line.rect.y + ":" + editor.source.line.rect.x}
          mark={editor.mark} k={k} fallback={fallback} onDone={finish} toolbar={toolbar} reg={(f) => {
          activeEditor.current = f;
          const unregister = registerFlush(docId, async () => (await f()) !== false || !refused.current?.kept);
          return () => { unregister(); if (activeEditor.current === f) activeEditor.current = null; };
        }}
          correction={{
            background: editor.background, pageWidth: size.widthPt,
            baseline: "line" in editor.source ? editor.source.line.baseline : undefined, canvas: editor.canvas,
            locked: busy,
          }} />
        {toolbarSlot && createPortal(
          <div className="edit-text-toolbar" ref={toolbar} inert={busy}
            onKeyDown={(e) => {
              if (e.key !== "Escape") return;
              e.preventDefault();
              e.stopPropagation();
              void activeEditor.current?.();
            }}>
            <ObjectRow mark={editor.mark} original={original} fallback={fallback}
              custom={editor.mark.color} onChange={(patch) => setEditor({ ...editor, mark: {
                ...editor.mark, ...patch, font: patch.original ? sourceFont?.nearest ?? editor.initial.font : patch.font ?? editor.mark.font,
              } })}
              onDelete={() => void activeEditor.current?.("")} />
          </div>, toolbarSlot)}
      </>}
    </div>
  );
}
