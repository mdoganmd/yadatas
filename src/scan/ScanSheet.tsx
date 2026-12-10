import { open } from "@tauri-apps/plugin-dialog";
import { type MutableRefObject, useCallback, useEffect, useId, useLayoutEffect, useReducer, useRef, useState } from "react";
import { CoreError, nextScanJobId, onScanProgress, scanAdd, scanBuild, scanCancel, scanRelease, scanThumb, type ScanAdjust, type ScanAddResult, type ScanQuad, type Settings } from "../api/core";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import type { NoticeOpts } from "../shell/NoticeBar";
import type { ResultInfo } from "../shell/ResultCard";
import { Sheet } from "../shell/Sheet";
import { usePointerReorder } from "../shell/usePointerReorder";
import { pickPaths } from "../tools/fileList";
import { pdfOutputStem } from "../tools/converters";
import { errorMessage, resolveOutputDir } from "../tools/output";
import { blobUrl, ScanEditor, type ScanView } from "./ScanEditor";
import { ScanPanel } from "./ScanPanel";
import { initialScan, MAX_PHOTOS, scanReducer, type ScanPage } from "./scanState";

interface Props {
  settings: Settings;
  /** Tara açıkken uygulamaya bırakılan fotoğraf yolları buradan eklenir. */
  addRef: MutableRefObject<((paths: string[]) => void) | null>;
  /** Sayfa tembel yüklenirken bırakılan yollar. */
  takePendingPaths?(): string[];
  /** Başka sekmede bekliyor: görünmez, kısayol ve bırakma almaz; taslak korunur. */
  hidden: boolean;
  /** Oluşturma sürerken sekme kapatılamaz. */
  onBusy(busy: boolean): void;
  /** Fotoğraf var ve son oluşturmadan sonra değişiklik var: kapatmadan önce sorulur. */
  onDirty(dirty: boolean): void;
  /** ✕ ve Escape: soruyu ve kapatmayı uygulama verir. */
  onRequestClose(): void;
  /** Kapatma sorusu ya da sonuç kartı açık: Delete / Ctrl+Z işlemez. */
  modalOpen?: boolean;
  onNotice(text: string, opts?: NoticeOpts): void;
  onResult(r: ResultInfo): void;
}

const ADD_CHUNK = 4; // ekleme parça büyüklüğü: sayfalar sırayla belirir
const ERR = { kind: "error" } as const;
const THUMB_DELAY_MS = 150;
const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;
/** Yalnız metin girişleri Ctrl+Z / Delete'i tarayıcıya bırakır; radyo, kaydırıcı ve onay kutusu bırakmaz. */
const inText = (t: EventTarget | null) => t instanceof Element && !!t.closest("textarea, select, [contenteditable], input:not([type=radio]):not([type=range]):not([type=checkbox])");
const mimeOf = (a: ScanAdjust) => (a.color === "bw" ? "image/png" : "image/jpeg");

type Fetch = (stale: () => boolean, id: number, quad: ScanQuad, adjust: ScanAdjust) => Promise<ArrayBuffer | null>;

/** Küçük resim: köşe ya da ayar değişince kısa gecikmeyle yenilenir; eski yanıt yeni durumu ezmez. */
function Thumb({ page, fetch }: { page: ScanPage; fetch: Fetch }) {
  const [url, setUrl] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const last = useRef<string | null>(null);
  const sig = JSON.stringify([page.id, page.quad, page.adjust]);
  useEffect(() => {
    let stale = false;
    const h = setTimeout(() => {
      fetch(() => stale, page.id, page.quad, page.adjust).then((b) => {
        if (stale || !b) return;
        const next = blobUrl(b, mimeOf(page.adjust));
        if (last.current) URL.revokeObjectURL(last.current);
        last.current = next;
        setUrl(next); setFailed(false);
      }).catch(() => { if (!stale) setFailed(true); });
    }, THUMB_DELAY_MS);
    return () => { stale = true; clearTimeout(h); };
  }, [sig]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => () => { if (last.current) URL.revokeObjectURL(last.current); }, []);
  return <div className={`sc-thumb${url || failed ? "" : " is-busy"}${page.changed ? " is-changed" : ""}`}>
    {url ? <img src={url} alt="" draggable={false} /> : !failed && <Icon name="ring" />}
  </div>;
}

