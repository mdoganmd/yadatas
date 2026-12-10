import { open } from "@tauri-apps/plugin-dialog";
import { type MutableRefObject, useEffect, useId, useReducer, useRef, useState } from "react";
import { addSource, closeDocument, CoreError, mergePdfs, openWorkspace, type PageSizePt, renderRef, type Settings } from "../api/core";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import type { NoticeOpts } from "../shell/NoticeBar";
import type { ResultInfo } from "../shell/ResultCard";
import { Sheet } from "../shell/Sheet";
import { usePointerReorder } from "../shell/usePointerReorder";
import { histReducer, inField, moveFile, pickPaths } from "./fileList";
import { FilePassword } from "./FilePassword";
import { errorMessage, openErrorMessage, resolveOutputDir } from "./output";

interface Props {
  settings: Settings;
  /** Pencere açıkken uygulamaya bırakılan PDF yolları buradan eklenir. */
  addRef: MutableRefObject<((paths: string[]) => void) | null>;
  /** Pencere başka sekmede bekliyor: görünmez, kısayol ve bırakma almaz; taslak korunur. */
  hidden: boolean;
  /** Birleştirme sürerken sekme kapatılamaz. */
  onBusy(busy: boolean): void;
  onClose(): void;
  /** İlk açılışta bir kez çağrılır; dönen yollar sırayla eklenir. */
  takePendingPaths?(): string[];
  onNotice(text: string, opts?: NoticeOpts): void;
  onResult(r: ResultInfo): void;
}

/** source: çalışma alanındaki kaynak sırası (yükleniyorsa ya da kilitliyse null). */
interface Item { id: number; path: string; source: number | null; pages: PageSizePt[]; locked: boolean; wrong: boolean }

const SHEET_W = 132, SHEET_H = 187; // --bb-sheet-w / --bb-sheet-h
const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;

/** İlk sayfa küçük resmi; çizilemezse yaprak boş kalır. */
function FirstPage({ docId, source, size }: { docId: number; source: number; size: PageSizePt }) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    let stop = false;
    const scale = Math.min(SHEET_W / size.widthPt, SHEET_H / size.heightPt) * (window.devicePixelRatio || 1);
    renderRef(docId, { source, page: 0, rotation: 0 }, scale).then((b) => {
      const c = ref.current, ctx = c?.getContext("2d");
      if (stop || !c || !ctx) return;
      c.width = b.width; c.height = b.height;
      ctx.putImageData(b.data, 0, 0);
    }).catch(() => {});
    return () => { stop = true; };
  }, [docId, source, size.widthPt, size.heightPt]);
  return <canvas ref={ref} />;
}

function LockedSheet({ item, onSubmit }: { item: Item; onSubmit(pw: string): void }) {
  return (
    <div className="org-sheet bb-sheet is-locked">
      <span className="bb-lockic"><Icon name="lock" /></span>
      <span className={`bb-locktx${item.wrong ? " is-bad" : ""}`}>{item.wrong ? t("error.wrong_password") : t("merge.locked")}</span>
      <FilePassword name={baseName(item.path)} wrong={item.wrong} onSubmit={onSubmit} />
    </div>
  );
}

