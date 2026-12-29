import type { ResultInfo } from "./shell/ResultCard";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open } from "@tauri-apps/plugin-dialog";
import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { getVersion } from "@tauri-apps/api/app";
import { applyDraft, cancelPrint, clearHistory, closeDocument, CoreError, DEFAULT_SETTINGS, documentProperties, drafts, erase, fileStatus, formInfo, getSettings, isMainWindow, newWindow, recoveryDelete, recoveryDiscardOpen, recoveryList, recoveryOpen, reloadDocument, type DocInfo, type DraftOp, type DraftView, type ErrorCode, listRecent, mdOpen, openDocument, openExternal, type PageBitmap, type PageLink, type RecentDoc, type RecoveryItemDto, redoPages, type SearchHit, type Settings, updateSettings, takePendingPaths, takeStartupDocument, undoPages, updatePosition, windowClosing, windowOpen, onUpdateClose, updateCloseBegin, updateCloseRefused, windowBusy } from "./api/core";
import { RecoveryCard } from "./recovery/RecoveryCard";
import { setLang, t, type MessageKey } from "./i18n";
import { Home } from "./home/Home";
import { MdBackups } from "./recovery/mdBackups";
import { recoverMd } from "./recovery/mdRecover";
import { useMdWatch } from "./markdown/useMdWatch";
import { useRecovery } from "./recovery/useRecovery";
import { useSave } from "./save/useSave";
import { SettingsPanel } from "./settings/SettingsPanel";
import { applyLightSurface, applyTheme, resolveLang, syncWindowBackdrop } from "./settings/theme";
import { NoticeBar, type Notice, type NoticeOpts } from "./shell/NoticeBar";
import { barsOverlap, initialMarkState, type MarkState } from "./marks/marks";
import { MarkToolbar } from "./marks/MarkToolbar";
import { FormToolbar } from "./form/FormToolbar";
import { resetFieldOverlay } from "./form/FieldLayer";
import { escapeForm, type FormNotice, initialFormState, isStampTool, pendingOpenNotices, type FormState, viewerMarkFor } from "./form/form";
import { ConfirmCard } from "./redact/ConfirmCard";
import { FindCard, type FindDraftResult, type FindMarks } from "./redact/FindCard";
import { bookRows, rowLabel } from "./viewer/book";
import { RedactToolbar } from "./redact/RedactToolbar";
import { initialRedactState, type DraftOverlay, type RedactState } from "./redact/redact";
import { Rail } from "./shell/Rail";
import { useOcr } from "./ocr/useOcr";
import { useReading, useRingDelay } from "./ocr/useReading";
import { Dialog } from "./shell/Dialog";
import { SignatureCard } from "./udf/SignatureCard";
import type { ToolId } from "./shell/tools";
import { TitleBar } from "./shell/TitleBar";
import { ConsentCard } from "./update/ConsentCard";
import { NotesPanel } from "./update/NotesPanel";
import { useSnapCenter } from "./shell/useSnapCenter";
import { pushJump, step } from "./tabs/history";
import { activeTab, mdEditorStale, newMdName, openTargetId, TAB_SOFT_LIMIT, tabWithDoc, type HomeTool, type ViewPos } from "./tabs/tabs";
import type { JumpTarget } from "./viewer/layout";
import { useTabs } from "./tabs/useTabs";
import { baseKey, CACHE_BUDGET_BYTES, LruCache } from "./viewer/cache";
import { redactionErrorMessage } from "./tools/output";
import { FindBar } from "./search/FindBar";
import { firstHitFrom, hitPages, SEARCH_MAX_HITS, stepHit } from "./search/search";
import { useSearch } from "./search/useSearch";
import { Thumbnails } from "./viewer/Thumbnails";
import { inMdEditor } from "./markdown/inMdEditor";
import { pruneEditors } from "./markdown/editorMemo";
import type { MdEditorApi, MdHistory } from "./markdown/MdEditor";
import { MdReader } from "./markdown/MdReader";
import { clampThumbsWidth, THUMBS_W_DEFAULT, thumbWidth } from "./viewer/thumbs";
import { PasswordCard } from "./viewer/PasswordCard";
import { epochOf, needsSettle, settle, withEdit } from "./viewer/editEpoch";
import { Viewer } from "./viewer/Viewer";
import { stepZoom } from "./viewer/zoom";

const MD_SCALE_MIN = 0.5, MD_SCALE_MAX = 2;
const isMarkdownPath = (path: string) => /[.](md|markdown)$/i.test(path);
const MdEditor = lazy(() => import("./markdown/MdEditor").then((m) => ({ default: m.MdEditor }))); // CodeMirror yalnız düzenleme görünümünde yüklenir
const FullscreenStrip = lazy(() => import("./shell/FullscreenStrip").then((m) => ({ default: m.FullscreenStrip })));
const PrintDialog = lazy(() => import("./print/PrintDialog").then((m) => ({ default: m.PrintDialog })));
const MergeSheet = lazy(() => import("./tools/MergeSheet").then((m) => ({ default: m.MergeSheet }))); // açılış yoluna girmez
const SplitSheet = lazy(() => import("./tools/SplitSheet").then((m) => ({ default: m.SplitSheet })));
const ConverterSheet = lazy(() => import("./tools/ConverterSheet").then((m) => ({ default: m.ConverterSheet })));
const ScanSheet = lazy(() => import("./scan/ScanSheet").then((m) => ({ default: m.ScanSheet })));
const BatchCompressSheet = lazy(() => import("./tools/BatchCompressSheet").then((m) => ({ default: m.BatchCompressSheet })));
const ResultCard = lazy(() => import("./shell/ResultCard").then((m) => ({ default: m.ResultCard }))); // açılış yoluna girmez
const PageInfoPanel = lazy(() => import("./pageinfo/PageInfoPanel").then((m) => ({ default: m.PageInfoPanel })));
const PropertiesPanel = lazy(() => import("./props/PropertiesPanel").then((m) => ({ default: m.PropertiesPanel }))); // açılış yoluna girmez
const OrganizeSheet = lazy(() => import("./organize/OrganizeSheet").then((m) => ({ default: m.OrganizeSheet }))); // açılış yoluna girmez
const CompressCard = lazy(() => import("./save/CompressCard").then((m) => ({ default: m.CompressCard })));
const SecurityCard = lazy(() => import("./save/SecurityCard").then((m) => ({ default: m.SecurityCard })));

const ZOOM_KEYS = ["+", "=", "-", "0", "*"];
const ZOOM_KEY_CODES = [187, 189, 48, 96, 107, 109]; // Chromium yakınlaştırma kısayolları (OEM +, OEM -, 0, Num0, Num+, Num-); Shift ile e.key değişse de kod aynı kalır

export const FILE_CHECK_MS = 3000;
export const POSITION_SAVE_MS = 500; // konum son değişiklikten bu kadar sonra kaydedilir
const RECOVERY_CLOSE_LIMIT_MS = 5_000;

const ERROR_KEYS: readonly string[] = ["not_found", "needs_password", "wrong_password", "corrupt", "internal", "udf_open_failed"];
const errorText = (code: string) => (code === "locked" ? t("error.open_locked") : t(`error.${ERROR_KEYS.includes(code) ? code : "internal"}` as MessageKey)); // açma yolu: kaydetme metni değil
const ERR = { kind: "error" } as const;
type QueuedNotice = FormNotice | "fields" | "redact.intro" | "redact.noPermission";
type QueuedNoticeItem = { docId: number; n: QueuedNotice; text: string };
const NO_HITS: ReadonlySet<number> = new Set();
const inTextField = (t: EventTarget | null) => t instanceof Element && !!t.closest("input, textarea, select, [contenteditable]"); // tarayıcının kendi metin geri alması işlesin
const inFieldNotMd = (t: EventTarget | null) => inTextField(t) && !inMdEditor(t); // Ctrl+S/W/F gibi uygulama kısayolları CodeMirror içinde de çalışır
const EMPTY_DRAFTS: DraftView[] = [];
const PAGE_CACHE_DOCS = 3;
const FIND_JUMP_MIN_ROOM = 120; // Sonucun çevresini görebilmek için kartın altında yeterli alan bırak.
const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;
const resetRedactState = ({ fill }: RedactState): RedactState => ({ ...initialRedactState, fill });

function EditTextToolbarSlot() {
  const snap = useSnapCenter<HTMLDivElement>();
  return <div className="mark-stage"><div className="ann-stack" ref={snap}><div className="ann-ctx-slot" /></div></div>;
}

export default function App({ initialSettings }: { initialSettings?: Settings }) {
  const [settings, setSettingsState] = useState(initialSettings);
  const settingsRevision = useRef(0);
  const applySettings = useCallback((next: React.SetStateAction<Settings | undefined>) => {
    settingsRevision.current++;
    setSettingsState(next);
  }, []);
  useEffect(() => {
    let gone = false;
    let off: (() => void) | undefined;
    const read = async () => {
      try {
        const unlisten = await getCurrentWebviewWindow().listen<Settings>("settings-changed", ({ payload }) => {
          if (gone) return;
          applySettings(payload);
        });
        if (gone) { unlisten(); return; }
        off = unlisten;
      } catch { /* Tauri dışında abonelik yok. */ }
      if (gone) return;
      const beforeRead = settingsRevision.current;
      const saved = await getSettings().catch(() => initialSettings ?? DEFAULT_SETTINGS);
      // Okuma beklerken gelen ayar sonradan eski değerle ezilmesin.
      if (!gone && settingsRevision.current === beforeRead) applySettings(saved);
    };
    void read();
    return () => { gone = true; off?.(); };
  }, [initialSettings, applySettings]);
  return settings && <WindowApp settings={settings} setSettingsState={applySettings} />;
}

