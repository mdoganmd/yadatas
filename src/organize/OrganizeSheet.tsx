import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useMemo, useReducer, useRef, useState } from "react";
import { addSource, applyPages, CoreError, type DocInfo, extractPages, type PageBitmap, type PageRef, type PageSizePt, renderRef, type Settings, type SourceInfo } from "../api/core";
import { t, type MessageKey } from "../i18n";
import { Icon } from "../icons/Icon";
import type { NoticeOpts } from "../shell/NoticeBar";
import type { ResultInfo } from "../shell/ResultCard";
import { Sheet } from "../shell/Sheet";
import { usePointerReorder } from "../shell/usePointerReorder";
import { errorMessage, openErrorMessage, resolveOutputDir } from "../tools/output";
import { baseKey, LruCache, pageKey } from "../viewer/cache";
import { withEdit } from "../viewer/editEpoch";
import { PasswordCard } from "../viewer/PasswordCard";
import { limiter, THUMB_INFLIGHT } from "../viewer/queue";
import { THUMB_CACHE_BYTES } from "../viewer/thumbs";
import { PagePickDialog } from "./PagePickDialog";
import { draftReducer, newDraft, ORG_SHEET_H, ORG_SHEET_W, refKey, refsFromKeys } from "./organize";

interface Props {
  doc: DocInfo;
  sourcePath: string | null;
  settings: Settings;
  hidden: boolean; // başka sekmede bekler: görünmez, kısayol almaz; taslak korunur
  notified: Set<string>; // belge başına bir kez gösterilen uyarılar (App'in kümesi)
  onApplied(doc: DocInfo): void;
  onBusy?(busy: boolean): void; // "yeni PDF olarak çıkar" dosya yazarken
  onClose(): void;
  onNotice(text: string, opts?: NoticeOpts): void;
  onResult(r: ResultInfo): void;
}

const inField = (t: EventTarget | null) => t instanceof Element && !!t.closest("input, textarea, select, [contenteditable]");
const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;
// Klavyeyle taşıma (sürüklemenin karşılığı): dönen değer, taşımadan önceki listede eklenecek konumdur.
const MOVES: Record<string, (first: number, last: number, n: number) => number> = {
  ArrowLeft: (first) => first - 1, ArrowRight: (_f, last) => last + 2, Home: () => 0, End: (_f, _l, n) => n,
};
const turned = (r: PageRef) => r.rotation % 180 !== 0;

/** Sayfayı kart kutusuna (dikey ya da yatay) sığdırır. */
export function fit(w: number, h: number, boxW = ORG_SHEET_W, boxH = ORG_SHEET_H) {
  const [bw, bh] = w >= h ? [boxH, boxW] : [boxW, boxH];
  const scale = Math.min(bw / w, bh / h);
  return { w: Math.round(w * scale), h: Math.round(h * scale), scale };
}

interface ThumbProps { docId: number; page: PageRef; renderKey?: string; w: number; h: number; scale: number; cache: LruCache<PageBitmap>; run: ReturnType<typeof limiter>; children?: React.ReactNode }
const NEAR_MARGIN = "600px 0px"; // görünür alanın bu kadar altı/üstü de çizilir
// Küçük resim sayfa içeriğine (kaynak:sayfa:dönüş) bağlıdır: sıra değişince yeniden çizilmez.
// Görünür alanın yakınında olmayan kart tuval taşımaz ve çizim istemez (yer tutucu kalır); önbellek (LRU) korunur.
export function Thumb({ docId, page, renderKey, w, h, scale, cache, run, children }: ThumbProps) {
  const box = useRef<HTMLDivElement>(null);
  const ref = useRef<HTMLCanvasElement>(null);
  const [, bump] = useState(0);
  const [near, setNear] = useState(typeof IntersectionObserver === "undefined"); // IO yoksa (jsdom) hepsi yakın sayılır
  useEffect(() => {
    const el = box.current;
    if (!el || typeof IntersectionObserver === "undefined") return;
    const io = new IntersectionObserver((es) => { const e = es[es.length - 1]; if (e) setNear(e.isIntersecting); }, { root: el.closest(".org-mbody, .pk-body"), rootMargin: NEAR_MARGIN });
    io.observe(el);
    return () => io.disconnect();
  }, []);
  const px = scale * (window.devicePixelRatio || 1), key = pageKey(docId, renderKey ? `${refKey(page)}:${renderKey}` : refKey(page), px);
  const bmp = near ? cache.get(key) ?? null : null;
  useEffect(() => {
    if (!near || cache.has(key)) return;
    let stop = false;
    void run([0], async () => {
      try {
        const b = await renderRef(docId, page, px);
        cache.set(key, b, b.width * b.height * 4);
        if (!stop) bump((v) => v + 1);
      } catch { /* küçük resmin yeri beyaz kalır */ }
    }, () => stop);
    return () => { stop = true; };
  }, [key, near]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    const c = ref.current, ctx = c?.getContext("2d");
    if (!bmp || !c || !ctx) return; // jsdom: tuval yok
    c.width = bmp.width;
    c.height = bmp.height;
    ctx.putImageData(bmp.data, 0, 0);
  }, [bmp]);
  return <div ref={box} className="org-sheet" style={{ width: w, height: h }}>{near && <canvas ref={ref} />}{children}</div>;
}

