import { open } from "@tauri-apps/plugin-dialog";
import { type MutableRefObject, useEffect, useMemo, useReducer, useRef, useState } from "react";
import { closeDocument, CoreError, openWorkspace, type PageBitmap, type PageSizePt, revealInFolder, type Settings, splitPdf } from "../api/core";
import { currentLang, t, type MessageKey } from "../i18n";
import { Icon } from "../icons/Icon";
import { Thumb } from "../organize/OrganizeSheet";
import type { NoticeOpts } from "../shell/NoticeBar";
import type { ResultInfo } from "../shell/ResultCard";
import { Sheet } from "../shell/Sheet";
import { LruCache } from "../viewer/cache";
import { PasswordCard } from "../viewer/PasswordCard";
import { limiter, THUMB_INFLIGHT } from "../viewer/queue";
import { THUMB_CACHE_BYTES } from "../viewer/thumbs";
import { errorMessage, openErrorMessage, joinPath, resolveOutputDir } from "./output";
import { RangeError } from "./RangeError";
import { parseRanges, partsToText, previewStem, splitEach, splitEvery, toggleCut } from "./ranges";

interface Props {
  settings: Settings;
  /** Pencere açıkken uygulamaya bırakılan PDF yolu buradan kaynak olur. */
  addRef: MutableRefObject<((paths: string[]) => void) | null>;
  /** Pencere başka sekmede bekliyor: görünmez, bırakma almaz; taslak korunur. */
  hidden: boolean;
  /** Bölme sürerken sekme kapatılamaz. */
  onBusy(busy: boolean): void;
  onClose(): void;
  onNotice(text: string, opts?: NoticeOpts): void;
  onResult(r: ResultInfo): void;
}

type Mode = "secili" | "her" | "aralik" | "n";
const MODES: Mode[] = ["secili", "her", "aralik", "n"];
const SHEET_W = 62, SHEET_H = 88; // --bs-sheet-w / --bs-sheet-h
const ERR = { kind: "error" } as const;
const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;
const fit = (w: number, h: number) => { const scale = Math.min(SHEET_W / w, SHEET_H / h); return { w: Math.round(w * scale), h: Math.round(h * scale), scale }; };
const asc = (a: number, b: number) => a - b;
const inField = (t: EventTarget | null) => t instanceof Element && !!t.closest("input, textarea, select, [contenteditable]");

/** Geri alınabilen durum: yöntem, seçim, aralık yazısı ve N. */
interface SState { mode: Mode; sel: Set<number>; text: string; nText: string }
interface Hist { cur: SState; past: SState[]; future: SState[]; last: string }
type HistAction = { t: "set"; patch: Partial<SState>; kind: string } | { t: "reset"; patch: Partial<SState> } | { t: "undo" } | { t: "redo" };
const HIST_LIMIT = 100;
function histReducer(h: Hist, a: HistAction): Hist {
  switch (a.t) {
    case "set": {
      const cur = { ...h.cur, ...a.patch };
      if (cur.mode === h.cur.mode && cur.text === h.cur.text && cur.nText === h.cur.nText && cur.sel.size === h.cur.sel.size && [...cur.sel].every((x) => h.cur.sel.has(x))) return h; // değişmeyen adım kaydedilmez
      if ((a.kind === "text" || a.kind === "n") && a.kind === h.last) return { ...h, cur }; // art arda yazma tek adım sayılır
      return { cur, past: [...h.past, h.cur].slice(-HIST_LIMIT), future: [], last: a.kind };
    }
    case "reset": return { cur: { ...h.cur, ...a.patch }, past: [], future: [], last: "" };
    case "undo": return h.past.length ? { cur: h.past[h.past.length - 1], past: h.past.slice(0, -1), future: [h.cur, ...h.future], last: "" } : h;
    case "redo": return h.future.length ? { cur: h.future[0], past: [...h.past, h.cur], future: h.future.slice(1), last: "" } : h;
  }
}

