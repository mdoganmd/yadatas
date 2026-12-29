import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { currentLang, type Lang } from "../i18n";

export type ErrorCode =
  | "not_found"
  | "needs_password"
  | "wrong_password"
  | "password_too_long"
  | "password_invalid"
  | "corrupt"
  | "page_out_of_range"
  | "cancelled"
  | "open_in_other_window"
  | "unknown_document"
  | "invalid_pages"
  | "invalid_dpi"
  | "file_too_large"
  | "target_exists"
  | "target_open"
  | "recovery_already_open"
  | "target_is_source"
  | "invalid_name"
  | "locked"
  | "disk_full"
  | "read_only"
  | "source_changed"
  | "verify_failed"
  | "encryption_keep_failed"
  | "saved_reopen_failed"
  | "placed_not_reopened"
  | "no_printer"
  | "print_failed"
  | "print_busy"
  | "convert_busy"
  | "ocr_busy"
  | "ocr_unavailable"
  | "invalid_mark"
  | "mark_not_found"
  | "image_too_large"
  | "image_invalid"
  | "image_unsupported"
  | "page_too_large"
  | "page_info_invalid"
  | "foreign_watermark_not_found"
  | "page_info_slot_conflict"
  | "marks_verify_failed"
  | "mark_write_failed"
  | "field_not_found"
  | "field_invalid"
  | "form_verify_failed"
  | "flatten_same_file"
  | "draft_not_found"
  | "draft_invalid"
  | "redact_refused"
  | "correction_pending"
  | "redact_failed"
  | "redact_verify_failed"
  | "redact_unsupported_content"
  | "redact_unsupported_image"
  | "redact_pending"
  | "edit_pending"
  | "edit_refused"
  | "signature_store_failed"
  | "signature_limit"
  | "busy"
  | "badQuad"
  | "badAdjust"
  | "office_encrypted"
  | "office_open_failed"
  | "office_word_missing"
  | "office_excel_missing"
  | "office_powerpoint_missing"
  | "office_empty"
  | "office_unresponsive"
  | "office_timeout"
  | "udf_open_failed"
  | "changed_on_disk"
  | "unsupported"
  | "read_only_udf"
  | "internal";

const CODES: readonly string[] = [
  "not_found",
  "needs_password",
  "wrong_password",
  "password_too_long",
  "password_invalid",
  "corrupt",
  "page_out_of_range",
  "cancelled",
  "open_in_other_window",
  "unknown_document",
  "invalid_pages",
  "invalid_dpi",
  "file_too_large",
  "target_exists",
  "target_open",
  "recovery_already_open",
  "target_is_source",
  "invalid_name",
  "locked",
  "disk_full",
  "read_only",
  "source_changed",
  "verify_failed",
  "encryption_keep_failed",
  "saved_reopen_failed",
  "placed_not_reopened",
  "no_printer",
  "print_failed",
  "print_busy",
  "convert_busy",
  "ocr_busy",
  "ocr_unavailable",
  "invalid_mark",
  "mark_not_found",
  "image_too_large",
  "image_invalid",
  "image_unsupported",
  "page_too_large",
  "page_info_invalid",
  "foreign_watermark_not_found",
  "page_info_slot_conflict",
  "marks_verify_failed",
  "mark_write_failed",
  "field_not_found",
  "field_invalid",
  "form_verify_failed",
  "flatten_same_file",
  "draft_not_found",
  "draft_invalid",
  "redact_refused",
  "correction_pending",
  "redact_failed",
  "redact_verify_failed",
  "redact_unsupported_content",
  "redact_unsupported_image",
  "redact_pending",
  "edit_pending",
  "edit_refused",
  "signature_store_failed",
  "signature_limit",
  "busy",
  "badQuad",
  "badAdjust",
  "office_encrypted",
  "office_open_failed",
  "office_word_missing",
  "office_excel_missing",
  "office_powerpoint_missing",
  "office_empty",
  "office_unresponsive",
  "office_timeout",
  "udf_open_failed",
  "changed_on_disk",
  "unsupported",
  "read_only_udf",
  "internal",
];

const REDACT_REFUSALS = ["noText", "imageText", "clipText", "unreachableText", "partialLetter"] as const;
export type RedactRefusal = (typeof REDACT_REFUSALS)[number];
const EDIT_REFUSALS = [
  "noText", "skewed", "unreadable", "sizeOutOfRange", "complexScript", "clipText", "inField",
  "neighbourGlyphs", "redactedArea", "redactedString", "annotsChanged", "missingGlyph", "noRoom",
] as const;
export type EditRefusal = (typeof EDIT_REFUSALS)[number];

export class CoreError extends Error {
  constructor(
    public code: ErrorCode,
    public doc?: DocInfo,
    public page?: number,
    public draft?: number,
    public reason?: EditRefusal | RedactRefusal,
    public warnings?: WriteWarning[],
  ) {
    super(code);
  }
}