function WindowApp({ settings, setSettingsState }: {
  settings: Settings;
  setSettingsState: React.Dispatch<React.SetStateAction<Settings | undefined>>;
}) {
  const [mainWindow] = useState(isMainWindow);
  const lang = resolveLang(settings.lang, navigator.language);
  setLang(lang); // her çizimde ilk iş: metinler canlı değişir
  const [fullscreen, setFullscreen] = useState(false);
  const [stripShown, setStripShown] = useState(false);
  const fullscreenBusy = useRef(false);
  const app = useRef<HTMLDivElement>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [consentLater, setConsentLater] = useState(false); // Escape: bu çalıştırmada bir daha sorulmaz
  const [recoveryListed, setRecoveryListed] = useState(false); // izin kartı kurtarma listesinden önce yanıp sönmesin
  const [notesOpen, setNotesOpen] = useState(false);
  const [notesDismissed, setNotesDismissed] = useState(false);
  const [thumbsLive, setThumbsLive] = useState<number | null>(null); // sürükleme sırasındaki canlı genişlik; kaydedilmez
  const [propsMounted, setPropsMounted] = useState(false); // ilk açılıştan sonra bağlı kalır (kayarak kapanır)
  const [pageInfoOpen, setPageInfoOpen] = useState(false);
  const [pageInfoDirty, setPageInfoDirty] = useState<number | null>(null);
  const pageInfoDirtyRef = useRef<number | null>(null);
  const [pageInfoRender, setPageInfoRender] = useState<{ base: DocInfo; view: DocInfo } | null>(null);
  const [propsOpen, setPropsOpen] = useState(false); // Belge özellikleri paneli; Ayarlar ile aynı anda açık olmaz
  const [version, setVersion] = useState("");
  const { state, dispatch, get } = useTabs();
  const [recoveryRows, setRecoveryRows] = useState<RecoveryItemDto[]>([]);
  const recoveryRowsRef = useRef<RecoveryItemDto[]>([]);
  const updateRecoveryRows = useCallback((rows: RecoveryItemDto[]) => {
    recoveryRowsRef.current = rows;
    setRecoveryRows(rows);
  }, []);
  const [recoveryBusy, setRecoveryBusy] = useState(false);
  const recoveryInFlight = useRef(false);
  const recoveryPassword = state.tabs.some((x) => x.kind === "password" && x.recoveryId !== undefined);
  const recoveryOpenNow = recoveryRows.length > 0 && !recoveryPassword;
  useEffect(() => {
    if (!mainWindow) return;
    let gone = false, frame = 0;
    // İlk pencere çizimi kurtarma deposunu beklemez.
    const first = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => {
        void recoveryList().then((rows) => {
          if (!gone && rows.length) updateRecoveryRows(rows);
        }).catch(() => {}).finally(() => { if (!gone) setRecoveryListed(true); });
      });
    });
    return () => { gone = true; cancelAnimationFrame(first); cancelAnimationFrame(frame); };
  }, [mainWindow, updateRecoveryRows]);
  // Her yeni uyarı yeni kimlik alır ve öncekinin yerine geçer (aynı metin de olsa süre baştan başlar).
  // fromDoc: uyarı bir belgenin çiziminden geldi (başka belge açılınca silinir); açma/bırakma hataları silinmez.
  const [printTarget, setPrintTarget] = useState<{ doc: DocInfo; fileName: string; currentPage: number } | null>(null);
  const printBusy = useRef<number | null>(null);
  const printOpen = useRef(false);
  printOpen.current = printTarget !== null;
  const printExit = useRef(false);
  const cancelPending = useRef(false);
  const [result, setResult] = useState<ResultInfo | null>(null); // sonuç kartı Tamam'a kadar durur
  const [noticeBox, setNoticeBox] = useState<(Notice & { fromDoc: boolean }) | null>(null);
  const noticeId = useRef(0);
  const formQ = useRef<QueuedNoticeItem[]>([]); // Form doldur ve Kalıcı sil uyarıları aynı sırada
  const formCur = useRef<number | null>(null); // sırada şu an görünen form uyarısının kimliği
  const formItem = useRef<QueuedNoticeItem | null>(null); // görünen uyarının sıradaki karşılığı
  const extShown = useRef(false); // dosya değişti/kayıp uyarısı görünüyor: form uyarıları onu bekletmez, ona yol verir
  const boxShown = useRef<number | null>(null); // görünen uyarının kimliği
  const activeDocId = useRef<number | null>(null); // geç gelen belge uyarısı, belge artık etkin değilse düşer
  const show = useCallback((text: string, fromDoc: boolean, o: NoticeOpts = {}) => {
    const kind = o.kind ?? "info";
    formCur.current = null; // başka bir uyarı görünen form uyarısının yerini alır; sıra o bitince sürer
    setNoticeBox({ id: ++noticeId.current, text, kind, action: o.action, sticky: kind === "error" || !!o.sticky, fromDoc, sub: o.sub, closable: o.closable, alert: o.alert, lead: o.lead, onClose: o.onClose, wrap: o.wrap, fit: o.fit, ms: o.ms });
  }, []);
  const setNotice = useCallback((text: string | null, opts?: NoticeOpts) => { if (text === null) setNoticeBox(null); else show(text, false, opts); }, [show]);
  const setDocNotice = useCallback((text: string | null, docId: number, opts?: NoticeOpts) => { if (docId !== activeDocId.current) return; if (text === null) setNoticeBox(null); else show(text, true, opts); }, [show]);
  const dismissNotice = useCallback((id: number) => setNoticeBox((b) => (b?.id === id ? null : b)), []);
  const dropDocNotice = useCallback(() => setNoticeBox((b) => (b?.fromDoc ? null : b)), []);
  const notified = useRef(new Set<string>()); // belge başına bir kez gösterilen uyarılar; belge kapanınca silinir
  const [paintedDoc, setPaintedDoc] = useState<number | null>(null); // küçük resimler bu belgenin ilk çiziminden sonra başlar
  const [jumpTo, setJumpTo] = useState<JumpTarget | null>(null);
  const [hover, setHover] = useState<string | null>(null); // bağlantı üzerindeki metin: uyarının yerini alır, süresini etkilemez
  const [toolsOpen, setToolsOpen] = useState(false);
  const [tipsTab, setTipsTab] = useState<number | null>(null); // Markdown ipuçları kartının açık olduğu sekme
  const [saveOptionTarget, setSaveOptionTarget] = useState<{ tool: "compress" | "security"; tabId: number; docId: number } | null>(null);
  // Sayfaları düzenle pencereleri sekmeye aittir: başka sekmeye geçilince gizlenir, taslak korunur; sekme kapanınca ya da belge değişince kapanır.
  const [organizeTabs, setOrganizeTabs] = useState<{ tabId: number; docId: number }[]>([]);
  const mergeBusy = useRef(new Set<number>()); // birleştirme ya da bölme süren sekmeler kapatılamaz
  const extractBusy = useRef(new Set<number>()); // "yeni PDF olarak çıkar" yazan sekmeler
  const savingRef = useRef<ReadonlySet<number>>(new Set()); // kaydı süren sekmeler (useSave'den)
  const exitWaiting = useRef(false); // kapatma isteği yazma işleri bitince yeniden verilecek
  const [windowIsClosing, setWindowIsClosing] = useState(false);
  const closingPhase = useRef<Promise<void> | null>(null);
  const closingAttempt = useRef(false);
  const reopenWindow = useCallback(async () => {
    await closingPhase.current;
    try { await windowOpen(); }
    catch { setNotice(t("error.internal"), ERR); }
    finally { closingPhase.current = null; setWindowIsClosing(false); }
  }, [setNotice]);
  const writing = useCallback(() => svRef.current.isWriting() || mergeBusy.current.size > 0 || extractBusy.current.size > 0, []);
  const closeDeferred = useCallback(() => writing() || svRef.current.isSaving(), [writing]);
  const reissueClose = useCallback(() => {
    if (exitWaiting.current && !closeDeferred()) { exitWaiting.current = false; void getCurrentWindow().close(); } // normal kapatma akışı yeniden işler
  }, [closeDeferred]);
  const exitAfterWrites = useCallback(() => {
    exitWaiting.current = true;
    if (writing() && !svRef.current.isPicking()) setNotice(t("notice.closingAfterSave"));
  }, [setNotice, writing]);
  const toolBusy = (set: React.MutableRefObject<Set<number>>, id: number, b: boolean) => { if (b) set.current.add(id); else set.current.delete(id); syncBusy(); reissueClose(); };
  const mergeAdd = useRef<((paths: string[]) => void) | null>(null); // Birleştir penceresi açıkken bırakılan dosyalar oraya eklenir
  const splitAdd = useRef<((paths: string[]) => void) | null>(null); // Böl penceresi açıkken bırakılan dosya kaynak olur
  const convertAdd = useRef<((paths: string[]) => void) | null>(null);
  const scanAddRef = useRef<((paths: string[]) => void) | null>(null); // Tara açıkken bırakılan fotoğraflar oraya eklenir
  const scanDirty = useRef(new Set<number>()); // kaydedilmemiş Tara taslağı olan sekmeler: kapatma önce sorar
  const pendingConvertDrops = useRef(new Map<number, string[]>());
  const pendingMergePaths = useRef(new Map<number, string[]>()); // Dönüştürücü → Birleştir aktarımı; pendingConvertDrops temizliğinden ayrı
  const [cacheGen, setCacheGen] = useState(0); // geçmiş temizleyen kayıttan sonra görüntü/küçük resim/bağlantı önbellekleri yeniden kurulur (sayfa anahtarları farklı içerikle yeniden kullanılabilir)
  const [pageCache] = useState(() => new LruCache<PageBitmap>(CACHE_BUDGET_BYTES));
  const recentPageDocs = useRef(new Set<number>());
  const dropPageCache = useCallback((docId: number) => {
    pageCache.deleteByPrefix(`${docId}:`);
  }, [pageCache]);
  const invalidateCaches = useCallback((docId: number) => {
    dropPageCache(docId);
    setCacheGen((g) => g + 1);
  }, [dropPageCache]);
  // OCR yalnız görünmez metin ekler: sayfa resmi aynı kalır, taşınan bitmap yeniden çizilmez. Eski bitmap'ler yeni anahtarlara taşınır; yoksa yeniden çizime kadar sayfa boş kalır.
  const refreshAfterOcr = useCallback((docId: number, from: string[], to: string[]) => {
    if (from.length !== to.length) { invalidateCaches(docId); return; } // sayfa sayısı değiştiyse eşleme güvenilmez
    to.forEach((key, i) => { if (from[i] !== undefined && from[i] !== key) pageCache.copyPrefix(`${docId}:${from[i]}:`, `${docId}:${key}:`); });
    setCacheGen((g) => g + 1);
  }, [pageCache, invalidateCaches]);
  const [mk, setMk] = useState<MarkState>(initialMarkState); // İşaretle çubuğu ve araç ayarları
  const patchMk = useCallback((p: Partial<MarkState>) => setMk((o) => ({ ...o, ...p })), []);
  const mkRef = useRef(mk);
  mkRef.current = mk;
  const [form, setForm] = useState<FormState>(initialFormState); // Form doldur çubuğu; İşaretle ile aynı anda açık olmaz
  const patchForm = useCallback((p: Partial<FormState>) => setForm((o) => ({ ...o, ...p })), []);
  const [redact, setRedact] = useState<RedactState>(initialRedactState);
  const [editTextOpen, setEditTextOpen] = useState(false);
  const editTextOpener = useRef<HTMLButtonElement | null>(null);
  const closeEditText = useCallback(() => {
    setEditTextOpen(false);
    editTextOpener.current?.focus({ preventScroll: true });
  }, []);
  const [applyRequest, setApplyRequest] = useState<{ tabId: number; info?: DocInfo } | null>(null);
  const [correctionOpen, setCorrectionOpen] = useState(false);
  const correctionWait = useRef<((confirmed: boolean) => void) | null>(null);
  const answerCorrection = (confirmed: boolean) => {
    const resolve = correctionWait.current;
    correctionWait.current = null;
    setCorrectionOpen(false);
    resolve?.(confirmed);
  };
  const [applySaving, setApplySaving] = useState<ReadonlySet<number>>(new Set());
  const applyModal = applyRequest !== null || correctionOpen;
  const applyRequestRef = useRef(applyRequest);
  applyRequestRef.current = applyRequest;
  const applySavingRef = useRef(applySaving);
  applySavingRef.current = applySaving;
  const [draftSelection, setDraftSelection] = useState<{ docId: number; page?: number; id: number }>();
  // Yeni belge bilgisi okunurken aynı belgenin son taslakları görünür kalır.
  const draftCache = useRef(new Map<number, { info?: DocInfo; items?: DraftView[] }>());
  const findMarks = useRef(new Map<number, FindMarks>());
  const marksFor = (docId: number) => {
    const marks = findMarks.current.get(docId) ?? new Map();
    findMarks.current.set(docId, marks);
    return marks;
  };
  const [, refreshRedact] = useState(0);
  const draftGesture = useRef<(() => boolean) | null>(null);
  const redactQueue = useRef(new Map<number, Promise<unknown>>());
  const queueRedact = useCallback(<T,>(docId: number, run: () => Promise<T>) => {
    const previous = redactQueue.current.get(docId);
    const next = (previous ?? Promise.resolve()).then(run).finally(() => {
      if (redactQueue.current.get(docId) !== next) return;
      redactQueue.current.delete(docId);
      refreshRedact((v) => v + 1);
    });
    redactQueue.current.set(docId, next);
    if (!previous) refreshRedact((v) => v + 1);
    return next;
  }, []);
  const readDrafts = useCallback(async (info: DocInfo) => {
    const cached = draftCache.current.get(info.docId);
    if (cached?.info === info) return;
    const entry = { info, items: cached?.items };
    draftCache.current.set(info.docId, entry);
    try {
      const items = await drafts(info.docId);
      if (draftCache.current.get(info.docId) !== entry) return;
      entry.items = items;
      refreshRedact((v) => v + 1);
    } catch {
      if (draftCache.current.get(info.docId) !== entry) return;
      draftCache.current.set(info.docId, { items: entry.items });
      if (activeDocId.current === info.docId) setNotice(t("error.internal"), ERR);
    }
  }, [setNotice]);
  const patchRedact = useCallback((p: Partial<RedactState>) => setRedact((o) => ({ ...o, ...p })), []);
  const redactOpener = useRef<HTMLButtonElement | null>(null);
  const closeRedact = useCallback(() => {
    setRedact(resetRedactState);
    setDraftSelection(undefined);
    const opener = redactOpener.current;
    if (opener?.isConnected) opener.focus();
    else app.current?.querySelector<HTMLButtonElement>(".tools-btn")?.focus();
  }, []);
  const formInfos = useRef(new Map<number, Promise<import("./api/core").FormInfo>>()); // belge başına bir okuma; alanlar yalnız ilk boyamadan sonra ve mod açılınca sorulur
  const dropFormState = useCallback((id: number) => { for (const n of ["fields", "noScripts", "noFields", "noPermission", "skipped", "redact.intro", "redact.noPermission"]) notified.current.delete(`${id}:queued:${n}`); formInfos.current.delete(id); formQ.current = formQ.current.filter((q) => q.docId !== id); }, []); // kapanışta ve yeniden yüklemede: alan bilgisi ve bildirimler belgeyle birlikte atılır
  const pumpForm = useCallback(() => {
    if (formCur.current !== null || boxShown.current !== null || extShown.current) return;
    while (formQ.current.length) {
      const it = formQ.current.shift()!, key = `${it.docId}:queued:${it.n}`;
      if (it.docId !== activeDocId.current || notified.current.has(key)) continue;
      notified.current.add(key); // yalnız gösterilirken görülmüş sayılır
      const before = noticeId.current;
      setDocNotice(it.text, it.docId);
      if (noticeId.current !== before) { formItem.current = it; formCur.current = noticeId.current; boxShown.current = noticeId.current; return; }
    }
  }, [setDocNotice]);
  const enqueueForm = useCallback((docId: number, n: QueuedNotice, text: string) => {
    if (notified.current.has(`${docId}:queued:${n}`) || formQ.current.some((q) => q.docId === docId && q.n === n)) return;
    formQ.current.push({ docId, n, text });
    pumpForm();
  }, [pumpForm]);
  useEffect(() => { // görünen uyarı değişince (süre doldu, kapandı, yerine başkası geldi) sıra ilerler; üzerine gelince duran uyarı bitmiş sayılmaz
    boxShown.current = noticeBox?.id ?? null;
    if (formCur.current !== null && formCur.current !== boxShown.current) formCur.current = null;
    pumpForm();
  }, [noticeBox, pumpForm]);
  const forceFormFocus = useRef(false); // Esc modu kapatınca odak başka ray düğmesindeyse de Form doldur düğmesine döner
  const formRef = useRef(form);
  const formShownRef = useRef(false); // Form çubuğu görünüyor mu (Ctrl+Tab için)
  formRef.current = form;
  const [centerTick, setCenterTick] = useState(0), [canCenter, setCanCenter] = useState(false); // raydaki "Sayfayı ortala"; durumu Viewer bildirir
  const [findFocus, setFindFocus] = useState(0); // Ctrl+F açık kutuyu yeniden odaklar
  const tab = activeTab(state);
  const doc = tab?.kind === "doc" ? tab.doc : null;
  const mdTab = tab?.kind === "md";
  const mdEdit = mdTab && tab?.md?.mode === "edit";
  const tipsOpen = mdEdit && tipsTab === tab?.id;
  useEffect(() => { setTipsTab((id) => (mdEdit && id === tab?.id ? id : null)); }, [tab?.id, mdEdit]); // kip ya da sekme değişince kapanır, dönüşte açılmaz
  const mdApi = useRef<MdEditorApi | null>(null);
  const [mdHist, setMdHist] = useState<MdHistory>({ canUndo: false, canRedo: false });
  const readOnly = !!doc?.udf; // UDF sekmesi: düzenleme, kaydetme ve geri alma yok
  const [sigCard, setSigCard] = useState<number | null>(null); // imza kartı açık olduğu sekme
  useEffect(() => { setSigCard((id) => (id !== null && id === tab?.id ? id : null)); }, [tab?.id]);
  const ocrJobRef = useRef<{ tabId: number; docId: number } | null>(null); // OCR işi; aşağıda useOcr'dan sonra güncellenir
  const pageInfoOn = pageInfoOpen && !!doc && !readOnly && ocrJobRef.current?.docId !== doc.docId; // OCR sürerken Sayfa bilgisi paneli bu belgede açılmaz
  const [fit, setFit] = useState<{ docId: number; limit: number } | null>(null);
  const onFitLimit = useCallback((docId: number, limit: number) => setFit({ docId, limit }), []);
  const zoomLimit = pageInfoOn && fit?.docId === doc.docId ? fit.limit : Infinity;
  const [liveZoom, setLiveZoom] = useState<number | null>(null); // Ctrl+tekerlek sürerken çubuktaki yüzde
  const liveZoomRef = useRef(liveZoom);
  liveZoomRef.current = liveZoom;
  const closePageInfo = useCallback(() => {
    // Sekme zoom'u sığdırılmaz, kapanınca kendiliğinden döner; yalnız süren Ctrl+tekerlek hareketi kullanıcınındır ve kaydedilir.
    const a = activeTab(get()), live = liveZoomRef.current;
    if (pageInfoOpen && a?.kind === "doc" && live !== null) dispatch({ type: "zoom", tabId: a.id, zoom: live, limit: zoomLimit });
    setPageInfoOpen(false);
    setFit(null);
  }, [dispatch, get, pageInfoOpen, zoomLimit]);
  const viewerDoc = pageInfoRender?.base === doc ? pageInfoRender.view : doc;
  const sidePanelOpen = settingsOpen || (propsOpen && !!doc) || pageInfoOn || notesOpen;
  const pageDocId = doc?.docId;
  useLayoutEffect(() => {
    if (pageDocId === undefined) return;
    const recent = recentPageDocs.current;
    recent.delete(pageDocId);
    recent.add(pageDocId);
    if (recent.size > PAGE_CACHE_DOCS) {
      const oldest = recent.values().next().value!;
      recent.delete(oldest);
      dropPageCache(oldest);
    }
  }, [pageDocId, dropPageCache]);
  const draftItems = doc && draftCache.current.get(doc.docId)?.items;
  const selectedDraft = doc && draftSelection?.docId === doc.docId
    ? draftItems?.find((d) => d.id === draftSelection.id && (draftSelection.page === undefined || d.page === draftSelection.page))
    : undefined;
  activeDocId.current = doc?.docId ?? null;
  // Arka plan okuması ilk sayfayla yarışmaz: belge çizilince (ya da ilk çizim hata verince) bildirilir; o ana kadar önceki belge de bırakılır.
  const painted = useRef(new Set<number>());
  const reading = useReading(doc && (paintedDoc === doc.docId || painted.current.has(doc.docId)) ? doc.docId : null, (tab?.pos.page ?? 1) - 1);
  const readStatus = doc ? reading.get(doc.docId) : undefined;
  const ocr = useOcr({
    reading: (id) => {
      const s = reading.get(id), pages = get().tabs.find((x) => x.doc?.docId === id)?.doc?.pageCount;
      if (noticeBox?.kind === "error") return null; // not hatanın yerini almaz; kapanınca yeniden sorulur
      return !settings.ocrBackground || s?.state === "stopped" || (s?.state === "done" && !s.got && s.total === pages) ? "old" : s?.got ? "new" : null;
    },
    get, dispatch, clearNotice: () => setNoticeBox(null), refresh: refreshAfterOcr, isActive: (id) => activeDocId.current === id,
    notify: (id, text, opts) => setDocNotice(text, id, opts),
    canStart: () => !(otherModalOpen || applyModal || fullscreen || organizeOpen),
    prepare: () => { closePageInfo(); patchMk({ open: false, tool: "select" }); setForm(initialFormState); setRedact(resetRedactState); setEditTextOpen(false); }, // düzenleme kipleri OCR başlarken kapanır
  });
  const ocrLocked = !!ocr.job && ocr.job.docId === doc?.docId; // OCR sürerken bu belgede düzenleme ve kaydetme kilitli
  ocrJobRef.current = ocr.job;
  // Süren iş (yazdırma, OCR, dönüştürme, birleştirme/bölme/tarama) Rust'a bildirilir: herhangi bir pencerede varsa kurulum başlamaz.
  const working = useCallback(() => printBusy.current !== null || !!ocrJobRef.current || convertGate.current || mergeBusy.current.size > 0, []); // eslint-disable-line react-hooks/exhaustive-deps
  const sentBusy = useRef<boolean | null>(null);
  const syncBusy = useCallback(() => {
    const busy = working();
    if (busy === sentBusy.current) return;
    sentBusy.current = busy;
    // Gönderilemeyen değer Rust'ta asılı kalmasın: bir kez daha, o da olmazsa sonraki değişiklikte yeniden.
    void windowBusy(busy).catch(() => { sentBusy.current = null; void windowBusy(working()).catch(() => {}); });
  }, [working]);
  const [convertGate] = useState(() => { // dönüştürücü ve toplu sıkıştırma yalnız bu kapıyı açıp kapatır
    let on = false;
    return { get current() { return on; }, set current(value: boolean) { on = value; syncBusy(); } };
  });
  useEffect(syncBusy, [!!ocr.job, syncBusy]); // eslint-disable-line react-hooks/exhaustive-deps
  const ocrStopRef = useRef(ocr.cancelAndWait);
  ocrStopRef.current = ocr.cancelAndWait;
  useEffect(() => { if (tab?.md) setToolsOpen(false); }, [!!tab?.md]); // eslint-disable-line react-hooks/exhaustive-deps -- Markdown sekmesinde Tüm araçlar yok: açık menü kapanır
  useEffect(() => { if (doc) ocr.flush(doc.docId); }, [doc?.docId, ocr.flush]); // etkin olmadığı sırada biten OCR'nin bildirimi belge etkin olunca çıkar
  useEffect(() => { if (doc && paintedDoc === doc.docId) void ocr.askNote(doc.docId); }, [doc?.docId, paintedDoc, readStatus?.got, readStatus?.state, noticeBox?.kind === "error", settings.ocrBackground, ocr.askNote]); // eslint-disable-line react-hooks/exhaustive-deps -- ilk sayfa çizildikten sonra taranmış sayfa sorgusu; not okunan ilk sayfayı bekler
  // Sayfa eklenince (yeni kaynak:sayfa) "taranmış sayfa yok" yanıtı eskir; sıralama, döndürme ve silme sormaz.
  const seenPages = useRef(new Map<number, Set<string>>());
  useEffect(() => {
    if (!doc) return;
    const ids = doc.keys.map((k) => k.split(":", 2).join(":")), seen = seenPages.current.get(doc.docId);
    if (seen && ids.every((id) => seen.has(id))) return;
    seenPages.current.set(doc.docId, new Set([...(seen ?? []), ...ids]));
    if (seen) ocr.rescan(doc.docId);
  }, [doc?.docId, doc?.keys]); // eslint-disable-line react-hooks/exhaustive-deps
  const mergeOpen = tab?.kind === "home" && tab.homeTool !== null; // görünür pencere varken genel kısayollar işlemez
  const organizeOpen = organizeTabs.some((o) => o.tabId === tab?.id);
  useEffect(() => { if (mergeOpen || organizeOpen) setSettingsOpen(false); }, [mergeOpen, organizeOpen]); // sayfanın altında kalan ayar paneli tıklanamaz

  const reloading = useRef(new Set<number>());
  const [incompleteClosed, setIncompleteClosed] = useState<ReadonlySet<number>>(new Set()); // "eksik metin" uyarısı kapatılan belgeler
  const reopenIncomplete = useCallback((docId: number) => setIncompleteClosed((s) => new Set([...s].filter((d) => d !== docId))), []);
  const [reloadConfirm, setReloadConfirm] = useState<number | null>(null);
  const reloadTab = useCallback(async (id: number) => {
    const x = get().tabs.find((v) => v.id === id);
    if (!x?.doc || reloading.current.has(id) || savingRef.current.has(id)) return;
    if (applyRequestRef.current?.tabId === id || applySavingRef.current.has(id)) return;
    const docId = x.doc.docId;
    if (redactQueue.current.has(docId)) return;
    if (printBusy.current === docId) return; // basım sürerken belge yeniden yüklenmez
    reloading.current.add(id);
    try {
      const fresh = await withEdit(docId, () => reloadDocument(docId));
      if (get().tabs.find((v) => v.id === id)?.doc?.docId !== docId) return;
      findMarks.current.delete(docId);
      reopenIncomplete(docId);
      seenPages.current.set(docId, new Set()); // diskten gelen sayfalar aynı kimliklerle döner: taranmış sayfa yanıtı yeniden sorulsun
      dispatch({ type: "reloaded", tabId: id, doc: fresh });
      setOrganizeTabs((l) => l.filter((o) => o.tabId !== id));
      dropFormState(docId);
      setPaintedDoc((p) => (p === docId ? null : p)); // yeni içerik boyanmadan alan bildirimi gelmez
      painted.current.delete(docId);
      invalidateCaches(docId);
      setNotice(null);
    } catch (e) { setNotice(errorText(e instanceof CoreError ? e.code : "internal"), ERR); }
    finally { reloading.current.delete(id); }
  }, [get, dispatch, setNotice, dropFormState, invalidateCaches, reopenIncomplete]);

  // Kalıcı uyarı sekmenin durumundan türetilir; geçici bildirim bitince yeniden görünür.
  const externalNotice: Notice | null = tab?.external ? {
    id: -tab.id, kind: "info", sticky: true,
    text: t(tab.external === "missing" ? (tab.recovered ? "recovery.originalMissing" : "external.missing")
      : tab.dirty && !tab.recovered ? "external.changedDirty" : "external.changed"),
    ...(tab.external === "changed" && !applyModal && !applySaving.has(tab.id) && !recoveryOpenNow && reloadConfirm === null
      ? { action: { label: t("external.reload"), run: () => {
        if (tab.recovered) setReloadConfirm(tab.id);
        else void reloadTab(tab.id);
      } } } : {}),
  } : null;

  const incompleteNotice: Notice | null = tab && doc?.udf?.incomplete && !incompleteClosed.has(doc.docId) ? {
    id: -1e9 - tab.id, kind: "error", sticky: true, closable: true, wrap: true, text: t("udf.incomplete"), // dış değişiklik uyarısıyla (-tab.id) çakışmaz
    onClose: () => setIncompleteClosed((s) => new Set(s).add(doc.docId)),
  } : null;

  extShown.current = !!externalNotice;
  useEffect(() => { // dosya uyarısı geldiğinde görünen form uyarısı hemen yol verir: görülmüş sayılmaz, sıranın başına döner; dosya uyarısı bitince sürer
    if (externalNotice && formCur.current !== null && boxShown.current === formCur.current && formItem.current) {
      const it = formItem.current;
      notified.current.delete(`${it.docId}:queued:${it.n}`);
      formQ.current.unshift(it);
      formCur.current = null;
      setNoticeBox(null);
    }
    pumpForm();
  }, [!!externalNotice, noticeBox, pumpForm]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (paintedDoc === null) return; // İlk sayfa çizilmeden açılış yoluna dosya denetimi eklenmez.
    let gone = false;
    const pending = new Set<number>();
    const check = () => {
      if (document.visibilityState === "hidden") return;
      for (const x of get().tabs) {
        if (x.kind !== "doc" || !x.doc || pending.has(x.id) || reloading.current.has(x.id)) continue;
        const docId = x.doc.docId, epoch = epochOf(docId);
        pending.add(x.id);
        void fileStatus(docId).then((status) => {
          if (gone || epochOf(docId) !== epoch || reloading.current.has(x.id)) return;
          const current = get().tabs.find((v) => v.id === x.id);
          if (current?.doc?.docId !== docId) return;
          if (status === "same") { if (current.external === "missing") dispatch({ type: "external", tabId: x.id, status: null }); return; } // dosya geri geldi, damga aynı
          if (current.external !== status) dispatch({ type: "external", tabId: x.id, status });
        }).catch(() => {}).finally(() => pending.delete(x.id));
      }
    };
    const timer = setInterval(check, FILE_CHECK_MS);
    window.addEventListener("focus", check);
    return () => { gone = true; clearInterval(timer); window.removeEventListener("focus", check); };
  }, [paintedDoc !== null, get, dispatch]);

  const changeFullscreen = useCallback(async (value: boolean) => {
    if (fullscreenBusy.current) return;
    fullscreenBusy.current = true;
    try {
      await getCurrentWindow().setFullscreen(value);
      setFullscreen(value);
      setStripShown(false);
    } catch { setNotice(t("error.internal"), ERR); }
    finally { fullscreenBusy.current = false; }
  }, [setNotice]);
  useEffect(() => { // tam ekranda bu paneller görünmez; açık kalmasınlar
    if (fullscreen) { setSettingsOpen(false); setPropsOpen(false); closePageInfo(); setToolsOpen(false); }
  }, [fullscreen, closePageInfo]);
  useEffect(() => {
    if (fullscreen && !doc && !mdTab) void changeFullscreen(false);
  }, [fullscreen, doc, mdTab, changeFullscreen]);
  useEffect(() => {
    if (!fullscreen) return; // normal açılışta ek pencere çağrısı yapılmaz
    let gone = false;
    let off: (() => void) | undefined;
    let resizeSeq = 0;
    const win = getCurrentWindow();
    win.onResized(async () => {
      if (fullscreenBusy.current) return;
      const seq = ++resizeSeq;
      try {
        const value = await win.isFullscreen();
        if (!gone && seq === resizeSeq && !fullscreenBusy.current) {
          setFullscreen(value);
          if (!value) setStripShown(false);
        }
      } catch { if (!gone) setNotice(t("error.internal"), ERR); }
    }).then((unlisten) => { if (gone) unlisten(); else off = unlisten; }).catch(() => { if (!gone) setNotice(t("error.internal"), ERR); });
    return () => { gone = true; off?.(); };
  }, [fullscreen, setNotice]);
  useEffect(() => {
    if (!fullscreen) return;
    const tokens = getComputedStyle(document.documentElement);
    const reveal = parseFloat(tokens.getPropertyValue("--fs-reveal-px"));
    const gap = parseFloat(tokens.getPropertyValue("--fs-hide-gap"));
    const move = (e: MouseEvent) => {
      if (e.clientY <= reveal) setStripShown(true);
      else {
        const strip = app.current?.querySelector(".fs-strip");
        if (strip && e.clientY > strip.getBoundingClientRect().bottom + gap) setStripShown(false);
      }
    };
    window.addEventListener("mousemove", move);
    return () => window.removeEventListener("mousemove", move);
  }, [fullscreen]);

  useLayoutEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);
  useLayoutEffect(() => applyTheme(settings.theme, settings.backdrop !== "opaque"), [settings.theme, settings.backdrop]);
  useLayoutEffect(() => applyLightSurface(settings.lightSurface), [settings.lightSurface]);
  useLayoutEffect(() => { void syncWindowBackdrop(settings.backdrop); }, [settings.backdrop]);
  useEffect(() => {
    let gone = false;
    getVersion().then((v) => !gone && setVersion(v)).catch(() => {});
    return () => { gone = true; };
  }, []);

  const settingsSave = useRef(0);
  const changeSettings = useCallback((patch: Partial<Settings>) => {
    const save = ++settingsSave.current;
    setSettingsState((current) => {
      const base = current ?? DEFAULT_SETTINGS;
      return { ...base, ...patch, ...(patch.markdown ? { markdown: { ...base.markdown, ...patch.markdown } } : {}) }; // Markdown seçimleri alan alan birleşir
    });
    void updateSettings(patch).then((merged) => {
      if (settingsSave.current === save) setSettingsState(merged);
    }).catch(() => setNotice(t("error.internal"), ERR));
  }, [setSettingsState, setNotice]);
  const pinTool = useCallback((id: ToolId) => {
    const p = settings.pinnedTools;
    changeSettings({ pinnedTools: p.includes(id) ? p.filter((x) => x !== id) : [...p, id] });
  }, [settings, changeSettings]);
  const clearRecent = useCallback(async () => {
    try { await clearHistory(); setHistoryGen((g) => g + 1); } catch (e) { setNotice(t("error.internal"), ERR); throw e; }
  }, []);

  const homeVisible = !tab || tab.kind === "home";
  const [recent, setRecent] = useState<RecentDoc[] | null>(null);
  const [historyGen, setHistoryGen] = useState(0);
  useEffect(() => {
    if (!homeVisible || !settings.rememberHistory) { setRecent(null); return; }
    let request = 0;
    const refresh = () => {
      const latest = ++request;
      listRecent().then((r) => latest === request && setRecent(r)).catch(() => latest === request && setRecent([]));
    };
    refresh();
    window.addEventListener("focus", refresh);
    return () => { request++; window.removeEventListener("focus", refresh); };
  }, [homeVisible, settings.rememberHistory, historyGen]);

  useEffect(() => {
    if (!settingsOpen) return;
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") setSettingsOpen(false); };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [settingsOpen]);
  // Panel kapanınca odak dişli düğmesine döner.
  const wasSettingsOpen = useRef(false);
  useEffect(() => {
    if (wasSettingsOpen.current && !settingsOpen) document.querySelector<HTMLElement>(".tbgear:not(.tbview)")?.focus();
    wasSettingsOpen.current = settingsOpen;
  }, [settingsOpen]);

  // Rust aynı yolu tekilleştirir (sayaç yok): aynı yolu bekleyen başka sekme varsa belge kapatılmaz.
  const loadingSamePath = useCallback((path: string) => get().tabs.some((x) => (x.kind === "loading" || x.kind === "password") && x.path?.toLowerCase() === path.toLowerCase()), [get]);

  const openWith = useCallback(async (path: string, fileName: string, load: () => Promise<DocInfo>, opts?: { quiet?: boolean; tabId?: number }): Promise<{ tabId: number | null; error: ErrorCode | null }> => {
    const id = opts?.tabId ?? openTargetId(get());
    const prevActiveId = get().activeId, reusedHome = opts?.tabId === undefined && id !== get().nextId;
    dispatch({ type: "openStart", path, fileName, tabId: opts?.tabId });
    try {
      const d = await load();
      // Sekme beklerken kapatıldıysa (ve belge başka sekmede açık değilse ya da açılmak üzere değilse) belge bırakılır.
      if (!get().tabs.some((x) => x.id === id) && !tabWithDoc(get(), d.docId) && !loadingSamePath(path)) {
        void closeDocument(d.docId).catch(() => {});
        return { tabId: null, error: null };
      }
      dropDocNotice();
      dispatch({ type: "opened", tabId: id, doc: d });
      return { tabId: tabWithDoc(get(), d.docId)?.id ?? id, error: null }; // zaten açıksa var olan sekme
    } catch (e) {
      const code = e instanceof CoreError ? e.code : "internal";
      if (code === "needs_password") { dispatch({ type: "needsPassword", tabId: id, wrong: false }); return { tabId: id, error: null }; }
      else {
        // Başarısız açma kullanıcıyı olduğu yerde bırakır.
        if (reusedHome) dispatch({ type: "revertHome", tabId: id });
        else {
          const wasActive = get().activeId === id;
          dispatch({ type: "close", tabId: id });
          if (wasActive && prevActiveId !== null && get().tabs.some((x) => x.id === prevActiveId)) dispatch({ type: "activate", tabId: prevActiveId });
        }
        if (code === "open_in_other_window") return { tabId: null, error: null };
        if (!opts?.quiet) setNotice(errorText(code), ERR);
        return { tabId: null, error: code };
      }
    }
  }, [dispatch, get, loadingSamePath, dropDocNotice]);

  // Şifreli sekmede yeniden deneme: aynı sekme; şifre yalnızca openDocument'a geçer.
  const retryPassword = useCallback(async (id: number, path: string, pw: string) => {
    try {
      const d = await openDocument(path, pw);
      if (!get().tabs.some((x) => x.id === id) && !tabWithDoc(get(), d.docId) && !loadingSamePath(path)) {
        void closeDocument(d.docId).catch(() => {});
        return;
      }
      dropDocNotice();
      dispatch({ type: "opened", tabId: id, doc: d });
    } catch (e) {
      // Geç gelen eski sonuç: sekme artık şifre istemiyorsa (açıldı ya da kapandı) hiçbir şey yapılmaz.
      if (get().tabs.find((x) => x.id === id)?.kind !== "password") return;
      const code = e instanceof CoreError ? e.code : "internal";
      if (code === "wrong_password" || code === "needs_password") dispatch({ type: "needsPassword", tabId: id, wrong: true });
      else {
        dispatch({ type: "close", tabId: id });
        if (code !== "open_in_other_window") setNotice(errorText(code), ERR);
      }
    }
  }, [dispatch, get, loadingSamePath, dropDocNotice]);

  const removeRecoveryRow = (id: string) => updateRecoveryRows(recoveryRowsRef.current.filter((row) => row.id !== id));
  const withRecoveryAction = async (run: () => Promise<void>) => {
    if (recoveryInFlight.current) return;
    recoveryInFlight.current = true;
    setRecoveryBusy(true);
    try { await run(); }
    finally { recoveryInFlight.current = false; setRecoveryBusy(false); }
  };
  const recoverRow = (row: RecoveryItemDto, passwordTab?: { id: number; password: string; originalPath?: string }) => withRecoveryAction(async () => {
    if (row.kind === "md") {
      try {
        if (await recoverMd(row, { get, dispatch }) === "already") { setNotice(t("recovery.alreadyOpen")); return; }
        dropDocNotice();
        removeRecoveryRow(row.id);
        const x = get().tabs.find((v) => v.md?.backupId === row.id);
        if (x?.md?.diskGone) setNotice(t("recovery.originalMissing"));
      } catch (e) {
        const code = e instanceof CoreError ? e.code : "internal";
        if (code === "not_found") removeRecoveryRow(row.id);
        else if (code === "corrupt") updateRecoveryRows(recoveryRowsRef.current.map((item) => item.id === row.id ? { ...item, broken: true } : item));
        else setNotice(code === "recovery_already_open" ? t("recovery.alreadyOpen") : errorText(code), ERR);
      }
      return;
    }
    if (row.original === null) return;
    const path = row.original.toLowerCase();
    const matchingTabs = () => get().tabs.filter((x) => x.id !== passwordTab?.id && x.path?.toLowerCase() === path);
    const [same, duplicate] = matchingTabs();
    let id = passwordTab?.id;
    let originalPath = passwordTab?.originalPath;
    if (same) {
      if (passwordTab || duplicate || same.kind !== "doc" || !same.doc) {
        if (passwordTab) dispatch({ type: "close", tabId: passwordTab.id });
        setNotice(t("recovery.alreadyOpen"));
        return;
      }
      const docId = same.doc.docId;
      const busy = () => savingRef.current.has(same.id) || applySavingRef.current.has(same.id)
        || reloading.current.has(same.id) || printBusy.current === docId || printTarget?.doc.docId === docId
        || organizeTabs.some((o) => o.tabId === same.id) || extractBusy.current.has(same.id);
      const wasBusy = busy();
      const settled = await settle(docId).catch(() => false);
      const [current, other] = matchingTabs();
      // Modal kart açıkken çizim ve yazdırma/sayfa düzenleme başlatılamaz.
      if (!settled || wasBusy || busy() || other || current?.id !== same.id || current.kind !== "doc"
        || current.doc?.docId !== docId || current.dirty || current.doc.drafts || current.path === null) {
        setNotice(t("recovery.alreadyOpen"));
        return;
      }
      flushPending(undefined, docId);
      try { await closeDocument(docId); }
      catch (e) { setNotice(errorText(e instanceof CoreError ? e.code : "internal"), ERR); return; }
      dropClosedDocState(docId);
      id = current.id;
      originalPath = current.path;
    }
    if (row.encrypted && !passwordTab) {
      const target = id ?? openTargetId(get());
      dispatch({ type: "openStart", path: row.original, fileName: row.fileName, tabId: id, recoveryId: row.id, recoveryOriginal: originalPath });
      dispatch({ type: "needsPassword", tabId: target, wrong: false });
      return;
    }
    if (!passwordTab && id !== undefined) dispatch({ type: "openStart", path: row.original, fileName: row.fileName, tabId: id });
    try {
      const result = await recoveryOpen(row.id, passwordTab?.password);
      const target = id ?? openTargetId(get());
      if (id === undefined) dispatch({ type: "openStart", path: row.original, fileName: row.fileName });
      else dispatch({ type: "activate", tabId: target });
      dropDocNotice();
      dispatch({ type: "recovered", tabId: target, result });
      removeRecoveryRow(row.id);
    } catch (e) {
      const code = e instanceof CoreError ? e.code : "internal";
      if (passwordTab && (code === "wrong_password" || code === "needs_password")) {
        dispatch({ type: "needsPassword", tabId: passwordTab.id, wrong: true });
        return;
      }
      let reopenError: ErrorCode | null = null;
      if (id !== undefined && originalPath !== undefined) {
        const original = originalPath;
        ({ error: reopenError } = await openWith(original, baseName(original), () => openDocument(original), { tabId: id }));
      } else if (passwordTab) dispatch({ type: "close", tabId: passwordTab.id });
      if (code === "not_found") removeRecoveryRow(row.id);
      else if (code === "corrupt") updateRecoveryRows(recoveryRowsRef.current.map((item) => item.id === row.id ? { ...item, broken: true } : item));
      else if (!reopenError) {
        if (code === "recovery_already_open") setNotice(t("recovery.alreadyOpen"));
        else setNotice(errorText(code), ERR);
      }
    }
  });
  const deleteRecoveryRow = (row: RecoveryItemDto) => withRecoveryAction(async () => {
    try {
      await recoveryDelete(row.id);
      removeRecoveryRow(row.id);
    } catch { setNotice(t("error.internal"), ERR); }
  });

  const openMarkdown = useCallback(async (path: string, opts?: { quiet?: boolean }): Promise<{ tabId: number | null; error: ErrorCode | null }> => {
    const norm = (v: string | null) => v?.toLowerCase().replace(/\//g, "\\");
    const sameTab = (p: string, except?: number) => get().tabs.find((x) => (x.kind === "md" || x.kind === "loading") && x.id !== except && norm(x.path) === norm(p));
    const same = sameTab(path);
    if (same) { dispatch({ type: "activate", tabId: same.id }); return { tabId: same.id, error: null }; }
    const id = openTargetId(get());
    const prevActiveId = get().activeId, reusedHome = id !== get().nextId;
    dispatch({ type: "openStart", path, fileName: baseName(path) });
    try {
      const o = await mdOpen(path);
      if (!get().tabs.some((x) => x.id === id)) return { tabId: null, error: null }; // beklerken kapatıldı
      const dup = sameTab(o.path, id); // Rust'ın döndürdüğü yol başka md sekmesinde zaten açık
      if (dup) { dispatch({ type: "close", tabId: id }); dispatch({ type: "activate", tabId: dup.id }); return { tabId: dup.id, error: null }; }
      dispatch({ type: "mdOpened", tabId: id, open: o });
      if (o.encoding !== "utf8" && o.encoding !== "utf8bom") setNotice(t("md.notUtf8")); // kaydedince UTF-8 olur: açılışta bir kez bildirilir
      return { tabId: id, error: null };
    } catch (e) {
      const code = e instanceof CoreError ? e.code : "internal";
      if (reusedHome) dispatch({ type: "revertHome", tabId: id });
      else {
        const wasActive = get().activeId === id;
        dispatch({ type: "close", tabId: id });
        if (wasActive && prevActiveId !== null && get().tabs.some((x) => x.id === prevActiveId)) dispatch({ type: "activate", tabId: prevActiveId });
      }
      if (!opts?.quiet) setNotice(errorText(code), ERR);
      return { tabId: null, error: code };
    }
  }, [dispatch, get, setNotice]);
  const newMarkdown = useCallback(() => {
    const name = newMdName(get().tabs), id = openTargetId(get());
    dispatch({ type: "openStart", path: "", fileName: name });
    dispatch({ type: "mdNew", tabId: id, fileName: name });
  }, [dispatch, get]);
  const openFile = useCallback((path: string) => isMarkdownPath(path) ? openMarkdown(path) : openWith(path, baseName(path), () => openDocument(path)), [openWith, openMarkdown]);

  // Yolları sırayla açar; ilk yolun sekmesi etkin olur. Tek yolda hata özel metinle, çok yolda tek uyarıda gruplanır.
  const openMany = useCallback(async (paths: string[]) => {
    const single = paths.length === 1, failed: string[] = [];
    let first: number | null = null;
    for (const p of paths) {
      const r = isMarkdownPath(p) ? await openMarkdown(p, { quiet: !single }) : await openWith(p, baseName(p), () => openDocument(p), { quiet: !single });
      if (r.error) failed.push(baseName(p));
      else if (first === null) first = r.tabId;
    }
    if (first !== null && get().tabs.some((x) => x.id === first)) dispatch({ type: "activate", tabId: first });
    if (!single && failed.length) setNotice(t("notice.openFailed", { count: failed.length, names: failed.join(", ") }), ERR);
  }, [openWith, openMarkdown, dispatch, get]);

  const openTool = useCallback((tool: HomeTool) => {
    const a = activeTab(get());
    const idle = get().tabs.find((x) => x.kind === "home" && x.homeTool === null);
    const id = a?.kind === "home" ? a.id : idle?.id ?? get().nextId;
    if (a?.kind !== "home") dispatch({ type: "newHome" }); // sekme yoksa ya da belge açıksa boş ana sayfa açılır (varsa boştaki kullanılır)
    dispatch({ type: "homeTool", tabId: id, tool });
  }, [dispatch, get]);

  const [filePickerOpen, setFilePickerOpen] = useState(false);
  const pick = useCallback(async () => {
    try {
      setFilePickerOpen(true);
      const paths = await open({ multiple: true, filters: [{ name: t("dialog.docFilter"), extensions: ["pdf", "udf", "md", "markdown"] }, { name: t("dialog.pdfFilter"), extensions: ["pdf"] }, { name: t("convert.udfFilter"), extensions: ["udf"] }, { name: t("dialog.mdFilter"), extensions: ["md", "markdown"] }] }).finally(() => setFilePickerOpen(false));
      if (paths?.length) await openMany(paths);
    } catch {
      setNotice(t("error.internal"), ERR);
    }
  }, [openMany]);

  // Bekleyen konum kaydı: sekme değişince ya da kapanınca atılmaz, hemen yazılır.
  const pending = useRef<{ docId: number; page: number; zoom: number; frac: number; book: boolean } | null>(null);
  const flushPending = useCallback((onlyOtherThan?: number, onlyDoc?: number) => {
    const p = pending.current;
    if (!p || p.docId === onlyOtherThan || (onlyDoc !== undefined && p.docId !== onlyDoc)) return;
    pending.current = null;
    void updatePosition(p.docId, p.page, p.zoom, p.frac, p.book).catch(() => {});
  }, []);

  const dropClosedDocState = useCallback((docId: number) => {
    recentPageDocs.current.delete(docId);
    dropPageCache(docId);
    draftCache.current.delete(docId);
    findMarks.current.delete(docId);
    for (const n of ["font", "downscaled", "signedApply", "noAnnotate"]) notified.current.delete(`${docId}:${n}`);
    dropFormState(docId);
    reopenIncomplete(docId);
    ocr.forget(docId);
  }, [dropFormState, dropPageCache, ocr.forget, reopenIncomplete]);

  const closeTab = useCallback((id: number) => {
    const x = get().tabs.find((v) => v.id === id);
    if (x?.recoveryId !== undefined && recoveryInFlight.current) return;
    if (x?.kind === "doc" && x.doc) {
      flushPending(undefined, x.doc.docId);
      void closeDocument(x.doc.docId).catch(() => {});
      dropClosedDocState(x.doc.docId);
    }
    setNotice(null);
    dispatch({ type: "close", tabId: id });
  }, [dispatch, get, flushPending, dropClosedDocState]);

  // Geri al / yinele: taslak adımları belge bilgisini günceller ama sekmeyi kirli yapmaz.
  const stepHistory = useCallback((dir: "undo" | "redo", docId: number) => {
    if (pageInfoDirtyRef.current === docId || ocrJobRef.current?.docId === docId) return;
    const pending = redactQueue.current.has(docId);
    const run = async () => {
      if (!pending) await settle(docId);
      if (pageInfoDirtyRef.current === docId) return;
      const a = get().tabs.find((x) => x.kind === "doc" && x.doc?.docId === docId); // basıldığı andaki belge
      if (a?.kind !== "doc" || !a.doc || !(dir === "undo" ? a.doc.canUndo : a.doc.canRedo)) return;
      try {
        resetFieldOverlay(docId); // bekleyen alan değerleri geri alınan sürüme ait değil
        const d = await withEdit(docId, () => (dir === "undo" ? undoPages : redoPages)(docId));
        if (!d || get().tabs.find((x) => x.id === a.id)?.doc?.docId !== docId) return;
        const refreshed = draftCache.current.has(docId) || a.doc.drafts || d.drafts ? readDrafts(d) : undefined;
        dispatch({ type: "historyEdited", tabId: a.id, doc: d });
        await refreshed;
      } catch { setNotice(t("error.internal"), ERR); }
    };
    return redact.open || pending ? queueRedact(docId, run) : run();
  }, [dispatch, get, queueRedact, readDrafts, redact.open, setNotice]);

  // Yazdırma ve sayfa düzenleme çalışma alanını okur: bekleyen alan yazımları önce bitmeli.
  const openPrint = useCallback((tabId: number) => {
    const a = get().tabs.find((x) => x.id === tabId);
    if (a?.kind !== "doc" || !a.doc) return;
    const docId = a.doc.docId;
    void settle(docId, null).then(() => {
      const b = get().tabs.find((x) => x.id === tabId);
      if (b?.kind === "doc" && b.doc?.docId === docId) setPrintTarget({ doc: b.doc, fileName: b.fileName, currentPage: b.pos.page });
    });
  }, [get]);
  const openOrganize = useCallback((tabId: number) => {
    const a = get().tabs.find((x) => x.id === tabId);
    if (a?.kind !== "doc" || !a.doc) return;
    const docId = a.doc.docId;
    void settle(docId, null).then(() => {
      const b = get().tabs.find((x) => x.id === tabId);
      if (b?.kind === "doc" && b.doc?.docId === docId) {
        setOrganizeTabs((l) => l.some((o) => o.tabId === tabId) ? l : [...l, { tabId, docId }]);
      }
    });
  }, [get]);

  // Kaydet/Farklı kaydet/Sabitleyerek kaydet/Tümünü kaydet/sekme kapatırken Kaydet, kaydedilmemiş silmesi olan belgede Uygula kartını açar; kart sonucu kayıt akışına döner.
  const cardWait = useRef<((r: { cleanMetadata: boolean; release(): void } | null) => void) | null>(null);
  // Kart zaten açıkken gelen kayıt isteği sessizce yutulmaz: karar düğmesine (Vazgeç) odaklanılır.
  const focusCard = () => [...document.querySelectorAll<HTMLButtonElement>(".redact-confirm button")].find((b) => b.textContent === t("save.cancel"))?.focus();
  const focusCardRef = useRef(focusCard);
  focusCardRef.current = focusCard;
  const waitForRedact = (docId: number) => {
    if (!redactQueue.current.has(docId)) return;
    return (async () => {
      while (redactQueue.current.has(docId)) await redactQueue.current.get(docId)?.catch(() => {});
    })();
  };
  const confirmRedact = (tabId: number) => new Promise<{ cleanMetadata: boolean; release(): void } | null>((resolve) => {
    if (applyRequestRef.current?.tabId === tabId) focusCard();
    // cardWait: kart henüz çizilmeden gelen ikinci istek; applySaving: kartla başlayan kayıt sürüyor (ikinci kart açılmaz, ikinci yazım olmaz)
    if (applyRequestRef.current || cardWait.current || applySavingRef.current.has(tabId) || reloading.current.has(tabId)) { resolve(null); return; }
    cardWait.current = resolve;
    void (async () => {
      const x = get().tabs.find((v) => v.id === tabId);
      if (!x?.doc?.redacted) { cancelCard(); return; }
      dispatch({ type: "activate", tabId });
      if (x.doc.drafts) { // bekleyen taslaklar önce silinir (Sil), kart sayıları onları da kapsar; Sil başarısızsa kart açılmaz
        setApplyRequest({ tabId });
        const info = await editDrafts(x.doc.docId);
        if (cardWait.current !== resolve) return;
        if (info) setApplyRequest({ tabId, info }); else cancelCard();
      } else setApplyRequest({ tabId, info: x.doc });
    })();
  });
  const cancelCard = () => { setApplyRequest(null); const w = cardWait.current; cardWait.current = null; w?.(null); };
  const recoveryCloseRef = useRef<(Pick<ReturnType<typeof useRecovery>, "pauseForClose" | "resume"> & { enabled: boolean }) | null>(null);
  const [mdBackups] = useState(() => new MdBackups((tabId, id) => dispatch({ type: "mdBackup", tabId, id })));
  const closeApp = useCallback(async () => {
    if (closeDeferred()) { exitAfterWrites(); return; }
    const recovery = recoveryCloseRef.current!;
    const closing = recovery.pauseForClose();
    if (!closing) return;
    const { pending } = closing;
    try {
      await closingPhase.current;
      if (recovery.enabled || pending || get().tabs.some((x) => x.recovered || x.md?.backupId)) {
        let timer: ReturnType<typeof setTimeout> | undefined;
        let timedOut = false;
        const deadline = new Promise<void>((resolve) => {
          timer = setTimeout(() => { timedOut = true; resolve(); }, RECOVERY_CLOSE_LIMIT_MS);
        });
        try {
          await Promise.race([
            deadline,
            (async () => {
              await pending;
              if (!timedOut) {
                await recoveryDiscardOpen();
                await Promise.all(get().tabs.filter((x) => x.kind === "md").map((x) => mdBackups.discard(x.id, x.md?.backupId ?? null).catch(() => {}))); // Markdown kopyaları kapanışta silinir (kaydedilenler zaten silindi)
              }
            })(),
          ]);
        } finally {
          clearTimeout(timer);
        }
      }
      await getCurrentWindow().destroy();
    } catch {
      recovery.resume();
      setNotice(t("error.internal"), ERR);
    }
  }, [closeDeferred, exitAfterWrites, get, setNotice, mdBackups]);
  const sv = useSave({ stopOcr: ocr.cancelAndWait, saveBlocked: (id) => ocrJobRef.current?.tabId === id, toolDirty: (id) => scanDirty.current.has(id), get, dispatch, setNotice, closeTab, waitForRedact, confirmRedact, closeApp, openFile, mdBackups, onHistoryCleared: invalidateCaches });
  const closeScan = async (tabId: number) => { // Tara ✕ / Escape: kaydedilmemiş taslak varsa tek koruyucu sorar
    if (scanDirty.current.has(tabId) && !(await sv.confirmCloseTool())) return;
    dispatch({ type: "homeTool", tabId, tool: null });
  };
  useEffect(() => { savingRef.current = sv.saving; reissueClose(); }, [sv.saving, reissueClose]);
  const showFindError = useCallback(() => setNotice(t("error.internal"), ERR), [setNotice]);
  const editDrafts = useCallback((docId: number, op?: DraftOp | DraftOp[], onResult?: FindDraftResult) => {
    const a = activeTab(get());
    if (a?.doc?.docId !== docId || ocrJobRef.current?.docId === docId || applyModal || applySaving.has(a.id) || savingRef.current.has(a.id) || reloading.current.has(a.id) || redactQueue.current.has(docId)) return;
    if (!op && !a.doc.drafts) return;
    return queueRedact(docId, async () => {
      try {
        return await withEdit(docId, async () => {
          const ops = Array.isArray(op) ? op : [op];
          let info: DocInfo | undefined;
          for (const [index, operation] of ops.entries()) {
            const previous = draftCache.current.get(docId)?.items ?? EMPTY_DRAFTS;
            const epoch = epochOf(docId);
            const result = operation ? await applyDraft(docId, operation) : await erase(docId).catch(async (error: unknown) => {
              if (!(error instanceof CoreError) || error.code !== "correction_pending") throw error;
              if (activeTab(get())?.doc?.docId !== docId || correctionWait.current) return;
              const confirmed = await new Promise<boolean>((resolve) => {
                correctionWait.current = resolve;
                setCorrectionOpen(true);
              });
              if (confirmed && epochOf(docId) === epoch && activeTab(get())?.doc?.docId === docId) return erase(docId, true);
            });
            if (!result || get().tabs.find((tab) => tab.id === a.id)?.doc?.docId !== docId) return;
            info = result.info;
            draftCache.current.set(docId, { info: result.info, items: result.drafts });
            onResult?.(result.drafts, previous, index);
            dispatch({ type: operation ? "historyEdited" : "edited", tabId: a.id, doc: result.info });
            setDraftSelection((s) => s?.docId === docId && !result.drafts.some((d) => d.id === s.id && (s.page === undefined || d.page === s.page)) ? undefined : s);
            const key = `${docId}:historyDropped`;
            if ("droppedHistory" in result && result.droppedHistory && !notified.current.has(key)) {
              notified.current.add(key);
              setDocNotice(t("mark.historyDropped"), docId);
            }
          }
          return info;
        });
      } catch (e) {
        if (activeDocId.current === docId) {
          if (e instanceof CoreError && e.code === "redact_refused" && e.draft !== undefined) {
            const draft = draftCache.current.get(docId)?.items?.find((d) => d.id === e.draft);
            setDraftSelection({ docId, page: draft?.page, id: e.draft });
            const size = draft && a.doc?.pages[draft.page];
            if (draft && size) setJumpTo({ page: draft.page + 1, offsetFrac: (draft.rect.y + draft.rect.h / 2) / size.heightPt });
          }
          setNotice(redactionErrorMessage(e) ?? t("error.internal"), ERR);
        }
      }
    });
  }, [applyModal, applySaving, dispatch, get, queueRedact, setDocNotice, setNotice]);
  const applyRedactions = async () => {
    const a = activeTab(get());
    if (!a?.doc || applyModal || sv.dialogOpen || applySaving.has(a.id) || sv.saving.has(a.id) || reloading.current.has(a.id) || redactQueue.current.has(a.doc.docId)) return;
    if (a.doc.drafts) {
      setApplyRequest({ tabId: a.id });
      const info = await editDrafts(a.doc.docId);
      setApplyRequest(info ? { tabId: a.id, info } : null);
    } else if (a.doc.redacted) {
      setApplyRequest({ tabId: a.id, info: a.doc });
    }
  };
  const saveRedactions = async (cleanMetadata: boolean) => {
    if (!applyRequest?.info) return;
    const { tabId, info } = applyRequest;
    setApplyRequest(null);
    const waiting = cardWait.current;
    if (waiting) { // kayıt akışı kartı kendisi açtı: kayıt orada sürer, kilit akış bitince kalkar
      cardWait.current = null;
      setApplySaving((ids) => new Set(ids).add(tabId));
      waiting({ cleanMetadata, release: () => setApplySaving((ids) => new Set([...ids].filter((id) => id !== tabId))) });
      return;
    }
    const currentDoc = get().tabs.find((x) => x.id === tabId)?.doc;
    if (currentDoc?.docId !== info.docId || currentDoc.redacted === 0) return;
    setApplySaving((ids) => new Set(ids).add(tabId));
    try {
      await sv.save(tabId, { cleanMetadata, confirmed: true });
    } finally {
      setApplySaving((ids) => new Set([...ids].filter((id) => id !== tabId)));
    }
  };
  const svRef = useRef(sv);
  svRef.current = sv; // pencere olayları ve kısayollar her zaman güncel akışı çağırır
  useMdWatch({ get, dispatch, isSaving: (id) => svRef.current.isTabSaving(id), setNotice, resolveConflict: (id, disk) => svRef.current.resolveMdConflict(id, disk) });
  const [sigOpen, setSigOpen] = useState(false); // Viewer'ın imza penceresi: diğer pencereler gibi kısayolları durdurur
  const recoveryModal = recoveryOpenNow || (recoveryPassword && recoveryBusy);
  const saveOptionCard = tab?.id === saveOptionTarget?.tabId && doc?.docId === saveOptionTarget?.docId ? saveOptionTarget : null;
  const closeSaveOptionCard = () => setSaveOptionTarget(null);
  // Güncelleme izni: yalnız ilk pencerede, başka soru yokken. Kapanışı engellemez (yanıtsız kalırsa yeniden sorulur).
  const consentPending = mainWindow && settings.updateConsent === null && !consentLater;
  const consentShown = consentPending && recoveryListed && !recoveryRows.length && !sv.dialogOpen && !sigOpen && sigCard === null && !applyModal
    && reloadConfirm === null && saveOptionCard === null && printTarget === null && result === null && !organizeOpen && !mergeOpen;
  const nonSaveDialogOpen = sigCard !== null || sigOpen || recoveryModal || reloadConfirm !== null || saveOptionCard !== null || consentShown;
  const dialogOpen = sv.dialogOpen || nonSaveDialogOpen || applyModal;
  const nonSaveModalOpen = organizeOpen || mergeOpen || nonSaveDialogOpen || printTarget !== null || result !== null;
  const otherModalOpen = sv.dialogOpen || nonSaveModalOpen;
  const histBlocked = otherModalOpen || applyModal; // Ctrl+Z ile aynı korumalar
  const fileActionsBlocked = histBlocked || filePickerOpen || sv.pickerOpen || windowIsClosing;
  useEffect(() => {
    if (!settingsOpen || fileActionsBlocked) return;
    const closeOutside = (e: PointerEvent) => {
      if (!(e.target instanceof Element) || e.target.closest(".sset, .tbgear:not(.tbview)")) return;
      if (document.querySelector('[aria-modal="true"]:not([hidden] *, [inert] *)')) return;
      setSettingsOpen(false);
    };
    window.addEventListener("pointerdown", closeOutside, true);
    return () => window.removeEventListener("pointerdown", closeOutside, true);
  }, [settingsOpen, fileActionsBlocked]);
  const showWindowOpenFailure = useCallback(() => setNotice(t("window.openFailed"), ERR), [setNotice]);
  const requestNewWindow = useCallback(() => {
    if (!fileActionsBlocked && !closingPhase.current) void newWindow().catch(showWindowOpenFailure);
  }, [fileActionsBlocked, showWindowOpenFailure]);

  const { noteViewActivity, pauseForClose, resume, isClosing } = useRecovery({
    tabs: state.tabs, enabled: settings.autoRecovery,
    blocked: sv.saving.size > 0 || printTarget !== null || organizeTabs.length > 0,
    setNotice, mdBackups,
  });
  recoveryCloseRef.current = { pauseForClose, resume, enabled: settings.autoRecovery };

  const zoomTab = useCallback((tabId: number, zoom: number) => {
    const a = activeTab(get());
    const limit = a?.id === tabId ? zoomLimit : Infinity;
    if (a?.id === tabId && limit !== Infinity && Math.min(zoom, limit) === Math.min(a.zoom, limit)) return;
    noteViewActivity();
    dispatch({ type: "zoom", tabId, zoom, limit });
  }, [dispatch, get, noteViewActivity, zoomLimit]);
  const onLiveZoom = useCallback((zoom: number | null) => {
    if (zoom !== null) noteViewActivity();
    setLiveZoom(zoom);
  }, [noteViewActivity]);
  const zoomActive = useCallback((f: (z: number) => number) => {
    const a = activeTab(get());
    if (a?.kind === "md" && a.md) { dispatch({ type: "mdZoom", tabId: a.id, fontScale: Math.min(MD_SCALE_MAX, Math.max(MD_SCALE_MIN, Math.round(f(a.md.fontScale) * 100) / 100)) }); return; } // Markdown: yazı büyüklüğü %50–%200
    if (a?.kind !== "doc") return;
    const live = liveZoomRef.current, from = Math.min(live ?? a.zoom, zoomLimit);
    const z = Math.min(f(from), zoomLimit);
    const committed = Math.min(a.zoom, zoomLimit);
    // Adım sonucu kayıtlı değere eşitse değişiklik yok sayılırdı ve süren hareket sonra eski değeri uygulardı: önce hareket uygulanır.
    if (live !== null && from !== committed && z === committed) {
      flushSync(() => dispatch({ type: "zoom", tabId: a.id, zoom: from, limit: zoomLimit }));
    }
    zoomTab(a.id, z);
  }, [dispatch, get, zoomTab, zoomLimit]);

  // Dokunmatik yüzey kıstırması WebView2'de Ctrl+tekerlek olarak gelir; tuvalin dışında ve içinde tarayıcı yakınlaştırması engellenir (belge yakınlaştırmasını tuvalin kendi dinleyicisi yapar).
  useEffect(() => {
    const block = (e: WheelEvent) => { if (e.ctrlKey) e.preventDefault(); };
    window.addEventListener("wheel", block, { passive: false });
    return () => window.removeEventListener("wheel", block);
  }, []);

  // Gezinme geçmişi: atlamadan önceki konum etkin sekmenin geri yığınına yazılır (küçük resim tıklaması ve kaydırma girmez).
  const recordJump = useCallback((toPage: number) => {
    const a = activeTab(get());
    if (a?.kind === "doc") dispatch({ type: "nav", tabId: a.id, nav: pushJump(a.nav, a.pos, toPage) });
  }, [dispatch, get]);
  const goTo = useCallback((n: number) => { recordJump(n); setJumpTo({ page: n, offsetFrac: 0 }); }, [recordJump]);
  const toggleProps = useCallback(() => { closePageInfo(); setSettingsOpen(false); setPropsMounted(true); setPropsOpen((o) => !o); }, [closePageInfo]);
  const navStep = useCallback((dir: -1 | 1) => {
    const a = activeTab(get());
    const r = a?.kind === "doc" && a.doc ? step(a.nav, dir, a.pos, a.doc.pageCount) : null;
    if (!a || !r) return;
    dispatch({ type: "nav", tabId: a.id, nav: r.nav });
    setJumpTo(r.to);
  }, [dispatch, get]);

  // Kart ekrana geldiği anda kısayollar da güncel pencere durumunu görmeli.
  useLayoutEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "F11" && !e.ctrlKey && !e.altKey && !e.shiftKey) {
        e.preventDefault();
        if ((doc || mdTab) && !e.repeat && !organizeOpen && !mergeOpen && !dialogOpen && printTarget === null && result === null) void changeFullscreen(!fullscreen);
        return;
      }
      // İpuçları kartı: üstte pencere ya da panel varsa Esc onundur. Esc'i editör (seçimi daraltma) ya da yakınlaştırma kutusu kullandıysa kart kalır.
      if (e.key === "Escape" && tipsOpen && !e.defaultPrevented && !organizeOpen && !mergeOpen && !dialogOpen && printTarget === null && result === null && !sidePanelOpen) {
        e.preventDefault();
        setTipsTab(null);
        return;
      }
      // Esc sırası: seçim (Viewer) → araç (Seç'e dönülür) → çubuk. Odak başka bir alandaysa (menü, kutu, panel) tuş onundur.
      if (e.key === "Escape" && mkRef.current.open && doc && !organizeOpen && !mergeOpen && !dialogOpen && printTarget === null && result === null && !sidePanelOpen && !toolsOpen && !inTextField(e.target) && !document.activeElement?.closest(".ann-stack .k-pop")) {
        const a = document.activeElement;
        if (!a || a === document.body || a === document.documentElement || a.closest(".canvas, .ann-stack, .rail, [data-nav-keys]")) {
          e.preventDefault();
          setMk((o) => (o.tool !== "select" ? { ...o, tool: "select" } : { ...o, open: false }));
          return;
        }
      }
      if (e.key === "Escape" && formRef.current.open && doc && !organizeOpen && !mergeOpen && !dialogOpen && printTarget === null && result === null && !sidePanelOpen && !toolsOpen && !inTextField(e.target) && !document.activeElement?.closest(".ann-stack .k-pop")) {
        const a = document.activeElement;
        if (!a || a === document.body || a === document.documentElement || a.closest(".canvas, .ann-stack, .rail, [data-nav-keys]")) {
          e.preventDefault();
          const closing = formRef.current.tool === "fields";
          if (closing) forceFormFocus.current = true;
          setForm(escapeForm);
          return;
        }
      }
      const escapeFind = e.key === "Escape" && e.target instanceof Element && !!e.target.closest(".redact-find");
      if (e.key === "Escape" && editTextOpen && doc && !histBlocked && !sidePanelOpen && !toolsOpen && !inTextField(e.target)) {
        const a = document.activeElement;
        if (!a || a === document.body || a === document.documentElement || a.closest(".canvas, .ann-stack, .rail, [data-nav-keys]")) {
          e.preventDefault();
          closeEditText();
          return;
        }
      }
      if (redact.open && doc && !readOnly && !histBlocked && !sidePanelOpen && !toolsOpen
          && (e.key === "Escape" || e.key === "Delete") && (escapeFind || !inTextField(e.target))) {
        const a = document.activeElement;
        if (!a || a === document.body || a === document.documentElement || a.closest(".canvas, .ann-stack, .rail, [data-nav-keys]")) {
          if (e.key === "Escape") {
            e.preventDefault();
            if (draftGesture.current?.()) return;
            if (selectedDraft) setDraftSelection(undefined);
            else if (redact.findOpen) {
              patchRedact({ findOpen: false, tool: "area" });
              app.current?.querySelector<HTMLButtonElement>(".redacttoolbar [aria-expanded]")?.focus({ preventScroll: true });
            }
            else closeRedact();
            return;
          }
          if (selectedDraft && !e.repeat && !e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey) {
            e.preventDefault();
            if (editDrafts(doc.docId, { delete: [selectedDraft.id] })) {
              app.current?.querySelector<HTMLElement>(`.page[data-page="${selectedDraft.page}"] .draft-layer`)?.focus({ preventScroll: true });
            }
            return;
          }
        }
      }
      if (e.key === "Escape" && fullscreen) {
        if (organizeOpen || mergeOpen || dialogOpen || printTarget !== null || result !== null || inTextField(e.target)) return;
        e.preventDefault();
        void changeFullscreen(false);
        return;
      }
      if (e.altKey && !e.ctrlKey && !e.shiftKey && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
        if (organizeOpen || mergeOpen || dialogOpen || printTarget !== null || result !== null || inTextField(e.target)) return;
        e.preventDefault(); navStep(e.key === "ArrowLeft" ? -1 : 1);
        return;
      }
      if (e.altKey && !e.ctrlKey && !e.shiftKey && e.key === "Enter") {
        if (!doc || fullscreen || organizeOpen || mergeOpen || dialogOpen || printTarget !== null || result !== null) return;
        e.preventDefault(); toggleProps();
        return;
      }
      if (!e.ctrlKey || e.altKey) return;
      if (!e.shiftKey && !e.metaKey && e.key.toLowerCase() === "n") {
        e.preventDefault();
        if (!e.repeat) requestNewWindow();
        return;
      }
      if (["s", "p"].includes(e.key.toLowerCase())) e.preventDefault(); // Ctrl+S / Ctrl+Shift+S tarayıcıya gitmez
      if (ZOOM_KEYS.includes(e.key) || ZOOM_KEY_CODES.includes(e.keyCode)) e.preventDefault(); // WebView2'nin kendi sayfa yakınlaştırması her durumda kapalı (zoomHotkeysEnabled açık)
      if (e.key.toLowerCase() === "s" && applyRequestRef.current?.info) focusCardRef.current();
      if (organizeOpen || mergeOpen || dialogOpen || printTarget !== null || result !== null) return;
      if (e.shiftKey && (e.key === "PageUp" || e.key === "PageDown")) {
        const st = get(), i = st.tabs.findIndex((x) => x.id === st.activeId);
        if (i >= 0) dispatch({ type: "move", tabId: st.tabs[i].id, to: e.key === "PageUp" ? i - 1 : i + 2 });
      }
      else if (e.key === "Tab") { if (inTextField(e.target) || formShownRef.current) return; /* Form çubuğu görünürken Tab alan sırasıdır */ setNotice(null); dispatch({ type: "cycle", dir: e.shiftKey ? -1 : 1 }); }
      else if (e.key.toLowerCase() === "s") {
        const a = activeTab(get());
        if (a?.kind === "md") { if (!e.repeat) { if (e.shiftKey) void svRef.current.saveAs(a.id); else if (a.dirty || a.md?.untitled) void svRef.current.save(a.id, { onlyIfDirty: true }); } return; }
        if (a?.kind !== "doc" || !a.doc || e.repeat || (inFieldNotMd(e.target) && !needsSettle(a.doc.docId))) return;
        const shift = e.shiftKey;
        if (a.doc.udf) { if (shift) void svRef.current.saveAs(a.id); return; } // UDF: Ctrl+S yok; Ctrl+Shift+S "PDF olarak kaydet"
        // Açık yazı alanındaki metin önce işlenir; yoksa kaydedilen dosyada olmaz.
        void settle(a.doc.docId).then(() => { const b = activeTab(get()); if (b?.kind === "doc" && b.id === a.id && (shift || b.dirty)) void (shift ? svRef.current.saveAs(b.id) : svRef.current.save(b.id)); });
      }
      else if (e.shiftKey) return;
      else if (e.key.toLowerCase() === "p") {
        const a = activeTab(get());
        if (a?.kind === "doc" && a.doc && !e.repeat) openPrint(a.id);
      }
      else if (e.key.toLowerCase() === "o") void pick();
      else if (e.key.toLowerCase() === "f") {
        const a = activeTab(get());
        if ((a?.kind === "doc" || a?.kind === "md") && !fullscreen) { // tam ekranda bulma çubuğu görünmez
          dispatch({ type: "search", tabId: a.id, search: { open: true } });
          setFindFocus((n) => n + 1);
        }
      } // preventDefault her durumda: WebView2'nin kendi bulma çubuğu açılmasın
      else if (e.key.toLowerCase() === "t") { setNotice(null); dispatch({ type: "newHome" }); }
      else if (e.key.toLowerCase() === "w") { if (inFieldNotMd(e.target)) return; const a = activeTab(get()); if (a) void svRef.current.requestCloseTab(a.id); }
      else if (e.key.toLowerCase() === "z" || e.key.toLowerCase() === "y") { if (inTextField(e.target)) return; if (!e.repeat) { const a = activeTab(get()), dir = e.key.toLowerCase() === "z" ? "undo" : "redo"; if (a?.kind === "doc" && a.doc && !a.doc.udf) void stepHistory(dir, a.doc.docId); } }
      else if (e.key === "+" || e.key === "=" || e.key === "*") zoomActive((z) => stepZoom(z, 1));
      else if (e.key === "-") zoomActive((z) => stepZoom(z, -1));
      else if (e.key === "0") zoomActive(() => 1);
      else return;
      e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [pick, zoomActive, stepHistory, navStep, dispatch, get, organizeOpen, mergeOpen, dialogOpen, printTarget, result, doc, toggleProps, fullscreen, changeFullscreen, settingsOpen, sidePanelOpen, toolsOpen, redact.open, redact.findOpen, histBlocked, patchRedact, closeRedact, selectedDraft, editDrafts, editTextOpen, closeEditText, requestNewWindow, tipsOpen]);

  // Farenin yan tuşları (3 geri, 4 ileri): WebView2'nin kendi gezinmesi engellenir.
  useEffect(() => {
    const blocked = organizeOpen || mergeOpen || dialogOpen || printTarget !== null || result !== null;
    const side = (e: MouseEvent) => e.button === 3 || e.button === 4;
    const down = (e: MouseEvent) => { if (side(e)) e.preventDefault(); };
    const up = (e: MouseEvent) => { if (!side(e)) return; e.preventDefault(); if (!blocked) navStep(e.button === 3 ? -1 : 1); };
    window.addEventListener("mousedown", down);
    window.addEventListener("mouseup", up);
    return () => { window.removeEventListener("mousedown", down); window.removeEventListener("mouseup", up); };
  }, [navStep, organizeOpen, mergeOpen, dialogOpen, printTarget, result]);

  // Güncelleme sırası bu pencereden kapanmasını ister; aşağıdaki bugünkü kapatma yolu aynen işler.
  const updateAsked = useRef(false);
  useEffect(() => {
    let off: (() => void) | undefined, gone = false;
    try {
      onUpdateClose((id) => void (async () => {
        if (!(await updateCloseBegin(id))) return; // geç gelen istek: bu sıra artık yok
        // Süren iş iptal edilmez: kapatmaya hiç başlanmaz.
        if (working()) {
          setNotice(t("update.busy"), { wrap: true });
          await updateCloseRefused();
          return;
        }
        updateAsked.current = true;
        await getCurrentWindow().close();
      })().catch(() => {}))
        .then((u) => (gone ? u() : (off = u)))
        .catch(() => {});
    } catch { /* Tauri dışında (tarayıcıda) yok */ }
    return () => { gone = true; off?.(); };
  }, [setNotice, working]);

  // Pencere kapanmadan önce açık belgelerin kurtarma kopyaları silinir.
  useEffect(() => {
    let off: (() => void) | undefined, gone = false;
    try {
      getCurrentWindow()
        .onCloseRequested((e) => {
          e.preventDefault();
          const forUpdate = updateAsked.current;
          updateAsked.current = false;
          if (isClosing() || closingAttempt.current || exitWaiting.current) return;
          if (!closeDeferred() && (svRef.current.dialogOpen || applyRequestRef.current || correctionWait.current || recoveryInFlight.current || reloadConfirm !== null || saveOptionCard !== null)) {
            if (forUpdate) void updateCloseRefused().catch(() => {});
            if (closingPhase.current) {
              closingAttempt.current = true;
              void reopenWindow().finally(() => { closingAttempt.current = false; });
            }
            return;
          }
          if (!closingPhase.current) {
            closingPhase.current = windowClosing().catch(() => setNotice(t("error.internal"), ERR));
            setWindowIsClosing(true);
          }
          if (printBusy.current !== null || cancelPending.current) {
            if (!printExit.current) {
              printExit.current = true; cancelPending.current = true;
              void cancelPrint(printBusy.current!).then(() => {
                cancelPending.current = false;
                if (printBusy.current === null) { printExit.current = false; void getCurrentWindow().close(); }
              }).catch(() => {
                cancelPending.current = false; printExit.current = false;
                setNotice(t("error.internal"), ERR);
                closingAttempt.current = true;
                void reopenWindow().finally(() => { closingAttempt.current = false; });
              });
            }
            return;
          }
          if (closeDeferred()) { exitAfterWrites(); return; }
          closingAttempt.current = true;
          const close = async () => {
            try {
              const stopping = ocrStopRef.current();
              if (stopping) await stopping; // OCR bitmeden kaydet sorusu çıkmaz (kayıt `ocr_busy` alırdı)
              if (scanDirty.current.size > 0 || get().tabs.some((x) => (x.kind === "doc" && (x.dirty || (x.doc && needsSettle(x.doc.docId)))) || (x.kind === "md" && x.dirty))) {
                await svRef.current.requestCloseApp();
              } else await closeApp();
            } finally {
              if (!isClosing() && !exitWaiting.current) await reopenWindow();
              closingAttempt.current = false;
            }
          };
          void close().catch(() => setNotice(t("error.internal"), ERR));
        })
        .then((u) => (gone ? u() : (off = u)))
        .catch(() => {});
    } catch { /* Tauri dışında (tarayıcıda) yok */ }
    return () => { gone = true; off?.(); };
  }, [get, closeDeferred, exitAfterWrites, closeApp, isClosing, reloadConfirm, reopenWindow, saveOptionCard, setNotice]);

  const droppedPaths = useRef<string[]>([]);
  const handleDrop = useCallback((paths: string[]) => {
    const target = activeTab(get());
    if (target?.homeTool === "scan") { // PDF süzgecinden önce: fotoğraflar PDF olarak açılmaz; sayfa tembel yükleniyorsa yollar sekme kimliğiyle bekler
      if (scanAddRef.current) scanAddRef.current(paths);
      else pendingConvertDrops.current.set(target.id, [...(pendingConvertDrops.current.get(target.id) ?? []), ...paths]);
      return;
    }
    if (target?.homeTool === "convert" || target?.homeTool === "compress") {
      if (convertAdd.current) convertAdd.current(paths);
      else {
        const pending = pendingConvertDrops.current.get(target.id) ?? [];
        pendingConvertDrops.current.set(target.id, [...pending, ...paths]);
      }
      return;
    }
    const toolAdd = mergeAdd.current ?? splitAdd.current; // Birleştir ve Böl yalnız PDF alır; UDF yalnız ana açma yolunda
    const files = paths.filter((p) => (toolAdd ? /\.pdf$/i : /\.(pdf|udf|md|markdown)$/i).test(p));
    if (files.length === 0) { setNotice(t(toolAdd ? "notice.notPdf" : "notice.notOpenable")); return; }
    if (toolAdd) toolAdd(files);
    else void openMany(files);
  }, [get, openMany, setNotice]);
  useEffect(() => {
    for (const id of pendingMergePaths.current.keys()) if (!state.tabs.some((item) => item.id === id)) pendingMergePaths.current.delete(id);
    for (const id of pendingConvertDrops.current.keys()) {
      if (!state.tabs.some((item) => item.id === id && (item.homeTool === "convert" || item.homeTool === "compress" || item.homeTool === "scan"))) pendingConvertDrops.current.delete(id);
    }
  }, [state.tabs]);
  useEffect(() => {
    let off: (() => void) | undefined, gone = false;
    try {
      getCurrentWebview()
        .onDragDropEvent((e) => {
          if (e.payload.type !== "drop") return;
          if (recoveryRowsRef.current.length) { droppedPaths.current.push(...e.payload.paths); return; }
          if (printOpen.current || applyRequestRef.current || correctionWait.current) return;
          handleDrop(e.payload.paths);
        })
        .then((u) => (gone ? u() : (off = u)))
        .catch(() => {});
    } catch { /* Tauri dışında (tarayıcıda) yok */ }
    return () => { gone = true; off?.(); };
  }, [handleDrop]);

  // Komut satırındaki dosya Rust tarafında önceden açılır (bir kez alınır).
  useEffect(() => {
    if (!mainWindow) return;
    void takeStartupDocument()
      .then((r) => {
        if (!r) return;
        return openWith(r.path, r.fileName, async () => {
          if (r.doc) return r.doc;
          throw new CoreError(r.error ?? "internal");
        });
      })
      .catch(() => {});
  }, [mainWindow, openWith]);

  // İkinci kopyadan gelen yollar.
  const takenPaths = useRef<string[]>([]);
  const drainRequested = useRef(false);
  // Sayfa düzenle/Birleştir sayfaları sekmeye bağlı taslaktır: yeni sekme açılmasını engellemez, ama sekme seçmeyi engeller.
  const drainBlocked = dialogOpen || printTarget !== null || result !== null || filePickerOpen || sv.pickerOpen || windowIsClosing || recoveryRows.length > 0;
  const fileEvents = useRef({ drainBlocked, selectBlocked: drainBlocked || fileActionsBlocked || settingsOpen });
  fileEvents.current = { drainBlocked, selectBlocked: drainBlocked || fileActionsBlocked || settingsOpen };
  const openingBlocked = useCallback(() => !!(
    closingPhase.current || recoveryRowsRef.current.length || applyRequestRef.current || correctionWait.current
  ), []);
  const drain = useCallback(async () => {
    drainRequested.current = true;
    if (fileEvents.current.drainBlocked || openingBlocked()) return;
    drainRequested.current = false;
    const paths = await takePendingPaths().catch(() => []);
    takenPaths.current.push(...paths);
    if (fileEvents.current.drainBlocked || openingBlocked()) {
      if (takenPaths.current.length) drainRequested.current = true;
      return;
    }
    for (const p of takenPaths.current.splice(0)) void openFile(p);
  }, [openFile, openingBlocked]);
  const hadRecoveryRows = useRef(false);
  useEffect(() => {
    if (hadRecoveryRows.current && !recoveryRows.length) {
      const paths = droppedPaths.current.splice(0);
      if (paths.length) handleDrop(paths);
    }
    hadRecoveryRows.current = recoveryRows.length > 0;
  }, [recoveryRows.length, handleDrop]);
  useEffect(() => {
    const offs: (() => void)[] = [];
    let gone = false;
    const keep = (p: Promise<() => void>, ready?: () => void) => {
      void p.then((off) => {
        if (gone) off();
        else { offs.push(off); ready?.(); }
      }).catch(() => {});
    };
    try {
      const win = getCurrentWebviewWindow();
      keep(win.listen<{ docId: number }>("select-path", ({ payload }) => {
        if (gone || fileEvents.current.selectBlocked || openingBlocked()) return;
        const target = tabWithDoc(get(), payload.docId);
        if (target) { setNotice(null); dispatch({ type: "activate", tabId: target.id }); }
      }));
      keep(win.listen("window-open-failed", () => { if (!gone) showWindowOpenFailure(); }));
      keep(win.listen("open-path", () => { if (!gone) void drain(); }), () => void drain());
    } catch { /* Tauri dışında (tarayıcıda) yok */ }
    return () => { gone = true; offs.forEach((off) => off()); };
  }, [dispatch, drain, get, openingBlocked, setNotice, showWindowOpenFailure]);
  useEffect(() => {
    if (!drainBlocked && drainRequested.current) void drain();
  }, [drainBlocked, drain]);

  // Atlama bir kez tüketilir; aynı sayfaya yeniden gidilebilsin.
  useEffect(() => {
    if (jumpTo !== null) setJumpTo(null);
  }, [jumpTo]);


  // İç bağlantı o sayfaya gider; dış bağlantı yalnız ayar açıksa işletim sistemine verilir (Rust ayarı ve adresi yeniden denetler).
  const onLink = useCallback((l: PageLink) => {
    if (l.page !== null) { setHover(null); goTo(l.page + 1); }
    else if (l.uri && settings.openLinks) void openExternal(l.uri).catch(() => setNotice(t("error.internal"), ERR));
  }, [settings.openLinks, goTo]);

  // Çok sekme: oturumda bir kez sessiz uyarı, açmayı engellemez.
  const tabWarned = useRef(false);
  useEffect(() => {
    if (tabWarned.current || state.tabs.length <= TAB_SOFT_LIMIT) return;
    tabWarned.current = true;
    setNotice(t("notice.manyTabs"));
  }, [state.tabs.length, setNotice]);

  // Konum, son değişiklikten sonra sessizlik olunca kaydedilir.
  const docId = doc?.docId, pageCount = doc?.pageCount ?? 0;
  useEffect(() => {
    setOrganizeTabs((l) => (l.every((o) => state.tabs.find((x) => x.id === o.tabId)?.doc?.docId === o.docId) ? l : l.filter((o) => state.tabs.find((x) => x.id === o.tabId)?.doc?.docId === o.docId)));
  }, [state.tabs]);
  const zoom = tab?.zoom ?? 1, book = tab?.book ?? false, coverAlone = settings.bookCoverAlone, page = tab?.pos.page ?? 1, frac = tab?.pos.offsetFrac ?? 0;
  const editToolOpen = !readOnly && (mk.open || form.open || redact.open || editTextOpen || pageInfoOpen); // kitap modunu kapatan beş düzenleme aracı
  // Kapak ayrı / Sayfa arası değişince kitap sekmeleri yeniden sığdırılır: boşluk eklenince yatay kaydırma çıkmasın
  const bookOpts = `${settings.bookCoverAlone}${settings.bookGap}`, lastBookOpts = useRef(bookOpts);
  useEffect(() => { if (lastBookOpts.current !== bookOpts) { lastBookOpts.current = bookOpts; dispatch({ type: "refit" }); } }, [bookOpts, dispatch]);
  // Ayar paneli açıkken alan dar: işaret panel kapanınca ve sekme görününce tüketilir
  const fitNow = !!tab?.book && !!tab.needsFit && !sidePanelOpen, fitTabId = tab?.id;
  useEffect(() => { if (fitNow && fitTabId !== undefined) dispatch({ type: "fitDone", tabId: fitTabId }); }, [fitNow, fitTabId, dispatch]);
  const pageLabel = useMemo(() => book && doc && doc.pageCount > 0 ? rowLabel(bookRows(doc.pages, coverAlone), page) : undefined, [book, doc, coverAlone, page]);
  const leaveBook = () => { if (tab?.book) dispatch({ type: "book", tabId: tab.id, on: false }); }; // araç açılırken tek sütuna dön
  // Araç App'e ait, kip sekmeye: açık araçla kitap kipindeki sekmeye geçilirse o sekme tek sütuna döner (araç kapanmaz)
  useEffect(() => { if (tab?.book && editToolOpen) dispatch({ type: "book", tabId: tab.id, on: false }); }, [tab?.id, tab?.book, editToolOpen, dispatch]);
  useEffect(() => {
    flushPending(docId);
    if (docId === undefined || pageCount === 0) return;
    pending.current = { docId, page, zoom, frac, book };
    const h = setTimeout(() => flushPending(), POSITION_SAVE_MS);
    return () => clearTimeout(h);
  }, [docId, pageCount, zoom, page, frac, book, flushPending]);

  // Ayarlar açıkken küçük resim paneli gizlenir (ayarlar onun yerini alır); --inset-r yalnız ayarlardan gelir.
  const thumbsWanted = tab?.panel === "thumbs";
  const propsOn = propsOpen && !!doc;
  // Çubuk, sayfa ve yan panel üstü pencerelerin (Sırala, Birleştir, Yazdır, Ayarlar…) altında kalmaz: onlar açıkken gizlenir.
  const markShown = !!doc && !readOnly && mk.open && !(ocrLocked || organizeOpen || mergeOpen || sv.dialogOpen || printTarget !== null || result !== null || sidePanelOpen);
  const formShown = !!doc && !readOnly && form.open && !(ocrLocked || organizeOpen || mergeOpen || sv.dialogOpen || printTarget !== null || result !== null || sidePanelOpen);
  const redactShown = !!doc && !readOnly && redact.open && !ocrLocked && !otherModalOpen && !sidePanelOpen;
  // Kayıt sorusu kapanırsa açık düzeltme taslağı aynı yerde kalmalı.
  const keepEditText = !!doc && !readOnly && editTextOpen && !ocrLocked && !nonSaveModalOpen && !applyModal && !sidePanelOpen;
  const editTextShown = keepEditText && !sv.dialogOpen;
  useEffect(() => { if (redactShown && doc) void readDrafts(doc); }, [redactShown, doc, readDrafts]);
  useEffect(() => {
    if (draftSelection && (!redact.open || draftSelection.docId !== doc?.docId || (draftItems && !selectedDraft))) {
      setDraftSelection(undefined);
    }
  }, [redact.open, doc?.docId, draftSelection, draftItems, selectedDraft]);
  const redactLocked = !!doc && !!tab && (ocrLocked || applyModal || applySaving.has(tab.id) || sv.saving.has(tab.id) || redactQueue.current.has(doc.docId));
  const draftOverlay: DraftOverlay | undefined = redactShown && doc && tab ? {
    state: redact, drafts: draftItems ?? EMPTY_DRAFTS, selected: selectedDraft,
    locked: redactLocked, cancelRef: draftGesture,
    onSelect: (d) => setDraftSelection({ docId: doc.docId, page: d.page, id: d.id }),
    onOp: (op) => void editDrafts(doc.docId, op),
  } : undefined;
  formShownRef.current = formShown;
  const barShown = markShown || formShown || redactShown || keepEditText; // çubuklar aynı yeri tutar
  const viewerMark = useMemo(() => viewerMarkFor(mk, form, markShown, formShown), [markShown, formShown, mk, form]); // çubuk gizliyken çizim/silgi kapalı; Form doldur'da yalnız Metin kutusu ve İmza araçları beslenir
  const wasMark = useRef(false);
  useEffect(() => {
    // Çubuk kapanınca odak gövdede kalmaz: rayın İşaretle düğmesine döner.
    if (wasMark.current && !mk.open && (!document.activeElement || document.activeElement === document.body)) document.querySelector<HTMLElement>(`.rail button[aria-label="${t("mark.open")}"]`)?.focus();
    wasMark.current = mk.open;
  }, [mk.open]);
  const activeDoc = doc?.docId;
  const anyDoc = state.tabs.some((x) => x.kind === "doc");
  useEffect(() => { if (!anyDoc) setEditTextOpen(false); }, [anyDoc]);
  const anyDocRef = useRef(anyDoc);
  anyDocRef.current = anyDoc;
  useEffect(() => { setForm((o) => ({ open: o.open && anyDocRef.current, tool: "fields" })); }, [activeDoc, anyDoc]); // etkin belge değişince kip açık kalır ama araç `fields`'e döner (kendiliğinden yerleştirme olmaz); açık belge kalmadıysa (Ana sayfa sekmesi etkin olsa da) kip kapanır; yeni belgenin uyarıları mod açılışı gibi gelir
  useEffect(() => {
    setRedact((o) => o.open && anyDoc ? { ...o, tool: "area", findOpen: false } : resetRedactState(o));
  }, [activeDoc, anyDoc]);
  const wasForm = useRef(false);
  useEffect(() => { // Form doldur kapanınca odak rayın düğmesine döner
    if (wasForm.current && !form.open && (forceFormFocus.current || !document.activeElement || document.activeElement === document.body)) document.querySelector<HTMLElement>(`.rail button[aria-label="${t("form.open")}"]`)?.focus();
    if (!form.open) forceFormFocus.current = false;
    wasForm.current = form.open;
  }, [form.open]);
  const readForm = useCallback((id: number) => {
    let p = formInfos.current.get(id);
    if (!p) { p = formInfo(id); formInfos.current.set(id, p); p.catch(() => formInfos.current.delete(id)); }
    return p;
  }, []);
  const seenForm = (id: number, n: FormNotice | "fields") => notified.current.has(`${id}:queued:${n}`);
  const formDocId = doc && paintedDoc === doc.docId ? doc.docId : undefined;
  useEffect(() => { // form alanlı belge ilk boyandığında belge başına bir kez
    if (formDocId === undefined || seenForm(formDocId, "fields")) return;
    let gone = false;
    void readForm(formDocId).then((i) => { if (!gone && i.hasFields) enqueueForm(formDocId, "fields", t("form.hasFields")); }).catch(() => {});
    return () => { gone = true; };
  }, [formDocId, readForm, enqueueForm, cacheGen]);
  const formDocShown = formShown ? doc?.docId : undefined;
  useEffect(() => { // mod açılınca: izin yok, betik var ya da alan yok uyarıları art arda (her biri belge başına bir kez); izin eklemeye engel olmaz
    if (formDocShown === undefined) return;
    let gone = false;
    void Promise.all([readForm(formDocShown), documentProperties(formDocShown)]).then(([i, p]) => {
      if (gone) return;
      const q = pendingOpenNotices({ hasFields: i.hasFields, hasScripts: i.hasScripts, canFill: p.canFillForms }, (x) => seenForm(formDocShown, x));
      q.forEach((n) => enqueueForm(formDocShown, n, t(`form.${n}` as MessageKey)));
    }).catch(() => {});
    return () => { gone = true; };
  }, [formDocShown, readForm, enqueueForm, cacheGen]);
  const redactDocId = redactShown ? doc?.docId : undefined;
  useEffect(() => {
    if (redactDocId === undefined) return;
    enqueueForm(redactDocId, "redact.intro", t("redact.intro"));
    if (notified.current.has(`${redactDocId}:queued:redact.noPermission`)) return;
    let gone = false;
    void documentProperties(redactDocId).then((p) => {
      if (!gone && !p.canModify) enqueueForm(redactDocId, "redact.noPermission", t("redact.noPermission"));
    }).catch(() => {});
    return () => { gone = true; };
  }, [redactDocId, enqueueForm, cacheGen]);
  const markDocId = markShown ? doc?.docId : undefined;
  useEffect(() => { // izin yoksa çubuk açılınca belge başına bir kez bilgi verilir; eklemeye engel olmaz
    if (markDocId === undefined) return;
    const k = `${markDocId}:noAnnotate`;
    if (notified.current.has(k)) return;
    let gone = false;
    void documentProperties(markDocId).then((p) => { if (gone) return; notified.current.add(k); if (!p.canAnnotate) setDocNotice(t("mark.noPermission"), markDocId); }).catch(() => {});
    return () => { gone = true; };
  }, [markDocId, setDocNotice]);
  const wasDocumentPanelOn = useRef(false);
  useEffect(() => { // panel kapanınca odak Araçlar düğmesine döner (Ayarlar açılışı hariç)
    if (wasDocumentPanelOn.current && !sidePanelOpen) document.querySelector<HTMLElement>(".tools-btn")?.focus();
    wasDocumentPanelOn.current = propsOn || pageInfoOn;
  }, [propsOn, pageInfoOn, sidePanelOpen]);
  const thumbsW = thumbsLive ?? clampThumbsWidth(settings.thumbsWidth ?? THUMBS_W_DEFAULT);
  const thumbsOn = !!doc && thumbsWanted && !sidePanelOpen;
  const tabId = tab?.id ?? null;
  const find = tab?.search ?? { open: false, query: "", current: 0 };
  const { hits, done: searchDone, busy: searchBusy, research } = useSearch(docId ?? null, pageCount, find.open ? find.query : "", cacheGen, doc?.keys);
  const docKeys = useRef<string[]>([]);
  docKeys.current = doc?.keys ?? [];
  useEffect(() => reading.subscribe((id, keys) => {
    if (id !== activeDocId.current) return;
    if (!keys) { research(); return; }
    const fresh = new Set(keys.map(baseKey));
    research(docKeys.current.flatMap((k, i) => (fresh.has(baseKey(k)) ? [i] : [])));
  }), [reading.subscribe, research]);
  const stillReading = !!doc && !mdTab && settings.ocrBackground && (readStatus?.state === "reading" || (readStatus?.state === "done" && readStatus.total !== doc.pageCount)) && ocr.scanned(doc.docId) !== false;
  const ring = useRingDelay(stillReading, docId ?? null);
  const [mdTotal, setMdTotal] = useState(0); // Markdown sekmesinde eşleşme sayısı (okuma: MdReader, düzenleme: MdEditor bildirir)
  const total = mdTab ? mdTotal : hits.length;
  let current = Math.min(find.current, Math.max(0, total - 1));
  // Okunan sayfalar listeye sonuç ekler: kullanıcının durduğu sonuç sırasıyla değil kendisiyle bulunur.
  const anchor = useRef<{ hit: SearchHit | undefined; index: number }>({ hit: undefined, index: 0 });
  if (!mdTab && anchor.current.hit && anchor.current.index === find.current && hits[current] !== anchor.current.hit) {
    const at = hits.indexOf(anchor.current.hit);
    if (at >= 0) current = at;
  }
  const mdQuery = mdTab && find.open ? find.query : "";
  useEffect(() => { if (!settings.ocrBackground && docId !== undefined && find.open && find.query.trim() && searchDone && total === 0) void ocr.askNote(docId); }, [settings.ocrBackground, docId, find.open, find.query, searchDone, total, ocr.askNote]); // okuma kapalıyken sonuçsuz arama: taranmış belge olabilir
  const [markLow, setMarkLow] = useState(false); // araç çubuğu arama çubuğuyla yatayda çakışıyorsa altına iner
  const stageEl = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const st = stageEl.current;
    if (!st || !barShown || !find.open) { setMarkLow(false); return; }
    const measure = () => {
      const bar = st.querySelector(".ann-bar")?.getBoundingClientRect(), fb = st.querySelector(".finder")?.getBoundingClientRect();
      if (bar && fb) setMarkLow(barsOverlap(bar, fb));
    };
    measure();
    const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure); // jsdom: yok
    if (ro) { ro.observe(st); st.querySelectorAll(".ann-bar, .finder").forEach((e) => ro.observe(e)); }
    st.addEventListener("transitionend", measure); // yan panel kayarken arama çubuğu yer değiştirir
    return () => { ro?.disconnect(); st.removeEventListener("transitionend", measure); };
  }, [barShown, markShown, formShown, redactShown, editTextShown, find.open, mk.tool, form.tool, sidePanelOpen, mk.custom]);
  const marked = useMemo(() => (find.open ? hitPages(hits) : NO_HITS), [find.open, hits]);
  const setFind = (search: Partial<typeof find>) => tabId !== null && dispatch({ type: "search", tabId, search });
  // Geçerli eşleşme, açık sayfada ya da sonrasındaki ilk eşleşmedir; o gelene (ya da tur bitene) kadar Viewer'a verilmez.
  const [seededKey, setSeededKey] = useState<string | null>(null);
  const seedKey = `${tabId}|${docId}|${find.open}|${find.query.trim()}`;
  // Sonuçsuz biten aramanın görünüm konumu: kullanıcı sonra yer değiştirdiyse geç gelen ilk sonuç görünümü taşımaz.
  const emptyAt = useRef<{ key: string; page: number; frac: number } | null>(null);
  useEffect(() => {
    if (emptyAt.current?.key !== seedKey) emptyAt.current = null;
    if (!mdTab && total === 0 && searchDone && !emptyAt.current) emptyAt.current = { key: seedKey, page, frac };
  }, [total, searchDone, seedKey]);
  useEffect(() => {
    if (total === 0 || mdTab) { setSeededKey(null); return; } // Markdown: eşleşmeler PDF sonuçlarına bağlı değil
    if (seededKey === seedKey) return;
    const empty = emptyAt.current;
    if (empty?.key === seedKey && (empty.page !== page || empty.frac !== frac)) return;
    const i = firstHitFrom(hits, page - 1);
    if (hits[i].page < page - 1 && !searchDone) return; // firstHitFrom bulamazsa 0 verir: tur bitmediyse beklenir
    setSeededKey(seedKey);
    recordJump(hits[i].page + 1);
    setFind({ current: i });
  }, [hits, searchDone, seedKey]);
  const seeded = seededKey === seedKey;
  useEffect(() => {
    anchor.current = { hit: seeded && !mdTab ? hits[current] : undefined, index: current };
    if (seeded && !mdTab && total > 0 && current !== find.current) setFind({ current });
  }, [hits, current, seeded]);
  const hitStep = (dir: -1 | 1) => {
    if (mdTab) { // okuma: sayaç ilerler; düzenleme: yazım alanı eşleşmeyi seçer
      if (mdEdit) { const r = mdApi.current?.find(mdQuery, dir); if (r) { setMdTotal(r.total); setFind({ current: Math.max(0, r.current - 1) }); } }
      else setFind({ current: stepHit(current, total, dir) });
      return;
    }
    if (!total) return;
    // Geç gelen sonuçta henüz geçerli eşleşme yok: iki yön de açık sayfadan sonraki ilk eşleşmeye gider.
    const i = !seeded && emptyAt.current?.key === seedKey ? firstHitFrom(hits, page - 1) : stepHit(current, total, dir); setSeededKey(seedKey); recordJump(hits[i].page + 1); setFind({ current: i }); };
  const onPosition = useCallback((pos: ViewPos) => {
    if (tabId !== null) dispatch({ type: "pos", tabId, pos });
  }, [tabId, dispatch]);

  // TitleBar etkin sekmeyi dizi kimliği değişince görünür kılar: konum güncellemeleri diziyi yenilememeli.
  useEffect(() => { pruneEditors(state.tabs.map((x) => x.id)); }, [state.tabs]); // kapanan sekmenin düzenleyici belleği bırakılır
  const tabsKey = state.tabs.map((x) => `${x.id}|${x.kind}|${x.fileName}|${x.dirty}|${sv.saving.has(x.id)}|${!!x.doc?.udf}`).join("\n");
  const tabViews = useMemo(
    () => state.tabs.map((x) => ({ id: x.id, title: x.kind === "home" ? t("tabs.homeTitle") : x.fileName, dirty: x.dirty, saving: sv.saving.has(x.id), udf: !!x.doc?.udf, md: x.kind === "md" })),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [tabsKey, lang],
  );

  return (
    <div ref={app} className={`app${fullscreen ? " fullscreen" : ""}`} onScrollCapture={settings.autoRecovery ? (e) => {
      if (e.target instanceof HTMLElement && e.target.classList.contains("canvas")) noteViewActivity();
    } : undefined}>
      <div className="win">
        <TitleBar
          mdActive={mdTab}
          modalOpen={printTarget !== null || result !== null || applyModal || recoveryModal || reloadConfirm !== null || saveOptionCard !== null || consentShown}
          tabs={tabViews}
          activeId={state.activeId}
          onActivate={(id) => { setNotice(null); dispatch({ type: "activate", tabId: id }); }}
          onMove={(id, to) => dispatch({ type: "move", tabId: id, to })}
          onClose={(id) => { if (!mergeBusy.current.has(id)) void sv.requestCloseTab(id); }}
          onNew={() => { setNotice(null); dispatch({ type: "newHome" }); }}
          onNewWindow={fileActionsBlocked ? undefined : requestNewWindow}
          settingsOpen={settingsOpen} canSettings={!mergeOpen && !organizeOpen}
          onToggleSettings={() => { closePageInfo(); setPropsOpen(false); setSettingsOpen((o) => !o); }}
          canUndo={mdEdit ? mdHist.canUndo : !!doc?.canUndo && !readOnly && !histBlocked && !ocrLocked && pageInfoDirty !== doc.docId}
          canRedo={mdEdit ? mdHist.canRedo : !!doc?.canRedo && !readOnly && !histBlocked && !ocrLocked && pageInfoDirty !== doc.docId}
          onUndo={() => { if (mdEdit) mdApi.current?.undo(); else if (doc) void stepHistory("undo", doc.docId); }}
          onRedo={() => { if (mdEdit) mdApi.current?.redo(); else if (doc) void stepHistory("redo", doc.docId); }}
          canPrint={!!doc && !printTarget && !organizeOpen && !mergeOpen && !dialogOpen && !result}
          onPrint={() => tab && openPrint(tab.id)}
          canSave={mdTab ? !!tab?.dirty || !!tab?.md?.untitled : !!doc && !readOnly && !ocrLocked && (!!tab?.dirty || redactQueue.current.has(doc.docId))}
          canSaveAs={mdTab || (!!doc && !ocrLocked)}
          onSave={() => { if (tab) void sv.save(tab.id, { onlyIfDirty: true }); }}
          onSaveAs={() => { if (tab) void sv.saveAs(tab.id); }}
          saveAsLabel={readOnly ? t("udf.saveAsPdf") : undefined}
          thumbsOpen={thumbsOn}
          onToggleThumbs={() => {
            if (notesOpen) setNotesDismissed(true); // küçük resimler notları kapatır; zaten istenmişse yalnız görünürler
            if (tab && !(notesOpen && thumbsWanted)) dispatch({ type: "panel", tabId: tab.id, panel: thumbsWanted ? "none" : "thumbs" });
          }}
          searchOpen={find.open}
          onToggleSearch={() => { setFind({ open: !find.open }); setFindFocus((n) => n + 1); }}
          viewDisabled={(!doc && !mdTab) || organizeOpen || mergeOpen || dialogOpen}
        />
        <div ref={stageEl} style={{ "--thumbs-w-live": `${thumbsW}px`, "--thumb-w": `${thumbWidth(thumbsW)}px` } as React.CSSProperties} className={`stage${sidePanelOpen ? " settings-open" : thumbsOn ? " thumbs-on" : ""}${settings.openLinks ? "" : " links-off"}${toolsOpen ? " menu-open" : ""}${tipsOpen && !fullscreen ? " tips-open" : ""}${pageInfoOn ? " pi-open" : ""}${barShown ? " mark-open" : ""}${markLow ? " mark-low" : ""}`}>
          {doc && tab ? (
            <Viewer key={`v:${doc.docId}:${cacheGen}`} doc={viewerDoc ?? doc} bitmapCache={pageCache} zoom={tab.zoom} fitWidth={pageInfoOn} onFitLimit={onFitLimit} initialPos={tab.pos} onPosition={onPosition} onNotice={(m, opts) => setDocNotice(m, doc.docId, opts)} notified={notified.current} jumpTo={jumpTo} hits={hits} currentHit={find.open && total > 0 && seeded ? current : null} onLink={onLink} onHoverLink={setHover} onFirstPaint={() => { painted.current.add(doc.docId); setPaintedDoc(doc.docId); }} onZoom={(z) => zoomTab(tab.id, z)} onLiveZoom={onLiveZoom} blocked={organizeOpen || mergeOpen || dialogOpen || printTarget !== null || result !== null || sidePanelOpen} onMarkApplied={(r) => { if (get().tabs.find((x) => x.id === tab.id)?.doc?.docId === r.info.docId) dispatch({ type: "edited", tabId: tab.id, doc: r.info }); }} mark={viewerMark} stampTool={formShown && !markShown && isStampTool(form.tool) ? form.tool : null} draftOverlay={draftOverlay} editText={keepEditText} onCloseEditText={closeEditText} markTextTools={markShown} fieldMode={formShown && form.tool === "fields"} fieldsLocked={sv.saving.has(tab.id) || ocrLocked} editLocked={ocrLocked} onReadText={reading.subscribe} onFieldsSkipped={() => enqueueForm(doc.docId, "skipped", t("form.skipped"))} onCustomColor={(c) => patchMk({ custom: c })} onToolDone={() => (formRef.current.open && !mkRef.current.open ? patchForm({ tool: "fields" }) : patchMk({ tool: "select" }))} onPlaceCancel={formRef.current.open && !mkRef.current.open ? () => {} : undefined} onError={(m) => setNotice(m, ERR)} onSigOpen={setSigOpen} book={tab.book && !editToolOpen} coverAlone={coverAlone} fitSpread={tab.fitSpread} bookGap={settings.bookGap === "gap"} centerTick={centerTick} onCanCenter={setCanCenter} />
          ) : tab?.kind === "password" && tab.path ? (
            <PasswordCard key={tab.id} escapeCancels={!settingsOpen} fileName={tab.fileName} wrong={tab.wrongPassword} onSubmit={(pw) => {
              if (tab.recoveryId === undefined) { void retryPassword(tab.id, tab.path!, pw); return; }
              const row = recoveryRowsRef.current.find((item) => item.id === tab.recoveryId);
              if (row) void recoverRow(row, { id: tab.id, password: pw, originalPath: tab.recoveryOriginal });
            }} onCancel={() => closeTab(tab.id)} />
          ) : tab?.kind === "md" ? (
            tab.md?.mode === "edit" ? <Suspense fallback={null}><MdEditor key={tab.id} tab={tab} apiRef={mdApi} onHistoryChange={setMdHist} query={mdQuery} onFind={(r) => { setMdTotal(r.total); setFind({ current: Math.max(0, r.current - 1) }); }} onChange={(text, prevText) => { if (mdEditorStale(prevText, get().tabs.find((x) => x.id === tab.id))) dispatch({ type: "mdConflict", tabId: tab.id, on: true }); /* yeniden yükleme editöre ulaşmadan yazıldı: Kaydet sorar */ dispatch({ type: "mdEdited", tabId: tab.id, text }); }} onOpenLink={(p) => void openFile(p)} /></Suspense> : <MdReader key={tab.id} tab={tab} onOpenLink={(p) => void openFile(p)} query={mdQuery} current={current} onTotal={setMdTotal} onError={() => setNotice(t("error.internal"), ERR)} />
          ) : tab && tab.kind !== "home" ? (
            <div className="canvas" />
          ) : (
            <Home recent={recent} onPick={() => void pick()} onMerge={() => openTool("merge")} onSplit={() => openTool("split")} onConvert={() => openTool("convert")} onScan={() => openTool("scan")} onCompress={() => openTool("compress")} onNewMarkdown={newMarkdown} onOpenRecent={(p) => void openFile(p)} onClearHistory={clearRecent} />
          )}
          {state.tabs.filter((x) => x.kind === "home" && x.homeTool === "merge").map((x) => (
            <Suspense key={x.id} fallback={null}>
              <MergeSheet
                settings={settings} addRef={mergeAdd} hidden={x.id !== state.activeId} onNotice={setNotice} onResult={setResult}
                takePendingPaths={() => { const paths = pendingMergePaths.current.get(x.id) ?? []; pendingMergePaths.current.delete(x.id); return paths; }}
                onBusy={(b) => toolBusy(mergeBusy, x.id, b)}
                onClose={() => dispatch({ type: "homeTool", tabId: x.id, tool: null })}
              />
            </Suspense>
          ))}
          {state.tabs.filter((x) => x.kind === "home" && x.homeTool === "split").map((x) => (
            <Suspense key={x.id} fallback={null}>
              <SplitSheet
                settings={settings} addRef={splitAdd} hidden={x.id !== state.activeId} onNotice={setNotice} onResult={setResult}
                onBusy={(b) => toolBusy(mergeBusy, x.id, b)}
                onClose={() => dispatch({ type: "homeTool", tabId: x.id, tool: null })}
              />
            </Suspense>
          ))}
          {state.tabs.filter((x) => x.kind === "home" && x.homeTool === "scan").map((x) => (
            <Suspense key={x.id} fallback={null}>
              <ScanSheet
                settings={settings} addRef={scanAddRef} hidden={x.id !== state.activeId} onNotice={setNotice} onResult={setResult}
                takePendingPaths={() => { const paths = pendingConvertDrops.current.get(x.id) ?? []; pendingConvertDrops.current.delete(x.id); return paths; }}
                onBusy={(b) => toolBusy(mergeBusy, x.id, b)}
                onDirty={(d) => { if (d) scanDirty.current.add(x.id); else scanDirty.current.delete(x.id); }}
                onRequestClose={() => void closeScan(x.id)} modalOpen={sv.dialogOpen || result !== null}
              />
            </Suspense>
          ))}
          {state.tabs.filter((x) => x.kind === "home" && (x.homeTool === "convert" || x.homeTool === "compress")).map((x) => {
            const props = {
              settings, addRef: convertAdd, jobGate: convertGate, hidden: x.id !== state.activeId,
              takePendingPaths: () => {
                const paths = pendingConvertDrops.current.get(x.id) ?? [];
                pendingConvertDrops.current.delete(x.id);
                return paths;
              },
              onNotice: setNotice,
              onClose: () => dispatch({ type: "homeTool", tabId: x.id, tool: null }),
            };
            return <Suspense key={x.id} fallback={null}>
              {x.homeTool === "convert" ? <ConverterSheet {...props} onMergeOutputs={(paths) => { pendingMergePaths.current.set(x.id, paths); dispatch({ type: "homeTool", tabId: x.id, tool: "merge" }); }} confirmSignedFiles={sv.confirmSignedFiles} onPreferenceChange={changeSettings} onResult={setResult} /> : <BatchCompressSheet {...props} confirmSignedFiles={sv.confirmSignedFiles} />}
            </Suspense>;
          })}
          {organizeTabs.map((o) => {
            const x = state.tabs.find((v) => v.id === o.tabId);
            if (x?.doc?.docId !== o.docId) return null;
            const closeOrganize = () => setOrganizeTabs((l) => l.filter((v) => v.tabId !== o.tabId));
            return (
              <Suspense key={`${o.tabId}:${o.docId}`} fallback={null}>
                <OrganizeSheet doc={x.doc!} sourcePath={x.path} settings={settings} notified={notified.current} hidden={x.id !== state.activeId} onBusy={(b) => toolBusy(extractBusy, x.id, b)} onApplied={(d) => dispatch({ type: "edited", tabId: x.id, doc: d })} onClose={closeOrganize} onNotice={setNotice} onResult={setResult} />
              </Suspense>
            );
          })}
          {printTarget && <Suspense fallback={null}><PrintDialog {...printTarget} printPrinter={settings.printPrinter} printColor={settings.printColor} onPreferenceChange={changeSettings} onClose={() => setPrintTarget(null)} onNotice={setNotice} onBusy={(b) => {
            printBusy.current = b ? printTarget.doc.docId : null;
            syncBusy();
            if (!b && printExit.current && !cancelPending.current) { printExit.current = false; void getCurrentWindow().close(); }
          }} /></Suspense>}
          {result && (
            <Suspense fallback={null}>
              <ResultCard result={result} onError={(m) => setNotice(m, { kind: "error" })} onOpenFile={(p) => { setResult(null); void openFile(p); }} onClose={() => setResult(null)} />
            </Suspense>
          )}
          {markShown && <MarkToolbar s={mk} onChange={patchMk} onClose={() => patchMk({ open: false })} />}
          {formShown && <FormToolbar s={form} onChange={(p) => { if (p.tool && p.tool === form.tool && (p.tool === "text" || p.tool === "signature")) flushSync(() => patchForm({ tool: "fields" })); patchForm(p); }} onFlatten={() => { if (tab) void sv.saveFlat(tab.id); }} onClose={() => patchForm({ open: false })} />}
          {redactShown && doc && tab && <RedactToolbar s={redact} drafts={doc.drafts} redacted={doc.redacted} saving={redactLocked}
            selectedDraft={selectedDraft} onRecolor={(op) => void editDrafts(doc.docId, op)}
            onRecolorAll={async (fill) => { if (await editDrafts(doc.docId, { updateFill: fill })) patchRedact({ fill }); }}
            findCard={redact.findOpen && <FindCard key={doc.docId} docId={doc.docId} keys={doc.keys} pages={doc.pages} revision={cacheGen}
              fill={selectedDraft?.fill ?? redact.fill} locked={redactLocked || !draftItems} drafts={draftItems ?? EMPTY_DRAFTS} marks={marksFor(doc.docId)}
              onEdit={(ops, onResult) => void editDrafts(doc.docId, ops, onResult)} onError={showFindError}
              onJump={({ page, rects: [r] }) => {
                const size = doc.pages[page];
                if (!size || !r) return;
                const card = stageEl.current?.querySelector(".redact-find")?.getBoundingClientRect();
                const canvas = stageEl.current?.querySelector(".canvas")?.getBoundingClientRect();
                const cardBottom = card && canvas ? card.bottom - canvas.top : 0;
                const viewY = card && card.height > 0 && canvas && cardBottom > 0 && canvas.height - cardBottom >= FIND_JUMP_MIN_ROOM
                  ? Math.round((cardBottom + canvas.height) / 2) : undefined;
                recordJump(page + 1);
                setJumpTo({ page: page + 1, offsetFrac: (r.y + r.h / 2) / size.heightPt, viewY });
              }} />}
            onChange={patchRedact} onErase={() => void editDrafts(doc.docId)} onApply={() => void applyRedactions()} onClose={closeRedact} />}
          {editTextShown && <EditTextToolbarSlot />}
          <Rail
            fullscreen={fullscreen}
            onFullscreen={() => void changeFullscreen(!fullscreen)}
            zoom={tab?.md ? tab.md.fontScale : Math.min(liveZoom ?? zoom, zoomLimit)}
            zoomLimit={tab?.md ? MD_SCALE_MAX : zoomLimit}
            markdown={tab?.md ? { mode: tab.md.mode, onToggleMode: () => dispatch({ type: "mdMode", tabId: tab.id, mode: tab.md!.mode === "read" ? "edit" : "read" }), onSavePdf: () => { void sv.savePdf(tab.id); }, tips: tipsOpen, onToggleTips: () => setTipsTab(tipsOpen ? null : tab.id) } : undefined}
            onZoom={(z) => zoomActive(() => z)}
            page={page}
            pageCount={pageCount}
            onGoToPage={goTo}
            onOpen={() => void pick()}
            disabled={!doc && !mdTab}
            canCenter={canCenter}
            onCenter={() => setCenterTick((n) => n + 1)}
            readOnly={readOnly}
            udfSigned={!!doc?.udf?.signed}
            onSignatures={() => tab && setSigCard(tab.id)}
            markOpen={mk.open}
            onToggleMark={() => { if (readOnly) return; if (!mk.open) { leaveBook(); setForm(initialFormState); setRedact(resetRedactState); setEditTextOpen(false); } patchMk({ open: !mk.open, tool: "select" }); }}
            formOpen={form.open}
            onToggleForm={() => { if (readOnly) return; if (!form.open) { leaveBook(); patchMk({ open: false, tool: "select" }); setRedact(resetRedactState); setEditTextOpen(false); } setForm({ open: !form.open, tool: "fields" }); }}
            redactOpen={redact.open}
            editTextOpen={editTextOpen}
            toolsOpen={toolsOpen}
            onToggleTools={() => setToolsOpen((o) => !o)}
            onCloseTools={() => setToolsOpen(false)}
            pinned={settings.pinnedTools}
            onPin={pinTool}
            onProperties={() => { setToolsOpen(false); toggleProps(); }}
            propertiesDisabled={!doc}
            editLocked={ocrLocked}
            book={book}
            bookBlocked={editToolOpen}
            onBook={() => { if (tab) { setToolsOpen(false); dispatch({ type: "book", tabId: tab.id, on: !tab.book }); } }}
            pageLabel={pageLabel}
            onTool={(tool, opener) => {
              setToolsOpen(false);
              if (!doc || !tab || organizeOpen || ocrLocked || readOnly) return;
              if (tool === "ocr") {
                void ocr.start(tab.id, doc.docId);
                return;
              }
              if (tool === "compress" || tool === "security") {
                if (otherModalOpen || applyModal) return;
                if (toolsOpen) app.current?.querySelector<HTMLButtonElement>(".tools-btn")?.focus();
                else opener?.focus();
                setSaveOptionTarget({ tool, tabId: tab.id, docId: doc.docId });
                return;
              }
              if (tool === "pageInfo") {
                if (otherModalOpen || applyModal || fullscreen) return;
                setSettingsOpen(false);
                setPropsOpen(false);
                if (pageInfoOpen) closePageInfo();
                else { leaveBook(); setPageInfoOpen(true); }
                return;
              }
              if (tool === "organize") { openOrganize(tab.id); return; }
              if (tool === "editText") {
                if (editTextOpen) { closeEditText(); return; }
                leaveBook();
                editTextOpener.current = opener ?? app.current?.querySelector<HTMLButtonElement>(".tools-btn") ?? null;
                patchMk({ open: false, tool: "select" });
                setForm(initialFormState);
                setRedact(resetRedactState);
                setEditTextOpen(true);
                return;
              }
              if (redact.open) { closeRedact(); return; }
              leaveBook();
              setEditTextOpen(false);
              redactOpener.current = opener ?? app.current?.querySelector<HTMLButtonElement>(".tools-btn") ?? null;
              patchMk({ open: false, tool: "select" });
              setForm(initialFormState);
              setRedact((o) => ({ ...resetRedactState(o), open: true }));
            }}
          />
          {(doc || mdTab) && (
            <FindBar open={find.open} focusTick={findFocus} query={find.query} onQuery={(query) => setFind({ query, current: 0 })} current={current} total={total} done={mdTab || searchDone} reading={stillReading || searchBusy ? { done: readStatus?.done ?? 0, total: readStatus?.total ?? 0, ring } : null} capped={(mdTab || searchDone) && total >= SEARCH_MAX_HITS}
              onPrev={() => hitStep(-1)} onNext={() => hitStep(1)} onClose={() => setFind({ open: false })} />
          )}
          {doc && <Thumbnails key={`t:${doc.docId}:${cacheGen}`} doc={viewerDoc ?? doc} page={page} hitPages={marked} onGoToPage={(n) => setJumpTo({ page: n, offsetFrac: 0 })} open={thumbsOn} ready={paintedDoc === doc.docId} width={thumbsW} onResize={setThumbsLive}
            onResizeEnd={(w) => { setThumbsLive(null); changeSettings({ thumbsWidth: w }); }} />}
          <NoticeBar notice={noticeBox ?? externalNotice ?? incompleteNotice} hoverText={hover} onDismiss={dismissNotice} progress={ocr.job && ocr.job.tabId === tab?.id && noticeBox?.text !== t("update.busy") /* ilerleme uyarıyı örter; bu uyarı görünmeli */ ? { done: ocr.job.done, total: ocr.job.total, onCancel: ocr.cancel } : null} />
          {propsMounted && doc && tab && (
            <Suspense fallback={null}>
              <PropertiesPanel open={propsOn} doc={doc} path={tab.path ?? ""} onClose={() => setPropsOpen(false)} onError={(m) => setNotice(m, ERR)} />
            </Suspense>
          )}
          {pageInfoOn && doc && tab && (
            <Suspense fallback={null}>
              <PageInfoPanel key={doc.docId} doc={doc} onClose={closePageInfo}
                onDirty={(dirty) => {
                  const id = dirty ? doc.docId : null;
                  pageInfoDirtyRef.current = id;
                  setPageInfoDirty(id);
                }}
                onRendered={(info) => {
                  const active = activeTab(get())?.doc === doc;
                  if (!info) {
                    if (!active) setPageInfoRender((old) => old?.base.docId === doc.docId ? null : old);
                    return;
                  }
                  if (!active) return;
                  setPageInfoRender({ base: doc, view: { ...doc, renderKeys: info.renderKeys } });
                }}
                onApplied={(info) => {
                  if (get().tabs.find((item) => item.id === tab.id)?.doc?.docId === info.docId) {
                    dispatch({ type: "edited", tabId: tab.id, doc: info });
                  }
                }}
                onError={(message) => setDocNotice(message, doc.docId, ERR)} />
            </Suspense>
          )}
          <SettingsPanel open={settingsOpen} settings={settings} onChange={changeSettings} onClearHistory={clearRecent} onClose={() => setSettingsOpen(false)} version={version} showLinks onError={(m) => setNotice(m, ERR)} />
          {mainWindow && <NotesPanel hold={consentPending || !recoveryListed || recoveryRows.length > 0}
            closed={settingsOpen || (propsOpen && !!doc) || pageInfoOn || notesDismissed} onOpenChange={setNotesOpen} />}
          {saveOptionCard && tab && doc && <Suspense fallback={null}>
            {saveOptionCard.tool === "compress"
              ? <CompressCard doc={doc} pending={tab.saveOptions?.compress} onClose={closeSaveOptionCard}
                onApply={(level) => { dispatch({ type: "setCompress", tabId: saveOptionCard.tabId, level }); closeSaveOptionCard(); }} />
              : <SecurityCard doc={doc} pending={tab.saveOptions?.security} onClose={closeSaveOptionCard}
                onApply={(security) => { dispatch({ type: "setSecurity", tabId: saveOptionCard.tabId, security }); closeSaveOptionCard(); }} />}
          </Suspense>}
        </div>
        {fullscreen && stripShown && (doc || mdTab) && <Suspense fallback={null}><FullscreenStrip fileName={tab!.fileName} page={page} pageCount={doc ? pageCount : undefined} pageLabel={pageLabel} onExit={() => void changeFullscreen(false)} /></Suspense>}
        {sv.dialog}
        {sigCard !== null && tab?.id === sigCard && doc?.udf && <SignatureCard udf={doc.udf} onClose={() => setSigCard(null)} />}
        {consentShown && <ConsentCard onAnswer={(updateConsent) => changeSettings({ updateConsent })} onLater={() => setConsentLater(true)} />}
        {recoveryOpenNow && !sv.dialogOpen && !sigOpen && !applyModal && reloadConfirm === null && <RecoveryCard rows={recoveryRows} busy={recoveryBusy}
          onRecover={(row) => void recoverRow(row)} onDelete={(row) => void deleteRecoveryRow(row)}
          onLater={() => { if (!recoveryInFlight.current) updateRecoveryRows([]); }} />}
        {reloadConfirm !== null && <Dialog snapCenter title={t("recovery.reloadQuestion")} onCancel={() => setReloadConfirm(null)}
          actions={[
            { label: t("save.cancel"), kind: "secondary", initialFocus: true, onClick: () => setReloadConfirm(null) },
            { label: t("external.reload"), kind: "danger", onClick: () => { setReloadConfirm(null); void reloadTab(reloadConfirm); } },
          ]} />}
        {correctionOpen && <Dialog className="redact-confirm correction-confirm" snapCenter icon="alert"
          title={t("redact.correctionTitle")} body={t("redact.confirmCorrection")} onCancel={() => answerCorrection(false)} actions={[
            { label: t("save.cancel"), kind: "secondary", initialFocus: true, onClick: () => answerCorrection(false) },
            { label: t("redact.erase"), kind: "danger", onClick: () => answerCorrection(true) },
          ]} />}
        {applyRequest?.info && <ConfirmCard count={applyRequest.info.redacted} objects={applyRequest.info.redactedObjects}
          onCancel={cancelCard} onSave={(cleanMetadata) => void saveRedactions(cleanMetadata)} />}
      </div>
    </div>
  );
}