const ERR = { kind: "error" } as const;
export function OrganizeSheet({ doc, sourcePath, settings, hidden, notified, onApplied, onBusy, onClose, onNotice, onResult }: Props) {
  const [draft, dispatch] = useReducer(draftReducer, doc, (info) =>
    newDraft(refsFromKeys(info.keys).map((page, i) => ({ ...page, uid: info.pageUids?.[i] }))));
  const renderKeys = useMemo(() => new Map(doc.pageUids?.map((uid, i) => [uid, doc.renderKeys[i]])), [doc.pageUids, doc.renderKeys]);
  const draftRef = useRef(draft);
  draftRef.current = draft;
  // Kaynak sayfa boyutları (dönüşsüz): açık belgeninkiler anahtarlardan, eklenen dosyalarınki addSource'tan.
  const sizes = useRef<Map<string, PageSizePt> | null>(null);
  if (!sizes.current) {
    sizes.current = new Map();
    refsFromKeys(doc.keys).forEach((r, i) => {
      const p = doc.pages[i];
      sizes.current!.set(`${r.source}:${r.page}`, turned(r) ? { widthPt: p.heightPt, heightPt: p.widthPt } : p);
    });
  }
  const cache = useMemo(() => new LruCache<PageBitmap>(THUMB_CACHE_BYTES), []);
  const run = useMemo(() => limiter(THUMB_INFLIGHT), []);
  const [busy, setBusy] = useState(false);
  const working = useRef(false);
  const [pw, setPw] = useState<{ path: string; wrong: boolean } | null>(null);
  const [pick, setPick] = useState<SourceInfo | null>(null); // eklenecek dosyanın sayfa seçme penceresi
  const n = draft.pages.length, sel = draft.selected.size;
  const selectedRefs = () => [...draft.selected].sort((a, b) => a - b).map((i) => draft.pages[i]);

  const remove = () => {
    if (sel === 0) return;
    if (sel >= n) onNotice(t("organize.cannotDeleteAll"));
    else dispatch({ type: "delete" });
  };

  const guarded = async (job: () => Promise<void>) => {
    if (working.current) return;
    working.current = true;
    try { await job(); } finally { working.current = false; }
  };

  const apply = () => guarded(async () => {
    const unchanged = n === doc.keys.length && draft.pages.every((p, i) => refKey(p) === baseKey(doc.keys[i]) && p.uid === doc.pageUids?.[i]);
    if (unchanged) { onClose(); return; }
    setBusy(true);
    try {
      const d = await withEdit(doc.docId, () => doc.pageUids ? applyPages(doc.docId, draft.pages, true) : applyPages(doc.docId, draft.pages));
      onApplied(d);
      const k = `${doc.docId}:signedApply`;
      if (doc.signed && !notified.has(k)) { notified.add(k); onNotice(t("notice.signedApply")); }
      onClose();
    } catch (e) {
      setBusy(false);
      onNotice(errorMessage(e), ERR);
    }
  });

  const extract = () => guarded(async () => {
    if (sel === 0) return;
    let writing = false;
    try {
      const dir = await resolveOutputDir(settings, sourcePath);
      if (!dir) return;
      writing = true; onBusy?.(true); // pencere yalnız yazarken kapanmayı bekletir, klasör sorusunda değil
      const r = await extractPages(doc.docId, selectedRefs(), dir);
      onResult({ kind: "extract", dir, files: [r.fileName], warnings: r.warnings });
    } catch (e) {
      onNotice(errorMessage(e), ERR);
    } finally { if (writing) onBusy?.(false); }
  });

  const insertFrom = (path: string, password?: string) => guarded(() => addFrom(path, password));
  const addFrom = async (path: string, password?: string) => {
    try {
      const s = await addSource(doc.docId, path, password);
      s.pages.forEach((p, i) => sizes.current!.set(`${s.source}:${i}`, p));
      setPw(null);
      setPick(s);
    } catch (e) {
      const code = e instanceof CoreError ? e.code : "internal";
      if (code === "needs_password" || code === "wrong_password") setPw({ path, wrong: code === "wrong_password" && password !== undefined });
      else { setPw(null); onNotice(openErrorMessage(e), ERR); }
    }
  };
  const addPicked = (pages: number[]) => {
    if (!pick) return;
    const cur = draftRef.current;
    const at = cur.selected.size ? Math.max(...cur.selected) + 1 : cur.pages.length;
    dispatch({ type: "insert", at, pages: pages.map((page) => ({ source: pick.source, page, rotation: 0 })) });
    setPick(null);
  };
  const pickFile = () => guarded(async () => {
    try {
      const path = await open({ multiple: false, filters: [{ name: t("dialog.pdfFilter"), extensions: ["pdf"] }] });
      if (typeof path === "string") await addFrom(path);
    } catch { onNotice(t("error.internal"), ERR); }
  });

  // Pencere açıkken kısayollar taslağa gider (App'in genel kısayolları bu sırada kapalıdır).
  const keys = useRef<(e: KeyboardEvent) => void>(() => {});
  keys.current = (e) => {
    if (hidden || pw || pick || busy || inField(e.target) || (e.target instanceof Element && e.target.closest(".dlg-scrim"))) return; // uygulanırken ve üstte sonuç kartı varken taslak değişmez
    const k = e.key.toLowerCase();
    if (e.key === "Delete") { e.preventDefault(); remove(); }
    else if (e.ctrlKey && !e.altKey && !e.shiftKey && k === "a") { e.preventDefault(); dispatch({ type: "selectAll" }); }
    else if (e.ctrlKey && !e.altKey && !e.shiftKey && MOVES[e.key]) {
      e.preventDefault();
      const cur = draftRef.current, idx = [...cur.selected].sort((a, b) => a - b);
      if (idx.length) dispatch({ type: "move", from: idx, to: MOVES[e.key](idx[0], idx[idx.length - 1], cur.pages.length) });
    }
    else if (e.ctrlKey && !e.altKey && !e.shiftKey && (k === "z" || k === "y")) { e.preventDefault(); dispatch({ type: k === "z" ? "undo" : "redo" }); }
  };
  useEffect(() => {
    const h = (e: KeyboardEvent) => keys.current(e);
    document.addEventListener("keydown", h);
    return () => document.removeEventListener("keydown", h);
  }, []);

  const from = useRef<number[]>([]); // sürüklenen sayfalar: basılan kart seçiliyse tüm seçim, değilse yalnız o
  const { dragging, dropAt, bind } = usePointerReorder({
    enabled: !busy, list: draft.pages, cardSel: ".org-card",
    onStart: (i) => {
      const cur = draftRef.current;
      from.current = cur.selected.has(i) ? [...cur.selected].sort((a, b) => a - b) : [i];
      if (!cur.selected.has(i)) dispatch({ type: "select", index: i, mode: "single" });
    },
    onDrop: (_i, at) => dispatch({ type: "move", from: from.current, to: at }),
    clean: (g) => { g.classList.remove("is-selected"); g.removeAttribute("aria-selected"); g.querySelector(".org-chk")?.remove(); },
  });
  const seen = new Map<string, number>();

  const tbtn = (icon: "rotateLeft" | "rotateRight" | "extract" | "trash" | "filePlus", label: MessageKey, onClick: () => void, o: { disabled?: boolean; danger?: boolean } = {}) => (
    <button type="button" className={`org-tbtn${o.danger ? " is-danger" : ""}`} disabled={o.disabled} onClick={onClick}><Icon name={icon} /><span>{t(label)}</span></button>
  );

  return (<>
    <Sheet
      title={t("organize.title")}
      hidden={hidden}
      summary={<>{t("organize.pages", { count: n })}{sel > 0 && <> · <strong>{t("organize.selected", { count: sel })}</strong></>}</>}
      note={t("organize.draftNote")}
      headerRight={<>
        {tbtn("filePlus", "organize.insert", () => void pickFile())}
        <div className="org-vsep" />
        <button type="button" className="ib" aria-label={t("organize.undo")} title={t("organize.undo")} disabled={draft.past.length === 0} onClick={() => dispatch({ type: "undo" })}><Icon name="undo" /></button>
        <button type="button" className="ib" aria-label={t("organize.redo")} title={t("organize.redo")} disabled={draft.future.length === 0} onClick={() => dispatch({ type: "redo" })}><Icon name="redo" /></button>
      </>}
      footerLeft={<>
        {tbtn("rotateLeft", "organize.rotateLeft", () => dispatch({ type: "rotate", dir: -1 }), { disabled: sel === 0 })}
        {tbtn("rotateRight", "organize.rotateRight", () => dispatch({ type: "rotate", dir: 1 }), { disabled: sel === 0 })}
        {tbtn("extract", "organize.extract", () => void extract(), { disabled: sel === 0 })}
        {tbtn("trash", "organize.delete", remove, { disabled: sel === 0, danger: true })}
      </>}
      footerRight={<>
        <button type="button" className="btn sec" disabled={busy} onClick={onClose}>{t("common.cancel")}</button>
        <button type="button" className="btn primary" disabled={busy} onClick={() => void apply()}>{t("organize.apply")}</button>
      </>}
      overlay={pw && <PasswordCard fileName={baseName(pw.path)} wrong={pw.wrong} onSubmit={(p) => void insertFrom(pw.path, p)} onCancel={() => setPw(null)} />}
      onClose={busy ? () => {} : pw ? () => setPw(null) : onClose} // Escape: uygulanırken yok sayılır; şifre kartı açıkken yalnız kartı kapatır
    >
      <div
        className="org-grid" role="listbox" aria-label={t("organize.list")} aria-keyshortcuts="Control+ArrowLeft Control+ArrowRight Control+Home Control+End" aria-multiselectable="true"
      >
        {draft.pages.map((p, i) => {
          const base = sizes.current!.get(`${p.source}:${p.page}`)!;
          const size = turned(p) ? { widthPt: base.heightPt, heightPt: base.widthPt } : base;
          const f = fit(size.widthPt, size.heightPt);
          const k = refKey(p), occ = seen.get(k) ?? 0;
          seen.set(k, occ + 1);
          const on = draft.selected.has(i);
          const tag = p.rotation !== 0 ? `${p.rotation}°` : size.widthPt > size.heightPt ? t("organize.landscape") : null;
          const marker = <div className="org-drop-marker" aria-hidden="true"><span className="org-drop-dot" /><span className="org-drop-line" /><span className="org-drop-dot" /></div>;
          return (
            <div
              key={`${k}#${occ}`} role="option" aria-selected={on} aria-label={t("thumbs.page", { n: i + 1 })} tabIndex={0}
              className={`org-card${on ? " is-selected" : ""}${dragging !== null && from.current.includes(i) ? " is-ghost" : ""}`}
              onClick={(e) => dispatch({ type: "select", index: i, mode: e.shiftKey ? "range" : e.ctrlKey || e.metaKey ? "toggle" : "single" })}
              onKeyDown={(e) => {
                if (e.key === " " || e.key === "Enter") { e.preventDefault(); dispatch({ type: "select", index: i, mode: e.key === " " ? "toggle" : "single" }); }
                else if (!e.ctrlKey && (e.key === "ArrowRight" || e.key === "ArrowLeft")) (e.currentTarget.parentElement?.children[i + (e.key === "ArrowRight" ? 1 : -1)] as HTMLElement | undefined)?.focus();
              }}
              {...bind(i)}
            >
              {dropAt === i && marker}
              <div className="org-stage">
                {on && <span className="org-chk" aria-hidden="true"><Icon name="check" /></span>}
                <Thumb docId={doc.docId} page={p} renderKey={p.uid === undefined ? undefined : renderKeys.get(p.uid)} w={f.w} h={f.h} scale={f.scale} cache={cache} run={run} />
              </div>
              <div className="org-meta">
                <span className="org-num">{i + 1}</span>
                {tag && <span className="org-tag">{tag}</span>}
              </div>
              {dropAt === n && i === n - 1 && <div className="org-drop-after">{marker}</div>}
            </div>
          );
        })}
      </div>
    </Sheet>
    {pick && !hidden && <PagePickDialog docId={doc.docId} source={pick} onAdd={addPicked} onCancel={() => setPick(null)} />}
  </>);
}