export interface PageSizePt {
  widthPt: number;
  heightPt: number;
}
export interface DocInfo {
  docId: number;
  pageCount: number;
  pages: PageSizePt[];
  fileName: string;
  resume: Resume | null;
  keys: string[];
  renderKeys: string[];
  pageUids?: number[];
  signed: boolean;
  canUndo: boolean;
  canRedo: boolean;
  hasMarks: boolean;
  /** Silme taslakları (kopyalar bir kez sayılır). */
  drafts: number;
  /** Silinmiş ama dosyaya yazılmamış yer sayısı. */
  redacted: number;
  /** Silme sırasında kaldırılan not, işaret ve form alanı sayısı. */
  redactedObjects: number;
  encrypted: boolean;
  userPasswordRequired: boolean;
  permissions: { print: boolean; copy: boolean; modify: boolean };
  /** Yalnız UDF sekmesinde: imza bilgisi (salt okunur). */
  udf?: UdfInfo;
}
export interface UdfInfo {
  signed: boolean;
  signRead: boolean;
  signers: { name: string; issuer: string; signedAt: string | null }[];
  verifyCode: string | null;
  /** Metnin bir kısmı PDF'e geçmedi. */
  incomplete: boolean;
}
export interface PageRef {
  source: number;
  page: number;
  rotation: number;
  uid?: number;
}
export type PageInfoScope = { kind: "all" } | { kind: "pages"; pages: number[] };
export type PageInfoKeep = "removable" | "baked";
export type PageInfoSlot = "topLeft" | "topCenter" | "topRight" | "bottomLeft" | "bottomCenter" | "bottomRight";
export interface PageInfoTextStyle {
  font: FontName;
  sizePt: number;
  color: [number, number, number];
}
export interface PageInfo {
  watermark: {
    content: { kind: "text"; text: string; style: PageInfoTextStyle; opacity: number; angleDeg: number }
      | { kind: "image"; image: number; scale: number; opacity: number };
    anchor: { kind: "grid"; index: number } | { kind: "diagonal" };
    placement: "front" | "back";
    scope: PageInfoScope;
    keep: PageInfoKeep;
  } | null;
  numbers: {
    format: { kind: "plain" } | { kind: "ofTotal" } | { kind: "word"; word: string };
    slot: PageInfoSlot;
    start: number;
    style: PageInfoTextStyle;
    scope: PageInfoScope;
    keep: PageInfoKeep;
  } | null;
  headerFooter: {
    cells: [string, string, string, string, string, string];
    style: PageInfoTextStyle;
    date: string;
    scope: PageInfoScope;
    keep: PageInfoKeep;
  } | null;
  foreignRemoval: boolean;
}
export interface SourceInfo {
  source: number;
  pages: PageSizePt[];
  fileName: string;
}
export type WriteWarning = "tags_removed" | "form_fields_dropped" | "encryption_removed" | "font_fallback" | "compression_no_gain" | "compression_failed";
export type CompressLevel = "light" | "balanced" | "strong";
export type Security =
  | { kind: "set"; userPassword: string; allowPrint: boolean; allowCopy: boolean; allowModify: boolean }
  | { kind: "remove" };
export interface SaveOptions {
  compress?: CompressLevel;
  security?: Security;
}
export interface EstimateSizeResult {
  requestId: number;
  bytes: number;
  plainBytes: number;
}
export interface SaveResult {
  doc: DocInfo;
  historyCleared: boolean;
  warnings: WriteWarning[];
  redactionVerified: boolean;
}
export interface ExtractResult {
  fileName: string;
  warnings: WriteWarning[];
}
export interface MergeResult {
  fileName: string;
  warnings: WriteWarning[];
}
export interface SplitResult {
  written: string[];
  failedAt: number | null;
  error: ErrorCode | null;
  warnings: WriteWarning[];
}
export type ThemePref = "system" | "light" | "dark";
export type LightSurface = "a" | "c";
export type Backdrop = "opaque" | "acrylic";
export type RecoveryWriteDto = "written" | "skipped" | "mixed";
export interface RecoveryItemDto {
  kind: "pdf" | "md";
  id: string;
  fileName: string;
  folder: string;
  original: string | null;
  editedAt: number;
  encrypted: boolean;
  broken: boolean;
}
export interface RecoveryOpenDto {
  doc: DocInfo;
  path: string;
  external: "same" | "changed" | "missing";
  resumePage: number;
}

export interface Settings {
  theme: ThemePref;
  lightSurface: LightSurface;
  backdrop: Backdrop;
  lang: Lang | null;
  rememberHistory: boolean;
  openLinks: boolean;
  autoRecovery: boolean;
  outputMode: OutputMode;
  outputDir: string | null;
  pinnedTools: string[];
  thumbsWidth: number | null;
  printPrinter: string | null;
  printColor: NonNullable<PrintRequest["color"]> | null;
  markdown: MarkdownPrefs | null;
  bookCoverAlone: boolean;
  bookGap: "joined" | "gap";
  updateConsent: boolean | null; // null: henüz sorulmadı
  ocrBackground: boolean;
  ocrLang: "tr" | "en";
  // Son üçünü yalnız Rust yazar; yama bunları değiştiremez.
  updateLastCheck: number | null;
  updateFound: string | null;
  lastRunVersion: string | null;
}
/** Dönüştürücüdeki Markdown seçimlerinin son hali; boş alan varsayılan demektir. */
export interface MarkdownPrefs { paper?: string | null; margin?: string | null; size?: string | null; stripHeaders?: boolean | null }
export type OutputMode = "ask" | "source" | "fixed";
export const DEFAULT_SETTINGS: Settings = {
  theme: "system",
  lightSurface: "c",
  backdrop: "opaque",
  lang: null,
  rememberHistory: true,
  openLinks: true,
  autoRecovery: false,
  outputMode: "ask",
  outputDir: null,
  pinnedTools: [],
  thumbsWidth: null,
  printPrinter: null,
  printColor: null,
  markdown: null,
  bookCoverAlone: true,
  bookGap: "joined",
  updateConsent: null,
  ocrBackground: true,
  ocrLang: "tr",
  updateLastCheck: null,
  updateFound: null,
  lastRunVersion: null,
};
export interface Resume {
  page: number;
  zoom: number;
  offsetFrac: number;
  book: boolean;
}
export interface StartupResult {
  path: string;
  fileName: string;
  doc: DocInfo | null;
  error: ErrorCode | null;
}
export interface RecentDoc {
  path: string;
  fileName: string;
  folder: string;
  page: number;
}
export interface PageBitmap {
  width: number;
  height: number;
  downscaled: boolean;
  fontSubstituted: boolean;
  data: ImageData;
}

export interface RectPt {
  x: number;
  y: number;
  w: number;
  h: number;
}
export interface PointPt {
  x: number;
  y: number;
}
export interface QuadPt {
  ul: PointPt;
  ur: PointPt;
  ll: PointPt;
  lr: PointPt;
}
export interface TextChar {
  c: string;
  quad: QuadPt;
}
export interface TextLine {
  chars: TextChar[];
}
export type Rgb = [number, number, number];
/** Yönlendirilmiş görselin genişlik/yüksekliğine oranlı kırpma (0–1). */
export interface Crop { x: number; y: number; w: number; h: number }
export type MarkupKind = "highlight" | "underline" | "strikeOut";
export type FontName = "arial" | "calibri" | "timesNewRoman" | "segoeUi" | "courierNew";
export type Mark =
  | { kind: "textMarkup"; markup: MarkupKind; quads: QuadPt[]; color: Rgb }
  | { kind: "ink"; strokes: PointPt[][]; color: Rgb; width: number; highlighter: boolean; stamp?: boolean }
  | { kind: "note"; at: PointPt; text: string; created: string }
  | { kind: "textBox"; rect: RectPt; text: string; font: FontName; size: number; bold: boolean; italic: boolean; color: Rgb; upright?: number; fontReplaced?: string | null; original?: string; bake: boolean }
  | { kind: "image" | "signature"; rect: RectPt; image: number; upright?: number };