export function ScanSheet({ settings, addRef, takePendingPaths, hidden, onBusy, onDirty, onRequestClose, modalOpen = false, onNotice, onResult }: Props) {
  const [s, dispatch] = useReducer(scanReducer, initialScan);
  const { pages } = s;
  const selectedPage = pages.find((p) => p.key === s.selected) ?? null;
  const [view, setView] = useState<ScanView>("corners");
  const [enteredName, setName] = useState<string>();
  const name = enteredName ?? t("scan.defaultName");
  const [dir, setDir] = useState<string | null>(null);
  const [adding, setAdding] = useState(0); // okunmakta olan fotoğraf sayısı (şeritte dönen işaret)
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [stopping, setStopping] = useState(false);
  const [builtRev, setBuiltRev] = useState<number | null>(null);
  const busyRef = useRef(false);
  const job = useRef<number | null>(null);
  const gone = useRef(false);
  const allIds = useRef(new Set<number>()); // geri al aynı kaydı geri getirebilir: kayıtlar yalnız kapanınca bırakılır
  const count = useRef(0); // sıradaki ekleme hesaplanırken güncel sayfa sayısı: eklemeden sonra çizimi beklemeden artar
  count.current = pages.length;
  const afterBuild = useRef(false); // liste Tamam sonrası kendiliğinden boşaltıldı: yeni eklemede geri alma geçmişi atılır (kayıt tavanı)
  const focusEmpty = useRef(false); // liste boşalınca odak boş durumdaki ekleme düğmesine gider
  const emptyBtn = useRef<HTMLButtonElement>(null);
  const queue = useRef(Promise.resolve()); // eklemeler ve küçük resimler sıralanır
  const thumbQueue = useRef(Promise.resolve());
  const notice = useRef(onNotice);
  notice.current = onNotice;

  if (pages.length > 0) afterBuild.current = false; // geri alma sayfaları getirdi
  const dirty = pages.length > 0 && s.rev !== builtRev;
  useEffect(() => onDirty(dirty), [dirty]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => onBusy(busy), [busy]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    gone.current = false;
    return () => {
      gone.current = true;
      onBusy(false); onDirty(false);
      const ids = [...allIds.current];
      if (ids.length) void scanRelease(ids).catch(() => {});
    };
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  const fetchThumb = useCallback<Fetch>((stale, id, quad, adjust) => {
    const run = thumbQueue.current.then(() => (stale() ? null : scanThumb(id, quad, adjust)));
    thumbQueue.current = run.then(() => {}, () => {});
    return run;
  }, []);

  const report = (results: ScanAddResult[], overflow: boolean) => {
    const bad = (e: string) => results.filter((r) => !r.ok && r.error === e);
    const unreadable = bad("unreadable").map((r) => baseName(r.path));
    const lines = [
      bad("unsupported").length && t("scan.unsupported"),
      bad("heicMissing").length && t("scan.heicMissing"),
      bad("hevcMissing").length && t("scan.hevcMissing"),
      bad("fileTooLarge").length && t("convert.mdFileTooLarge"),
      bad("tooManyPixels").length && t("scan.tooBig"),
      unreadable.length && (unreadable.length === 1 ? t("scan.unreadable", { name: unreadable[0] }) : t("scan.unreadableMany", { n: unreadable.length })),
      (overflow || bad("limit").length) && t("scan.limit"),
    ].filter((x): x is string => !!x);
    if (lines.length) notice.current(lines[0], { kind: "error", sub: lines.slice(1) }); // bar tek uyarı gösterir: ötekiler ikinci satırlarda
  };
  const doAdd = async (paths: string[]) => {
    const room = Math.max(0, MAX_PHOTOS - count.current);
    const send = paths.slice(0, room), overflow = send.length < paths.length;
    if (!send.length) { report([], overflow); return; }
    setAdding((n) => n + send.length);
    let left = send.length;
    const all: ScanAddResult[] = [];
    try {
      // Sayfalar parça parça görünsün; uyarı tek: bütün bırakma/seçim için toplanır.
      for (let i = 0; i < send.length && !gone.current; i += ADD_CHUNK) {
        const part = send.slice(i, i + ADD_CHUNK);
        const results = await scanAdd(part);
        const ok = results.flatMap((r) => (r.ok ? [r] : []));
        ok.forEach((r) => allIds.current.add(r.id));
        if (gone.current) { if (ok.length) void scanRelease(ok.map((r) => r.id)).catch(() => {}); return; }
        if (ok.length && afterBuild.current && count.current === 0) {
          afterBuild.current = false;
          dispatch({ t: "resetHistory" });
          const keep = new Set(ok.map((r) => r.id)), old = [...allIds.current].filter((id) => !keep.has(id));
          old.forEach((id) => allIds.current.delete(id));
          if (old.length) void scanRelease(old).catch(() => {});
        }
        count.current += ok.length;
        dispatch({ t: "add", pages: ok.map((r) => ({ id: r.id, path: r.path, name: baseName(r.path), w: r.w, h: r.h, quad: r.quad, autoQuad: r.autoQuad })) });
        all.push(...results);
        left -= part.length;
        setAdding((n) => n - part.length);
      }
      if (!gone.current) report(all, overflow);
    } catch {
      // Önceki parçalardan toplanan uyarılar kaybolmasın; hata en son gösterilir.
      if (!gone.current) { report(all, overflow); notice.current(t("error.internal"), ERR); }
    } finally { if (!gone.current) setAdding((n) => n - left); }
  };
  const addPaths = useCallback((paths: string[]) => {
    if (!paths.length || busyRef.current || gone.current) return;
    queue.current = queue.current.then(() => doAdd(paths));
  }, []); // eslint-disable-line react-hooks/exhaustive-deps
  const pending = useRef(takePendingPaths);
  pending.current = takePendingPaths;
  useLayoutEffect(() => {
    if (hidden) return;
    addRef.current = addPaths;
    addPaths(pending.current?.() ?? []);
    return () => { if (addRef.current === addPaths) addRef.current = null; };
  }, [addPaths, addRef, hidden]);

  const pickFiles = async () => {
    try { addPaths(await pickPaths(t("convert.imageFilter"), ["jpg", "jpeg", "png", "heic", "heif"])); }
    catch { notice.current(t("error.internal"), ERR); }
  };
  const pickDir = async () => {
    try {
      const r = await open({ directory: true, defaultPath: dir ?? (settings.outputMode === "fixed" ? settings.outputDir ?? undefined : undefined) });
      if (typeof r === "string" && !gone.current) setDir(r);
    } catch { notice.current(t("error.internal"), ERR); }
  };

  const stem = pdfOutputStem(name);
  const canRun = pages.length > 0 && adding === 0 && stem !== null;
  const run = async () => {
    if (busyRef.current || !canRun || stem === null) return;
    busyRef.current = true;
    setBusy(true); setStopping(false); setProgress({ done: 0, total: pages.length });
    dispatch({ t: "clearChanged" });
    const jobId = nextScanJobId();
    job.current = jobId;
    const sent = pages, rev = s.rev;
    let off: (() => void) | undefined;
    try {
      const target = dir ?? await resolveOutputDir(settings, sent[0].path);
      if (!target) return;
      off = await onScanProgress((done, total) => { if (!gone.current) setProgress({ done, total }); }, jobId); // ilerleme olayı komuttan önce dinlenir
      const r = await scanBuild(sent.map((p) => ({ id: p.id, quad: p.quad, adjust: p.adjust })), target, stem, jobId);
      if (gone.current) return;
      if ("changed" in r) {
        const bad = sent[r.changed];
        if (bad) { dispatch({ t: "changed", key: bad.key }); notice.current(t("scan.changed", { name: bad.name }), ERR); }
      } else {
        setBuiltRev(rev);
        dispatch({ t: "clear" }); setName(undefined); afterBuild.current = true; focusEmpty.current = true; // Tamam'dan sonra boş durum; Ctrl+Z sayfaları geri getirir
        onResult({ kind: "scan", dir: target, files: [baseName(r.path)], warnings: [] });
      }
    } catch (e) {
      if (!gone.current && !(e instanceof CoreError && e.code === "cancelled")) notice.current(errorMessage(e), ERR);
    } finally {
      off?.();
      job.current = null;
      busyRef.current = false;
      if (!gone.current) { setBusy(false); setProgress(null); setStopping(false); }
    }
  };
  const stop = () => {
    if (job.current === null || stopping) return;
    setStopping(true);
    void scanCancel(job.current).catch(() => {});
  };
  const close = () => { if (!busyRef.current) onRequestClose(); };

  // Geri al / yinele / Delete: metin alanlarında tarayıcının kendi davranışı işler.
  const keys = useRef<(e: KeyboardEvent) => void>(() => {});
  keys.current = (e) => {
    if (hidden || busyRef.current || modalOpen || inText(e.target) || e.altKey) return;
    const k = e.key.toLowerCase();
    if (e.ctrlKey && !e.shiftKey && (k === "z" || k === "y")) { e.preventDefault(); dispatch({ t: k === "z" ? "undo" : "redo" }); }
    // Odaklı köşe tutamağında Delete sayfayı silmez.
    else if (!e.ctrlKey && e.key === "Delete" && s.selected !== null && !(e.target instanceof Element && e.target.closest(".sc-handle"))) { e.preventDefault(); dispatch({ t: "remove", key: s.selected }); }
  };
  useEffect(() => {
    const h = (e: KeyboardEvent) => keys.current(e);
    document.addEventListener("keydown", h);
    return () => document.removeEventListener("keydown", h);
  }, []);

  const moveTo = (key: number, at: number) => dispatch({ t: "move", key, at: Math.max(0, Math.min(at, pages.length)) });
  const { dragging, dropAt, bind } = usePointerReorder({
    enabled: !busy && !hidden, list: pages, cardSel: ".sc-tcard", axis: "y",
    onDrop: (i, at) => moveTo(pages[i].key, at),
    clean: (g) => { g.querySelectorAll("button").forEach((x) => x.remove()); },
  });
  const hintId = useId();
  const n = pages.length;
  const emptyState = n === 0 && adding === 0;
  useEffect(() => { if (focusEmpty.current && emptyState && !busy) { focusEmpty.current = false; emptyBtn.current?.focus(); } }, [emptyState, busy]);
  const targetShown = dir ?? (settings.outputMode === "fixed" ? settings.outputDir : null) ?? t(settings.outputMode === "ask" ? "settings.outputAsk" : "convert.sourceFolder");

  return (
    <Sheet
      title={t("scan.title")}
      summary={n > 0 ? t("organize.pages", { count: n }) : undefined} summaryBadge
      hidden={hidden}
      headerRight={<>
        <button type="button" className="ib" aria-label={t("organize.undo")} title={t("organize.undo")} disabled={busy || s.past.length === 0} onClick={() => dispatch({ t: "undo" })}><Icon name="undo" /></button>
        <button type="button" className="ib" aria-label={t("organize.redo")} title={t("organize.redo")} disabled={busy || s.future.length === 0} onClick={() => dispatch({ t: "redo" })}><Icon name="redo" /></button>
        <div className="org-vsep" />
        <button type="button" className="ib" aria-label={t("win.close")} title={t("win.close")} disabled={busy} onClick={close}><Icon name="x" /></button>
      </>}
      footerLeft={busy ? (
        <div className="sc-build" role="progressbar" aria-valuemin={0} aria-valuemax={progress?.total ?? n} aria-valuenow={progress?.done ?? 0}>
          <Icon name="ring" />
          <span className="cv-bar" aria-hidden="true"><i style={{ width: `round(down, ${progress && progress.total ? Math.min(100, progress.done / progress.total * 100) : 0}%, 1px)` }} /></span>
          <span>{t("scan.progress", { k: Math.min((progress?.done ?? 0) + 1, progress?.total ?? n), n: progress?.total ?? n })}</span>
        </div>
      ) : (
        <div className="sc-fl">
          <label className="field bb-oname">
            <span className="bb-flbl">{t("props.name")}</span>
            <input value={name} spellCheck={false} aria-label={t("props.name")} aria-invalid={stem === null} title={stem === null ? t("error.invalid_name") : undefined} onChange={(e) => setName(e.target.value)} />
          </label>
          <div className="sc-folder">
            <Icon name="folder" /><span>{t("scan.folder")}</span>
            <span className="sc-folder-path" title={targetShown}>{targetShown}</span>
            <button type="button" className="sbtn" onClick={() => void pickDir()}>{t("security.change")}</button>
          </div>
        </div>
      )}
      footerRight={busy
        ? <button type="button" className="btn sec" disabled={stopping} onClick={stop}>{t("convert.cancel")}</button>
        : <button type="button" className="btn primary" disabled={!canRun} onClick={() => void run()}>{t("scan.run")}</button>}
      onClose={close}
    >
      <div className="sc-body" inert={busy}>
        {emptyState ? (
          <div className="cv-emptywrap">
            <button ref={emptyBtn} type="button" className="drop bb-empty is-click" onClick={() => void pickFiles()}>
              <span className="dico"><Icon name="upload" /></span>
              <span className="dt">{t("scan.emptyTitle")}</span>{" "}
              <span className="bb-flbl">{t("scan.emptyHint")}</span>
              <span className="btn sec" aria-hidden="true"><Icon name="filePlus" />{t("drop.choose")}</span>
            </button>
          </div>
        ) : <>
          <aside className="sc-strip" aria-label={t("scan.title")}>
            <span id={hintId} className="sr-only">{t("merge.reorderHint")}</span>
            <div className="sc-strip-scroll" role="list">
              {pages.map((p, i) => (
                <div
                  key={p.key} role="listitem" tabIndex={0} aria-describedby={hintId} aria-current={p.key === s.selected} aria-label={`${i + 1}. ${p.name}`}
                  aria-keyshortcuts="Control+ArrowUp Control+ArrowDown Control+Home Control+End"
                  className={`sc-tcard${p.key === s.selected ? " on" : ""}${dragging === i ? " is-ghost" : ""}${dropAt === i ? " is-before" : ""}${dropAt === n && i === n - 1 ? " is-after" : ""}`}
                  onClick={() => dispatch({ t: "select", key: p.key })}
                  onKeyDown={(e) => {
                    if (busy || e.target !== e.currentTarget) return;
                    if (!e.ctrlKey && (e.key === "Enter" || e.key === " ")) { e.preventDefault(); dispatch({ t: "select", key: p.key }); return; }
                    if (!e.ctrlKey || e.altKey || e.shiftKey) return;
                    const at = e.key === "ArrowUp" || e.key === "ArrowLeft" ? i - 1 : e.key === "ArrowDown" || e.key === "ArrowRight" ? i + 2 : e.key === "Home" ? 0 : e.key === "End" ? n : null;
                    if (at === null) return;
                    e.preventDefault();
                    moveTo(p.key, at);
                  }}
                  {...bind(i)}
                >
                  <span className="sc-grip" aria-hidden="true"><Icon name="grip" /></span>
                  <div className="sc-tmid">
                    <div className="sc-thumb-wrap">
                      <span className="sc-num" aria-hidden="true">{i + 1}</span>
                      <Thumb page={p} fetch={fetchThumb} />
                      {p.changed && <span className="sc-bad" title={t("scan.changed", { name: p.name })}><Icon name="alert" /></span>}
                    </div>
                    {!p.autoQuad && <div className="sc-tnote"><Icon name="alert" /><span>{t("scan.noEdge")}</span></div>}
                  </div>
                  <button type="button" className="sc-rm" aria-label={t("merge.remove", { name: p.name })} title={t("merge.remove", { name: p.name })} onClick={(e) => { e.stopPropagation(); dispatch({ t: "remove", key: p.key }); }}><Icon name="x" /></button>
                </div>
              ))}
              {Array.from({ length: adding }, (_, i) => <div key={`add${i}`} className="sc-tpend" aria-busy="true"><div className="sc-tmid"><div className="sc-thumb is-busy"><Icon name="ring" /></div></div></div>)}
            </div>
            <div className="sc-strip-foot"><button type="button" className="sc-add" onClick={() => void pickFiles()}>{t("scan.add")}</button></div>
          </aside>
          {selectedPage ? <>
            <ScanEditor page={selectedPage} view={view} onView={setView} onError={(e) => notice.current(errorMessage(e), ERR)} onSeal={() => dispatch({ t: "seal" })}
              onQuad={(key, quad, tag) => dispatch({ t: "setQuad", key, quad, tag })} />
            <ScanPanel adjust={selectedPage.adjust} onSeal={() => dispatch({ t: "seal" })}
              onChange={(patch, tag) => dispatch({ t: "setAdjust", key: selectedPage.key, patch, tag: tag && `${tag}:${selectedPage.key}` })}
              onApplyAll={() => dispatch({ t: "applyAll", key: selectedPage.key })} onClear={() => { focusEmpty.current = true; dispatch({ t: "clear" }); }} />
          </> : <div className="sc-editor" />}
        </>}
      </div>
    </Sheet>
  );
}
