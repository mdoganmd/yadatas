import { open } from "@tauri-apps/plugin-dialog";
import { type MutableRefObject, useCallback, useEffect, useId, useLayoutEffect, useReducer, useRef, useState } from "react";
import {
  batchCompress, cancelConvert, closeDocument, CoreError, documentProperties, onBatchCompressProgress, openOutputFolder, openWorkspace,
  type BatchCompressProgress, type BatchCompressResult, type CompressLevel, type Settings,
} from "../api/core";
import { currentLang, t } from "../i18n";
import { Icon } from "../icons/Icon";
import { formatBytes } from "../props/format";
import type { NoticeOpts } from "../shell/NoticeBar";
import { Sheet } from "../shell/Sheet";
import { FilePassword } from "./FilePassword";
import { histReducer, inField, pickPaths } from "./fileList";
import { errorMessage, folderOf, openErrorMessage, resolveOutputDir } from "./output";

type AddFiles = (paths: string[]) => void;
interface Props {
  settings: Settings;
  addRef: MutableRefObject<AddFiles | null>;
  takePendingPaths?(): string[];
  jobGate: MutableRefObject<boolean>;
  hidden: boolean;
  confirmSignedFiles(names: string[]): Promise<boolean>;
  onClose(): void;
  onNotice(text: string, opts?: NoticeOpts): void;
}
type Check = { kind: "loading" } | { kind: "locked"; wrong: boolean; tooLong?: boolean }
  | { kind: "ready"; pages: number; bytes: number | null; signed: boolean; password?: string } | { kind: "failed"; error: unknown };
type FileItem = { id: number; path: string };
type Job = { id: string; started: boolean; cancelled: boolean };
const ERROR = { kind: "error" } as const;
const LEVELS = ["light", "balanced", "strong"] as const;
const percent = (value: number) => new Intl.NumberFormat(currentLang(), { style: "percent" }).format(value / 100);
const progressValue = (event?: BatchCompressProgress) =>
  event?.kind === "finished" ? 100 : event?.kind === "verifying" ? Math.floor(event.done / event.total * 100) : 0;
const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;

function clearBatchPasswords(checks: Record<number, Check>): Record<number, Check> {
  return Object.fromEntries(Object.entries(checks).map(([id, check]) => [
    id, check.kind === "ready" ? { ...check, password: undefined } : check,
  ]));
}

function ProgressBar({ value }: { value: number }) {
  return <span className="cv-bar" aria-hidden="true"><i style={{ width: `round(down, ${value}%, 1px)` }} /></span>;
}