export interface MarkView {
  id: number;
  origin: { kind: "file"; obj: number } | { kind: "new" };
  mark: Mark;
  behind?: boolean; // görsel/imza sayfanın kendi içeriğinin arkasında
  correctionFont?: CorrectionFont;
  viewRotation?: number;
}
export type MarkOp =
  | { kind: "add"; mark: Mark }
  | { kind: "update"; id: number; mark: Mark }
  | { kind: "delete" | "raise" | "lower"; id: number };
export interface MarksResult {
  marks: MarkView[];
  skipped: boolean;
}
export interface ApplyMarkResult {
  info: DocInfo;
  marks: MarkView[];
  droppedHistory: boolean;
  behindHidden?: boolean; // görsel arkaya gitti ama sayfa zemini örtüyor
  fontWarning?: FontRefusal;
}
export type LineStatus = "editable" | "skewed" | "unreadable" | "sizeOutOfRange" | "complexScript" | "clipText" | "inField";
export type FontRefusal = "notInstalled" | "styleMissing" | "licenseForbids" | "unloadable";
export interface CorrectionFont {
  name: string;
  nearest: FontName;
  refusals: (FontRefusal | null)[];
}
export interface LineInfo {
  rect: RectPt;
  baseline: number;
  text: string;
  size: number;
  color: Rgb;
  bold: boolean;
  italic: boolean;
  font: string;
  nearest: FontName;
  original?: string;
  fontWarning?: FontRefusal;
  correctionFont?: CorrectionFont;
  status: LineStatus;
}
export interface EditLines {
  lines: LineInfo[];
  scanned: boolean;
}
export interface LineEdit {
  line: RectPt;
  text: string;
  font: FontName;
  original?: string;
  size: number;
  bold: boolean;
  italic: boolean;
  color: Rgb;
}
export interface FieldOption {
  export: string;
  label: string;
}
export type FieldKind =
  | { type: "text"; multiline: boolean; comb: boolean; maxLen: number | null; password: boolean }
  | { type: "checkbox"; on: string }
  | { type: "radio"; on: string; noToggleOff: boolean; inUnison: boolean }
  | { type: "combo"; options: FieldOption[]; editable: boolean }
  | { type: "list"; options: FieldOption[]; multi: boolean }
  | { type: "button" }
  | { type: "signature" };
export type FieldValue = { text: string } | { toggle: string | null } | { choice: string[] };
export interface FieldView {
  obj: number;
  name: string;
  kind: FieldKind;
  rect: RectPt;
  value: FieldValue;
  readonly: boolean;
  required: boolean;
  /** Sayfa içi Tab sırası; sıraya girmeyen alan 4294967295. */
  tab: number;
  /** 0 = otomatik. */
  fontSize: number;
  /** 0 sol, 1 orta, 2 sağ. */
  align: number;
}
export interface FormInfo {
  hasFields: boolean;
  hasScripts: boolean;
  xfa: boolean; // şimdilik kullanılmıyor; ileride XFA bildirimi için tutuluyor
}
export interface PageFields {
  fields: FieldView[];
  skipped: boolean;
}
export interface SetFieldResult {
  info: DocInfo;
  fields: FieldView[];
  droppedHistory: boolean;
}
export type Fill = "white" | "black" | "textOnly";
/** `page`: liste sırası; `rect`: ekran (döndürülmüş) çerçevesi. */
export interface DraftView {
  page: number;
  id: number;
  rect: RectPt;
  fill: Fill;
}
export type DraftOp =
  | { add: { page: number; rect: RectPt; fill: Fill }[] }
  /** `page`: dikdörtgenin ait olduğu liste sırası. */
  | { update: { page: number; id: number; rect: RectPt; fill: Fill } }
  | { updateFill: Fill }
  | { delete: number[] };
export interface DraftResult {
  info: DocInfo;
  drafts: DraftView[];
}
export interface EraseResult extends DraftResult {
  droppedHistory: boolean;
}
export type FindQuery = { text: string } | { pattern: "tckn" | "iban" | "phone" | "email" };
export interface FindHit {
  page: number;
  text: string;
  rects: RectPt[];
}
export interface FindResult {
  hits: FindHit[];
  /** Metni olmayan (taranmış) sayfalar. */
  noTextPages: number[];
  /** Metni çıkarılamayan sayfalar (aranamadı). */
  failedPages: number[];
  /** Eşleşme sınırı aşıldı; sonuç eksik. */
  truncated: boolean;
  /** Sayfanın görünen çerçevesi dışında kalan, işaretlenemeyen eşleşmeler. */
  hiddenHits: number;
}
export interface AddedImage extends PageSizePt {
  imageId: number;
}
export interface SavedSignature {
  id: string;
  created: number; // Unix zamanından itibaren milisaniye
  /** Bozuk dosyada null; yine listelenir ve silinebilir. */
  pngBase64: string | null;
  broken?: boolean;
  /** Kullanıcının verdiği ad; null ise varsayılan "İmza {defaultN}". */
  name: string | null;
  defaultN: number;
}
export interface SearchHit {
  page: number; // 0 tabanlı
  rects: RectPt[];
}
export interface PageLink {
  rect: RectPt;
  page: number | null;
  uri: string | null;
}

export function decodePage(buf: ArrayBuffer): PageBitmap {
  if (buf.byteLength < 12) throw new Error("page buffer too short");
  const v = new DataView(buf);
  const width = v.getUint32(0, true);
  const height = v.getUint32(4, true);
  const flags = v.getUint32(8, true);
  // BigInt: başlıktaki büyük değerler karşılaştırmada taşmasın.
  if (BigInt(buf.byteLength) !== 12n + BigInt(width) * BigInt(height) * 4n) {
    throw new Error("page buffer length does not match header");
  }
  const pixels = new Uint8ClampedArray(buf, 12);
  return { width, height, downscaled: (flags & 1) === 1, fontSubstituted: (flags & 2) === 2, data: new ImageData(pixels, width, height) };
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    const error = e as { code?: unknown; page?: unknown; draft?: unknown; reason?: unknown } | null;
    const code = error?.code;
    const save = cmd === "save_document" ? e as { doc?: DocInfo; warnings?: WriteWarning[] } | null : null;
    const page = error?.page;
    const draft = code === "redact_refused" && typeof error?.draft === "number" ? error.draft : undefined;
    const reasons = code === "redact_refused" ? REDACT_REFUSALS : code === "edit_refused" ? EDIT_REFUSALS : [];
    const reason = reasons.find((reason) => reason === error?.reason);
    throw new CoreError(
      typeof code === "string" && CODES.includes(code) ? (code as ErrorCode) : "internal",
      save?.doc, typeof page === "number" ? page : undefined, draft, reason, save?.warnings,
    );
  }
}

