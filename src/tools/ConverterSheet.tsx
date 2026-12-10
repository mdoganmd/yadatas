import { open } from "@tauri-apps/plugin-dialog";
import { type MutableRefObject, type ReactNode, useCallback, useEffect, useId, useLayoutEffect, useReducer, useRef, useState } from "react";
import { batchExport, batchMarkdownPdf, batchOcr, batchOfficePdf, batchUdfPdf, cancelConvert, closeDocument, convertFiles, CoreError, documentProperties, ocrLanguages, onBatchExportProgress, onBatchMarkdownProgress, onBatchOcrProgress, onBatchOfficeProgress, onBatchUdfProgress, officeApps,
  fileSizes, onConvertProgress, openOutputFolder, openWorkspace, probeImages, type BatchExportOutcome, type BatchMarkdownOutcome, type BatchOcrOutcome, type BatchOfficeOutcome, type BatchUdfOutcome, type OfficeApps, type BatchTextProgress,
  type ConvertImageFormat, type ConvertJob, type ConvertPageSize, type ConvertProgress, type ConvertResult, type ErrorCode, type ImageProbe, type MarkdownPrefs, type OcrLanguages, type Settings } from "../api/core";
import { currentLang, t, type Lang, type MessageKey } from "../i18n";
import { tr } from "../i18n/tr";
import { Icon } from "../icons/Icon";
import { missingLangLines } from "../ocr/ocrText";
import { formatBytes } from "../props/format";
import type { NoticeOpts } from "../shell/NoticeBar";
import type { ResultInfo } from "../shell/ResultCard";
import { Sheet } from "../shell/Sheet";
import { usePointerReorder } from "../shell/usePointerReorder";
import { converters, fileExtension, officeRowIcon, pdfOutputStem } from "./converters";
import { FilePassword } from "./FilePassword";
import { histReducer, inField, moveFile, pickPaths } from "./fileList";
import { folderOf, resolveOutputDir } from "./output";
import { RangeError } from "./RangeError";
import { parseRanges } from "./ranges";

type AddFiles = (paths: string[]) => void;
interface Props {
  settings: Settings;
  addRef: MutableRefObject<AddFiles | null>;
  takePendingPaths?(): string[];
  jobGate: MutableRefObject<boolean>;
  hidden: boolean;
  confirmSignedFiles(names: string[]): Promise<boolean>;
  onClose(): void;
  /** Office → PDF bitişinde yazılan PDF'ler Birleştir'e aktarılır. */
  onMergeOutputs?(paths: string[]): void;
  onNotice(text: string, opts?: NoticeOpts): void;
  onPreferenceChange?(patch: Partial<Pick<Settings, "markdown">>): void;
  onResult(result: ResultInfo): void;
}
interface Item { id: number; path: string }
type PdfCheck = { state: "loading" } | { state: "locked"; wrong: boolean }
  | { state: "ready"; pageCount: number; fileSize: number | null; signed: boolean; encrypted: boolean; password?: string } | { state: "failed"; code: ErrorCode };
interface Running { id: string; started: boolean; cancelled: boolean }
type TextKind = "pdfToOcrPdf" | "pdfToDocx" | "pdfToTxt" | "pdfToMd";
type ExportKind = Exclude<TextKind, "pdfToOcrPdf">;
type BatchKind = TextKind | "mdToPdf" | "officeToPdf" | "udfToPdf";
type Outcome = BatchOcrOutcome | BatchExportOutcome | BatchMarkdownOutcome | BatchOfficeOutcome | BatchUdfOutcome;
/** Çıktı türüne göre metinler ve çağrı değeri; Word ve metin satırları eskisiyle aynı, Markdown kendi anahtarlarını kullanır. */
const EXPORT: Record<ExportKind, { kind: "docx" | "txt" | "md"; noPassword: MessageKey; ocrHint: MessageKey; out: MessageKey }> = {
  pdfToDocx: { kind: "docx", noPassword: "convert.noPasswordWord", ocrHint: "convert.ocrOptionWord", out: "convert.outDocx" },
  pdfToTxt: { kind: "txt", noPassword: "convert.noPasswordText", ocrHint: "convert.ocrOptionText", out: "convert.outTxt" },
  pdfToMd: { kind: "md", noPassword: "convert.noPasswordMd", ocrHint: "convert.ocrOptionText", out: "convert.outMd" },
};
type MdPaper = "a4" | "letter";
type MdMargin = "narrow" | "normal" | "wide";
type MdSize = "small" | "normal" | "large";
/** Kayıtlı değer geçerli değilse varsayılana düşer. */
const isMd = (path: string) => ["md", "markdown"].includes(fileExtension(path));
const isOffice = (path: string) => converters.find((entry) => entry.id === "officeToPdf")!.accepts.includes(fileExtension(path));
const isUdf = (path: string) => fileExtension(path) === "udf";
const pick = <T extends string>(value: string | null | undefined, allowed: readonly T[], fallback: T): T => allowed.find((a) => a === value) ?? fallback;
type Note = { icon?: "lock" | "info" | "alert"; warn?: boolean; text: string };
/** OCR'lı PDF, Word ve metin çevirilerinin dosya başına bitiş görünümü. */
type RowDone = { meta: string; notes: Note[]; end: "ok" | "skip" | "fail"; error?: string };
interface Finished { dir: string | null; cancelled: boolean; rows: Record<number, RowDone>; missing: Lang[]; written: number; noScanned: number; merge: string[] }

const ERR = { kind: "error" } as const;
const groups = ["toPdf", "fromPdf"] as const;
const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;

function errorText(code: ErrorCode, page?: number): string {
  if (code === "image_invalid") return t("convert.imageInvalid");
  if (code === "file_too_large") return t("convert.fileTooLarge");
  if (code === "page_too_large" && page !== undefined) return t("convert.pageTooLarge", { page });
  const key = `error.${code}`;
  return t(Object.prototype.hasOwnProperty.call(tr, key) ? key as MessageKey : "error.internal");
}

/** Markdown satırı: sınır 50 MB; çözülemeyen dosya "okunamadı" der. */
const mdErrorText = (code: ErrorCode) => code === "file_too_large" ? t("convert.mdFileTooLarge") : code === "corrupt" ? t("convert.mdUnreadable") : errorText(code);
const errorCode = (error: unknown) => error instanceof CoreError ? error.code : "internal";
const pct = (p?: ConvertProgress) => p && p.total > 0 ? Math.min(100, Math.floor(p.done / p.total * 100)) : 0;
const percent = (value: number) => new Intl.NumberFormat(currentLang(), { style: "percent" }).format(value / 100);

function ProgressBar({ value, indet = false }: { value: number; indet?: boolean }) {
  return <span className={`cv-bar${indet ? " is-indet" : ""}`} aria-hidden="true">
    <i style={indet ? undefined : { width: `round(down, ${value}%, 1px)` }} />
  </span>;
}

type Choice<T> = { value: T; label: string; detail?: string };
function Choices<T extends string | number>({ label, choices, value, change, compact = false, segmented = false }:
  { label: string; choices: Choice<T>[]; value: T; change(value: T): void; compact?: boolean; segmented?: boolean }) {
  const name = useId();
  return <div className={segmented ? "dlg-choice" : "bs-modes"} role="radiogroup" aria-label={label}>
    {choices.map((choice) => <label key={choice.value} className={segmented ? undefined : `bs-mode cv-choice${compact ? " is-compact" : ""}`}>
      <input type="radio" name={name} checked={value === choice.value} onChange={() => change(choice.value)} />
      {segmented ? choice.label : <><span className="bs-radio" aria-hidden="true" />
        <span className="bs-mode-t"><b>{choice.label}</b>{choice.detail && <small>{choice.detail}</small>}</span></>}
    </label>)}
  </div>;
}