export function BatchCompressSheet({ settings, addRef, takePendingPaths, jobGate, hidden, confirmSignedFiles, onClose, onNotice }: Props) {
  const [hist, dispatch] = useReducer(histReducer, { ids: [], past: [], future: [] });
  const [files, setFiles] = useState<Record<number, FileItem>>({});
  const [checks, setChecks] = useState<Record<number, Check>>({});
  const [level, setLevel] = useState<CompressLevel>("balanced");
  const [dir, setDir] = useState<string | null>(null);
  const [progress, setProgress] = useState<Record<number, BatchCompressProgress>>({});
  const [busy, setBusy] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [finished, setFinished] = useState<{ dir: string | null; cancelled: boolean }>();
  const nextId = useRef(1);
  const gone = useRef(false);
  const active = useRef<Job | null>(null);
  const confirming = useRef(false);
  const finishedRef = useRef(false);
  const queue = useRef(Promise.resolve());
  const levelGroup = useId();
  const frozen = busy || !!finished;
  const defaultDir = settings.outputMode === "fixed" ? settings.outputDir : null;
  const targetSetting = dir ?? defaultDir ?? (settings.outputMode === "source" ? null : finished?.dir);

  const checkPdf = useCallback(({ id, path }: FileItem, password?: string) => {
    const update = (check: Check) => {
      if (!gone.current) setChecks((old) => ({ ...old, [id]: check }));
    };
    if (password !== undefined && new TextEncoder().encode(password).length > 127) {
      update({ kind: "locked", wrong: true, tooLong: true });
      return;
    }
    update({ kind: "loading" });
    queue.current = queue.current.then(async () => {
      if (gone.current) return;
      try {
        const doc = await openWorkspace(path, password);
        let bytes: number | null = null;
        try {
          if (!gone.current) bytes = (await documentProperties(doc.docId)).fileSize;
        } catch { /* Boyut okunamasa da belge sıkıştırılabilir. */ }
        finally { await closeDocument(doc.docId).catch(() => {}); }
        update({ kind: "ready", pages: doc.pageCount, bytes, signed: doc.signed, password });
      } catch (error) {
        const locked = error instanceof CoreError && (error.code === "needs_password" || error.code === "wrong_password");
        update(locked ? { kind: "locked", wrong: password !== undefined } : { kind: "failed", error });
      }
    });
  }, []);

  const addPaths = useCallback<AddFiles>((paths) => {
    if (gone.current || active.current || confirming.current || finishedRef.current || !paths.length) return;
    const newFiles = paths.filter((path) => /\.pdf$/i.test(path)).map((path) => ({ id: nextId.current++, path }));
    if (!newFiles.length) { onNotice(t("notice.notPdf")); return; }
    setFiles((old) => ({ ...old, ...Object.fromEntries(newFiles.map((file) => [file.id, file])) }));
    for (const file of newFiles) checkPdf(file);
    dispatch({ t: "add", ids: newFiles.map((file) => file.id) });
  }, [checkPdf, onNotice]);

  const pending = useRef(takePendingPaths);
  pending.current = takePendingPaths;
  useLayoutEffect(() => {
    if (hidden) return;
    addRef.current = addPaths;
    addPaths(pending.current?.() ?? []);
    return () => { if (addRef.current === addPaths) addRef.current = null; };
  }, [addPaths, addRef, hidden]);

  const cancel = () => {
    const job = active.current;
    if (!job || job.cancelled) return;
    job.cancelled = true;
    setStopping(true);
    if (job.started) void cancelConvert(job.id).catch((error) => {
      if (!gone.current) onNotice(errorMessage(error), ERROR);
    });
  };
  useEffect(() => {
    gone.current = false;
    return () => {
      gone.current = true;
      const job = active.current;
      if (!job || job.cancelled) return;
      job.cancelled = true;
      if (job.started) void cancelConvert(job.id).catch(() => {});
    };
  }, []);
  useEffect(() => {
    if (hidden || frozen) return;
    const key = (e: KeyboardEvent) => {
      if (active.current || confirming.current || inField(e.target) || !e.ctrlKey || e.altKey || e.shiftKey) return;
      const k = e.key.toLowerCase();
      if (k === "z" || k === "y") { e.preventDefault(); dispatch({ t: k === "z" ? "undo" : "redo" }); }
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, [hidden, frozen]);

  const pickFiles = async () => {
    try { addPaths(await pickPaths(t("dialog.pdfFilter"), ["pdf"])); }
    catch (error) { if (!gone.current) onNotice(errorMessage(error), ERROR); }
  };
  const pickDir = async () => {
    try {
      const selected = await open({ directory: true, defaultPath: targetSetting ?? undefined });
      if (!gone.current && !active.current && !confirming.current && !finishedRef.current && typeof selected === "string") setDir(selected);
    } catch (error) { if (!gone.current) onNotice(errorMessage(error), ERROR); }
  };
  const rows = hist.ids.map((id) => ({ ...files[id], check: checks[id], event: progress[id] }));
  const ready = rows.filter((row) => row.check?.kind === "ready");
  const locked = rows.filter((row) => row.check?.kind === "locked").length;
  const canRun = ready.length > 0 && rows.every((row) => row.check && row.check.kind !== "loading");
  const inputs = rows.filter((row) => row.check?.kind === "ready" || row.check?.kind === "failed");
  const written = rows.filter((row) => row.event?.kind === "finished" && row.event.outcome.kind === "written").length;
  const noGain = rows.filter((row) => row.event?.kind === "finished" && row.event.outcome.kind === "noGain").length;
  const errors = rows.filter((row) => row.event?.kind === "finished" ? row.event.outcome.kind === "failed" : row.check?.kind === "failed").length;
  const overall = inputs.length ? Math.floor(inputs.reduce((total, row) => total + progressValue(row.event), 0) / inputs.length) : 0;
  const count = (n: number) => t(n === 1 ? "convert.fileCountOne" : "convert.fileCount", { count: n });
  const errorCount = errors > 0 && <> · <span className="cv-problems">{t(errors === 1 ? "convert.errorCountOne" : "convert.errorCount", { count: errors })}</span></>;
  const summary = frozen
    ? <><strong>{written} / {count(rows.length)}</strong>{" "}{t("batchCompress.written")}
      {noGain > 0 && <> · {t("batchCompress.noGainCount", { count: noGain })}</>}{errorCount}</>
    : rows.length ? <>{count(rows.length)} · <strong>{t("batchCompress.ready", { count: ready.length })}</strong>
      {locked > 0 && <> · {t("batchCompress.locked", { count: locked })}</>}{errorCount}</> : t("convert.empty");

  const run = async () => {
    if (!canRun || active.current || confirming.current || finishedRef.current) return;
    if (jobGate.current) { onNotice(t("error.convert_busy"), ERROR); return; }
    const signed = ready.flatMap(({ check, path }) => check?.kind === "ready" && check.signed ? [baseName(path)] : []);
    if (signed.length) {
      confirming.current = true;
      try { if (!await confirmSignedFiles(signed) || gone.current) return; }
      finally { confirming.current = false; }
      if (jobGate.current) { onNotice(t("error.convert_busy"), ERROR); return; }
    }
    const job: Job = { id: crypto.randomUUID(), started: false, cancelled: false };
    active.current = job;
    jobGate.current = true;
    setProgress({});
    setBusy(true);
    let off: (() => void) | undefined;
    const update = (event: BatchCompressProgress) => {
      const row = inputs[event.file];
      if (row && !gone.current && active.current === job) {
        setProgress((old) => ({ ...old, [row.id]: event }));
      }
    };
    try {
      const besideSource = dir === null && settings.outputMode === "source";
      const outDir = besideSource ? null : dir ?? await resolveOutputDir(settings, ready[0].path);
      if (!besideSource && !outDir && !job.cancelled) return;
      if (!job.cancelled) off = await onBatchCompressProgress(update, job.id);
      let result: BatchCompressResult = { outcomes: [], cancelled: true };
      if (!job.cancelled) {
        job.started = true;
        result = await batchCompress({
          inputs: inputs.map(({ path, check }) => ({ path, password: check?.kind === "ready" ? check.password : undefined })),
          level, outDir,
        }, job.id);
      }
      if (gone.current) return;
      setProgress((old) => {
        const completed: Record<number, BatchCompressProgress> = Object.fromEntries(result.outcomes.map((outcome, file) => [
          inputs[file].id, { kind: "finished", file, outcome },
        ]));
        const next = inputs[result.outcomes.length];
        const interrupted = next && old[next.id];
        if (result.cancelled && interrupted && interrupted.kind !== "finished") completed[next.id] = interrupted;
        return completed;
      });
      finishedRef.current = true;
      setChecks(clearBatchPasswords);
      const firstWritten = result.outcomes.find((outcome) => outcome.kind === "written");
      setFinished({
        dir: besideSource ? folderOf(firstWritten?.path ?? null) : outDir,
        cancelled: result.cancelled || job.cancelled,
      });
    } catch (error) {
      if (!gone.current && !job.cancelled) onNotice(errorMessage(error), ERROR);
    } finally {
      off?.();
      jobGate.current = false;
      active.current = null;
      if (!gone.current) { setBusy(false); setStopping(false); }
    }
  };
  const close = () => { if (active.current) cancel(); else if (!confirming.current) onClose(); };
  const showFolder = async () => {
    if (!finished?.dir) return;
    try { await openOutputFolder(finished.dir); }
    catch (error) { if (!gone.current) onNotice(errorMessage(error), ERROR); }
  };

  return <Sheet title={t("batchCompress.title")} summary={summary} hidden={hidden} onClose={close}
    note={finished?.cancelled ? t("batchCompress.cancelled") : undefined}
    headerRight={<>
      <button type="button" className="btn sec" disabled={frozen} onClick={() => void pickFiles()}><Icon name="filePlus" />{t("merge.add")}</button>
      <div className="org-vsep" />
      <button type="button" className="ib" aria-label={t("organize.undo")} disabled={frozen || !hist.past.length} onClick={() => dispatch({ t: "undo" })}><Icon name="undo" /></button>
      <button type="button" className="ib" aria-label={t("organize.redo")} disabled={frozen || !hist.future.length} onClick={() => dispatch({ t: "redo" })}><Icon name="redo" /></button>
    </>}
    footerLeft={<div className="cv-fl">
      <button type="button" className="ib" disabled={frozen} aria-label={t("merge.folder")} title={targetSetting ?? t("merge.folder")}
        onClick={() => void pickDir()}><Icon name="folder" /></button>
      {busy ? <span className="cv-total" role="progressbar" aria-label={t("convert.total")} aria-valuenow={overall}>
        <Icon name="ring" /><span>{t("convert.total")}</span><ProgressBar value={overall} /><strong>{percent(overall)}</strong>
      </span> : <span className="bb-flbl cv-out" title={finished?.dir ?? targetSetting ?? undefined}>
        {t("convert.outputFolder", { folder: targetSetting ?? t(settings.outputMode === "source" ? "convert.sourceFolder" : settings.outputMode === "ask" ? "settings.outputAsk" : "settings.outputNone") })}
      </span>}
    </div>}
    footerRight={finished ? <>
      {finished.dir && <button type="button" className="btn sec" onClick={() => void showFolder()}>{t("convert.showFolder")}</button>}
      <button type="button" className="btn primary" onClick={onClose}>{t("result.ok")}</button>
    </> : <>
      <button type="button" className="btn sec" disabled={stopping} onClick={close}>{t("convert.cancel")}</button>
      <button type="button" className="btn primary" disabled={busy || !canRun} onClick={() => void run()}>{t("tools.compress")}</button>
    </>}>
    <div className="cv-body batch-compress">
      {!rows.length ? <div className="cv-emptywrap">
        <button type="button" className="drop bb-empty is-click" onClick={() => void pickFiles()}>
          <span className="dico"><Icon name="upload" /></span>
          <span className="dt">{t("convert.pdfDrop")}</span>{" "}
          <span className="bb-flbl">{t("batchCompress.dropHint")}</span>
          <span className="btn sec" aria-hidden="true"><Icon name="filePlus" />{t("drop.choose")}</span>
        </button>
      </div> : <div className="cv-files cv-col" role="list" aria-label={t("batchCompress.files")}>
        {rows.map(({ id, path, check, event }) => {
          const name = baseName(path);
          const isLocked = check?.kind === "locked";
          const outcome = event?.kind === "finished" ? event.outcome : undefined;
          const stopped = finished?.cancelled && event && event.kind !== "finished";
          const error = outcome?.kind === "failed" ? errorMessage(new CoreError(outcome.code))
            : !stopped && check?.kind === "failed" ? openErrorMessage(check.error) : null;
          const queued = (busy || finished?.cancelled) && !event && check?.kind === "ready";
          const pages = check?.kind === "ready" ? t(check.pages === 1 ? "convert.onePage" : "organize.pages", { count: check.pages }) : null;
          const bytes = check?.kind === "ready" && check.bytes !== null ? formatBytes(check.bytes) : null;
          const value = progressValue(event);
          return <div key={id} className={`cv-row${error ? " is-fail" : ""}${queued ? " is-queued" : ""}`}
            role="listitem" aria-busy={check?.kind === "loading"}>
            <span className={`cv-th ${isLocked ? "lock" : "pdf"}`} aria-hidden="true">{isLocked && <Icon name="lock" />}</span>
            <div className="cv-info">
              <span className="cv-name" title={name}>{name}</span>
              {isLocked ? <>
                <span className={`cv-meta cv-lock-label${check.wrong && !frozen ? " is-err" : ""}`}>
                  {t(check.wrong && !frozen ? check.tooLong ? "security.tooLong" : "error.wrong_password" : "convert.locked")}
                </span>
                {!frozen && <FilePassword name={name} wrong={check.wrong} onSubmit={(password) => checkPdf({ id, path }, password)} />}
              </> : error ? <span className="cv-meta is-err">{error}</span>
                : outcome?.kind === "noGain" ? <span className="cv-meta">{t("notice.compression_no_gain")}</span>
                : outcome?.kind === "written" ? <span className="cv-meta">{pages && `${pages} · `}<span className="cv-gain">{formatBytes(outcome.before)} → {formatBytes(outcome.after)}</span></span>
                : busy && event?.kind === "verifying" ? <span className="cv-prog" role="progressbar" aria-label={name} aria-valuenow={value}>
                  <ProgressBar value={value} /><b>{percent(value)}</b>
                </span> : busy && event?.kind === "started" ? <span className="cv-prog" role="progressbar" aria-label={name}><Icon name="ring" /></span>
                : <span className="cv-meta">{[stopped ? t("batchCompress.cancelled") : queued ? t("batchCompress.queued") : null, pages, bytes].filter(Boolean).join(" · ")}</span>}
              {check?.kind === "ready" && check.signed && <span className="cv-meta cv-signed">{t("batchCompress.signed")}</span>}
            </div>
            {outcome?.kind === "noGain" ? <span className="cv-pill mute">{t("batchCompress.notWritten")}</span>
              : error ? <span className="cv-end is-err"><Icon name="alert" /></span>
              : outcome?.kind === "written" ? <span className="cv-end is-ok"><Icon name="checkCircle" /></span>
              : busy && event?.kind === "verifying" ? <span className="cv-meta">{t(event.total === 1 ? "convert.pageProgressOne" : "convert.pageProgress", { done: event.done, count: event.total })}</span> : null}
            <button type="button" className="cv-rm" disabled={frozen} aria-label={t("merge.remove", { name })} title={t("convert.remove")}
              onClick={() => dispatch({ t: "set", ids: hist.ids.filter((file) => file !== id) })}><Icon name="x" /></button>
          </div>;
        })}
      </div>}
      <aside className="cv-opts cv-col" aria-label={t("convert.options")}>
        <fieldset className="cv-fields" disabled={frozen}>
          <section className="cv-og">
            <h3 className="lbl">{t("compress.level")}</h3>
            <div className="bs-modes" role="radiogroup" aria-label={t("compress.level")}>
              {LEVELS.map((choice) => <label className="bs-mode cv-choice" key={choice}>
                <input type="radio" name={levelGroup} checked={level === choice} onChange={() => setLevel(choice)} />
                <span className="bs-radio" aria-hidden="true" />
                <span className="bs-mode-t"><b>{t(`compress.${choice}`)}</b><small>{t(`compress.${choice}Desc`)}</small></span>
              </label>)}
            </div>
          </section>
          {level !== "light" && <p className="cv-note"><Icon name="warnTriangle" />{t("compress.warning")}</p>}
          <p className="cv-note"><Icon name="info" />{noteParts(t("batchCompress.note"))}</p>
        </fieldset>
      </aside>
    </div>
  </Sheet>;
}

// Çıktı adı kalıbı (<ad>-sikistirilmis.pdf) satır sonunda "-" yerinden bölünmesin.
function noteParts(text: string) {
  return text.split(/(<[^>]+>\S*?\.pdf)/).map((part, i) => i % 2 ? <span key={i} style={{ whiteSpace: "nowrap" }}>{part}</span> : part);
}