export const openDocument = (path: string, password?: string) =>
  call<DocInfo>("open_document", { path, password: password ?? null });

async function decodeOrInternal(buf: ArrayBuffer): Promise<PageBitmap> {
  try {
    return decodePage(buf);
  } catch {
    throw new CoreError("internal");
  }
}

/** `screen`: sayfa görünümü; not simgeleri çizilmez (arayüz sabit boyda rozet koyar). Küçük resim ve yazdırma önizlemesi çizer. */
export async function renderPage(docId: number, index: number, scale: number, generation: number, screen = false, thumbnail = false): Promise<PageBitmap> {
  return decodeOrInternal(await call<ArrayBuffer>("render_page", { docId, index, scale, generation, screen, ...(thumbnail ? { thumbnail } : {}) }));
}

// Düzenlemeler çizim nesline dokunmaz: çağıran apply/undo/redo/save sonrası kendi nesil sayacını artırıp setGeneration çağırmalıdır.
export const applyPages = (docId: number, pages: PageRef[], identified = pages.some((page) => page.uid !== undefined)) =>
  call<DocInfo>("apply_pages", { docId, pages, ...(identified ? { identified } : {}) });
export const getPageInfo = (docId: number) => call<PageInfo>("get_page_info", { docId });
export const setPageInfo = (docId: number, info: PageInfo, generation: number) =>
  call<DocInfo>("set_page_info", { docId, info, generation });
export const previewPageInfo = (docId: number, info: PageInfo, generation: number) =>
  call<DocInfo>("preview_page_info", { docId, info, generation });
export const clearPageInfoPreview = (docId: number, generation: number) =>
  call<DocInfo>("clear_page_info_preview", { docId, generation });
export const undoPages = (docId: number) => call<DocInfo | null>("undo_pages", { docId });
export const redoPages = (docId: number) => call<DocInfo | null>("redo_pages", { docId });
export const addSource = (docId: number, path: string, password?: string) =>
  call<SourceInfo>("add_source", { docId, path, password: password ?? null });
export async function renderRef(docId: number, page: PageRef, scale: number): Promise<PageBitmap> {
  const { source, page: index, rotation, uid } = page;
  return decodeOrInternal(await call<ArrayBuffer>("render_ref", { docId, source, page: index, rotation, scale, ...(uid === undefined ? {} : { uid }) }));
}
/** `path` verilmezse açık dosyanın üzerine yazar. `cleanMetadata`: belge bilgisi ve XMP dosyaya yazılmaz (yalnız silmeli kayıtta anlamlı). */
export const saveDocument = (docId: number, path?: string, cleanMetadata = false, options?: SaveOptions) =>
  call<SaveResult>("save_document", { docId, path: path ?? null, cleanMetadata, ...(options === undefined ? {} : { options }) });

const pendingEstimates = new Map<number, object>();
export async function estimateCompressedSize(docId: number, level: CompressLevel, requestId: number): Promise<EstimateSizeResult> {
  const request = {};
  pendingEstimates.set(docId, request);
  try {
    const result = await call<EstimateSizeResult>("estimate_compressed_size", { docId, level, requestId });
    if (result.requestId !== requestId || pendingEstimates.get(docId) !== request) throw new CoreError("cancelled");
    return result;
  } catch (error) {
    if (pendingEstimates.get(docId) !== request) throw new CoreError("cancelled");
    throw error;
  } finally {
    if (pendingEstimates.get(docId) === request) pendingEstimates.delete(docId);
  }
}
export const cancelEstimate = (docId: number, requestId: number) => call<void>("cancel_estimate", { docId, requestId });

export interface OcrProgress {
  requestId: string;
  done: number;
  /** 0 iken sayfalar hâlâ sınıflandırılıyor ("hazırlanıyor"). */
  total: number;
}

export interface OcrOutcome {
  recognized: number;
  total: number;
  failed: number;
  cancelled: boolean;
  droppedHistory: boolean;
  doc: DocInfo;
}

/** Belge açılışındaki sorguyu ilk sayfa çizildikten sonra başlat. */
export const hasScannedPages = (session: number) => call<boolean>("has_scanned_pages", { session });
export const runOcr = (session: number, requestId: string) => call<OcrOutcome>("run_ocr", { session, requestId });
export const cancelOcr = (requestId: string) => call<void>("cancel_ocr", { requestId });
export const readingFocus = (docId: number | null, index: number) => call<void>("reading_focus", { docId, index });
export interface OcrText { docId: number; keys: string[]; done: number; total: number; state: "reading" | "done" | "stopped"; cleared: boolean /* saklanan metin az önce silindi */ }
export const onOcrText = (cb: (text: OcrText) => void): Promise<UnlistenFn> =>
  getCurrentWebviewWindow().listen<OcrText>("ocr-text", ({ payload }) => cb(payload));
export const onOcrProgress = (cb: (progress: OcrProgress) => void): Promise<UnlistenFn> =>
  getCurrentWebviewWindow().listen<OcrProgress>("ocr-progress", ({ payload }) => cb(payload));
export const extractPages = (docId: number, pages: PageRef[], dir: string) =>
  call<ExtractResult>("extract_pages", { docId, pages, dir, language: currentLang() });
export const openWorkspace = (path: string, password?: string) =>
  call<DocInfo>("open_workspace", { path, password: password ?? null });
export const splitPdf = (docId: number, parts: number[][], dir: string) => call<SplitResult>("split_pdf", { docId, parts, dir, language: currentLang() });
export const mergePdfs = (docId: number, order: number[], dir: string, name: string) => call<MergeResult>("merge_pdfs", { docId, order, dir, name });