export function SplitSheet({ settings, addRef, hidden, onBusy, onClose, onNotice, onResult }: Props) {
  const [src, setSrc] = useState<{ path: string; pages: PageSizePt[] } | null>(null);
  const [lock, setLock] = useState<{ path: string; wrong: boolean } | null>(null);
  const [loading, setLoading] = useState(false);
  const [hist, dispatch] = useReducer(histReducer, { cur: { mode: "secili", sel: new Set<number>(), text: "", nText: "5" }, past: [], future: [], last: "" });
  const { mode, sel, text, nText } = hist.cur;
  const set = (patch: Partial<SState>, kind: string) => dispatch({ t: "set", patch, kind });
  const [dir, setDir] = useState<string | null>(null); // klasör düğmesiyle seçilen, yalnız bu seferlik çıktı klasörü
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const doc = useRef<number | null>(null);
  const gone = useRef(false);
  const loadSeq = useRef(0); // geç dönen eski açma sonucu yok sayılır
  const cache = useMemo(() => new LruCache<PageBitmap>(THUMB_CACHE_BYTES), []);
  const run = useMemo(() => limiter(THUMB_INFLIGHT), []);

  const release = () => {
    const id = doc.current;
    doc.current = null;
    if (id !== null) void closeDocument(id).catch(() => {});
  };
  useEffect(() => {
    gone.current = false;
    return () => { gone.current = true; loadSeq.current++; release(); };
  }, []);

  const load = async (path: string, pw?: string) => {
    const seq = ++loadSeq.current;
    setLoading(true);
    try {
      const d = await openWorkspace(path, pw);
      if (gone.current || seq !== loadSeq.current) { void closeDocument(d.docId).catch(() => {}); return; }
      release(); // önceki dosyanın çalışma alanı yenisi açılınca bırakılır
      doc.current = d.docId;
      cache.clear();
      setSrc({ path, pages: d.pages });
      dispatch({ t: "reset", patch: { sel: new Set(), text: "" } }); setLock(null);
    } catch (e) {
      if (gone.current || seq !== loadSeq.current) return;
      const code = e instanceof CoreError ? e.code : "internal";
      if (code === "needs_password" || code === "wrong_password") setLock({ path, wrong: code === "wrong_password" && pw !== undefined });
      else { setLock(null); onNotice(openErrorMessage(e), ERR); }
    } finally {
      if (seq === loadSeq.current) setLoading(false);
    }
  };
  useEffect(() => {
    if (hidden) return;
    addRef.current = (p) => { if (!busyRef.current && p[0]) void load(p[0]); };
    return () => { addRef.current = null; };
  }, [hidden]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => onBusy(busy), [busy]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => () => onBusy(false), []); // eslint-disable-line react-hooks/exhaustive-deps

  // Geri al / yinele: Ctrl+Z / Ctrl+Y (metin alanlarında tarayıcının kendi geri alması işler).
  const keys = useRef<(e: KeyboardEvent) => void>(() => {});
  keys.current = (e) => {
    if (hidden || busyRef.current || lock || loading || inField(e.target) || !e.ctrlKey || e.altKey || e.shiftKey) return;
    const k = e.key.toLowerCase();
    if (k === "z" || k === "y") { e.preventDefault(); dispatch({ t: k === "z" ? "undo" : "redo" }); }
  };
  useEffect(() => {
    const h = (e: KeyboardEvent) => keys.current(e);
    document.addEventListener("keydown", h);
    return () => document.removeEventListener("keydown", h);
  }, []);

  const pickFile = async () => {
    try {
      const r = await open({ multiple: false, filters: [{ name: t("dialog.pdfFilter"), extensions: ["pdf"] }] });
      if (typeof r === "string") void load(r);
    } catch { onNotice(t("error.internal"), ERR); }
  };
  const pickDir = async () => {
    try {
      const r = await open({ directory: true, defaultPath: dir ?? undefined });
      if (typeof r === "string") setDir(r);
    } catch { onNotice(t("error.internal"), ERR); }
  };

  const count = src?.pages.length ?? 0;
  const name = src ? baseName(src.path) : "";
  const base = name.replace(/\.pdf$/i, "");
  const range = src && mode === "aralik" ? parseRanges(text, count) : null;
  const nNum = /^\d+$/.test(nText.trim()) ? Number(nText) : 0;
  const parts: number[][] | null = !src ? null
    : mode === "secili" ? (sel.size ? [[...sel].sort(asc)] : [])
    : mode === "her" ? splitEach(count)
    : mode === "n" ? (nNum >= 1 ? splitEvery(nNum, count) : null)
    : range?.ok ? range.parts : null;
  // Gruplar ve işaretler yalnız geçerli parçalardan çizilir (geçersiz ya da boş yazıda hiçbiri).
  const view = mode === "secili" ? [] : parts ?? [];
  const groupOf = new Map<number, number>();
  view.forEach((p, i) => p.forEach((pg) => groupOf.set(pg, i)));
  const starts = new Set(view.map((p) => p[0]));
  const cuts = new Set(view.map((p) => p[p.length - 1]).filter((e) => e < count - 1 && starts.has(e + 1)));
  // Bir işaret yalnız bir parçanın içinde ya da p'de biten parça ile p+1'de başlayan arasında işler; yazı boşken her yer işler.
  const canCut = (p: number) => {
    if (!text.trim()) return true;
    const gi = groupOf.get(p);
    return gi !== undefined && (view[gi][view[gi].length - 1] !== p || starts.has(p + 1));
  };
  const canRun = !!src && !loading && !lock && !busy && !!parts && parts.length > 0;

  const toggleMarker = (p: number) => {
    const cur = !text.trim() ? [Array.from({ length: count }, (_, i) => i)] : range?.ok ? range.parts : null;
    if (cur) set({ text: partsToText(toggleCut(cur, p)) }, "marker");
  };
  const toggleSel = (p: number) => { const n = new Set(sel); if (!n.delete(p)) n.add(p); set({ sel: n }, "sel"); };

  const finish = () => { release(); onClose(); };
  const close = () => { if (!busyRef.current) finish(); };
  const go = async () => {
    if (busyRef.current || !canRun || !src) return;
    busyRef.current = true;
    setBusy(true);
    try {
      const target = dir ?? await resolveOutputDir(settings, src.path);
      if (!target) return;
      const r = await splitPdf(doc.current!, parts!, target);
      if (r.failedAt === null) {
        onResult({ kind: "split", dir: target, files: r.written, warnings: r.warnings });
        busyRef.current = false;
        finish();
      } else {
        const error = errorMessage(new CoreError((r.error ?? "internal") as CoreError["code"]));
        const reveal = r.written.length > 0 ? { label: t("organize.revealFolder"), run: () => void revealInFolder(joinPath(target, r.written[0])).catch(() => onNotice(t("error.internal"), ERR)) } : undefined;
        onNotice(t("split.partial", { count: r.written.length, k: r.failedAt + 1, error }), { kind: "error", action: reveal });
      }
    } catch (e) {
      onNotice(errorMessage(e), ERR);
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  const names = (view_: number[][]) => view_.map((p) => `${previewStem(base, p.map((x) => x + 1), currentLang())}.pdf`);
  let previewHead: string, previewNames = "";
  if (mode === "secili") {
    previewHead = sel.size ? t("split.previewCount", { count: 1 }) : t("split.previewNone");
    if (sel.size) previewNames = names([[...sel]])[0];
  } else if (!parts || parts.length === 0) {
    previewHead = t("split.previewNeedRange");
  } else {
    const ns = names(parts);
    previewHead = t("split.previewCount", { count: ns.length });
    previewNames = ns.length <= 3 ? ns.join(", ") : `${ns[0]} … ${ns[ns.length - 1]}`;
  }
  const sumPart = !src ? null : mode === "secili" ? t("split.sumSelected", { count: sel.size })
    : mode === "aralik" ? t("split.sumRanges", { count: parts?.length ?? 0 }) : t("split.sumFiles", { count: parts?.length ?? 0 });

  const modeHint = (m: Mode) => t(`split.mode.${m}Hint` as MessageKey);
  const field = () => {
    if (mode === "secili") return (
      <>
        <span className="bs-hint"><strong>{t("split.selectedCount", { count: sel.size })}</strong> · {t("split.selectHow")}</span>
        <span className="bs-quiets">
          <button type="button" className="quiet" disabled={busy} onClick={() => set({ sel: new Set(Array.from({ length: count }, (_, i) => i)) }, "sel")}>{t("split.selectAll")}</button>
          <button type="button" className="quiet" disabled={busy} onClick={() => set({ sel: new Set() }, "sel")}>{t("split.clear")}</button>
        </span>
      </>
    );
    if (mode === "her") return <span className="bs-hint"><strong>{t("split.sumFiles", { count })}</strong> · {t("split.eachHow")}</span>;
    if (mode === "aralik") {
      const bad = range && !range.ok && range.error !== "empty" ? range : null;
      return (
        <>
          <label className={`field bs-field${bad ? " is-err" : ""}`}>
            <span className="bb-flbl">{t("split.rangesLabel")}</span>
            <input value={text} placeholder={t("split.rangesPlaceholder")} spellCheck={false} aria-label={t("split.rangesAria")} aria-invalid={!!bad} disabled={busy} onChange={(e) => set({ text: e.target.value }, "text")} />
          </label>
          {bad ? (
            <RangeError problem={bad} pageCount={count} />
          ) : <span className="bs-hint">{t("split.rangesHow")} <Icon name="scissors" /></span>}
        </>
      );
    }
    return (
      <>
        <label className="field bs-field is-num">
          <span className="bb-flbl">{t("split.everyA")}</span>
          <input type="number" min={1} max={count} value={nText} aria-label={t("split.everyAria")} disabled={busy} onChange={(e) => set({ nText: e.target.value }, "n")} />
          <span className="bb-flbl">{t("split.everyB")}</span>
        </label>
        {parts && <span className="bs-hint">{t("split.cutPoints", { count: parts.length - 1 })}</span>}
      </>
    );
  };

  return (
    <Sheet
      title={t("split.title")}
      summary={src && <>{t("split.summary", { name, pages: count })} · <strong>{sumPart}</strong></>}
      note={t("split.note")}
      hidden={hidden}
      headerRight={<>
        <button type="button" className="btn sec" disabled={busy || loading} onClick={() => void pickFile()}><Icon name="swap" />{t(src ? "split.change" : "split.pick")}</button>
        <div className="org-vsep" />
        <button type="button" className="ib" aria-label={t("organize.undo")} title={t("organize.undo")} disabled={busy || hist.past.length === 0} onClick={() => dispatch({ t: "undo" })}><Icon name="undo" /></button>
        <button type="button" className="ib" aria-label={t("organize.redo")} title={t("organize.redo")} disabled={busy || hist.future.length === 0} onClick={() => dispatch({ t: "redo" })}><Icon name="redo" /></button>
      </>}
      footerLeft={<button type="button" className="ib" aria-label={t("split.folder")} title={dir ?? t("split.folder")} disabled={busy} onClick={() => void pickDir()}><Icon name="folder" /></button>}
      footerRight={<>
        <button type="button" className="btn sec" disabled={busy} onClick={close}>{t("common.cancel")}</button>
        <button type="button" className="btn primary" disabled={!canRun} onClick={() => void go()}>{t("split.run")}</button>
      </>}
      overlay={lock && <PasswordCard fileName={baseName(lock.path)} wrong={lock.wrong} onSubmit={(pw) => void load(lock.path, pw)} onCancel={() => setLock(null)} />}
      onClose={busy ? () => {} : lock ? () => setLock(null) : close}
    >
      {!src ? (
        <button type="button" className="drop bb-empty is-click" aria-busy={loading} disabled={busy || loading} onClick={() => void pickFile()}>
          <span className="dico"><Icon name="upload" /></span>
          <span className="dt">{t("split.emptyTitle")}</span>{" "}
          <span className="bb-flbl">{t("split.emptyHint")}</span>
          <span className="btn sec" aria-hidden="true"><Icon name="filePlus" />{t("drop.choose")}</span>
        </button>
      ) : (
        <div className="bs-split">
          <aside className="bs-side">
            <div className="bs-modes" role="radiogroup" aria-label={t("split.modes")}>
              {MODES.map((m) => (
                <button key={m} type="button" className="bs-mode" role="radio" aria-checked={m === mode} disabled={busy} onClick={() => set({ mode: m }, "mode")}>
                  <span className="bs-radio" aria-hidden="true" />
                  <span className="bs-mode-t"><b>{t(`split.mode.${m}` as MessageKey)}</b><small>{modeHint(m)}</small></span>
                </button>
              ))}
            </div>
            <div className="bs-fld">{field()}</div>
            <div className="bs-prev" role="status"><Icon name="doc" /><strong>{previewHead}</strong>{previewNames && <span className="bs-prev-names" title={previewNames}>{previewNames}</span>}</div>
          </aside>
          <div className="org-mbody">
            <div className="bs-grid" key={doc.current ?? 0} role={mode === "secili" ? "listbox" : "group"} aria-label={t("split.pages", { name })} aria-multiselectable={mode === "secili" || undefined}>
              {src.pages.map((size, p) => {
                const isSel = mode === "secili" && sel.has(p), gi = groupOf.get(p);
                const first = gi !== undefined && view[gi][0] === p && (mode === "aralik" || mode === "n");
                const f = fit(size.widthPt, size.heightPt);
                const cut = cuts.has(p), live = mode === "aralik";
                return (
                  <div className="bs-cell" key={p}>
                    <div
                      className={`org-card bs-pg${isSel ? " is-selected" : ""}${gi !== undefined && mode !== "secili" ? ` bs-g${gi % 2}` : ""}`}
                      role={mode === "secili" ? "option" : undefined} aria-selected={mode === "secili" ? isSel : undefined} aria-label={mode === "secili" ? t("split.page", { n: p + 1 }) : undefined}
                      tabIndex={mode === "secili" ? 0 : undefined}
                      onClick={mode === "secili" && !busy ? () => toggleSel(p) : undefined}
                      onKeyDown={mode === "secili" ? (e) => { if ((e.key === " " || e.key === "Enter") && !busy) { e.preventDefault(); toggleSel(p); } } : undefined}
                    >
                      <div className="bs-stage">
                        {isSel && <span className="org-chk" aria-hidden="true"><Icon name="check" /></span>}
                        <Thumb docId={doc.current ?? 0} page={{ source: 0, page: p, rotation: 0 }} w={f.w} h={f.h} scale={f.scale} cache={cache} run={run} />
                      </div>
                      <div className="org-meta"><span className="org-num">{p + 1}</span>{first && <span className="org-tag">{t("split.tag", { n: gi! + 1 })}</span>}</div>
                    </div>
                    {p < count - 1 && (live ? (
                      <button type="button" className={`bs-gap is-live${cut ? " is-cut" : ""}`} disabled={busy || !canCut(p)} aria-pressed={cut} aria-label={t("split.gap", { p: p + 1 })} title={canCut(p) ? t(cut ? "split.gapRemove" : "split.gapAdd") : undefined} onClick={() => toggleMarker(p)}>
                        {cut && <span className="bs-cut-ic"><Icon name="scissors" /></span>}
                      </button>
                    ) : (
                      <div className={`bs-gap${cut ? " is-cut" : ""}${mode === "her" ? " is-fine" : ""}`} aria-hidden="true">
                        {cut && mode === "n" && <span className="bs-cut-ic"><Icon name="scissors" /></span>}
                      </div>
                    ))}
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      )}
    </Sheet>
  );
}
