import { defaultKeymap, history, historyField, historyKeymap, redo, redoDepth, undo, undoDepth } from "@codemirror/commands";
import { markdownKeymap, markdownLanguage } from "@codemirror/lang-markdown";
import { Annotation, EditorState, Prec, Transaction } from "@codemirror/state";
import { drawSelection, EditorView, highlightActiveLine, keymap } from "@codemirror/view";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { t } from "../i18n";
import type { Tab } from "../tabs/tabs";
import { cmTheme } from "./cmTheme";
import { FormatToolbar } from "./FormatToolbar";
import { findInText } from "./mdFind";
import { insertLink, toggleBold, toggleItalic, type FormatCmd } from "./formatBar";
import { saveEditor, takeEditor } from "./editorMemo";
import "./md.css";
import { MdReader } from "./MdReader";

export interface MdEditorApi {
  undo(): void; redo(): void; canUndo(): boolean; canRedo(): boolean;
  /** `q`'yu (büyük/küçük harf duyarsız, ı/İ/I/i eşit; `keep`: seçili eşleşmede kal) imleçten sonraki (dir 1) ya da önceki (dir -1) eşleşmeye taşır; `current` 1'den başlar, eşleşme yoksa 0. */
  find(q: string, dir: 1 | -1, keep?: boolean): { current: number; total: number };
  /** Seçimi oynatmadan sayaç: `current` seçili eşleşme ya da imleçten sonraki ilk eşleşme (1'den), eşleşme yoksa 0. */
  count(q: string): { current: number; total: number };
  focus(): void;
}
export interface MdHistory { canUndo: boolean; canRedo: boolean }

const external = Annotation.define<boolean>(); // dışarıdan (sekme durumundan) gelen değişiklik: geri dönüş olarak bildirilmez, geçmişe girmez
const px = (n: number, k: number) => `${Math.round(n * k)}px`;
const PREVIEW_DELAY = 150;
/** Yapıştırma/bırakma: CRLF ve tek CR belge ayırıcısı LF olur (yoksa satır sonunda başıboş CR kalır, kayıtta CR CR LF olur). */
export const normalizeEol = (s: string): string => s.replace(/\r\n?/g, "\n");