export type ConvertPageSize = "a4" | "letter" | "native";
export type ConvertImageFormat = { kind: "png" | "jpeg" } | { kind: "tiff"; singleFile: boolean };
export type ConvertPdfInput = {
  path: string;
  password?: string;
  /** Sıfır tabanlı sayfa dizinleri. */
  pages?: number[];
};
export type ConvertJob =
  | { kind: "imagesToPdf"; inputs: string[]; size: ConvertPageSize; outDir: string; separate: false; outStem: string }
  | { kind: "imagesToPdf"; inputs: string[]; size: ConvertPageSize; outDir: string; separate: true }
  | { kind: "pdfToImages"; inputs: ConvertPdfInput[]; dpi: 96 | 150 | 300; format: ConvertImageFormat; outDir: string };
export type ConvertResult = {
  files: string[];
  failed: {
    path: string;
    /** Bir tabanlı sayfa numarası. */
    page?: number;
    code: ErrorCode;
  }[];
  skipped: string[];
  cancelled: boolean;
};
export type ConvertProgress = {
  /** Sıfır tabanlı girdi dizini. */
  file: number;
  done: number;
  total: number;
  outcome?: { kind: "done"; files: number } | { kind: "failed"; code: ErrorCode; page?: number; pages?: number } | { kind: "skipped" };
};

export type ImageProbe = { path: string } & (
  { kind: "jpeg" | "png" | "gif" | "bmp" | "tiff"; width: number; height: number | null; frames: number; bytes: number }
  | { code: ErrorCode; format?: string }
);

/** Dosyaların bayt boyutu (açmadan); okunamayan için null. */
export const fileSizes = (paths: string[]) => call<(number | null)[]>("file_sizes", { paths });
export const probeImages = (paths: string[]) => call<ImageProbe[]>("probe_images", { paths });
export const convertFiles = (job: ConvertJob, jobId: string) =>
  call<ConvertResult>("convert_files", { job: job.kind === "pdfToImages" ? { ...job, language: currentLang() } : job, jobId });
export const cancelConvert = (jobId: string) => call<void>("cancel_convert", { jobId });
export type BatchCompressOutcome =
  | { kind: "written"; path: string; before: number; after: number }
  | { kind: "noGain" }
  | { kind: "failed"; code: ErrorCode };
export type BatchCompressProgress =
  | { kind: "started"; file: number }
  | { kind: "verifying"; file: number; done: number; total: number }
  | { kind: "finished"; file: number; outcome: BatchCompressOutcome };
export type BatchCompressResult = { outcomes: BatchCompressOutcome[]; cancelled: boolean };
export const batchCompress = (job: { inputs: Omit<ConvertPdfInput, "pages">[]; level: CompressLevel; outDir: string | null }, jobId: string) =>
  call<BatchCompressResult>("batch_compress", { job: { ...job, language: currentLang() }, jobId });
export const onBatchCompressProgress = (cb: (event: BatchCompressProgress) => void, jobId: string): Promise<UnlistenFn> =>
  getCurrentWebviewWindow().listen<BatchCompressProgress & { jobId: string }>("batch-compress-progress", ({ payload }) => {
    if (payload.jobId === jobId) cb(payload);
  });
type ScopedConvertProgress = ConvertProgress & { jobId: string };
export const onConvertProgress = (cb: (events: ConvertProgress[]) => void, jobId: string): Promise<UnlistenFn> =>
  getCurrentWebviewWindow().listen<ScopedConvertProgress | ScopedConvertProgress[]>("convert-progress", ({ payload }) => {
    const events = (Array.isArray(payload) ? payload : [payload]).filter((event) => event.jobId === jobId);
    if (events.length) cb(events);
  });
export type BatchOcrOutcome =
  | { kind: "written"; path: string; recognized: number; failed: number }
  | { kind: "noScannedPages" }
  | { kind: "failed"; code: ErrorCode; pages?: number }; // pages: hiçbir sayfa tanınamadı, tanınamayan sayfa sayısı
export type BatchExportOutcome =
  | { kind: "written"; path: string; ocrPages: number; ocrFailed: number; empty: boolean; failedImages: number }
  | { kind: "failed"; code: ErrorCode };
/** `total == 0` iken sayfalar hâlâ sınıflandırılıyor ("hazırlanıyor"). */
export type BatchTextProgress<O> =
  | { kind: "started"; file: number }
  | { kind: "page"; file: number; done: number; total: number }
  | { kind: "noOcrTargets"; file: number } // yalnız Word/metin: OCR açık, tanınacak sayfa yok
  | { kind: "finished"; file: number; outcome: O };
type BatchTextInput = Omit<ConvertPdfInput, "pages">;
export type BatchOcrResult = { outcomes: BatchOcrOutcome[]; cancelled: boolean };
export type BatchExportResult = { outcomes: BatchExportOutcome[]; cancelled: boolean };
export const batchOcr = (job: { inputs: BatchTextInput[]; outDir: string | null }, jobId: string) =>
  call<BatchOcrResult>("batch_ocr", { job, jobId });
export const batchExport = (job: { inputs: BatchTextInput[]; outDir: string | null; kind: "docx" | "txt" | "md"; ocr: boolean; stripHeaders?: boolean; language?: Lang }, jobId: string) =>
  call<BatchExportResult>("batch_export", { job, jobId });
const onBatchText = <O,>(event: string, cb: (event: BatchTextProgress<O>) => void, jobId: string): Promise<UnlistenFn> =>
  getCurrentWebviewWindow().listen<BatchTextProgress<O> & { jobId: string }>(event, ({ payload }) => {
    if (payload.jobId === jobId) cb(payload);
  });
export const onBatchOcrProgress = (cb: (event: BatchTextProgress<BatchOcrOutcome>) => void, jobId: string) => onBatchText("batch-ocr-progress", cb, jobId);
export const onBatchExportProgress = (cb: (event: BatchTextProgress<BatchExportOutcome>) => void, jobId: string) => onBatchText("batch-export-progress", cb, jobId);
export type BatchMarkdownOutcome =
  | { kind: "written"; path: string; failedImages: number; webImages: number; decoded1254: boolean; empty: boolean; overflowedTables: number }
  | { kind: "failed"; code: ErrorCode };