function OptionSection({ title, children }: { title: string; children: ReactNode }) {
  return <section className="cv-og"><h3 className="lbl">{title}</h3>{children}</section>;
}
const pair = <T extends string | number>(value: T, label: string, detail?: string): Choice<T> => ({ value, label, detail });

export function ConverterSheet({ settings, hidden, addRef, takePendingPaths, jobGate, confirmSignedFiles, onClose, onMergeOutputs, onNotice, onPreferenceChange, onResult }: Props) {
  const [type, setType] = useState(converters[0]);
  const [hist, dispatch] = useReducer(histReducer, { ids: [], past: [], future: [] });
  const [items, setItems] = useState<Record<number, Item>>({});
  const [checks, setChecks] = useState<Record<number, PdfCheck>>({});
  const [imageChecks, setImageChecks] = useState<Record<number, ImageProbe>>({});
  const [mdSizes, setMdSizes] = useState<Record<number, number | null>>({});
  const [size, setSize] = useState<ConvertPageSize>("a4");
  const [pdfOutput, setPdfOutput] = useState("single");
  const [enteredName, setName] = useState<string>();
  const name = enteredName ?? t("convert.defaultName");
  const [dir, setDir] = useState<string | null>(null);
  const [format, setFormat] = useState<ConvertImageFormat["kind"]>("png");
  const [tiffOutput, setTiffOutput] = useState("single");
  const [dpi, setDpi] = useState<96 | 150 | 300>(150);
  const [pages, setPages] = useState("all");
  const [rangeText, setRangeText] = useState("");
  const [busy, setBusy] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [progress, setProgress] = useState<Record<number, ConvertProgress & { noScan?: boolean; noTargets?: boolean }>>({});
  const [ocrOn, setOcrOn] = useState(true);
  const [paper, setPaper] = useState<MdPaper>(() => pick(settings.markdown?.paper, ["a4", "letter"], currentLang() === "en" ? "letter" : "a4"));
  const [mdMargin, setMdMargin] = useState<MdMargin>(() => pick(settings.markdown?.margin, ["narrow", "normal", "wide"], "normal"));
  const [mdSize, setMdSize] = useState<MdSize>(() => pick(settings.markdown?.size, ["small", "normal", "large"], "normal"));
  const [stripHeaders, setStripHeaders] = useState(settings.markdown?.stripHeaders ?? true);
  const [langs, setLangs] = useState<OcrLanguages | null>(null);
  const [apps, setApps] = useState<OfficeApps | null>(null);
  const [finished, setFinished] = useState<Finished>();
  const finishedRef = useRef(false);
  const confirming = useRef(false);
  const nextId = useRef(1);
  const checked = useRef(new Set<number>());
  const probed = useRef(new Set<number>());
  const sized = useRef(new Set<number>());
  const preflightQueue = useRef(Promise.resolve());
  const active = useRef<Running | null>(null);
  const gone = useRef(false);
  const hintId = useId();
  const stripHintId = useId();
  const typeGroupId = useId();
  const noLangId = useId();
  const officeTipId = useId();
  const bodyRef = useRef<HTMLDivElement>(null);
  // İpucu kaydırılan sütunun dışında çizilir (kırpılmasın); konum tam piksele yuvarlanır.
  const [tip, setTip] = useState<{ left: number; top: number } | null>(null);
  const showTip = (row: HTMLElement) => {
    const body = bodyRef.current?.getBoundingClientRect(), at = row.getBoundingClientRect();
    // Satırın dikey ortası: (satır yüksekliği - ipucu yüksekliği) / 2, tam piksele yuvarlanır.
    const tipH = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--tip-h")) || 26;
    if (body) setTip({ left: Math.round(at.right - body.left), top: Math.round(at.top - body.top + (at.height - tipH) / 2) });
  };
  useEffect(() => { if (hidden) setTip(null); }, [hidden]);
  const imageInput = type.options === "imagesToPdf";
  const textKind = type.options === "pdfToOcrPdf" || type.options === "pdfToDocx" || type.options === "pdfToTxt" || type.options === "pdfToMd" ? type.options : null;
  const mdInput = type.options === "mdToPdf"; // Markdown girdisi PDF yoklamasından geçmez (görseller gibi)
  const officeInput = type.options === "officeToPdf";
  const udfInput = type.options === "udfToPdf";
  const fileInput = mdInput || officeInput || udfInput; // yalnız uzantıya bakılır; PDF yoklaması yok
  const batchKind: BatchKind | null = mdInput ? "mdToPdf" : officeInput ? "officeToPdf" : udfInput ? "udfToPdf" : textKind;
  const officeOff = !!apps && !apps.word && !apps.excel && !apps.powerpoint;
  const officeBlocked = officeInput && officeOff; // Office yokluğu yalnız Office girişini engeller
  // Yalnız değişen alan gönderilir; çekirdek alan alan birleştirir, iki pencere birbirinin seçimini ezmez.
  const saveMd = (patch: MarkdownPrefs) => onPreferenceChange?.({ markdown: patch });
  const noLang = langs !== null && !langs.tr && !langs.en;
  const ocrNow = ocrOn && !noLang;
  const frozen = busy || !!finished;
  const singlePdf = imageInput && pdfOutput === "single";
  const tiff = format === "tiff";
  const rangeMode = type.options === "pdfToImages" && pages === "range";
  const targetSetting = dir ?? (settings.outputMode === "fixed" ? settings.outputDir : null);

  const cancel = () => {
    const run = active.current;
    if (!run || run.cancelled) return;
    run.cancelled = true;
    setStopping(true);
    if (run.started) void cancelConvert(run.id).catch((err) => { if (!gone.current) onNotice(errorText(errorCode(err)), ERR); });
  };
  useEffect(() => {
    gone.current = false;
    return () => {
      gone.current = true;
      const run = active.current;
      if (!run || run.cancelled) return;
      run.cancelled = true;
      if (run.started) void cancelConvert(run.id).catch(() => {});
    };
  }, []);

  useEffect(() => {
    ocrLanguages().then((l) => { if (!gone.current) setLangs(l); }, () => {});
  }, []);
  useEffect(() => {
    officeApps().then((a) => { if (!gone.current) setApps(a); }, () => {});
  }, []);

  const typeRef = useRef(type);
  typeRef.current = type;
  const noticeRef = useRef(onNotice);
  noticeRef.current = onNotice;
  const officeOffRef = useRef(false);
  officeOffRef.current = officeOff;
  const addPaths = useCallback<AddFiles>((all) => {
    // Markdown → PDF yalnız .md/.markdown, Office → PDF yalnız Office dosyası alır; öteki türlerin davranışı değişmez.
    const only = typeRef.current.options === "mdToPdf" ? isMd : typeRef.current.options === "officeToPdf" ? isOffice : typeRef.current.options === "udfToPdf" ? isUdf : null;
    if (only && typeRef.current.options === "officeToPdf" && officeOffRef.current) return; // Office yok: eklenemez
    const paths = only ? all.filter(only) : all;
    if (paths.length < all.length && !gone.current) noticeRef.current(t(only === isMd ? "convert.mdOnlyMd" : only === isUdf ? "convert.udfOnlyUdf" : "convert.officeOnlyOffice"));
    if (gone.current || active.current || confirming.current || finishedRef.current || !paths.length) return;
    const fresh = paths.map((path) => ({ path, id: nextId.current++ }));
    setItems((old) => ({ ...old, ...Object.fromEntries(fresh.map((item) => [item.id, item])) }));
    dispatch({ t: "add", ids: fresh.map((item) => item.id) });
  }, []);

  const pending = useRef(takePendingPaths);
  pending.current = takePendingPaths;
  useLayoutEffect(() => {
    if (hidden) return;
    addRef.current = addPaths;
    addPaths(pending.current?.() ?? []);
    return () => { if (addRef.current === addPaths) addRef.current = null; };
  }, [addPaths, addRef, hidden]);

  const loadPdf = useCallback((item: Item, password?: string) => {
    const patch = (check: PdfCheck) => {
      if (!gone.current) setChecks((old) => ({ ...old, [item.id]: check }));
    };
    patch({ state: "loading" });
    preflightQueue.current = preflightQueue.current.then(async () => {
      if (gone.current) return;
      try {
        const doc = await openWorkspace(item.path, password);
        let fileSize: number | null = null;
        try { if (!gone.current) fileSize = (await documentProperties(doc.docId)).fileSize; }
        catch { /* Boyut bilgisi dönüşümü engellemez. */ }
        finally { await closeDocument(doc.docId).catch(() => {}); }
        patch({ state: "ready", pageCount: doc.pageCount, fileSize, signed: doc.signed, encrypted: doc.encrypted, password });
      } catch (err) {
        const code = errorCode(err);
        patch(code === "needs_password" || code === "wrong_password"
          ? { state: "locked", wrong: password !== undefined && code === "wrong_password" }
          : { state: "failed", code });
      }
    });
  }, []);

  useEffect(() => {
    if (imageInput) {
      const fresh = hist.ids.filter((id) => !probed.current.has(id));
      if (!fresh.length) return;
      fresh.forEach((id) => probed.current.add(id));
      const paths = fresh.map((id) => items[id].path);
      preflightQueue.current = preflightQueue.current.then(async () => {
        if (gone.current) return;
        const results = await probeImages(paths).catch((err: unknown) => paths.map((path) => ({ path, code: errorCode(err) })));
        const byPath = new Map(results.map((result) => [result.path, result]));
        if (!gone.current) setImageChecks((old) => ({
          ...old,
          ...Object.fromEntries(fresh.map((id, index) => {
            const path = paths[index];
            return [id, byPath.get(path) ?? { path, code: "image_invalid" }];
          })),
        }));
      });
      return;
    }
    if (fileInput) return;
    for (const id of hist.ids) {
      const item = items[id];
      if (!type.accepts.includes(fileExtension(item.path)) || checked.current.has(id)) continue;
      checked.current.add(id);
      void loadPdf(item);
    }
  }, [hist.ids, items, type, imageInput, fileInput, loadPdf]);

  useEffect(() => {
    if (!fileInput) return;
    const fresh = hist.ids.filter((id) => !sized.current.has(id));
    if (!fresh.length) return;
    fresh.forEach((id) => sized.current.add(id));
    fileSizes(fresh.map((id) => items[id].path)).then((sizes) => {
      if (!gone.current) setMdSizes((old) => ({ ...old, ...Object.fromEntries(fresh.map((id, index) => [id, sizes[index] ?? null])) }));
    }, () => {});
  }, [hist.ids, items, fileInput]);

  useEffect(() => {
    if (hidden) return;
    const key = (e: KeyboardEvent) => {
      if (active.current || finishedRef.current || inField(e.target) || !e.ctrlKey || e.altKey || e.shiftKey) return;
      const k = e.key.toLowerCase();
      if (k === "z" || k === "y") { e.preventDefault(); dispatch({ t: k === "z" ? "undo" : "redo" }); }
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, [hidden]);

  /** Tür değişince yeni türün alamayacağı satırlar listeden çıkar (Markdown ↔ PDF, Office). */
  const selectType = (entry: (typeof converters)[number]) => {
    setType(entry);
    const drop = (path: string) => entry.options === "mdToPdf" ? !isMd(path) : entry.options === "officeToPdf" ? !isOffice(path) : entry.options === "udfToPdf" ? !isUdf(path)
      : isOffice(path) || isUdf(path) || (entry.accepts.includes("pdf") && isMd(path));
    const kept = hist.ids.filter((id) => !drop(items[id].path));
    if (kept.length !== hist.ids.length) {
      dispatch({ t: "set", ids: kept });
      if (entry.options === "officeToPdf") onNotice(t("convert.officeOnlyOffice"));
      if (entry.options === "udfToPdf") onNotice(t("convert.udfOnlyUdf"));
    }
  };
  const pickFiles = async () => {
    try { addPaths(await pickPaths(t(imageInput ? "convert.imageFilter" : mdInput ? "convert.mdFilter" : officeInput ? "convert.officeFilter" : udfInput ? "convert.udfFilter" : "dialog.pdfFilter"), type.accepts)); }
    catch (err) { if (!gone.current) onNotice(errorText(errorCode(err)), ERR); }
  };
  const pickDir = async () => {
    try {
      const selected = await open({ directory: true, defaultPath: targetSetting ?? undefined });
      if (!gone.current && !active.current && !confirming.current && !finishedRef.current && typeof selected === "string") setDir(selected);
    } catch (err) { if (!gone.current) onNotice(errorText(errorCode(err)), ERR); }
  };

  const rows = hist.ids.map((id) => {
    const item = items[id];
    const ext = fileExtension(item.path);
    const image = imageInput ? imageChecks[id] : undefined;
    const accepted = imageInput ? !(image && "code" in image && image.code === "image_unsupported") : type.accepts.includes(ext);
    const check = !imageInput && !fileInput && accepted ? checks[id] : undefined;
    return { ...item, accepted, check, image, size: fileInput ? mdSizes[id] ?? null : null };
  });
  const maxPages = rows.reduce((max, row) => row.check?.state === "ready" ? Math.max(max, row.check.pageCount) : max, 0);
  const range = rangeMode ? parseRanges(rangeText, maxPages, true) : null;
  const selected = range?.ok ? range.parts.flat() : null;
  const rangeProblem = range && (!range.ok ? range : !selected?.length && rangeText.trim()
    ? { ok: false as const, error: "outOfRange" as const, at: rangeText.trim() } : null);
  const inputs = rows.flatMap((row) => {
    if (!row.accepted || (imageInput ? !row.image || "code" in row.image : !fileInput && row.check?.state !== "ready")) return [];
    const pageCount = row.check?.state === "ready" ? row.check.pageCount : 0;
    const selectedPages = selected?.filter((page) => page < pageCount);
    return selectedPages?.length === 0 ? [] : [{ ...row, pages: selectedPages }];
  });
  const rowProblems = new Map<number, string>();
  for (const row of rows) {
    if (row.accepted && row.image && "code" in row.image) rowProblems.set(row.id, errorText(row.image.code));
    if (row.check?.state === "failed") rowProblems.set(row.id, errorText(row.check.code));
    if (row.check?.state === "ready" && selected) {
      const { pageCount } = row.check;
      if (!selected.some((page) => page < pageCount)) {
        rowProblems.set(row.id, t("split.err.outOfRange", { at: rangeText.trim(), pages: pageCount }));
      }
    }
  }
  const skipped = rows.filter((row) => !row.accepted);
  const lockedRows = rows.filter((row) => row.check?.state === "locked");
  const unsettled = rows.some((row) => row.accepted && (imageInput ? !row.image : !fileInput && (!row.check || row.check.state === "loading")));
  const stem = singlePdf ? pdfOutputStem(name) : null;
  const canRun = !officeBlocked && inputs.length > 0 && !unsettled && (!singlePdf || stem !== null) && !rangeProblem;
  const done = inputs.filter((row) => progress[row.id]?.outcome?.kind === "done").length;
  const failureCount = inputs.filter((row) => progress[row.id]?.outcome?.kind === "failed").length;
  // Sayfa olayı gelmeyen dosya (OCR kapalı ya da taranmış sayfası yok) işlenirken yüzde bilinmez: satırda belirsiz çubuk.
  const isIndet = (id: number) => { const e = progress[id]; if (fileInput) return !!e && !e.outcome; return !!textKind && !!e && !e.outcome && !e.noScan && e.total === 0 && (!(textKind === "pdfToOcrPdf" || ocrNow) || !!e.noTargets); };
  // "OCR hazırlanıyor…" sürerken (sayfa sayısı henüz yok) satırda çubuk yok: sağ sütun metni yer tutar, sol sütunda dosyanın bilgi satırı kalır.
  const isPreparing = (id: number) => { const e = progress[id]; return !!textKind && !!e && !e.outcome && !e.noScan && e.total === 0 && !e.noTargets && (textKind === "pdfToOcrPdf" || ocrNow); };
  const anyIndet = inputs.some((row) => isIndet(row.id) || isPreparing(row.id));
  const finishedFiles = inputs.filter((row) => progress[row.id]?.outcome || progress[row.id]?.noScan).length;
  // Bu durumda Toplam biten dosya sayısına göre belirli; tek dosyada o da belirsiz.
  const waiting = !!batchKind && busy && inputs.every((row) => !progress[row.id]); // hiçbir dosya başlamadı: tek dosyada Toplam %0 göstermez
  const totalIndet = (anyIndet || waiting) && inputs.length === 1;
  const overall = anyIndet ? Math.round(finishedFiles / inputs.length * 100)
    : inputs.length ? Math.round(inputs.reduce((sum, row) => sum + pct(progress[row.id]), 0) / inputs.length) : 0;
  const writingPdf = busy && singlePdf && inputs.length > 0 && inputs.every(({ id }) => {
    const event = progress[id];
    return event && event.total > 0 && event.done === event.total;
  }) && inputs.some(({ id }) => {
    const outcome = progress[id].outcome;
    return !outcome || outcome.kind === "done";
  });

  /** Başarısız satır metni: hiçbir sayfa tanınamadıysa sayfa sayısı, yoksa hata kodu. */
  const failText = (code: Parameters<typeof errorText>[0], page?: number, pages?: number) =>
    code === "udf_open_failed" ? t("error.office_open_failed") : pages ? t(pages === 1 ? "convert.ocrPagesFailedOne" : "convert.ocrPagesFailed", { count: pages }) : errorText(code, page);

  /** Bir dosyanın bitiş satırı: yazılan ad, notlar ve uyarılar. */
  const describe = (row: (typeof inputs)[number], outcome: Outcome, kind: BatchKind): RowDone => {
    if (outcome.kind === "failed") return { meta: "", notes: [], end: "fail", error: kind === "mdToPdf" ? mdErrorText(outcome.code) : failText(outcome.code, undefined, "pages" in outcome ? outcome.pages : undefined) };
    if (outcome.kind === "noScannedPages") return { meta: t("ocr.noScanned"), notes: [], end: "skip" };
    if (kind === "officeToPdf" || kind === "udfToPdf") return { meta: [row.size !== null ? formatBytes(row.size) : null, baseName(outcome.path)].filter(Boolean).join(" · "), notes: [], end: "ok" };
    if ("webImages" in outcome) { // yalnız Markdown → PDF sonucunda var
      const notes: Note[] = [];
      if (outcome.failedImages > 0) notes.push({ icon: "alert", warn: true, text: t("convert.mdFailedImages", { n: outcome.failedImages }) });
      if (outcome.webImages > 0) notes.push({ icon: "info", warn: true, text: t("convert.mdWebImages", { n: outcome.webImages }) });
      if (outcome.decoded1254) notes.push({ icon: "info", warn: true, text: t("convert.mdDecoded1254") });
      if (outcome.empty) notes.push({ icon: "info", warn: true, text: t("convert.mdEmpty") });
      if (outcome.overflowedTables > 0) notes.push({ icon: "alert", warn: true, text: t("convert.mdOverflowedTables", { n: outcome.overflowedTables }) });
      return { meta: [row.size !== null ? formatBytes(row.size) : null, baseName(outcome.path)].filter(Boolean).join(" · "), notes, end: "ok" };
    }
    const ready = row.check?.state === "ready" ? row.check : null;
    const recognized = "ocrPages" in outcome ? outcome.ocrPages : "recognized" in outcome ? outcome.recognized : 0;
    const failed = "ocrFailed" in outcome ? outcome.ocrFailed : "failed" in outcome ? outcome.failed : 0;
    const notes: Note[] = [];
    if (recognized > 0) notes.push({ text: t("convert.ocrRecognized") });
    if (failed > 0) notes.push({ icon: "alert", warn: true, text: t(failed === 1 ? "convert.ocrPagesFailedOne" : "convert.ocrPagesFailed", { count: failed }) });
    if (kind !== "pdfToOcrPdf" && kind !== "mdToPdf" && ready?.encrypted) notes.push({ icon: "lock", warn: true, text: t(EXPORT[kind].noPassword) });
    if ("empty" in outcome && outcome.empty) notes.push({ icon: "info", warn: true, text: t(ocrNow || noLang ? "convert.emptyTextOcr" : "convert.emptyText") });
    if (kind === "pdfToMd" && "failedImages" in outcome && outcome.failedImages > 0) notes.push({ icon: "alert", warn: true, text: t("convert.pdfFailedImages", { n: outcome.failedImages }) });
    const meta = [ready ? t(ready.pageCount === 1 ? "convert.onePage" : "organize.pages", { count: ready.pageCount }) : null, baseName(outcome.path)].filter(Boolean).join(" · ");
    return { meta, notes, end: "ok" };
  };

  /** OCR'lı PDF, Word, metin ve Markdown çevirileri; sonuç pencerede kalır (Toplu sıkıştır gibi). */
  const runText = async (kind: BatchKind) => {
    if (!canRun || active.current || confirming.current || finishedRef.current) return;
    if (jobGate.current) { onNotice(errorText("convert_busy"), ERR); return; }
    if (kind === "pdfToOcrPdf") {
      // OCR'lı PDF yeniden yazıldığı için imzalı kaynaklar için soru bir kez, toplu olarak sorulur.
      const signed = inputs.flatMap((row) => row.check?.state === "ready" && row.check.signed ? [baseName(row.path)] : []);
      if (signed.length) {
        confirming.current = true;
        try { if (!await confirmSignedFiles(signed) || gone.current) return; }
        finally { confirming.current = false; }
        if (jobGate.current) { onNotice(errorText("convert_busy"), ERR); return; }
      }
    }
    const state: Running = { id: crypto.randomUUID(), started: false, cancelled: false };
    active.current = state;
    jobGate.current = true;
    setBusy(true);
    setProgress({});
    let off: (() => void) | undefined;
    const update = (event: BatchTextProgress<Outcome>) => {
      const input = inputs[event.file];
      if (!input || gone.current || active.current !== state || state.cancelled) return;
      const next: ConvertProgress & { noScan?: boolean; noTargets?: boolean } = event.kind === "started" ? { file: event.file, done: 0, total: 0 }
        : event.kind === "noOcrTargets" ? { file: event.file, done: 0, total: 0, noTargets: true }
        : event.kind === "page" ? { file: event.file, done: event.done, total: event.total }
        : event.outcome.kind === "noScannedPages" ? { file: event.file, done: 1, total: 1, noScan: true }
        : { file: event.file, done: 1, total: 1, outcome: event.outcome.kind === "failed" ? { kind: "failed", code: event.outcome.code, pages: "pages" in event.outcome ? event.outcome.pages : undefined } : { kind: "done", files: 1 } };
      setProgress((old) => ({ ...old, [input.id]: next }));
    };
    try {
      const besideSource = dir === null && settings.outputMode === "source";
      const outDir = besideSource ? null : dir ?? await resolveOutputDir(settings, inputs[0].path);
      if (!besideSource && !outDir) return;
      const jobInputs = inputs.map((row) => ({ path: row.path, password: row.check?.state === "ready" ? row.check.password : undefined }));
      if (state.cancelled) return;
      off = kind === "pdfToOcrPdf" ? await onBatchOcrProgress(update, state.id)
        : kind === "mdToPdf" ? await onBatchMarkdownProgress(update, state.id)
        : kind === "officeToPdf" ? await onBatchOfficeProgress(update, state.id)
        : kind === "udfToPdf" ? await onBatchUdfProgress(update, state.id) : await onBatchExportProgress(update, state.id);
      if (state.cancelled) return;
      state.started = true;
      const result = kind === "pdfToOcrPdf" ? await batchOcr({ inputs: jobInputs, outDir }, state.id)
        : kind === "mdToPdf" ? { ...await batchMarkdownPdf({ inputs: inputs.map((row) => row.path), outDir: outDir ?? undefined, paper, margin: mdMargin, size: mdSize }, state.id), missingLangs: [] as Lang[] }
        : kind === "officeToPdf" ? { ...await batchOfficePdf({ inputs: inputs.map((row) => row.path), outDir }, state.id), missingLangs: [] as Lang[] }
        : kind === "udfToPdf" ? { ...await batchUdfPdf({ inputs: inputs.map((row) => row.path), outDir }, state.id), missingLangs: [] as Lang[] }
        : kind === "pdfToMd" ? await batchExport({ inputs: jobInputs, outDir, kind: "md", ocr: ocrNow, stripHeaders, language: currentLang() }, state.id)
        : await batchExport({ inputs: jobInputs, outDir, kind: EXPORT[kind].kind, ocr: ocrNow }, state.id);
      if (gone.current) return;
      const outcomes: Outcome[] = result.outcomes;
      const doneRows = Object.fromEntries(outcomes.map((outcome, index) => [inputs[index].id, describe(inputs[index], outcome, kind)]));
      const firstWritten = outcomes.find((outcome) => outcome.kind === "written");
      finishedRef.current = true;
      // Şifreler yalnız çeviri sırasında gerekir; bitince bellekten atılır.
      setChecks((old) => Object.fromEntries(Object.entries(old).map(([id, check]) => [id, check.state === "ready" ? { ...check, password: undefined } : check])));
      setFinished({
        dir: besideSource ? folderOf(firstWritten && "path" in firstWritten ? firstWritten.path : null) : outDir,
        cancelled: result.cancelled || state.cancelled, rows: doneRows, missing: result.missingLangs,
        written: outcomes.filter((outcome) => outcome.kind === "written").length,
        noScanned: outcomes.filter((outcome) => outcome.kind === "noScannedPages").length,
        merge: kind === "officeToPdf" || kind === "udfToPdf" ? outcomes.flatMap((outcome) => outcome.kind === "written" && "path" in outcome ? [outcome.path] : []) : [],
      });
    } catch (err) {
      if (gone.current) return;
      const code = errorCode(err);
      if (!state.cancelled || (state.started && code !== "cancelled")) onNotice(errorText(code), ERR);
    } finally {
      off?.();
      jobGate.current = false;
      active.current = null;
      if (!gone.current) { setBusy(false); setStopping(false); }
    }
  };
  const dropRef = useRef<HTMLButtonElement>(null);
  const refocus = useRef(false);
  useEffect(() => {
    if (refocus.current) { refocus.current = false; dropRef.current?.focus(); }
  });
  /** Yeni tur: liste ve sonuçlar sıfırlanır; tür, seçenekler ve çıktı klasörü kalır. */
  const startOver = () => {
    if (active.current || confirming.current) return;
    finishedRef.current = false;
    checked.current.clear();
    probed.current.clear();
    sized.current.clear();
    dispatch({ t: "reset" });
    setItems({}); setChecks({}); setImageChecks({}); setMdSizes({}); setProgress({}); setFinished(undefined); setStopping(false);
    refocus.current = true;
  };
  const showFolder = async () => {
    if (!finished?.dir) return;
    try { await openOutputFolder(finished.dir); }
    catch (err) { if (!gone.current) onNotice(errorText(errorCode(err)), ERR); }
  };

  const run = async () => {
    if (batchKind) return runText(batchKind);
    if (!canRun || active.current) return;
    if (jobGate.current) { onNotice(errorText("convert_busy"), ERR); return; }
    const state: Running = { id: crypto.randomUUID(), started: false, cancelled: false };
    active.current = state;
    jobGate.current = true;
    setBusy(true);
    setProgress({});
    let off: (() => void) | undefined;
    let outDir: string | null = null;
    let jobError: string | null = null;
    let converted: ConvertResult = { files: [], failed: [], skipped: [], cancelled: false };
    try {
      outDir = dir ?? await resolveOutputDir(settings, inputs[0].path);
      if (!state.cancelled && !outDir) return;
      if (outDir && !state.cancelled) {
        off = await onConvertProgress((events) => {
          if (!gone.current && active.current === state && !state.cancelled) {
            const updates = events.flatMap((event) => {
              const input = inputs[event.file];
              return input ? [[input.id, event] as const] : [];
            });
            setProgress((old) => ({ ...old, ...Object.fromEntries(updates) }));
          }
        }, state.id);
        if (!state.cancelled) {
          const imageFormat: ConvertImageFormat = format === "tiff" ? { kind: "tiff", singleFile: tiffOutput === "single" } : { kind: format };
          const job: ConvertJob = imageInput
            ? stem !== null
              ? { kind: "imagesToPdf", inputs: inputs.map((r) => r.path), size, outDir, separate: false, outStem: stem }
              : { kind: "imagesToPdf", inputs: inputs.map((r) => r.path), size, outDir, separate: true }
            : { kind: "pdfToImages", inputs: inputs.map((r) => ({
              path: r.path, password: r.check?.state === "ready" ? r.check.password : undefined, pages: r.pages,
            })), dpi, format: imageFormat, outDir };
          state.started = true;
          converted = await convertFiles(job, state.id);
        }
      }
    } catch (err) {
      if (gone.current) return;
      const code = errorCode(err);
      if (!state.cancelled || (state.started && code !== "cancelled")) {
        const reason = errorText(code);
        if (!state.started) { onNotice(reason, ERR); return; }
        jobError = reason;
      }
    } finally {
      off?.();
      jobGate.current = false;
      active.current = null;
      if (!gone.current) { setBusy(false); setStopping(false); }
    }
    if (gone.current) return;

    const errors = rows.flatMap((row) => {
      const problem = rowProblems.get(row.id);
      return problem ? [t("convert.failureResult", { name: baseName(row.path), reason: problem })] : [];
    });
    errors.push(...converted.failed.map((failure) => t("convert.failureResult", { name: baseName(failure.path), reason: errorText(failure.code, failure.page) })));
    if (jobError) errors.push(jobError);
    const skippedNames = [...skipped.map((row) => row.path), ...converted.skipped].map(baseName);
    const cancelled = converted.cancelled || state.cancelled;
    onResult({
      kind: "convert", dir: outDir ?? "", files: converted.files, warnings: [], errors,
      skipped: skippedNames, locked: lockedRows.map((row) => baseName(row.path)), cancelled,
      output: singlePdf ? "singlePdf" : imageInput ? "pdfs" : "images",
    });
    onClose();
  };
  const close = () => { if (active.current) cancel(); else onClose(); };
  const move = (i: number, at: number) => dispatch({ t: "set", ids: moveFile(hist.ids, i, at) });
  const { dragging, dropAt, bind } = usePointerReorder({
    enabled: !frozen && !hidden, list: hist.ids, cardSel: ".cv-row", handle: ".cv-grip", axis: "y",
    onDrop: (i, at) => { if (!active.current && !finishedRef.current) move(i, at); },
    clean: (ghost) => { ghost.querySelectorAll("form, button").forEach((node) => node.remove()); },
  });

  const outputLabel = t("convert.output");
  const outputChoices = (tiffChoices: boolean) => [
    pair("single", t(tiffChoices ? "convert.singleTiff" : "convert.singlePdf"), t(tiffChoices ? "convert.singleTiffHint" : "convert.singlePdfHint")),
    pair("separate", t(tiffChoices ? "convert.separateTiff" : "convert.separatePdf"), t(tiffChoices ? "convert.separateTiffHint" : "convert.separatePdfHint")),
  ];
  const outputOptions = (isTiff: boolean) => <OptionSection title={outputLabel}>
    <Choices<string> label={outputLabel} choices={outputChoices(isTiff)} value={isTiff ? tiffOutput : pdfOutput} change={isTiff ? setTiffOutput : setPdfOutput} />
  </OptionSection>;
  const errorCount = rowProblems.size + failureCount;
  const skipCount = rows.length - inputs.length;
  const finishedErrors = finished ? Object.values(finished.rows).filter((row) => row.end === "fail").length : 0;
  const summary = finished
    ? <><strong>{finished.written} / {t(inputs.length === 1 ? "convert.fileCountOne" : "convert.fileCount", { count: inputs.length })}</strong>{" "}{t("convert.converted")}
        {finished.noScanned > 0 && <> · {t("convert.noScannedCount", { count: finished.noScanned })}</>}
        {finishedErrors > 0 && <> · <span className="cv-problems">{t(finishedErrors === 1 ? "convert.errorCountOne" : "convert.errorCount", { count: finishedErrors })}</span></>}</>
    : busy
    ? <><strong>{done} / {t(inputs.length === 1 ? "convert.fileCountOne" : "convert.fileCount", { count: inputs.length })}</strong>{" "}{t("convert.converted")}
        {errorCount > 0 && <> · <span className="cv-problems">{t(errorCount === 1 ? "convert.errorCountOne" : "convert.errorCount", { count: errorCount })}</span></>}</>
    : rows.length === 0 ? t("convert.empty") : <>{t(rows.length === 1 ? "convert.fileCountOne" : "convert.fileCount", { count: rows.length })} · <strong>{t("convert.readyCount", { count: inputs.length })}</strong>
        {!unsettled && skipCount > 0 && <> · {t("convert.skipCount", { count: skipCount })}</>}</>;

  const dropHint: MessageKey = imageInput ? "convert.imageDropHint" : type.options === "pdfToOcrPdf" ? "convert.ocrDropHint"
    : type.options === "pdfToDocx" ? "convert.wordDropHint" : type.options === "pdfToTxt" ? "convert.textDropHint"
    : type.options === "pdfToMd" ? "convert.markdownDropHint" : type.options === "mdToPdf" ? "convert.mdDropHint" : officeInput ? "convert.officeDropHint" : udfInput ? "convert.udfDropHint" : "convert.pdfDropHint";
  return <Sheet title={t("convert.title")} summary={summary} note={finished?.cancelled ? t("convert.cancelled") : undefined} hidden={hidden} onClose={close}
    headerRight={<>
      <button type="button" className="btn sec" disabled={frozen || officeBlocked} onClick={() => void pickFiles()}><Icon name="filePlus" />{t("merge.add")}</button>
      <div className="org-vsep" />
      <button type="button" className="ib" aria-label={t("organize.undo")} title={t("organize.undo")} disabled={frozen || !hist.past.length} onClick={() => dispatch({ t: "undo" })}><Icon name="undo" /></button>
      <button type="button" className="ib" aria-label={t("organize.redo")} title={t("organize.redo")} disabled={frozen || !hist.future.length} onClick={() => dispatch({ t: "redo" })}><Icon name="redo" /></button>
    </>}
    footerLeft={<div className="cv-fl">
      {!busy && singlePdf && <label className="field bb-oname">
        <span className="bb-flbl">{t("merge.nameLabel")}</span>
        <input value={name} spellCheck={false} aria-label={t("merge.nameAria")} aria-invalid={stem === null}
          title={stem === null ? t("error.invalid_name") : undefined} onChange={(e) => setName(e.target.value)} />
      </label>}
      {!busy && singlePdf && stem === null && <span className="cv-problems" role="alert">{t("error.invalid_name")}</span>}
      <button type="button" className="ib" disabled={frozen} aria-label={t("merge.folder")} title={targetSetting ?? t("merge.folder")}
        onClick={() => void pickDir()}><Icon name="folder" /></button>
      {writingPdf ? <span className="cv-total" role="status"><Icon name="ring" />{t("convert.writingPdf")}</span>
        : busy ? <span className="cv-total" role="progressbar" aria-label={t("convert.total")} aria-valuenow={totalIndet ? undefined : overall}>
        <Icon name="ring" /><span>{t("convert.total")}</span><ProgressBar value={overall} indet={totalIndet} />{!totalIndet && <strong>{percent(overall)}</strong>}
      </span> : <span className="bb-flbl cv-out" title={targetSetting ?? undefined}>
        {t("convert.outputFolder", { folder: targetSetting ?? t(settings.outputMode === "source" ? "convert.sourceFolder" : settings.outputMode === "ask" ? "settings.outputAsk" : "settings.outputNone") })}
      </span>}
    </div>}
    footerRight={finished ? <>
      <button type="button" className="btn sec" onClick={startOver}>{t("convert.again")}</button>
      {onMergeOutputs && finished.merge.length >= 2 && <button type="button" className="btn sec" onClick={() => onMergeOutputs(finished.merge)}><Icon name="merge" />{t("home.merge")}</button>}
      {finished.dir && <button type="button" className="btn sec" onClick={() => void showFolder()}>{t("convert.showFolder")}</button>}
      <button type="button" className="btn primary" onClick={onClose}>{t("result.ok")}</button>
    </> : <>
      <button type="button" className="btn sec" disabled={stopping} onClick={close}>{t("convert.cancel")}</button>
      <button type="button" className="btn primary" disabled={busy || !canRun} onClick={() => void run()}>{t("convert.run")}</button>
    </>}>
    <div className="cv-body" ref={bodyRef}>
      <nav className="cv-types cv-col" onScroll={() => setTip(null)} role="radiogroup" aria-label={t("convert.type")}>
        {groups.map((group) => <div className="cv-type-group" key={group}>
          <span className="lbl">{t(group === "toPdf" ? "convert.toGroup" : "convert.fromGroup")}</span>
          {converters.filter((entry) => entry.group === group).map((entry) => {
            const dim = entry.id === "officeToPdf" && officeOff; // soluk ama seçilebilir (OCR'ın disabled'ından ayrı)
            return <label className={`cv-type${dim ? " is-dim" : ""}`} key={entry.id}
              onMouseEnter={dim ? (e) => showTip(e.currentTarget) : undefined} onMouseLeave={dim ? () => setTip(null) : undefined}>
              <input type="radio" name={typeGroupId} checked={type.id === entry.id} aria-describedby={entry.id === "pdfToOcrPdf" && noLang ? noLangId : dim ? officeTipId : undefined}
                onFocus={dim ? (e) => showTip(e.currentTarget.parentElement!) : undefined} onBlur={dim ? () => setTip(null) : undefined}
                aria-disabled={dim || undefined} disabled={frozen || (entry.id === "pdfToOcrPdf" && noLang)} onChange={() => selectType(entry)} />
              <Icon name={entry.icon} /><span>{t(entry.label)}</span>
            </label>;
          })}
          {group === "fromPdf" && noLang && <div className="cv-type-warn" id={noLangId}><Icon name="alert" /><span>{t("convert.ocrNoLang")}</span></div>}
        </div>)}
      </nav>
      {officeInput && officeOff ? <div className="cv-emptywrap">
        <div className="drop bb-empty"><span className="dico"><Icon name="alert" /></span><span className="dt">{t("convert.officeMissingBody")}</span></div>
      </div> : rows.length === 0 ? <div className="cv-emptywrap">
        <button type="button" ref={dropRef} className="drop bb-empty is-click" onClick={() => void pickFiles()}>
          <span className="dico"><Icon name="upload" /></span>
          <span className="dt">{t(imageInput ? "convert.imageDrop" : mdInput ? "convert.mdDrop" : officeInput ? "convert.officeDrop" : udfInput ? "convert.udfDrop" : "convert.pdfDrop")}</span>{" "}
          <span className="bb-flbl">{t(dropHint)}</span>
          <span className="btn sec" aria-hidden="true"><Icon name="filePlus" />{t("drop.choose")}</span>
        </button>
      </div> : <>
        <span id={hintId} className="sr-only">{t("merge.reorderHint")}</span>
        <div className="cv-files cv-col" role="list" aria-label={t("convert.files")}>
          {rows.map((row, index) => {
            const fileName = baseName(row.path);
            const locked = row.check?.state === "locked";
            const event = busy ? progress[row.id] : undefined;
            const outcome = event?.outcome;
            const fin = finished?.rows[row.id];
            const error = fin ? fin.error : outcome?.kind === "failed" ? failText(outcome.code, outcome.page, outcome.pages) : rowProblems.get(row.id);
            const unsupported = !row.accepted || outcome?.kind === "skipped";
            const value = pct(event);
            const loading = row.accepted && (imageInput ? !row.image : !fileInput && (!row.check || row.check.state === "loading"));
            const queued = busy && !event && !error && !locked && !unsupported;
            const ext = fileExtension(row.path);
            const detectedFormat = row.image && ("code" in row.image ? row.image.format : row.image.kind.toUpperCase());
            const unsupportedFormat = detectedFormat ?? ext.toUpperCase();
            const meta = row.check?.state === "ready"
              ? [t(row.check.pageCount === 1 ? "convert.onePage" : "organize.pages", { count: row.check.pageCount }), row.check.fileSize !== null ? formatBytes(row.check.fileSize) : null]
                .filter(Boolean).join(" · ")
              : row.image && "kind" in row.image
                ? [row.image.kind.toUpperCase(), row.image.kind === "tiff"
                  ? t(row.image.frames === 1 ? "convert.onePage" : "organize.pages", { count: row.image.frames })
                  : row.image.height ? `${row.image.width}×${row.image.height}` : null, formatBytes(row.image.bytes)].filter(Boolean).join(" · ")
                : fileInput && row.size !== null ? (officeInput ? `${ext.toUpperCase()} · ${formatBytes(row.size)}` : formatBytes(row.size)) : "";
            const classes = `${unsupported ? " is-bad" : ""}${error ? " is-fail" : ""}${queued ? " is-queued" : ""}${dragging === index ? " is-ghost" : ""}`;
            return <div key={row.id} className={`cv-row${classes}${dropAt === index ? " is-before" : ""}${dropAt === rows.length && index === rows.length - 1 ? " is-after" : ""}`}
              role="listitem" tabIndex={frozen ? -1 : 0} aria-describedby={hintId} aria-busy={loading}
              aria-keyshortcuts="Control+ArrowUp Control+ArrowDown Control+Home Control+End"
              onKeyDown={(e) => {
                if (active.current || finishedRef.current || !e.ctrlKey || e.altKey || e.shiftKey || e.target !== e.currentTarget) return;
                const at = { ArrowUp: index - 1, ArrowDown: index + 2, Home: 0, End: rows.length }[e.key];
                if (at === undefined) return;
                e.preventDefault();
                move(index, Math.max(0, Math.min(at, rows.length)));
              }}
              {...bind(index)}>
              <span className="cv-grip" aria-hidden="true"><Icon name="grip" /></span>
              <span aria-hidden="true" className={`cv-th${locked ? " lock" : unsupported ? " bad" : imageInput ? " img" : mdInput ? " md" : officeInput || udfInput ? " off" : " pdf"}`}>
                {(locked || unsupported) ? <Icon name={locked ? "lock" : "alert"} /> : officeInput ? <Icon name={officeRowIcon(ext)} /> : udfInput && <Icon name="udfDoc" />}
              </span>
              <div className="cv-info">
                <span className="cv-name" title={fileName}>{fileName}</span>
                {fin && !error ? <>
                  <span className="cv-meta">{fin.meta}</span>
                  {fin.notes.length > 0 && <div className="cv-notes">{fin.notes.map((note) => <span key={note.text} className={`cv-subnote${note.warn ? " is-warn" : ""}`}>
                    {note.icon && <Icon name={note.icon} />}<span>{note.text}</span></span>)}</div>}
                </> : locked && row.check?.state === "locked" ? <>
                  <span className={`cv-meta cv-lock-label${!frozen && row.check.wrong ? " is-err" : ""}`} role={!frozen && row.check.wrong ? "alert" : undefined}>
                    {t(!frozen && row.check.wrong ? "error.wrong_password" : "convert.locked")}
                  </span>
                  {!frozen && <FilePassword name={fileName} wrong={row.check.wrong} onSubmit={(password) => void loadPdf(row, password)} />}
                </> : error ? <span className="cv-meta is-err">{error}</span>
                  : event?.noScan ? <span className="cv-meta">{t("ocr.noScanned")}</span>
                  : event && !outcome && !isPreparing(row.id) ? <span className="cv-prog" role="progressbar" aria-label={fileName} aria-valuenow={isIndet(row.id) ? undefined : value}>
                    <ProgressBar value={value} indet={isIndet(row.id)} />{!isIndet(row.id) && <b>{percent(value)}</b>}
                  </span> : <span className="cv-meta">{unsupported && unsupportedFormat ? t("convert.unsupportedFormat", { format: unsupportedFormat }) : meta}</span>}
              </div>
              {unsupported ? <span className={`cv-pill${busy ? " mute" : ""}`}>{t(busy ? "convert.willSkip" : "convert.unsupported")}</span>
                : error ? <span className="cv-end is-err"><Icon name="alert" /></span>
                : fin?.end === "skip" || event?.noScan ? <span className="cv-pill mute">{t("batchCompress.notWritten")}</span>
                : fin || outcome?.kind === "done" ? <span className="cv-end is-ok is-disc"><Icon name="check" /></span>
                : event && !imageInput ? <span className="cv-meta">{event.total === 0 ? (isPreparing(row.id) ? t("ocr.preparing") : officeInput || udfInput ? t("convert.officeWorking") : null)
                  : t(event.total === 1 ? "convert.pageProgressOne" : "convert.pageProgress", { done: event.done, count: event.total })}</span> : null}
              <button type="button" className="cv-rm" disabled={frozen} aria-label={t("merge.remove", { name: fileName })} title={t("convert.remove")}
                onClick={() => { if (!active.current) dispatch({ t: "set", ids: hist.ids.filter((id) => id !== row.id) }); }}><Icon name="x" /></button>
            </div>;
          })}
        </div>
      </>}
      {tip && <span className="cv-tip" aria-hidden="true" style={{ left: tip.left, top: tip.top }}>{t("convert.officeMissing")}</span>}
      {officeOff && <span id={officeTipId} className="sr-only">{t("convert.officeMissing")}</span>}
      <aside className="cv-opts cv-col" aria-label={t("convert.options")}>
        <fieldset className="cv-fields" disabled={frozen || (officeInput && officeOff)}>
          {textKind === "pdfToOcrPdf" ? <div className="cv-info-box"><Icon name="info" />
            <div><strong>{t("convert.ocrNoOptions")}</strong><p>{t("convert.ocrNoOptionsHint")}</p></div></div>
          : textKind ? <>
            <OptionSection title={t("convert.options")}>
              <div className="cv-sw-row">
                <div className="cv-sw-t"><b>{t("convert.ocrOption")}</b>
                  <small>{t(noLang ? "convert.ocrOptionOff" : EXPORT[textKind].ocrHint)}</small></div>
                <button type="button" className="sw" role="switch" aria-checked={ocrNow} aria-label={t("convert.ocrOption")}
                  disabled={noLang} onClick={() => setOcrOn((on) => !on)} />
              </div>
              {textKind === "pdfToMd" && <div className="cv-sw-row">
                <div className="cv-sw-t"><b>{t("convert.stripHeaders")}</b><small id={stripHintId}>{t("convert.stripHeadersHint")}</small></div>
                <button type="button" className="sw" role="switch" aria-checked={stripHeaders} aria-label={t("convert.stripHeaders")} aria-describedby={stripHintId}
                  onClick={() => { setStripHeaders(!stripHeaders); saveMd({ stripHeaders: !stripHeaders }); }} />
              </div>}
            </OptionSection>
            {textKind === "pdfToDocx" && <p className="cv-note"><Icon name="info" />{t("convert.wordNote")}</p>}
            <p className="cv-note"><Icon name="info" />{t(EXPORT[textKind].out)}</p>
          </> : officeInput ? <>
            <p className="cv-note is-word"><Icon name="officeText" />{t("convert.officeWordInfo")}</p>
            <p className="cv-note is-excel"><Icon name="officeGrid" />{t("convert.officeExcelInfo")}</p>
            <p className="cv-note is-ppt"><Icon name="officeSlide" />{t("convert.officePptInfo")}</p>
            <p className="cv-note"><Icon name="info" />{t("convert.officeMacros")}</p>
            <p className="cv-note"><Icon name="info" />{t("convert.outPdfFromOffice")}</p>
          </> : udfInput ? <>
            <p className="cv-note"><Icon name="info" />{t("convert.udfLook")}</p>
            <p className="cv-note"><Icon name="info" />{t("convert.udfSign")}</p>
            <p className="cv-note"><Icon name="info" />{t("convert.outPdfFromUdf")}</p>
          </> : mdInput ? <>
            <OptionSection title={t("convert.paper")}>
              <Choices<MdPaper> label={t("convert.paper")} compact choices={[pair("a4", "A4", "210 × 297 mm"), pair("letter", "Letter", "216 × 279 mm")]}
                value={paper} change={(value) => { setPaper(value); saveMd({ paper: value }); }} />
            </OptionSection>
            <OptionSection title={t("convert.margin")}>
              <Choices<MdMargin> label={t("convert.margin")} segmented choices={[pair("narrow", t("convert.narrow")), pair("normal", t("convert.normal")), pair("wide", t("convert.wide"))]}
                value={mdMargin} change={(value) => { setMdMargin(value); saveMd({ margin: value }); }} />
            </OptionSection>
            <OptionSection title={t("convert.textSize")}>
              <Choices<MdSize> label={t("convert.textSize")} segmented choices={[pair("small", t("convert.small")), pair("normal", t("convert.normal")), pair("large", t("convert.large"))]}
                value={mdSize} change={(value) => { setMdSize(value); saveMd({ size: value }); }} />
            </OptionSection>
            <p className="cv-note"><Icon name="info" />{t("convert.outPdfFromMd")}</p>
          </> : imageInput ? <>
            <OptionSection title={t("convert.pageSize")}>
              <Choices<ConvertPageSize> label={t("convert.pageSize")} compact choices={[pair("a4", "A4", "210 × 297 mm"), pair("letter", "Letter", "216 × 279 mm"), pair("native", t("convert.nativeSize"))]}
                value={size} change={setSize} />
            </OptionSection>
            {outputOptions(false)}
          </> : <>
            <OptionSection title={t("convert.format")}>
              <Choices<ConvertImageFormat["kind"]> label={t("convert.format")} segmented choices={[pair("png", "PNG"), pair("jpeg", "JPEG"), pair("tiff", "TIFF")]} value={format} change={setFormat} />
            </OptionSection>
            {tiff && outputOptions(true)}
            <OptionSection title={t("convert.quality")}>
              <Choices<96 | 150 | 300> label={t("convert.quality")} compact segmented={tiff} choices={([96, 150, 300] as const).map((value, index) =>
                pair(value, tiff ? `${value} dpi` : t((["convert.screen", "convert.normal", "convert.print"] as const)[index]), tiff ? undefined : `${value} dpi`))}
                value={dpi} change={setDpi} />
            </OptionSection>
            <OptionSection title={t("convert.pages")}>
              <Choices<string> label={t("convert.pages")} segmented choices={[pair("all", t("convert.all")), pair("range", t("convert.range"))]} value={pages} change={setPages} />
              {rangeMode && <><label className="field bs-field"><span className="bb-flbl">{t("convert.range")}</span>
                <input value={rangeText} placeholder="1-3, 7" spellCheck={false} aria-label={t("convert.pageRange")}
                  aria-invalid={!!rangeProblem && rangeProblem.error !== "empty"} onChange={(e) => setRangeText(e.target.value)} />
              </label>{rangeProblem && <RangeError problem={rangeProblem} pageCount={maxPages} />}</>}
            </OptionSection>
            {!tiff && <p className="cv-note"><Icon name="info" />{t("convert.subfolders")}</p>}
          </>}
        </fieldset>
        {finished?.missing.length ? missingLangLines(finished.missing).map((line) => <p key={line} className="cv-note is-warn"><Icon name="alert" />{line}</p>) : null}
      </aside>
    </div>
  </Sheet>;
}