/** Kod bloğu çitleri dışında, imleç satırına kadar (dahil) kaç başlık var: önizlemede kaydırılacak başlığın sırası + 1. */
function headingsUpTo(state: EditorState): number {
  const upto = state.doc.lineAt(state.selection.main.head).number;
  let n = 0, fence = false;
  for (const l of state.doc.iterLines(1, upto + 1)) {
    if (/^ {0,3}(```|~~~)/.test(l)) fence = !fence;
    else if (!fence && /^ {0,3}#{1,6}(\s|$)/.test(l)) n++;
  }
  return n;
}

export function MdEditor({ tab, onChange, apiRef, onHistoryChange, onOpenLink, query, onFind }: {
  tab: Pick<Tab, "id" | "path" | "md" | "editRev">; onChange(text: string, prevText: string): void; apiRef?: { current: MdEditorApi | null };
  onHistoryChange?(h: MdHistory): void; onOpenLink(path: string): void;
  /** Arama sorgusu (boşsa arama yok): değişince ilk eşleşme seçilir ve sonuç `onFind` ile bildirilir. */
  query?: string; onFind?(r: { current: number; total: number }): void;
}) {
  const md = tab.md!;
  const cm = useRef<HTMLDivElement>(null);
  const split = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const seenRev = useRef(tab.editRev); // sekmenin düzenleme sayacı: mdEdited her yazımda artırır; artmadan değişen metin dışarıdan gelmiştir
  const cb = useRef({ onChange, onHistoryChange, onFind });
  cb.current = { onChange, onHistoryChange, onFind };
  const qRef = useRef(query);
  qRef.current = query;
  const lastText = useRef(md.text); // belgenin son bilinen tam metni: her değişiklikte (dışarıdan gelen dahil) yenilenir, prevText tam doğru olur
  const hist = useRef<MdHistory>({ canUndo: false, canRedo: false });
  const [focusHeading, setFocusHeading] = useState<number | null>(null);

  useEffect(() => {
    const host = cm.current!;
    let timer: ReturnType<typeof setTimeout> | undefined, api: MdEditorApi, dirty = false; // dirty: gecikme içinde belge değişti, sayaç yenilenecek
    const run = (cmd: FormatCmd) => (v: EditorView) => { v.dispatch(cmd(v.state), { scrollIntoView: true, userEvent: "input.format" }); return true; };
    const extensions = [
      keymap.of([{ key: "Mod-b", run: run(toggleBold) }, { key: "Mod-i", run: run(toggleItalic) }, { key: "Mod-k", run: run(insertLink) }, ...historyKeymap, ...defaultKeymap]),
      history(), markdownLanguage, Prec.high(keymap.of(markdownKeymap)), EditorState.lineSeparator.of("\n"), EditorView.clipboardInputFilter.of(normalizeEol), drawSelection(), highlightActiveLine(), EditorView.lineWrapping, cmTheme,
      EditorView.contentAttributes.of({ "aria-label": t("md.editorLabel"), spellcheck: "false" }),
      EditorView.updateListener.of((u) => {
        if (u.docChanged) {
          const prev = lastText.current, now = u.state.doc.toString();
          lastText.current = now;
          if (!u.transactions.some((tr) => tr.annotation(external))) cb.current.onChange(now, prev);
        }
        const h = { canUndo: undoDepth(u.state) > 0, canRedo: redoDepth(u.state) > 0 };
        if (h.canUndo !== hist.current.canUndo || h.canRedo !== hist.current.canRedo) { hist.current = h; cb.current.onHistoryChange?.(h); }
        if (u.docChanged || u.selectionSet) { if (u.docChanged) dirty = true; clearTimeout(timer); timer = setTimeout(() => {
          setFocusHeading(() => { const c = headingsUpTo(v.state) - 1; return c < 0 ? null : c; });
          const d = dirty; dirty = false;
          if (d && qRef.current?.trim()) cb.current.onFind?.(api.count(qRef.current)); // yazım sonrası sayaç aynı gecikmeyle yenilenir
        }, PREVIEW_DELAY); }
      }),
    ];
    // Okuma moduna geçip dönünce geçmiş, seçim ve kaydırma geri gelir (metin değişmediyse).
    const saved = takeEditor(tab.id);
    const restored = saved && saved.json.doc === md.text ? (() => { try { return EditorState.fromJSON(saved.json, { extensions }, { history: historyField }); } catch { return null; } })() : null;
    const v = new EditorView({ parent: host, state: restored ?? EditorState.create({ doc: md.text, extensions }) });
    if (restored && saved) v.scrollDOM.scrollTop = saved.top;
    view.current = v;
    lastText.current = v.state.doc.toString(); // geri yükleme yalnız metin eşleşirse olur; yine de görünümün gerçek metni esas alınır
    const h0 = { canUndo: undoDepth(v.state) > 0, canRedo: redoDepth(v.state) > 0 }; // geri yüklenen geçmiş başlık çubuğuna bildirilir
    if (h0.canUndo || h0.canRedo) { hist.current = h0; cb.current.onHistoryChange?.(h0); }
    v.focus();
    api = {
      undo: () => { undo(v); v.focus(); },
      redo: () => { redo(v); v.focus(); },
      canUndo: () => undoDepth(v.state) > 0,
      canRedo: () => redoDepth(v.state) > 0,
      focus: () => v.focus(),
      find: (q, dir, keep = false) => {
        const hits = findInText(v.state.doc.toString(), q);
        if (!hits.length) return { current: 0, total: 0 };
        const sel = v.state.selection.main;
        let i = dir === 1 ? hits.findIndex((h) => h.from >= (keep ? sel.from : sel.to)) : hits.map((h) => h.to <= sel.from).lastIndexOf(true);
        if (i < 0) i = dir === 1 ? 0 : hits.length - 1;
        v.dispatch({ selection: { anchor: hits[i].from, head: hits[i].to }, scrollIntoView: true });
        return { current: i + 1, total: hits.length };
      },
      count: (q) => {
        const hits = findInText(v.state.doc.toString(), q);
        if (!hits.length) return { current: 0, total: 0 };
        const from = v.state.selection.main.from, i = hits.findIndex((h) => h.from >= from);
        return { current: (i < 0 ? 0 : i) + 1, total: hits.length };
      },
    };
    if (apiRef) apiRef.current = api;
    return () => {
      clearTimeout(timer);
      if (apiRef?.current && view.current === v) apiRef.current = null;
      saveEditor(tab.id, { json: v.state.toJSON({ history: historyField }) as { doc: string }, top: v.scrollDOM.scrollTop });
      v.destroy(); view.current = null;
      if (hist.current.canUndo || hist.current.canRedo) cb.current.onHistoryChange?.({ canUndo: false, canRedo: false });
      hist.current = { canUndo: false, canRedo: false };
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Metin sayaç artmadan değiştiyse (yeniden yükleme, kurtarma) dışarıdan gelmiştir: ortak baş/son korunarak yazılır, geçmişe girmez, imleç kayar.
  useEffect(() => {
    const v = view.current, own = seenRev.current !== tab.editRev;
    seenRev.current = tab.editRev;
    if (!v || own) return;
    const old = v.state.doc.toString(), nw = md.text;
    if (old === nw) return;
    let a = 0; while (a < old.length && a < nw.length && old[a] === nw[a]) a++;
    let b = 0; while (b < old.length - a && b < nw.length - a && old[old.length - 1 - b] === nw[nw.length - 1 - b]) b++;
    v.dispatch({ changes: { from: a, to: old.length - b, insert: nw.slice(a, nw.length - b) }, annotations: [external.of(true), Transaction.addToHistory.of(false)] });
  }, [md.text, tab.editRev]);

  // Sorgu değişince (ya da düzenleme görünümüne girince) ilk eşleşme seçilir; sayaç üst bileşene bildirilir.
  useEffect(() => {
    if (query !== undefined) cb.current.onFind?.(apiRef?.current?.find(query, 1, true) ?? { current: 0, total: 0 });
  }, [query, apiRef]);

  // Tam piksel: iki yarı eşit; tek sayıda kalan piksel önizlemeye gider (1fr kesirli çıkabilir).
  useLayoutEffect(() => {
    const el = split.current;
    if (!el) return;
    const fit = () => el.style.setProperty("--md-ed-w", `${Math.floor((el.clientWidth - 1) / 2)}px`);
    fit();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(fit);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const k = md.fontScale;
  const apply = (cmd: FormatCmd) => { const v = view.current; if (v) { v.dispatch(cmd(v.state), { scrollIntoView: true, userEvent: "input.format" }); v.focus(); } };
  return (
    <div className="md-split" ref={split} style={{ "--cm-fs": px(13, k), "--cm-lh": px(22, k) } as React.CSSProperties}>
      <section className="md-editor-pane" aria-label={t("md.editorLabel")}>
        <FormatToolbar onRun={apply} />
        <div className="md-cm" ref={cm} />
      </section>
      <div className="md-split-sep" />
      <section className="md-preview-pane" aria-label={t("md.previewLabel")}>
        <MdReader tab={tab} onOpenLink={onOpenLink} preview focusHeading={focusHeading} />
      </section>
    </div>
  );
}