export type BatchMarkdownProgress = { kind: "started"; file: number } | { kind: "finished"; file: number; outcome: BatchMarkdownOutcome };
export type BatchMarkdownResult = { outcomes: BatchMarkdownOutcome[]; cancelled: boolean };
export type BatchMarkdownJob = {
  inputs: string[];
  outDir?: string;
  paper: "a4" | "letter";
  margin: "narrow" | "normal" | "wide";
  size: "small" | "normal" | "large";
};
export const batchMarkdownPdf = (job: BatchMarkdownJob, jobId: string) => call<BatchMarkdownResult>("batch_markdown_pdf", { job, jobId });
export const onBatchMarkdownProgress = (cb: (event: BatchMarkdownProgress) => void, jobId: string) =>
  onBatchText<BatchMarkdownOutcome>("batch-markdown-progress", cb as (event: BatchTextProgress<BatchMarkdownOutcome>) => void, jobId);
export type OfficeApps = { word: boolean; excel: boolean; powerpoint: boolean };
export const officeApps = () => call<OfficeApps>("office_apps");
export type BatchOfficeOutcome = { kind: "written"; path: string } | { kind: "failed"; code: ErrorCode };
export type BatchOfficeProgress = { kind: "started"; file: number } | { kind: "finished"; file: number; outcome: BatchOfficeOutcome };
export type BatchOfficeResult = { outcomes: BatchOfficeOutcome[]; cancelled: boolean };
export const batchOfficePdf = (job: { inputs: string[]; outDir: string | null }, jobId: string) => call<BatchOfficeResult>("batch_office_pdf", { job, jobId });
export const onBatchOfficeProgress = (cb: (event: BatchOfficeProgress) => void, jobId: string) =>
  onBatchText<BatchOfficeOutcome>("batch-office-progress", cb as (event: BatchTextProgress<BatchOfficeOutcome>) => void, jobId);
export type BatchUdfOutcome = { kind: "written"; path: string; incomplete: boolean } | { kind: "failed"; code: ErrorCode };
export type BatchUdfProgress = { kind: "started"; file: number } | { kind: "finished"; file: number; outcome: BatchUdfOutcome };
export type BatchUdfResult = { outcomes: BatchUdfOutcome[]; cancelled: boolean };
export const batchUdfPdf = (job: { inputs: string[]; outDir: string | null }, jobId: string) => call<BatchUdfResult>("batch_udf_pdf", { job, jobId });
export const onBatchUdfProgress = (cb: (event: BatchUdfProgress) => void, jobId: string) =>
  onBatchText<BatchUdfOutcome>("batch-udf-progress", cb as (event: BatchTextProgress<BatchUdfOutcome>) => void, jobId);
export const revealInFolder = (path: string) => call<void>("reveal_in_folder", { path });
export const openOutputFolder = (path: string) => call<void>("reveal_in_folder", { path, openFolder: true });

export const setGeneration = (docId: number, generation: number) => call<void>("set_generation", { docId, generation });
export const closeDocument = (docId: number) => call<void>("close_document", { docId });
export const takeStartupDocument = () => call<StartupResult | null>("take_startup_document");
export const takePendingPaths = () => call<string[]>("take_pending_paths");
export const newWindow = () => call<void>("new_window");
export const windowClosing = () => call<void>("window_closing");
export const windowOpen = () => call<void>("window_open");
export const isMainWindow = () => {
  try { return (getCurrentWebviewWindow().label ?? "main") === "main"; }
  catch { return true; }
};
export const reportFirstPaint = () => isMainWindow() ? call<void>("report_first_paint") : Promise.resolve();
export const getSettings = () => call<Settings>("get_settings");
export const updateSettings = (patch: Partial<Settings>) => call<Settings>("update_settings", { patch });
export const recoveryWrite = (docId: number, rev: number, editedAt: number, page: number) =>
  call<RecoveryWriteDto>("recovery_write", { docId, rev, editedAt, page });
export const recoveryDiscardOpen = () => call<void>("recovery_discard_open");
export const recoveryList = () => call<RecoveryItemDto[]>("recovery_list");
export const recoveryOpen = (id: string, password?: string) => call<RecoveryOpenDto>("recovery_open", { id, password });
export const recoveryDelete = (id: string) => call<void>("recovery_delete", { id });
export interface MdRecoveryOpenDto {
  original: string | null;
  fileName: string;
  text: string;
  lineEnding: "lf" | "crlf";
  bom: boolean;
  stamp: { size: number; mtimeMs: number } | null;
  external: "same" | "changed" | "missing" | null;
}
export const mdRecoveryWrite = (a: { id: string | null; original: string | null; fileName: string; text: string; lineEnding: "lf" | "crlf"; bom: boolean; editedAt: number; stamp: { size: number; mtimeMs: number } | null }) => call<string>("md_recovery_write", a);
export const mdRecoveryDiscard = (id: string) => call<void>("md_recovery_discard", { id });
export const mdRecoveryOpen = (id: string) => call<MdRecoveryOpenDto>("md_recovery_open", { id });
export type ResolvedTheme = Exclude<ThemePref, "system">;
export const setWindowBackdrop = (backdrop: Backdrop, theme: ResolvedTheme) =>
  call<Backdrop>("set_window_backdrop", { backdrop, theme });
export const listRecent = () => call<RecentDoc[]>("list_recent");
export const clearHistory = () => call<void>("clear_history");
export const updatePosition = (docId: number, page: number, zoom: number, offsetFrac: number, book: boolean) =>
  call<void>("update_position", { docId, page, zoom, offsetFrac, book });
/** `includeOcr`: arka planda okunan metin de katılır; yalnız arama kutusu ve seçim ister. */
export const searchPages = (docId: number, query: string, from: number, to: number, maxHits: number, includeOcr?: boolean) =>
  call<SearchHit[]>("search_pages", { docId, query, from, to, maxHits, includeOcr });
export const pageLinks = (docId: number, index: number) => call<PageLink[]>("page_links", { docId, index });
export const pageText = (docId: number, index: number, includeOcr?: boolean) => call<TextLine[]>("page_text", { docId, index, includeOcr });
export const pageMarks = (docId: number, index: number) => call<MarksResult>("page_marks", { docId, index });
export const applyMark = (docId: number, index: number, op: MarkOp) => {
  if ("mark" in op && op.mark.kind === "textBox") {
    const { bake: _bake, ...mark } = op.mark;
    return call<ApplyMarkResult>("apply_mark", { docId, index, op: { ...op, mark } });
  }
  return call<ApplyMarkResult>("apply_mark", { docId, index, op });
};
export const editLines = (docId: number, index: number) =>
  call<EditLines>("edit_lines", { docId, index });