const ERR = { kind: "error" } as const;
export function MergeSheet({ settings, addRef, hidden, onBusy, onClose, takePendingPaths, onNotice, onResult }: Props) {
  const [hist, histDispatch] = useReducer(histReducer, { ids: [], past: [], future: [] });
  const [data, setData] = useState<Record<number, Item>>({});
  const items = hist.ids.map((id) => data[id]);
  const [enteredName, setName] = useState<string>();
  const name = enteredName ?? t("merge.defaultName");
  const [dir, setDir] = useState<string | null>(null); // klasör düğmesiyle seçilen, yalnız bu seferlik çıktı klasörü
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const doc = useRef<number | null>(null); // çalışma alanı: ilk açılan dosyayla kurulur
  const gone = useRef(false);
  const queue = useRef(Promise.resolve()); // açma/ekleme sıralanır: iki dosya aynı anda çalışma alanı kurmasın
  const nextId = useRef(1);
  const notice = useRef(onNotice);
  notice.current = onNotice;

  const release = () => {
    const id = doc.current;
    doc.current = null;
    if (id !== null) void closeDocument(id).catch(() => {});
  };
  useEffect(() => {
    gone.current = false;
    return () => { gone.current = true; release(); };
  }, []);

  const patch = (id: number, p: Partial<Item>) => setData((d) => (d[id] ? { ...d, [id]: { ...d[id], ...p } } : d));
  const load = async (it: Item, pw?: string) => {
    try {
      let source = 0, pages: PageSizePt[];
      if (doc.current === null) {
        const d = await openWorkspace(it.path, pw);
        if (gone.current) { void closeDocument(d.docId).catch(() => {}); return; }
        doc.current = d.docId;
        pages = d.pages;
      } else {
        const s = await addSource(doc.current, it.path, pw);
        source = s.source; pages = s.pages;
      }
      patch(it.id, { source, pages, locked: false, wrong: false });
    } catch (e) {
      const code = e instanceof CoreError ? e.code : "internal";
      if (code === "needs_password" || code === "wrong_password") patch(it.id, { locked: true, wrong: code === "wrong_password" && pw !== undefined });
      else { histDispatch({ t: "purge", id: it.id }); notice.current(openErrorMessage(e), ERR); }
    }
  };
  const enqueue = (it: Item, pw?: string) => { queue.current = queue.current.then(() => load(it, pw)); };
  const addPaths = (paths: string[]) => {
    const fresh = paths.map((path): Item => ({ id: nextId.current++, path, source: null, pages: [], locked: false, wrong: false }));
    setData((d) => ({ ...d, ...Object.fromEntries(fresh.map((x) => [x.id, x])) }));
    histDispatch({ t: "add", ids: fresh.map((x) => x.id) });
    fresh.forEach((it) => enqueue(it));
  };
  const unlock = (it: Item, pw: string) => { patch(it.id, { locked: false, wrong: false }); enqueue({ ...it, locked: false }, pw); };
  useEffect(() => {
    if (hidden) return;
    addRef.current = (p) => { if (!busyRef.current) addPaths(p); };
    return () => { addRef.current = null; };
  }, [hidden]); // eslint-disable-line react-hooks/exhaustive-deps
  const took = useRef(false);
  useEffect(() => {
    if (took.current) return;
    took.current = true;
    const paths = takePendingPaths?.() ?? [];
    if (paths.length) addPaths(paths);
  }, []); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => onBusy(busy), [busy]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => () => onBusy(false), []); // eslint-disable-line react-hooks/exhaustive-deps

  // Geri al / yinele: Ctrl+Z / Ctrl+Y (metin alanlarında tarayıcının kendi geri alması işler).
  const keys = useRef<(e: KeyboardEvent) => void>(() => {});
  keys.current = (e) => {
    if (hidden || busyRef.current || inField(e.target) || !e.ctrlKey || e.altKey || e.shiftKey) return;
    const k = e.key.toLowerCase();
    if (k === "z" || k === "y") { e.preventDefault(); histDispatch({ t: k === "z" ? "undo" : "redo" }); }
  };
  useEffect(() => {
    const h = (e: KeyboardEvent) => keys.current(e);
    document.addEventListener("keydown", h);
    return () => document.removeEventListener("keydown", h);
  }, []);

  const pickFiles = async () => {
    try {
      const paths = await pickPaths(t("dialog.pdfFilter"), ["pdf"]);
      if (paths.length) addPaths(paths);
    } catch { notice.current(t("error.internal"), ERR); }
  };
  const pickDir = async () => {
    try {
      const r = await open({ directory: true, defaultPath: dir ?? undefined });
      if (typeof r === "string") setDir(r);
    } catch { notice.current(t("error.internal"), ERR); }
  };

  const ready = items.filter((x) => x.source !== null);
  const settled = ready.length === items.length; // yüklenen ya da kilitli kart varken birleştirilmez: listedeki hiçbir dosya sessizce atlanmasın
  const total = ready.reduce((n, x) => n + x.pages.length, 0);

  const finish = () => { release(); onClose(); };
  const close = () => { if (!busyRef.current) finish(); };
  const run = async () => {
    if (busyRef.current || !settled || ready.length < 2) return;
    busyRef.current = true;
    setBusy(true);
    try {
      const target = dir ?? await resolveOutputDir(settings, ready[0].path);
      if (!target) return;
      const r = await mergePdfs(doc.current!, ready.map((x) => x.source!), target, name);
      onResult({ kind: "merge", dir: target, files: [r.fileName], warnings: r.warnings });
      busyRef.current = false;
      finish();
    } catch (e) {
      onNotice(errorMessage(e), ERR);
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  };

  const moveTo = (id: number, at: number) => {
    const l = hist.ids, i = l.indexOf(id), to = Math.max(0, Math.min(at, l.length));
    if (i < 0) return;
    histDispatch({ t: "set", ids: moveFile(l, i, to) });
  };
  const remove = (id: number) => { if (!busyRef.current) histDispatch({ t: "set", ids: hist.ids.filter((x) => x !== id) }); };
  const { dragging, dropAt, bind } = usePointerReorder({
    enabled: !busy, list: hist.ids, cardSel: ".bb-card",
    onDrop: (i, at) => moveTo(hist.ids[i], at),
    clean: (g) => { g.removeAttribute("aria-busy"); g.querySelectorAll(".bb-rm, .bb-order, form").forEach((x) => x.remove()); },
  });
  const n = items.length;
  const hintId = useId();
  const marker = <div className="org-drop-marker" aria-hidden="true"><span className="org-drop-dot" /><span className="org-drop-line" /><span className="org-drop-dot" /></div>;

  return (
    <Sheet
      title={t("merge.title")}
      summary={t("merge.summary", { files: ready.length, pages: total })}
      hidden={hidden}
      note={t("merge.note")}
      headerRight={<>
        <button type="button" className="btn sec" disabled={busy} onClick={() => void pickFiles()}><Icon name="filePlus" />{t("merge.add")}</button>
        <div className="org-vsep" />
        <button type="button" className="ib" aria-label={t("organize.undo")} title={t("organize.undo")} disabled={busy || hist.past.length === 0} onClick={() => histDispatch({ t: "undo" })}><Icon name="undo" /></button>
        <button type="button" className="ib" aria-label={t("organize.redo")} title={t("organize.redo")} disabled={busy || hist.future.length === 0} onClick={() => histDispatch({ t: "redo" })}><Icon name="redo" /></button>
      </>}
      footerLeft={<>
        <label className="field bb-oname"><span className="bb-flbl">{t("merge.nameLabel")}</span><input value={name} spellCheck={false} aria-label={t("merge.nameAria")} onChange={(e) => setName(e.target.value)} /></label>
        <button type="button" className="ib" aria-label={t("merge.folder")} title={dir ?? t("merge.folder")} disabled={busy} onClick={() => void pickDir()}><Icon name="folder" /></button>
      </>}
      footerRight={<>
        <button type="button" className="btn sec" disabled={busy} onClick={close}>{t("common.cancel")}</button>
        <button type="button" className="btn primary" disabled={busy || !settled || ready.length < 2} onClick={() => void run()}>{t("merge.run")}</button>
      </>}
      onClose={close}
    >
      {n === 0 ? (
        <button type="button" className="drop bb-empty is-click" disabled={busy} onClick={() => void pickFiles()}>
          <span className="dico"><Icon name="upload" /></span>
          <span className="dt">{t("merge.emptyTitle")}</span>{" "}
          <span className="bb-flbl">{t("merge.emptyHint")}</span>
          <span className="btn sec" aria-hidden="true"><Icon name="filePlus" />{t("drop.choose")}</span>
        </button>
      ) : (
        <>
        <span id={hintId} className="sr-only">{t("merge.reorderHint")}</span>
        <div
          className="bb-mgrid" role="list" aria-label={t("merge.list")}
        >
          {items.map((it, i) => {
            const fileName = baseName(it.path), pending = it.source === null && !it.locked;
            return (
              <div
                key={it.id} role="listitem" tabIndex={0} aria-describedby={hintId} aria-keyshortcuts="Control+ArrowLeft Control+ArrowRight Control+Home Control+End" aria-label={`${i + 1}. ${fileName}`} aria-busy={pending}
                className={`bb-card${dragging === i ? " is-ghost" : ""}`}
                onKeyDown={(e) => {
                  if (busy || !e.ctrlKey || e.altKey || e.shiftKey || e.target !== e.currentTarget) return;
                  const at = e.key === "ArrowLeft" ? i - 1 : e.key === "ArrowRight" ? i + 2 : e.key === "Home" ? 0 : e.key === "End" ? n : null;
                  if (at === null) return;
                  e.preventDefault();
                  moveTo(it.id, at);
                }}
                {...bind(i)}
              >
                {dropAt === i && marker}
                <div className="bb-stage">
                  <span className="bb-order"><span aria-hidden="true">{i + 1}</span><span className="sr-only">{t("merge.position", { n: i + 1 })}</span></span>
                  <button type="button" className="bb-rm" aria-label={t("merge.remove", { name: fileName })} title={t("merge.remove", { name: fileName })} onClick={() => remove(it.id)}><Icon name="x" /></button>
                  <div className={`bb-pile${it.pages.length > 1 ? " is-stack" : ""}`}>
                    {it.locked ? <LockedSheet item={it} onSubmit={(pw) => unlock(it, pw)} /> : (
                      <div className="org-sheet bb-sheet">{it.source !== null && doc.current !== null && <FirstPage docId={doc.current} source={it.source} size={it.pages[0]} />}</div>
                    )}
                    {it.pages.length > 1 && <span className="bb-pages">{t("organize.pages", { count: it.pages.length })}</span>}
                  </div>
                </div>
                <div className="bb-name" title={fileName}><span>{fileName}</span></div>
                {dropAt === n && i === n - 1 && <div className="org-drop-after">{marker}</div>}
              </div>
            );
          })}
        </div>
        </>
      )}
    </Sheet>
  );
}