export const editLine = (docId: number, index: number, edit: LineEdit) =>
  call<ApplyMarkResult>("edit_line", { docId, index, edit });
export const drafts = (docId: number) => call<DraftView[]>("drafts", { docId });
export const applyDraft = (docId: number, op: DraftOp) => call<DraftResult>("apply_draft", { docId, op });
export const erase = (docId: number, confirmCorrection?: boolean) => call<EraseResult>("erase", confirmCorrection === true ? { docId, confirmCorrection } : { docId });
/** `maxHits`: pozitif tam sayıya yuvarlanır, en çok 1000 (çekirdek sınırı); verilmezse ya da geçersizse 1000. */
export const FIND_MAX_HITS = 1000;
export const findText = (docId: number, query: FindQuery, maxHits?: number) =>
  call<FindResult>("find_text", { docId, query, maxHits: Number.isFinite(maxHits) && maxHits! >= 1 ? Math.min(Math.floor(maxHits!), FIND_MAX_HITS) : FIND_MAX_HITS });
export const formInfo = (docId: number) => call<FormInfo>("form_info", { docId });
export const pageFields = (docId: number, index: number) => call<PageFields>("page_fields", { docId, index });
/** `name` ve `kind`: arayüzün bildiği alan; nesne numarası eskimişse çekirdek başka alana yazmaz (field_not_found). */
export const setField = (docId: number, index: number, obj: number, value: FieldValue, name: string, kind: FieldKind["type"]) =>
  call<SetFieldResult>("set_field", { docId, index, obj, value, name, kind });
/** Her zaman yeni bir dosyaya yazar; hedef açık dosyaysa `flatten_same_file` / `target_open`. */
export const saveFlattened = (docId: number, path: string, cleanMetadata = false) => call<{ warnings: WriteWarning[] }>("save_flattened", { docId, path, cleanMetadata });
export const addImage = (docId: number, path: string, crop?: Crop) => call<AddedImage>("add_image", { docId, path, crop });
export const addImageBytes = (docId: number, pngBase64: string) =>
  call<AddedImage>("add_image_bytes", { docId, pngBase64 });
export const listSignatures = () => call<SavedSignature[]>("list_signatures");
export const saveSignature = (pngBase64: string) => call<string>("save_signature", { pngBase64 });
export const saveSignatureFromPath = (path: string, crop?: Crop) => call<string>("save_signature_from_path", { path, crop });
export const imagePreview = (path: string) => call<string>("image_preview", { path });
export const renameSignature = (id: string, name: string) => call<void>("rename_signature", { id, name });
export const deleteSignature = (id: string) => call<void>("delete_signature", { id });
export interface DocProperties {
  fileName: string;
  path: string;
  folder: string;
  fileSize: number | null;
  title: string | null;
  author: string | null;
  subject: string | null;
  keywords: string | null;
  creator: string | null;
  producer: string | null;
  created: string | null;
  modified: string | null;
  pdfVersion: string | null;
  encrypted: boolean;
  signed: boolean;
  canPrint: boolean;
  canCopy: boolean;
  canAnnotate: boolean;
  canFillForms: boolean;
  canModify: boolean;
}
export interface FontInfo {
  name: string;
  kind: string;
  embedded: boolean;
}
export const documentProperties = (docId: number) => call<DocProperties>("document_properties", { docId });
export const documentFonts = (docId: number) => call<FontInfo[]>("document_fonts", { docId });
export const openExternal = (url: string) => call<void>("open_external", { url });
export const openSourceCode = () => call<void>("open_source_code");
export const openLicense = () => call<void>("open_license");

export interface Printers {
  printers: string[];
  default: string | null;
}
export interface PaperInfo {
  widthPt: number;
  heightPt: number;
  printable: RectPt;
}
export interface PrintRequest {
  printer: string;
  copies: number;
  pages: number[]; // ekran sırası, 0 tabanlı
  orientation: "auto" | "portrait" | "landscape";
  color?: "color" | "mono";
  duplex?: "simplex" | "long" | "short";
  paper?: number;
  scale: "fit" | "actual" | { percent: number };
  pagesPerSheet?: 1 | 2 | 4 | 6; // varsayılan 1
  jobName: string;
}
export interface PrintResult {
  sent: number;
  total: number;
  cancelled: boolean;
  error: string | null;
}
export interface PrintProgress {
  docId: number;
  sent: number;
  total: number;
}
export const listPrinters = () => call<Printers>("list_printers");
export const printerSettings = (printer: string, picks?: Pick<PrintRequest, "color" | "duplex" | "paper">) => call<boolean>("printer_settings", { printer, ...picks });
export interface PaperSize {
  id: number;
  name: string;
  widthMm: number;
  heightMm: number;
}
export interface PrinterCaps {
  color: boolean;
  duplex: boolean;
  papers: PaperSize[];
  current: { color: "color" | "mono"; duplex: "simplex" | "long" | "short"; paper: number | null };
}
export const printerCaps = (printer: string) => call<PrinterCaps>("printer_caps", { printer });
export const printerPaper = (printer: string, paper?: number) => call<PaperInfo>("printer_paper", { printer, paper: paper ?? null });
export const printDocument = (docId: number, req: PrintRequest) => call<PrintResult>("print_document", { docId, req });
export const cancelPrint = (docId: number) => call<void>("cancel_print", { docId });
export const onPrintProgress = (cb: (p: PrintProgress) => void): Promise<UnlistenFn> => listen<PrintProgress>("print-progress", (e) => cb(e.payload));

/** UDF sekmesinin geçici PDF'ini `.pdf` hedefine kopyalar; sekme değişmez. */
export const saveUdfPdf = (docId: number, path: string) => call<void>("save_udf_pdf", { docId, path });
export const fileStatus = (docId: number) => call<"same" | "changed" | "missing">("file_status", { docId });
export const reloadDocument = (docId: number) => call<DocInfo>("reload_document", { docId });

export interface FileStamp { size: number; mtimeMs: number }
export type MdEncoding = "utf8" | "utf8bom" | "win1254" | "utf16le" | "utf16be";
export type MdLineEnding = "lf" | "crlf";
export interface MdOpen { path: string; fileName: string; text: string; encoding: MdEncoding; lineEnding: MdLineEnding; stamp: FileStamp }
export interface MdHeading { level: number; text: string; id: string }
export interface MdImage { name: string; key: string; mime: string }
export interface MdScreen { html: string; headings: MdHeading[]; images: MdImage[]; webImages: number; failedImages: number }
export interface MdStatus { status: "same" | "changed" | "missing"; stamp: FileStamp | null }
export interface MdPdfResult { failedImages: number; webImages: number }

/** `record`: son belgeler sırasına yazılsın mı (sessiz yeniden yüklemede false). */
export const mdOpen = (path: string, record = true) => call<MdOpen>("md_open", { path, record });
export const mdRender = (text: string, path: string | null) => call<MdScreen>("md_render", { text, path });
/** Ham ikili yanıt: resim baytları. */
export const mdImage = (key: string) => call<ArrayBuffer>("md_image", { key });
export const mdSave = (path: string, text: string, lineEnding: MdLineEnding, bom: boolean, expected: FileStamp | null) =>
  call<FileStamp>("md_save", { path, text, lineEnding, bom, expected });
export const mdStatus = (path: string, stamp: FileStamp) => call<MdStatus>("md_status", { path, stamp });
/** `paper` yalnız `Settings.markdown.paper` boşken kullanılır; ayarlara yazılmaz. */
export const mdSavePdf = (text: string, mdPath: string | null, out: string, paper?: "a4" | "letter") =>
  call<MdPdfResult>("md_save_pdf", { text, mdPath, out, paper: paper ?? null });
export const mdResolveLink = (from: string | null, href: string) => call<string | null>("md_resolve_link", { from, href });

export type ScanColor = "color" | "gray" | "bw";
export type ScanSize = "own" | "a4";
export interface ScanAdjust { rotation: 0 | 90 | 180 | 270; color: ScanColor; brightness: number; contrast: number; shadow: boolean; size: ScanSize }
export type ScanQuad = [[number, number], [number, number], [number, number], [number, number]];
export type ScanAddResult =
  | { path: string; ok: true; id: number; quad: ScanQuad; autoQuad: ScanQuad | null; w: number; h: number }
  | { path: string; ok: false; error: "unreadable" | "unsupported" | "heicMissing" | "hevcMissing" | "fileTooLarge" | "tooManyPixels" | "limit" };
export interface ScanPageInput { id: number; quad: ScanQuad; adjust: ScanAdjust }
/** Sırayla, her yol için bir sonuç. */
export const scanAdd = (paths: string[]) => call<ScanAddResult[]>("scan_add", { paths });
/** Çalışma kopyası JPEG (Köşeler görünümü). */
export const scanSource = (id: number) => call<ArrayBuffer>("scan_source", { id });
/** Renkli ve gri JPEG, siyah-beyaz PNG (MIME'ı `adjust.color` belirler). `maxEdge` 400..2400'e sıkıştırılır. */
export const scanPreview = (id: number, quad: ScanQuad, adjust: ScanAdjust, maxEdge: number) =>
  call<ArrayBuffer>("scan_preview", { id, quad, adjust, maxEdge: Math.round(maxEdge) });
/** Uzun kenar 160 px; MIME'ı `scanPreview` gibi `adjust.color` belirler. */
export const scanThumb = (id: number, quad: ScanQuad, adjust: ScanAdjust) => call<ArrayBuffer>("scan_thumb", { id, quad, adjust });
let scanJobCounter = 0;
/** `scanBuild`/`scanCancel` için iş kimliği: küçük tam sayı, pencere ömrü boyunca tekil olmalı (erken iptal başka işe karışmasın). */
export const nextScanJobId = () => ++scanJobCounter;
/** `{ changed }`: o sıradaki fotoğraf değişmiş ya da silinmiş (PDF oluşturulmadı). İptalde `cancelled` hatası. */
export const scanBuild = (pages: ScanPageInput[], outDir: string, stem: string, jobId: number) =>
  call<{ path: string } | { changed: number }>("scan_build", { pages, outDir, stem, jobId });
export const scanCancel = (jobId: number) => call<void>("scan_cancel", { jobId });
export const scanRelease = (ids: number[]) => call<void>("scan_release", { ids });
export const onScanProgress = (cb: (done: number, total: number) => void, jobId: number): Promise<UnlistenFn> =>
  getCurrentWebviewWindow().listen<{ jobId: number; done: number; total: number }>("scan-progress", ({ payload }) => {
    if (payload.jobId === jobId) cb(payload.done, payload.total);
  });

export type UpdateState =
  | { state: "idle" }
  | { state: "available"; version: string }
  | { state: "downloading"; version: string; got: number; total: number | null }
  | { state: "ready"; version: string }
  | { state: "failed"; kind: "network" | "verify" | "install" };
export type UpdateCheck = { result: "current" } | { result: "available"; version: string } | { result: "unreachable" };
export const onUpdateState = (cb: (state: UpdateState) => void): Promise<UnlistenFn> => listen<UpdateState>("update-state", (e) => cb(e.payload));
export const updateState = () => call<UpdateState>("update_state");
export const updateCheckNow = () => call<UpdateCheck>("update_check_now");
/** `ready` iken bir pencerede iş sürüyorsa ya da pencere açılıyorsa kurulum başlamaz; öteki durumlarda hep `started: true`. */
export const updateDownload = () => call<{ started: true } | { started: false; reason: "busy" | "opening" }>("update_download");
export const updateCancel = () => call<void>("update_cancel");
export const updateOpenRelease = () => call<void>("update_open_release");
export const updateTakeNotes = () => call<string | null>("update_take_notes");
export const updateNotesShown = () => call<void>("update_notes_shown");
/** Kurulum için bu pencereden kapanması istenir; yalnız hedef pencereye gelir. */
export const onUpdateClose = (cb: (id: number) => void): Promise<UnlistenFn> => getCurrentWebviewWindow().listen<number>("update-close", ({ payload }) => cb(payload));
export const updateCloseBegin = (id: number) => call<boolean>("update_close_begin", { id });
export const windowBusy = (busy: boolean) => call<void>("window_busy", { busy });
export const updateCloseRefused = () => call<void>("update_close_refused");
