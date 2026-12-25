import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { addImage, addImageBytes, CoreError, saveSignature, saveSignatureFromPath, type ApplyMarkResult, type PointPt, type Rgb, applyMark, type MarkOp, type DocInfo, type SetFieldResult, type MarkupKind, type PageBitmap, type PageLink, pageLinks, pageText, type TextLine, renderPage, reportFirstPaint, type SearchHit, setGeneration } from "../api/core";
import { currentLang, t } from "../i18n";
import { baseKey, CACHE_BUDGET_BYTES, LruCache, pageKey } from "./cache";
import { epochOf, registerFlush, trackEdit, withEdit } from "./editEpoch";
import { HIGHLIGHT_COLORS, LINE_COLORS } from "../marks/ColorDots";
import { colorAt, fitRect, HIGHLIGHT_RGB, initialMarkState, inkSpec, isDrawing, SIGNATURE_HEIGHT_PT, SIGNATURE_WIDTH_PT, type MarkState } from "../marks/marks";
import { open as pickFile } from "@tauri-apps/plugin-dialog";
import { Icon, type IconName } from "../icons/Icon";
import type { NoticeOpts } from "../shell/NoticeBar";
import type { TextListener } from "../ocr/useReading";
import { MarkLayer } from "../marks/MarkLayer";
import { StampGhost } from "../form/StampGhost";
import { stampMark, type StampTool } from "../form/form";
import { FieldLayer, FieldStore, type FocusReq, registerFieldStore } from "../form/FieldLayer";
import { DraftLayer } from "../redact/DraftLayer";
import type { DraftOverlay } from "../redact/redact";
import type { CorrectionTarget, EditTextCache, FinishCorrection } from "../textedit/EditTextLayer";
import type { DraftView } from "../api/core";
import { errorMessage } from "../tools/output";
import { imageErrorText, SignatureDialog, type SigPick } from "../marks/SignatureDialog";
import { useObjects } from "../marks/useObjects";
import { SelectionCard } from "../marks/SelectionCard";
import { selectionBox, selectRange, wordAt, type End, type Point, type Selection } from "../marks/textSelect";
import { firstPaint } from "./firstPaint";
import { bookRows, rowAlign } from "./book";
import { type Anchor, anchorAt, contentWidth, currentPage as pageAtCenter, type JumpTarget, layoutBook, layoutPages, type LayoutAt, PAGE_GAP_PX, pageAt, pageGapDevicePx, pageLeft, PT_TO_PX, scrollTopFor, totalHeight, viewPosAt, type ViewPos, visibleRange, zoomTarget } from "./layout";
import { PageCanvas, type HitMark } from "./PageCanvas";
import { COARSE_FACTOR, planRequests } from "./plan";
import { runLimited, VIEW_INFLIGHT } from "./queue";
import { clampZoom, wheelZoomFactor } from "./zoom";

// Belge değişse de azalmaz: çekirdek eski nesil numaralarını iptal sayar.
let generation = 0;
const NO_MARKS: HitMark[] = [];
const NO_DRAFTS: DraftView[] = [];
const NO_LINKS: PageLink[] = [];
const EDIT_STATUS_PULSE_MS = 600;
// Seçim sürüklerken kenardan kaydırma: bölge genişliği ve karedeki en büyük adım (px).
const EDGE_PX = 48, EDGE_MAX_STEP = 40, EDGE_FRAME_MS = 1000 / 60, EDGE_MAX_DT = 50; // adım 60 Hz karesine göredir
const EDGE_ARM_DRIFT_PX = 12, EDGE_ARM_NEAR_PX = 4; // bölgenin içinde başlayan sürüklemede kenara yönelme eşikleri
const TEXT_CACHE_PAGES = 200; // yoğun sayfada sayfa başına ~1 MB
interface SelPage { page: number; key: string; s: Selection }
// `pages`: sayfa sırasında, yalnız seçili metni olanlar; `release`: imlecin bırakıldığı sayfa; `ready`: aralıktaki bütün sayfaların metni geldi.
interface TextSel { pages: SelPage[]; release: number; ready: boolean; dragging: boolean; failed?: boolean }
const NOOP = () => {}; // araç çubuğu açıkken bağlantılar izlenmez (§5.1a)
const EditTextLayer = lazy(() => import("../textedit/EditTextLayer").then((m) => ({ default: m.EditTextLayer })));
// Ctrl+tekerlek: son olaydan bu kadar sonra yakınlaştırma uygulanır. FLIP geçişinin sigortası: süre belirteci (--dur-zoom) okunamazsa bu kadar, üstüne pay.
const ZOOM_IDLE_MS = 180, FLIP_FALLBACK_MS = 150, FLIP_MARGIN_MS = 50;
interface Gesture { z: number; anchor: Anchor; ax: number; ay: number; timer: ReturnType<typeof setTimeout> | undefined }
type ZoomPlan = ReturnType<typeof zoomTarget> & { anchor: Anchor; wheel: boolean };
interface Preview { s: number; tx: number; ty: number }
const flipMs = () => {
  const v = getComputedStyle(document.documentElement).getPropertyValue("--dur-zoom").trim(), n = parseFloat(v);
  return (Number.isFinite(n) ? n * (v.endsWith("ms") ? 1 : 1000) : FLIP_FALLBACK_MS) + FLIP_MARGIN_MS;
};

interface Props {
  doc: DocInfo;
  bitmapCache?: LruCache<PageBitmap>;
  zoom: number;
  fitWidth?: boolean;
  onFitLimit?(docId: number, limit: number): void;
  initialPos: ViewPos | null;
  onPosition(pos: ViewPos): void;
  onNotice(message: string | null, opts?: NoticeOpts): void;
  notified: Set<string>; // belge başına bir kez gösterilen uyarılar ("belge:tür"); sahibi App'tir, belge kapanınca silinir
  jumpTo: JumpTarget | null;
  hits: SearchHit[];
  currentHit: number | null;
  onLink(link: PageLink): void;
  onHoverLink(text: string | null): void;
  onFirstPaint?(): void; // bu belgenin görünen ilk sayfasının net görüntüsü tuvale konunca, belge başına bir kez
  onZoom(zoom: number): void; // Ctrl+tekerlek bitince uygulanacak yakınlaştırma
  onLiveZoom(zoom: number | null): void; // Ctrl+tekerlek sürerken canlı değer; bitince null
  blocked?: boolean; // sayfa/pencere üstte açıkken Esc ve Ctrl+C ele alınmaz
  onMarkApplied?(result: ApplyMarkResult): void; // seçim kartından eklenen vurgu/altı çizili/üstü çizili; kalem ve silgi
  mark?: MarkState; // İşaretle çubuğunun durumu; çubuk kapalıyken varsayılan
  onCustomColor?(c: Rgb): void; // "+" seçicide seçilen özel renk
  onPlaceCancel?(): void; // imza izi Esc ile bırakıldı; verilmezse onToolDone (Form doldur'da araç imza kalır, sonraki Esc onu bitirir)
  onToolDone?(): void; // görsel ve imza aracı işini bitirdi ya da vazgeçildi: çubuk "Seç" aracına döner
  onError?(message: string): void; // kalıcı hata uyarısı (yoksa onNotice)
  onSigOpen?(open: boolean): void; // imza penceresi açık/kapalı: uygulama kısayolları açıkken durur
  onReadText?(listener: TextListener): () => void; // arka planda okunan metin değişti: sayfanın seçim metni yeniden istenir
  editLocked?: boolean; // OCR sürüyor: işaret ekleme/değiştirme (kalem, nesne, imza, damga, metin işareti) tek denetimle kapalı
  fieldsLocked?: boolean; // belge kaydedilirken alan düzenlenmez (kayıt nesne numaralarını değiştirebilir); bitince sayfalar yeniden okunur
  stampTool?: StampTool | null; // Form doldur ✓/✗/Tarih: imleci izleyen önizleme, boş yere tık ekler (konanlar "Seç" kipinde seçilir)
  fieldMode?: boolean; // Form doldur açık ve araç `fields`: sayfalarda alan kutuları
  onFieldsSkipped?(): void; // sayfada okunamayan form alanı var (belge başına bir kez gösterilmesi App'te)
  draftOverlay?: DraftOverlay;
  editText?: boolean;
  onCloseEditText?(): void;
  markTextTools?: boolean;
  book?: boolean; // kitap modu: iki sayfalı, yalnız okuma düzeni
  coverAlone?: boolean; // kitap modunda 1. sayfa tek başına
  bookGap?: boolean; // kitap modunda çift sayfanın arasında boşluk
  fitSpread?: number; // artan sayaç: değişince bulunulan satır pencereye sığdırılır (ilk bağlanışta değil)
  centerTick?: number; // artan sayaç: değişince yatay kaydırma ortaya alınır (ilk bağlanışta değil)
  onCanCenter?(can: boolean): void; // yatay kaydırma varsa (içerik serbest alandan geniş) true; ayrılırken false
}

export function Viewer({ doc, bitmapCache, zoom: requestedZoom, fitWidth = false, onFitLimit, initialPos, onPosition, onNotice, notified, jumpTo, hits, currentHit, onLink, onHoverLink, onFirstPaint, onZoom, onLiveZoom, onMarkApplied, onReadText, mark = initialMarkState, onCustomColor, onToolDone, onPlaceCancel, onError, onSigOpen, stampTool = null, fieldMode = false, fieldsLocked = false, editLocked = false, onFieldsSkipped, blocked = false, draftOverlay, editText = false, onCloseEditText, markTextTools = true, book = false, coverAlone = true, bookGap = false, fitSpread = 0, centerTick = 0, onCanCenter }: Props) {
  const el = useRef<HTMLDivElement>(null);
  const topSpace = useRef(0);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportH, setViewportH] = useState(0);
  const [areaW, setAreaW] = useState(0); // yan panellerin bıraktığı serbest genişlik
  const sentinel = useRef<HTMLDivElement>(null); // canvas dolgusunun içindeki serbest alanı ölçen sıfır yükseklikli kutu
  const hadOverflow = useRef(false);
  const pagesRef = useRef<HTMLDivElement>(null);
  const scrollPos = useRef({ top: 0, left: 0 });
  const gesture = useRef<Gesture | null>(null);
  const pendingAnchor = useRef<{ anchor: Anchor; ax: number; ay: number } | null>(null); // Ctrl+tekerlek bitişinin demiri; yakınlaştırma gelince tüketilir
  const [preview, setPreview] = useState<Preview | null>(null);
  const flipTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const [, setVersion] = useState(0);
  const cache = useMemo(() => bitmapCache ?? new LruCache<PageBitmap>(CACHE_BUDGET_BYTES), [bitmapCache, doc.docId]);
  // Pencere başka ölçekli bir ekrana geçince dpr değişir; her değişimde yeni değere uyan sorguya yeniden abone olunur.
  const [dpr, setDpr] = useState(() => window.devicePixelRatio || 1);
  useEffect(() => {
    const mq = window.matchMedia(`(resolution: ${dpr}dppx)`);
    const onChange = () => setDpr(window.devicePixelRatio || 1);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [dpr]);
  const fitW = fitWidth && !book; // kitap düzeni tek sütun genişliğine sığdırılmaz
  const widestPt = useMemo(() => fitW ? doc.pages.reduce((width, page) => Math.max(width, page.widthPt), 0) : 0, [doc.pages, fitW]);
  // Sayfa ve iki kenar boşluğunun ayrı piksel yuvarlamaları için pay bırak.
  const fitLimit = fitW && areaW > 0 && widestPt > 0
    ? Math.max(1, Math.floor(areaW * dpr) - 2) / (dpr * (widestPt * PT_TO_PX + 2 * PAGE_GAP_PX))
    : Infinity;
  useLayoutEffect(() => {
    if (fitW) onFitLimit?.(doc.docId, fitLimit);
  }, [doc.docId, fitLimit, fitW, onFitLimit]);
  const zoom = Math.min(requestedZoom, fitLimit);
  const boxes = useMemo(() => book ? layoutBook(doc.pages, zoom, dpr, coverAlone, bookGap) : layoutPages(doc.pages, zoom, dpr), [doc, zoom, dpr, book, coverAlone, bookGap]);
  const rows = useMemo(() => book ? bookRows(doc.pages, coverAlone) : doc.pages.map((_, i) => [i]), [doc.pages, book, coverAlone]); // tek sütunda her sayfa bir satır
  const rowsRef = useRef(rows);
  rowsRef.current = rows;
  const contentW = contentWidth(boxes, areaW, zoom, dpr);
  const docPainted = useRef(false); // onFirstPaint belge başına bir kez
  const liveDocId = useRef(doc.docId);
  liveDocId.current = doc.docId;
  const liveKeys = useRef(doc.renderKeys);
  liveKeys.current = doc.renderKeys;
  const keyOf = (i: number) => doc.keys[i];
  const renderKeyOf = (i: number) => doc.renderKeys[i];
  const boxesRef = useRef(boxes);
  boxesRef.current = boxes;
  const live = useRef({ zoom, fitLimit, contentW, onZoom, onLiveZoom, pages: doc.pages, keys: doc.keys, dpr, areaW, book, coverAlone, bookGap });
  live.current = { zoom, fitLimit, contentW, onZoom, onLiveZoom, pages: doc.pages, keys: doc.keys, dpr, areaW, book, coverAlone, bookGap };
  const committed = useRef({ boxes, contentW }); // son işlenen düzen; yakınlaştırma efekti eski düzeni buradan okur
  const drawn = useRef(new Set<string>()); // ekranda görüntüsü olan sayfalar (belge:sayfa)
  const anchorPage = useRef<number | undefined>(undefined); // son yakınlaştırmanın demir sayfası: net istekte ilk sıra
  const prevZoom = useRef(zoom);
  const targetMemo = useRef<{ boxes: typeof boxes; t: ZoomPlan } | null>(null);

  // Kaydırma kaydı tuvalin, görünür aralık sayfaların koordinatında tutulur.
  const readScroll = useCallback((e: HTMLElement) => {
    scrollPos.current = { top: e.scrollTop, left: e.scrollLeft };
    setScrollTop(e.scrollTop - topSpace.current);
  }, []);
  const scrollTo = useCallback((top?: number, left?: number) => {
    const e = el.current;
    if (!e) return;
    if (top !== undefined) e.scrollTop = top;
    if (left !== undefined) e.scrollLeft = left;
    readScroll(e);
  }, [readScroll]);

  // Belge değişince görünür aralık başa döner (önbellek belgeye bağlı olduğundan zaten yenidir).
  useLayoutEffect(() => { scrollTo(0); }, [doc.docId]);

  // Canvas dolgusunun sol kenarı (kaydırılan içerik koordinatında): `.pages` koordinatı = kaydırma + görünüm konumu − bu.
  const originLeft = () => {
    const e = el.current, s = sentinel.current;
    return e && s ? s.getBoundingClientRect().left - e.getBoundingClientRect().left + e.scrollLeft : 0;
  };

  const layoutAt = (z: number): LayoutAt => {
    const l = live.current, bx = l.book ? layoutBook(l.pages, z, l.dpr, l.coverAlone, l.bookGap) : layoutPages(l.pages, z, l.dpr);
    return { boxes: bx, contentW: contentWidth(bx, l.areaW, z, l.dpr) };
  };
  const zoomView = (e: HTMLElement) => ({ clientH: e.clientHeight, areaW: live.current.areaW, left0: originLeft(), top0: topSpace.current });
  const endFlip = () => {
    clearTimeout(flipTimer.current);
    const p = pagesRef.current;
    if (p) { p.classList.remove("zflip"); p.style.transform = ""; p.style.transformOrigin = ""; }
  };

  // Yakınlaştırma sonrası hedef kaydırma ve demir: hem çizimde (görünür aralığı yeni konuma göre belirlemek için; yoksa demirdeki sayfa bir an düşüp boş tuvalle geri gelir) hem düzen efektinde AYNI işlevle hesaplanır. Salt okunurdur; sonuç düzen başına bir kez hesaplanır.
  const planZoom = (): ZoomPlan | null => {
    if (targetMemo.current?.boxes === boxes) return targetMemo.current.t;
    const e = el.current;
    if (!e) return null;
    const v = zoomView(e);
    let prev: LayoutAt = committed.current, scroll = scrollPos.current;
    const g = gesture.current;
    if (g) { // süren yakınlaştırma önce uygulanır (g.z), adım onun üstüne biner
      const gl = layoutAt(g.z), t1 = zoomTarget(prev, gl, g.anchor, scroll, g.ax, g.ay, v);
      prev = gl; scroll = { top: t1.top, left: t1.left };
    }
    const pa = pendingAnchor.current;
    const ax = pa?.ax ?? e.clientWidth / 2, ay = pa?.ay ?? e.clientHeight / 2;
    const anchor = pa?.anchor ?? anchorAt(prev.boxes, prev.contentW, scroll.left + ax - v.left0, scroll.top + ay - v.top0);
    const t = { ...zoomTarget(prev, { boxes, contentW }, anchor, scroll, ax, ay, v), anchor, wheel: !!pa };
    targetMemo.current = { boxes, t };
    return t;
  };
  const zoomTop = prevZoom.current !== zoom ? planZoom()?.top : undefined;
  const visibleTop = preview ? (scrollTop - preview.ty) / preview.s : zoomTop === undefined ? scrollTop : zoomTop - topSpace.current;
  const visibleH = preview ? viewportH / preview.s : viewportH;
  const range = visibleRange(boxes, visibleTop, visibleH);
  const currentPage = viewPosAt(boxes, visibleTop, visibleH).page - 1;

  useEffect(() => () => { void setGeneration(doc.docId, ++generation).catch(() => {}); }, [doc.docId]);

  // Sığdırmadan önceki yer; `at` sığdırmanın bıraktığı kaydırma (kullanıcı kaydırdı mı).
  const unfit = useRef<{ zoom: number; top: number; left: number; space: number; at: number } | null>(null);

  // Yakınlaştırma değişince demir noktası yerinde kalır: tuş/düğme/alan için görünüm merkezi, Ctrl+tekerlek için imleç.
  useLayoutEffect(() => {
    const e = el.current, old = prevZoom.current;
    prevZoom.current = zoom;
    const t = e && old !== zoom ? planZoom() : null;
    const g = gesture.current;
    if (g) { clearTimeout(g.timer); gesture.current = null; setPreview(null); onLiveZoom(null); }
    if (!t) return;
    targetMemo.current = null;
    pendingAnchor.current = null;
    anchorPage.current = t.anchor.page;
    const before = scrollPos.current, u = unfit.current;
    // 4 px: araç çubuğu boşluğu ölçümü kaydırmayı birkaç px oynatabilir.
    const still = u !== null && u.zoom === requestedZoom && Math.abs(before.top - u.at) <= 4;
    scrollTo(t.top, t.left);
    if (zoom === requestedZoom) { // sığdırma bitti (ya da kullanıcı yakınlaştırdı)
      if (still) scrollTo(u.top + topSpace.current - u.space, u.left);
      unfit.current = null;
    } else if (old === requestedZoom) unfit.current = { zoom: requestedZoom, top: before.top, left: before.left, space: topSpace.current, at: scrollPos.current.top };
    else unfit.current = still ? { ...u, at: scrollPos.current.top } : null;
    hadOverflow.current = contentW > areaW; // aşağıdaki "ilk taşmada ortala" efekti demiri bozmasın
    const p = pagesRef.current;
    endFlip();
    if (t.wheel || !p || window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    // FLIP: yeni düzen yerinde; eski görünümden (demirin gerçek eski/yeni ekran konumundan çözülen dönüşümle) kısa bir geçişle yenisine inilir.
    p.style.transform = `translate(${t.fx}px, ${t.fy}px) scale(${1 / t.s})`;
    void p.offsetWidth;
    p.classList.add("zflip");
    p.style.transform = "";
    flipTimer.current = setTimeout(endFlip, flipMs());
  }, [zoom, fitLimit]);

  // Yakınlaştırma demiri önce eski boşlukla hesaplanır.
  useLayoutEffect(() => {
    const e = el.current, stage = e?.parentElement;
    if (!e || !stage) return;
    let stack: Element | null = null;
    let rows = new Set<Element>();
    const gap = pageGapDevicePx(zoom, dpr) / dpr;
    const measure = () => {
      let bottom = -Infinity;
      for (const row of rows) {
        const bounds = row.getBoundingClientRect();
        if (bounds.height > 0) bottom = Math.max(bottom, bounds.bottom);
      }
      // Dördün katı, %125 ve %150'de de tam aygıt pikseline denk gelir.
      const next = Number.isFinite(bottom) ? Math.ceil((bottom - e.getBoundingClientRect().top + gap) / 4) * 4 : gap;
      const delta = next - topSpace.current;
      if (!delta) return;
      const previous = e.scrollTop;
      topSpace.current = next;
      targetMemo.current = null;
      e.style.setProperty("--toolbar-space", `${next}px`);
      scrollTo(previous > 0 ? Math.max(0, previous + delta) : 0);
    };
    const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    const refresh = () => {
      const nextStack = stage.querySelector(":scope > .mark-stage > .ann-stack");
      if (nextStack !== stack) {
        stackChanges.disconnect();
        stack = nextStack;
        if (stack) {
          stackChanges.observe(stack, { childList: true });
          const slot = stack.querySelector(":scope > .ann-ctx-slot");
          if (slot) stackChanges.observe(slot, { childList: true });
        }
      }
      const nextRows = new Set(stack?.querySelectorAll(
        ":scope > .ann-bar, :scope > .ann-ctx-slot > :is(.ctx-obj, .edit-status, .edit-text-toolbar)",
      ));
      for (const row of rows) if (!nextRows.has(row)) ro?.unobserve(row);
      for (const row of nextRows) if (!rows.has(row)) ro?.observe(row, { box: "border-box" });
      rows = nextRows;
      measure();
    };
    const stackChanges = new MutationObserver(refresh);
    const stageChanges = new MutationObserver(refresh);
    // Arama çubuğu yığını boyutu değişmeden aşağı itebilir.
    stageChanges.observe(stage, { childList: true, attributes: true, attributeFilter: ["class"] });
    refresh();
    return () => { ro?.disconnect(); stackChanges.disconnect(); stageChanges.disconnect(); };
  }, [zoom, dpr, scrollTo]);

  // Kip ya da "Kapak ayrı" değişince bulunulan konum eski düzenden okunup yeni düzende korunur (committed henüz eski düzende).
  // Konum çizim sırasında alınır: kip ile yakınlaştırma birlikte değişirse yakınlaştırma efekti kaydırmayı önce ezer.
  const prevMode = useRef({ book, coverAlone });
  const keepPos = useRef<ViewPos | null>(null);
  if ((prevMode.current.book !== book || prevMode.current.coverAlone !== coverAlone) && (prevMode.current.book || book) && viewportH > 0) // tek sütunda "Kapak ayrı" düzeni değiştirmez
    keepPos.current = viewPosAt(committed.current.boxes, scrollPos.current.top - topSpace.current, viewportH);
  useLayoutEffect(() => {
    prevMode.current = { book, coverAlone };
    const pos = keepPos.current;
    keepPos.current = null;
    if (!pos || !el.current) return;
    scrollTo(scrollTopFor(boxes, pos, viewportH, topSpace.current));
    endFlip(); // yakınlaştırma geçişi eski kaydırmaya göre hesaplanmıştı
  }, [book, coverAlone]);

  // Yayına sığdırma: bulunulan satırın genişliği ve yüksekliği pencereye sığar; zoom işlenince satırın üstü pencerenin üstüne gelir.
  const lastFit = useRef(fitSpread);
  const alignRow = useRef<{ page: number; zoom: number } | null>(null);
  // Panel kapanırken kenar dolgusu ~--dur (.34 s) kayar ve alan geç ölçülür: istek 700 ms açık kalır, alan/yükseklik değiştikçe yeniden sığdırılır.
  const fitPending = useRef(false), fitUntil = useRef(0), fitRan = useRef(false);
  useEffect(() => {
    if (fitSpread !== lastFit.current) { lastFit.current = fitSpread; fitPending.current = true; fitRan.current = false; fitUntil.current = performance.now() + 700; }
    if (!fitPending.current) return;
    const e = el.current, l = live.current, bx = boxesRef.current;
    if (!e || !l.book) { fitPending.current = false; return; }
    if (l.areaW <= 0 || e.clientHeight === 0 || bx.length === 0 || pendingInit.current) return; // kaydedilmiş konum dönmeden satır seçilmez; dönünce (viewportH) yeniden denenir
    const late = performance.now() > fitUntil.current;
    if (late) { fitPending.current = false; if (fitRan.current) return; } // pencere dışında yeniden sığdırma yok: kullanıcının yakınlaştırması ezilmez
    fitRan.current = true;
    const pg = pageAtCenter(bx, scrollPos.current.top - topSpace.current, e.clientHeight);
    const row = rowsRef.current.find((r) => r.includes(pg)) ?? [pg];
    const w = row.map((i) => l.pages[i].widthPt), h = Math.max(...row.map((i) => l.pages[i].heightPt));
    const centred = rowAlign(row, 0, l.pages, l.coverAlone) === "center", spaced = l.bookGap && !centred;
    const rowW = centred ? w[0] : 2 * Math.max(...w); // eksenin iki yanı
    // Boşlukta her yan ceil(g/2) alır: yuvarlama payı -3 yerine -5; boşluk (PAGE_GAP_PX/2 ile ölçeklenir) genişliğe eklenir.
    const zw = (Math.floor(l.areaW * l.dpr) - (spaced ? 5 : 3)) / (l.dpr * (rowW * PT_TO_PX + 2 * PAGE_GAP_PX + (spaced ? PAGE_GAP_PX / 2 : 0)));
    const zh = (Math.floor((e.clientHeight - topSpace.current) * l.dpr) - 3) / (l.dpr * (h * PT_TO_PX + PAGE_GAP_PX));
    const z = clampZoom(Math.min(zw, zh));
    if (z === l.zoom) { scrollTo(bx[row[0]].rowTop); return; }
    alignRow.current = { page: row[0], zoom: z };
    l.onZoom(z);
  }, [fitSpread, areaW, viewportH]);
  useLayoutEffect(() => {
    const a = alignRow.current;
    if (!a) return;
    alignRow.current = null;
    if (Math.abs(a.zoom - zoom) > 1e-9) return; // üst bileşen başka değer uyguladı
    scrollTo(boxesRef.current[a.page]?.rowTop);
    endFlip(); // yakınlaştırma geçişi eski kaydırmaya göre hesaplanmıştı
  }, [zoom]);

  useLayoutEffect(() => { committed.current = { boxes, contentW }; });

  // Yatay taşma ilk belirdiğinde kaydırma ortada başlar; kullanıcı kaydırırken konum korunur.
  useLayoutEffect(() => {
    const e = el.current;
    const overflow = contentW > areaW;
    if (e && overflow && !hadOverflow.current) scrollTo(undefined, (e.scrollWidth - e.clientWidth) / 2);
    hadOverflow.current = overflow;
  }, [contentW, areaW]);

  // Raydaki "Sayfayı ortala": yatay kaydırma aygıt pikseline yuvarlanmış ortaya gelir, dikey konum korunur.
  const lastCenter = useRef(centerTick);
  useEffect(() => {
    if (centerTick === lastCenter.current) return;
    lastCenter.current = centerTick;
    const e = el.current;
    if (e) scrollTo(undefined, Math.round((e.scrollWidth - e.clientWidth) / 2 * live.current.dpr) / live.current.dpr);
  }, [centerTick]);
  const canCenter = areaW > 0 && contentW > areaW; // areaW ölçülene kadar false
  const canCenterCb = useRef(onCanCenter);
  canCenterCb.current = onCanCenter;
  useEffect(() => { canCenterCb.current?.(canCenter); }, [canCenter]);
  useEffect(() => () => canCenterCb.current?.(false), []);

  // Ctrl+tekerlek (ve dokunmatik yüzey kıstırması): yeniden düzen/çizim yok, yalnız CSS ölçeği; durunca tek sefer uygulanır.
  useEffect(() => {
    const e = el.current;
    if (!e) return;
    const commit = () => {
      const g = gesture.current;
      gesture.current = null;
      if (!g) return;
      setPreview(null);
      live.current.onLiveZoom(null);
      if (g.z === live.current.zoom) return;
      pendingAnchor.current = { anchor: g.anchor, ax: g.ax, ay: g.ay };
      live.current.onZoom(g.z);
    };
    const onWheel = (ev: WheelEvent) => {
      if (!ev.ctrlKey) return;
      ev.preventDefault();
      let g = gesture.current;
      if (!g) {
        const r = e.getBoundingClientRect(), ax = ev.clientX - r.left, ay = ev.clientY - r.top;
        endFlip();
        pendingAnchor.current = null;
        g = gesture.current = { z: live.current.zoom, anchor: anchorAt(boxesRef.current, live.current.contentW, scrollPos.current.left + ax - originLeft(), scrollPos.current.top + ay - topSpace.current), ax, ay, timer: undefined };
      }
      g.z = Math.min(live.current.fitLimit, clampZoom(g.z * wheelZoomFactor(ev.deltaY, ev.deltaMode, e.clientHeight)));
      const t = zoomTarget({ boxes: boxesRef.current, contentW: live.current.contentW }, layoutAt(g.z), g.anchor, scrollPos.current, g.ax, g.ay, zoomView(e));
      setPreview({ s: t.s, tx: t.tx, ty: t.ty });
      live.current.onLiveZoom(g.z);
      clearTimeout(g.timer);
      g.timer = setTimeout(commit, ZOOM_IDLE_MS);
    };
    e.addEventListener("wheel", onWheel, { passive: false });
    return () => { e.removeEventListener("wheel", onWheel); clearTimeout(gesture.current?.timer); gesture.current = null; clearTimeout(flipTimer.current); live.current.onLiveZoom(null); };
  }, []);

  useLayoutEffect(() => {
    const e = el.current;
    if (!e) return;
    const s = sentinel.current;
    const measure = () => { setViewportH(e.clientHeight); setAreaW(s?.getBoundingClientRect().width ?? 0); };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(e, { box: "border-box" });
    if (s) ro.observe(s); // kenar dolguları değişince (panel açılır/kapanır) serbest genişlik de değişir
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    if (jumpTo === null) return;
    const b = boxesRef.current[Math.min(boxesRef.current.length, Math.max(1, jumpTo.page)) - 1];
    if (b) scrollTo(jumpTo.offsetFrac === 0 && jumpTo.viewY === undefined ? b.rowTop : scrollTopFor(boxesRef.current, jumpTo, viewportH, topSpace.current));
  }, [jumpTo]);

  // Geçerli eşleşmenin ilk dikdörtgeni görünümün dikey ortasına gelir.
  const cur = currentHit === null ? undefined : hits[currentHit];
  useEffect(() => {
    const e = el.current, r = cur?.rects[0];
    if (!e || !cur || !r) return;
    const b = boxesRef.current[cur.page], k = b && b.width / doc.pages[cur.page].widthPt;
    if (!b) return;
    scrollTo(Math.max(0, topSpace.current + b.top + (r.y + r.h / 2) * k - e.clientHeight / 2));
  }, [cur]);

  // Kaydedilmiş konum, görünüm yüksekliği ölçüldükten sonra bir kez uygulanır.
  const pendingInit = useRef(initialPos);
  useLayoutEffect(() => {
    const e = el.current, p = pendingInit.current;
    if (!e || !p || viewportH === 0) return;
    pendingInit.current = null;
    scrollTo(p.page === 1 && p.offsetFrac === 0 ? 0 : scrollTopFor(boxesRef.current, p, viewportH, topSpace.current));
  }, [viewportH]);

  // Konum yalnızca değişince bildirilir; boş belge bir kez {0, 0} bildirir.
  const lastPos = useRef<ViewPos | null>(null);
  useEffect(() => {
    const e = el.current;
    if (!e || (doc.pageCount > 0 && (viewportH === 0 || pendingInit.current))) return;
    const p = viewPosAt(boxes, e.scrollTop - topSpace.current, viewportH);
    if (lastPos.current?.page === p.page && lastPos.current.offsetFrac === p.offsetFrac) return;
    lastPos.current = p;
    onPosition(p);
    // onPosition kimliği değişse yeniden bildirim gerekmez.
  }, [scrollTop, viewportH, boxes, doc.pageCount]);

  useEffect(() => {
    if (range.last < range.first || viewportH === 0 || gesture.current) return;
    let stop = false;
    const gen = ++generation;
    const anchor = anchorPage.current;
    anchorPage.current = undefined; // yalnız bu turda kullanılır; sonraki kaydırmalar yeniden sıralanmaz
    // Ekranda zaten görüntüsü olan sayfa için kaba istek gereksiz: eski görüntü CSS ile ölçeklenmiş kalır, net olan gelince değişir.
    const requests = planRequests(range, doc.pageCount, (i) => boxes[i].scale, (i, s) =>
      cache.has(pageKey(doc.docId, renderKeyOf(i), s)) || (s === boxes[i].scale * COARSE_FACTOR && drawn.current.has(pageKey(doc.docId, baseKey(keyOf(i)), 0))), anchor);
    (async () => {
      try {
        await setGeneration(doc.docId, gen);
      } catch { /* belge kapanmış olabilir */ }
      await runLimited(requests, VIEW_INFLIGHT, async (r) => {
        const pageK = renderKeyOf(r.index), epoch = epochOf(doc.docId);
        try {
          const bmp = await renderPage(doc.docId, r.index, r.scale, gen, true);
          if (!el.current || liveDocId.current !== doc.docId) return;
          if (epochOf(doc.docId) !== epoch || liveKeys.current[r.index] !== pageK) return; // düzenleme araya girdi: sonuç başka içeriğe ait olabilir (istek anındaki içerik artık o sırada değil)
          cache.set(pageKey(doc.docId, pageK, r.scale), bmp, bmp.width * bmp.height * 4);
          const fontKey = `${doc.docId}:font`, downKey = `${doc.docId}:downscaled`;
          const fontNew = bmp.fontSubstituted && !notified.has(fontKey);
          if (fontNew) {
            notified.add(fontKey);
            onNotice(t("notice.fontSubstituted"));
          }
          if (stop) return; // aynı belgenin geçersiz kalmış turu: yalnız önbelleğe, bildirim/yeniden çizim yok
          // Aynı görüntüde iki bayrak varsa yazı tipi uyarısı önceliklidir; küçültme uyarısı da o turda tüketilir.
          if (bmp.downscaled && !notified.has(downKey)) {
            notified.add(downKey);
            if (!fontNew) onNotice(t("notice.downscaled"));
          }
          setVersion((v) => v + 1);
        } catch (err) {
          if (stop || liveDocId.current !== doc.docId) return;
          const code = (err as { code?: string } | null)?.code;
          // İptal edilen ya da kapanan belgenin istekleri normaldir.
          if (code !== "cancelled" && code !== "unknown_document") {
            // Küçük resim kapısı takılmasın: ilk çizim hata verse de sinyal bir kez verilir.
            if (!docPainted.current) { docPainted.current = true; onFirstPaint?.(); }
            onNotice(t("error.internal"));
          }
        }
      }, () => stop);
    })();
    return () => { stop = true; };
    // onNotice ve notified kimliği değişse yeniden planlama gerekmez.
  }, [doc, cache, boxes, range.first, range.last, viewportH]);

  // Çocuk tuvalin efekti (putImageData) ebeveynden önce çalışır; bu efekt tuval dolduktan sonra koşar.
  useEffect(() => {
    if (docPainted.current || range.last < range.first || !cache.has(pageKey(doc.docId, renderKeyOf(range.first), boxes[range.first].scale))) return;
    docPainted.current = true;
    onFirstPaint?.();
  });
  useEffect(() => {
    if (firstPaint.reported || range.first > 0 || range.last < 0 || !cache.has(pageKey(doc.docId, renderKeyOf(0), boxes[0].scale))) return;
    firstPaint.reported = true;
    requestAnimationFrame(() => void reportFirstPaint().catch(() => {}));
  });

  const from = Math.max(0, range.first - 1), to = Math.min(doc.pageCount - 1, range.last + 1);
  // Viewer kalkarken (sekme/belge değişimi) üzerinde gezinilen bağlantının metni askıda kalmasın.
  useEffect(() => () => onHoverLink(null), []);
  // Bağlı her sayfanın bağlantıları bir kez istenir ve Viewer ömrünce saklanır (Viewer belgeye anahtarlıdır); hata yutulur.
  const links = useRef(new Map<string, PageLink[]>()); // sayfa anahtarına göre
  useEffect(() => {
    if (range.last < range.first) return;
    for (let i = from; i <= to; i++) {
      const k = baseKey(keyOf(i)); // bağlantılar eklemelerden bağımsız
      if (links.current.has(k)) continue;
      links.current.set(k, NO_LINKS);
      const epoch = epochOf(doc.docId);
      pageLinks(doc.docId, i).then((l) => {
        if (epochOf(doc.docId) !== epoch) { if (links.current.get(k) === NO_LINKS) links.current.delete(k); return; } // atıldı: sonraki turda yeniden istenir
        if (liveDocId.current !== doc.docId || l.length === 0) return;
        links.current.set(k, l);
        setVersion((v) => v + 1);
      }).catch(() => {});
    }
  }, [doc, from, to, range.first, range.last]);
  // Metin seçimi (sayfalar arası): sürükleme, çift tık, Ctrl+C, Esc, seçim kartı.
  const [sel, setSel] = useState<TextSel | null>(null);
  const [selColor, setSelColor] = useState(HIGHLIGHT_COLORS.length - 1); // varsayılan sarı
  const texts = useRef(new Map<string, Promise<TextLine[]>>());
  // `read`: arka planda okunan metin de gelsin; silme kutusu çizimi istemez ve ayrı önbellekte durur.
  const textOf = (i: number, read = true) => {
    const k = (read ? "" : "!") + baseKey(keyOf(i)); // metin düzeni eklemelerden bağımsız
    let p = texts.current.get(k);
    if (!p) {
      p = pageText(doc.docId, i, read); texts.current.set(k, p); p.catch(() => texts.current.delete(k));
      // shortcut: en eski sayfa atılır (LRU değil); yeniden okumak ucuz. Sık yeniden okuma görülürse LruCache'e geçilir.
      if (texts.current.size > TEXT_CACHE_PAGES) texts.current.delete(texts.current.keys().next().value!);
    }
    return p;
  };
  // Süren seçim elindeki satırlarla kalır; yalnız sonraki istek yeniden okur.
  useEffect(() => onReadText?.((id, keys) => {
    if (id !== doc.docId) return;
    if (keys) for (const key of keys) texts.current.delete(baseKey(key));
    else for (const k of texts.current.keys()) if (!k.startsWith("!")) texts.current.delete(k);
  }), [onReadText, doc.docId]);
  const ptAt = (pageEl: Element, i: number, ev: { clientX: number; clientY: number }): Point => {
    const r = pageEl.getBoundingClientRect(), k = boxesRef.current[i].width / doc.pages[i].widthPt;
    return { x: (ev.clientX - r.left) / k, y: (ev.clientY - r.top) / k };
  };
  // Kalem, silgi, nesne düzenleme: tek ekleme işlemi; başarıda belge yenilenir, geri alma düşerse belge başına bir kez bildirilir.
  const dropNotice = (r: ApplyMarkResult) => {
    const k = `${doc.docId}:historyDropped`;
    if (r.droppedHistory && !notified.has(k)) { notified.add(k); onNotice(t("mark.historyDropped")); }
  };
  const applyOp = async (index: number, op: MarkOp): Promise<ApplyMarkResult | null> => {
    if (editLocked) return null;
    try {
      const r = await withEdit(doc.docId, () => applyMark(doc.docId, index, op));
      onMarkApplied?.(r);
      dropNotice(r);
      return r;
    } catch (e) { onNotice(e instanceof CoreError && e.code.startsWith("image_") ? imageErrorText(e) : errorMessage(e)); return null; }
  };
  const fieldStore = useMemo(() => new FieldStore(), [doc.docId]);
  useEffect(() => registerFieldStore(doc.docId, fieldStore), [doc.docId, fieldStore]);
  useEffect(() => { fieldStore.overlay.clear(); fieldStore.cache.clear(); fieldStore.notify(); }, [fieldsLocked, fieldStore]); // kayıt başlarken ve bitince bekleyen değerler ve okunmuş alanlar atılır (nesne numaraları değişebilir)
  const [fieldNav, setFieldNav] = useState<FocusReq | null>(null); // Tab sayfa sonuna varınca komşu sayfaya geçiş isteği
  const goFieldPage = (page: number, dir: 1 | -1) => {
    if (fieldsLocked) return;
    const p = page + dir, b = boxesRef.current[p];
    if (!b) { setFieldNav(null); return; }
    if (p < from || p > to) scrollTo(b.top); // komşu sayfanın katmanı bağlanınca ilk/son alana odaklanır
    setFieldNav({ page: p, dir });
  };
  const fieldApplied = (r: SetFieldResult) => { const a = { info: r.info, marks: [], droppedHistory: r.droppedHistory }; onMarkApplied?.(a); dropNotice(a); };
  useEffect(() => { if (!fieldMode || fieldsLocked) setFieldNav(null); }, [fieldMode, fieldsLocked]); // kayıt sürerken bekleyen Tab isteği düşer
  const objects = useObjects({
    docId: doc.docId, keys: doc.keys, pages: doc.pages, from, to, mark, blocked, scaleOf: (i) => boxesRef.current[i].width / doc.pages[i].widthPt,
    apply: applyOp, onNotice, notified, onCustom: onCustomColor, markTextTools, book, readOnly: !!doc.udf,
  });
  // Görsel aracı: dosya seç, görünen alanın ortasına koy. İmza aracı: pencere, sonra imleci izleyen imza.
  const [sigOpen, setSigOpen] = useState(false);
  const [stamp, setStamp] = useState<{ imageId: number; w: number; h: number; src: string; pick: SigPick } | null>(null);
  const picking = useRef(false), stamping = useRef(false);
  const L = useRef({ applyOp, onToolDone, onPlaceCancel, fail: (m: string) => (onError ?? onNotice)(m), currentPage, viewportH, blocked });
  L.current = { applyOp, onToolDone, onPlaceCancel, fail: (m: string) => (onError ?? onNotice)(m), currentPage, viewportH, blocked };
  const pickImage = async () => {
    if (picking.current || editLocked) return; // OCR sürerken dosya penceresi bile açılmaz
    picking.current = true;
    try {
      const path = await pickFile({ multiple: false, filters: [{ name: t("sig.image"), extensions: ["png", "jpg", "jpeg"] }] });
      if (typeof path !== "string") return;
      const img = await addImage(doc.docId, path);
      const { currentPage: i, viewportH: vh } = L.current, b = boxesRef.current[i], size = doc.pages[i];
      if (!b) return;
      // shortcut: yatayda sayfanın ortası; yatay kaydırılmış görünümde görünen alanın ortası değil
      const pageTop = scrollPos.current.top - topSpace.current - b.top;
      const top = Math.max(0, pageTop), bottom = Math.min(b.height, pageTop + vh);
      const rect = fitRect({ w: img.widthPt, h: img.heightPt }, size, { x: size.widthPt / 2, y: (top + bottom) / 2 / (b.width / size.widthPt) });
      await L.current.applyOp(i, { kind: "add", mark: { kind: "image", rect, image: img.imageId } });
    } catch (e) { L.current.fail(imageErrorText(e)); } finally { picking.current = false; L.current.onToolDone?.(); }
  };
  useEffect(() => { onSigOpen?.(sigOpen); }, [sigOpen]);
  // Sekme değişince/kapanınca açık pencere ya da süren iz başka belgede kendiliğinden açılmasın: araç bitirilir.
  const sigLive = useRef(false), placing = useRef(false), alive = useRef(true), firstMark = useRef(true);
  sigLive.current = sigOpen || stamp !== null;
  useEffect(() => { alive.current = true; return () => { alive.current = false; if (sigLive.current || placing.current) { L.current.onToolDone?.(); onSigOpen?.(false); } }; }, []); // StrictMode yeniden bağlamasında alive yeniden true olur
  useEffect(() => {
    // Yeniden bağlanışta (sekme değişimi) araç hâlâ "imza" ise pencere bir an bile açılmaz; araç bitirilir.
    const first = firstMark.current;
    firstMark.current = false;
    if (first && mark.open && mark.tool === "signature") { L.current.onToolDone?.(); return; }
    if (!mark.open || mark.tool !== "signature") { setSigOpen(false); setStamp(null); }
    else setSigOpen(true);
    if (mark.open && mark.tool === "image") void pickImage();
  }, [mark.open, mark.tool]);
  const placePick = async (p: SigPick) => {
    setSigOpen(false);
    placing.current = true;
    try {
      const a = p.kind === "file" ? await addImage(doc.docId, p.path, p.crop) : await addImageBytes(doc.docId, p.png);
      setStamp({ imageId: a.imageId, w: a.widthPt, h: a.heightPt, src: `data:image/png;base64,${p.kind === "file" ? p.preview : p.png}`, pick: p });
    } catch (e) { L.current.fail(imageErrorText(e)); L.current.onToolDone?.(); }
    finally { placing.current = false; }
  };
  const stampAt = async (i: number, p: PointPt) => {
    if (!stamp || stamping.current) return;
    stamping.current = true;
    const s = stamp;
    const r = await applyOp(i, { kind: "add", mark: { kind: "signature", rect: fitRect(s, doc.pages[i], p, SIGNATURE_WIDTH_PT, SIGNATURE_HEIGHT_PT), image: s.imageId } }).finally(() => { stamping.current = false; });
    if (!r) return; // hata bildirildi; imza imleci izlemeye devam eder
    if (alive.current) setStamp(null);
    if (s.pick.kind !== "saved" && s.pick.keep) {
      try { await (s.pick.kind === "draw" ? saveSignature(s.pick.png) : saveSignatureFromPath(s.pick.path, s.pick.crop)); }
      catch (e) { L.current.fail(t(e instanceof CoreError && e.code === "signature_limit" ? "sig.limit" : "sig.storeFailed")); }
    }
    if (alive.current) L.current.onToolDone?.(); // kaldırıldıysa temizlik zaten araç bitirdi; yeni belgedeki seçimi bozma
  };
  const hasStamp = stamp !== null;
  useEffect(() => {
    if (!hasStamp) return;
    // Yakalama aşaması: Esc imza izini bırakır, işaretleme çubuğunun Esc'ine ulaşmaz.
    const key = (e: KeyboardEvent) => { if (e.key === "Escape" && !L.current.blocked && !(e.target instanceof Element && e.target.closest('input, textarea, select, [contenteditable]:not([contenteditable="false"])'))) { e.preventDefault(); e.stopImmediatePropagation(); setStamp(null); (L.current.onPlaceCancel ?? L.current.onToolDone)?.(); } };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, [hasStamp]);
  const [stageSlot, setStageSlot] = useState<Element | null>(null);
  useLayoutEffect(() => { setStageSlot(hasStamp || stampTool ? document.querySelector(".mark-stage") : null); }, [hasStamp, stampTool]);
  const [ctxSlot, setCtxSlot] = useState<Element | null>(null);
  useLayoutEffect(() => { const s = document.querySelector(".ann-ctx-slot"); setCtxSlot((c) => (c === s ? c : s)); }); // çubuk değişince (Form doldur ↔ İşaretle) yuva da değişir; her çizimde yeniden bakılır
  const drawing = isDrawing(mark);
  useEffect(() => { if (drawing) setSel(null); }, [drawing]);
  const marking = useRef(false); // kart eylemi sürerken yeni seçim başlamaz
  const dragEnd = useRef<(() => void) | null>(null); // süren sürüklemenin dinleyicilerini söker
  const token = useRef(0); // her yeni sürükleme/çift tık/iptal artar: gecikmiş sayfa metni eski seçimi geri getirmesin
  useEffect(() => () => { token.current++; dragEnd.current?.(); }, []); // sökülünce bekleyen sayfa metni istekleri de durur
  const drafting = !!draftOverlay || editText;
  const editTextCache = useRef<EditTextCache | null>(null);
  const correctionCache = editText ? (editTextCache.current ??= new Map()) : null;
  const activeCorrection = useRef<FinishCorrection | null>(null);
  const [nextCorrection, setNextCorrection] = useState<CorrectionTarget>();
  const cancelSwitch = useCallback(() => setNextCorrection(undefined), []);
  useLayoutEffect(cancelSwitch, [cancelSwitch, doc.docId, editText, currentPage, blocked, fieldsLocked, preview]);
  const switchingCorrection = nextCorrection !== undefined;
  useLayoutEffect(() => {
    if (switchingCorrection) return registerFlush(doc.docId, cancelSwitch);
  }, [cancelSwitch, doc.docId, switchingCorrection]);
  const [lineEditors, setLineEditors] = useState(0);
  const [editPulse, setEditPulse] = useState(0);
  const lineEditorChange = useCallback((delta: 1 | -1) => {
    setLineEditors((n) => n + delta);
    if (delta === 1) setEditPulse(0);
  }, []);
  useEffect(() => {
    if (!editText) { setEditPulse(0); return; }
    if (!editPulse) return;
    const timer = setTimeout(() => setEditPulse(0), EDIT_STATUS_PULSE_MS);
    return () => clearTimeout(timer);
  }, [editText, editPulse]);
  useEffect(() => {
    const cache = editTextCache.current;
    if (!cache?.size) return;
    const keys = new Set(doc.keys.map((key, index) => `${index}:${key}`));
    for (const key of cache.keys()) if (!keys.has(key)) cache.delete(key);
  }, [doc.keys]);
  useEffect(() => {
    if (!drafting) return;
    token.current++;
    dragEnd.current?.();
    setSel(null);
    objRef.current.clear();
  }, [drafting]);
  const onSelDown = (e: React.PointerEvent) => {
    const tg = e.target as Element;
    if (drafting || e.button !== 0 || tg.closest(".selcard, .objui") || marking.current) return;
    if (drawing) { token.current++; setSel(null); return; } // çizim araçları: fare yalnız o aracı çalıştırır
    const pageEl = tg.closest<HTMLElement>(".page[data-page]");
    token.current++;
    if (!pageEl) { setSel(null); return; }
    if (objects.onDown(e, Number(pageEl.dataset.page), ptAt(pageEl, Number(pageEl.dataset.page), e))) { dragEnd.current?.(); setSel(null); return; } // ekleme metinden önce gelir (§5.1a)
    if (stampTool) {
      const i = Number(pageEl.dataset.page), p = ptAt(pageEl, i, e), x0 = e.clientX, y0 = e.clientY;
      const put = () => { if (!fieldsLocked && !zoomBusy()) void applyOp(i, { kind: "add", mark: stampMark(stampTool, p, doc.pages[i], currentLang()) }); }; // kayıt sürerken ya da canlı yakınlaştırmada yerleştirme yok
      if (e.pointerType !== "touch" && e.pointerType !== "pen") { put(); return; } // fare anında
      // Dokunma/kalem: kaydırma işareti eklemesin; yalnız kıpırdamadan bırakılan dokunuş yerleştirir.
      const stop = () => { window.removeEventListener("pointerup", up); window.removeEventListener("pointercancel", stop); };
      const up = (ev: PointerEvent) => { stop(); if (Math.hypot(ev.clientX - x0, ev.clientY - y0) <= 4) put(); };
      window.addEventListener("pointerup", up);
      window.addEventListener("pointercancel", stop);
      return;
    }
    dragEnd.current?.();
    const mine = token.current, canvas = el.current!, pagesEl = e.currentTarget;
    const i = Number(pageEl.dataset.page), from = ptAt(pageEl, i, e), x0 = e.clientX, y0 = e.clientY;
    const held = !!e.buttons; // tuş durumu bildirilmiyorsa (yapay olay) sonraki `buttons` 0'a güvenilmez
    // Başlangıç sayfası kaydırınca sökülebilir: sonraki konumlar öğesinden değil düzen kutularından ve `.pages` konumundan hesaplanır.
    const boxAt = (j: number) => { const b = boxesRef.current[j]; return { b, left: pageLeft(b, live.current.contentW, live.current.dpr), k: b.width / live.current.pages[j].widthPt }; };
    const busy = () => !!gesture.current || !!pagesRef.current?.classList.contains("zflip"); // zoomBusy'nin basıştan sonra da güncel kalan hali
    let moved = false, ended = false, cx = x0, cy = y0;
    let tip: { page: number; p: End } = { page: i, p: from };
    const head = (): typeof tip => {
      const pr = pagesEl.getBoundingClientRect(), x = cx - pr.left, y = cy - pr.top, all = boxesRef.current;
      const j = pageAt(all, live.current.contentW, live.current.dpr, x, y), { b, left, k } = boxAt(j);
      // İki satır arasındaki boşluk sonraki sayfadan harf kapmaz: aşağı sürüklerken üstteki sayfanın sonu, yukarı sürüklerken alttakinin başı.
      let a = -1; // boşluğun üstündeki son sayfa
      if (y < b.rowTop) { a = j - 1; while (a >= 0 && all[a].rowTop === b.rowTop) a--; }
      else if (y > b.rowTop + b.rowH) { a = j; while (all[a + 1]?.rowTop === b.rowTop) a++; }
      if (a >= 0 && a + 1 < all.length) return all[a].rowTop >= all[i].rowTop ? { page: a, p: "end" } : { page: a + 1, p: "start" };
      // Kitap satırında kısa sayfanın altı/üstü de o sayfanın sonu/başıdır.
      const p: End = j !== i && y < b.top ? "start" : j !== i && y > b.top + b.height ? "end" : { x: (x - left) / k, y: (y - b.top) / k };
      return { page: j, p };
    };
    const got = new Map<number, TextLine[]>(), keys = new Map<number, string>(), whole = new Map<number, Selection>();
    // Uzun sürüklemede binlerce istek birden gitmez: en çok VIEW_INFLIGHT, imleçteki sayfaya en yakından başlayarak.
    const queue = new Set<number>(), failed = new Set<number>();
    let running = 0;
    const pump = () => {
      while (running < VIEW_INFLIGHT && queue.size && mine === token.current) {
        let j = -1;
        for (const q of queue) if (j < 0 || Math.abs(q - tip.page) < Math.abs(j - tip.page)) j = q;
        queue.delete(j);
        running++;
        void textOf(j).catch((): TextLine[] => { failed.add(j); return []; }).then((l) => {
          got.set(j, l);
          running--;
          pump();
          if (!moved) return;
          if (!ended) schedule(); else if (!running && !queue.size) paint(); // bırakıldıktan sonra yalnız son sayfa gelince çizilir
        });
      }
    };
    const read = (j: number) => {
      if (!keys.has(j)) { keys.set(j, baseKey(keyOf(j))); queue.add(j); }
      return got.get(j);
    };
    // Sayfa metni sürükleme bittikten sonra gelirse seçim burada kesinleşir (kart hiç açılmamazlık olmaz).
    const paint = () => {
      if (mine !== token.current) return;
      if (!ended && !busy()) tip = head(); // canlı yakınlaştırmada sayfalar dönüşümlü: son konum korunur
      const lo = Math.min(i, tip.page), hi = Math.max(i, tip.page), pages: SelPage[] = [];
      let ready = true, unread = false;
      for (let j = lo; j <= hi; j++) {
        const lines = read(j);
        if (!lines) { ready = false; continue; }
        unread ||= failed.has(j);
        // İlk sayfa seçilen uçtan sonuna, son sayfa başından seçilen uca; aradakiler bütün (bir kez hesaplanır).
        const at = j === i ? from : tip.p, middle = j > lo && j < hi;
        const s = (middle ? whole.get(j) : undefined) ?? (lo === hi ? selectRange(lines, from, tip.p)
          : j === lo ? selectRange(lines, at, "end") : j === hi ? selectRange(lines, "start", at) : selectRange(lines, "start", "end"));
        if (middle) whole.set(j, s);
        if (s.quads.length) pages.push({ page: j, key: keys.get(j)!, s });
      }
      for (const q of queue) if (q < lo || q > hi) { queue.delete(q); keys.delete(q); } // geri sürüklendi: sırası gelmemiş uzak sayfalar beklenmez
      pump();
      if (pages.some((p) => !live.current.keys[p.page] || baseKey(live.current.keys[p.page]) !== p.key)) { setSel(null); return; } // metin beklerken sayfa değişti
      setSel(ended && ready && !pages.length ? null : { pages, release: tip.page, ready, dragging: !ended, failed: unread });
    };
    // Sürüklerken kare başına en çok bir çizim.
    let frame: number | null = null, dirty = false, auto: number | null = null;
    const schedule = () => {
      if (frame !== null) { dirty = true; return; }
      frame = requestAnimationFrame(() => { frame = null; if (dirty) { dirty = false; schedule(); } });
      paint();
    };
    // Üst/alt kenara yaklaşınca ya da dışına çıkınca kaydır; uzaklaştıkça hızlanır.
    // Bölgenin içinde basmak tek başına kaydırmaz. Kenar şunlardan biriyle kurulur: imleç bölgenin ya da tuvalin dışında görüldü,
    // basıştan o kenara doğru yeterince ilerledi, ya da o yöne giderek kenara dayandı (tam ekran pencerede dışına çıkılamaz).
    let armTop = false, armBottom = false;
    const arm = (y: number) => {
      const r = canvas.getBoundingClientRect();
      armTop ||= y >= r.top + EDGE_PX || y < r.top || y0 - y >= EDGE_ARM_DRIFT_PX || (y <= r.top + EDGE_ARM_NEAR_PX && y < y0);
      armBottom ||= y <= r.bottom - EDGE_PX || y > r.bottom || y - y0 >= EDGE_ARM_DRIFT_PX || (y >= r.bottom - EDGE_ARM_NEAR_PX && y > y0);
    };
    arm(y0);
    const edgeStep = () => {
      const r = canvas.getBoundingClientRect();
      if (!r.height) return 0;
      const under = armBottom ? Math.max(cy - (r.bottom - EDGE_PX), 0) : 0;
      const over = armTop ? Math.max(r.top + EDGE_PX - cy, 0) : 0;
      const d = under - over;
      return Math.sign(d) * Math.min(EDGE_MAX_STEP, Math.ceil(Math.abs(d) / 3));
    };
    let last: number | null = null, carry = 0; // önceki karenin zamanı; tam piksele tamamlanmamış yol
    const tick = (now: number) => {
      auto = null;
      const step = edgeStep(), top = canvas.scrollTop;
      if (!step) { last = null; carry = 0; return; }
      const dt = last === null ? EDGE_FRAME_MS : Math.min(EDGE_MAX_DT, Math.max(0, now - last));
      last = now;
      carry += step * dt / EDGE_FRAME_MS;
      const px = Math.trunc(carry + Math.sign(carry) * 1e-6); // kayan nokta artığı bir pikseli yutmasın
      carry -= px;
      if (px) {
        scrollTo(top + px);
        if (canvas.scrollTop === top) { last = null; carry = 0; return; } // belge sonu
        schedule();
      }
      auto = requestAnimationFrame(tick);
    };
    const halt = () => { if (auto !== null) cancelAnimationFrame(auto); auto = null; last = null; carry = 0; };
    const move = (ev: PointerEvent) => {
      if (held && ev.buttons === 0) { up(); return; } // bırakma olayı kaybolmuş
      arm(ev.clientY);
      if (!moved && Math.hypot(ev.clientX - x0, ev.clientY - y0) < 3) return;
      moved = true;
      cx = ev.clientX; cy = ev.clientY;
      schedule();
      if (auto === null && edgeStep()) auto = requestAnimationFrame(tick);
    };
    const scrolled = () => { if (moved) schedule(); }; // tekerlek süren sürüklemeyi uzatır; kıpırdamayan basışı sürüklemeye çevirmez
    const off = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("blur", halt);
      canvas.removeEventListener("scroll", scrolled);
      halt();
      if (frame !== null) cancelAnimationFrame(frame);
      dragEnd.current = null;
    };
    const up = () => {
      off();
      if (!moved) { setSel(null); return; }
      if (!busy()) tip = head();
      ended = true;
      paint();
      // Sürüklemeden sonra gelen tık (bağlantı düğmesi) yutulur; tık gelmezse dinleyici hemen kalkar.
      const stop = (ev: Event) => { ev.stopPropagation(); ev.preventDefault(); };
      window.addEventListener("click", stop, { capture: true, once: true });
      setTimeout(() => window.removeEventListener("click", stop, { capture: true }), 0);
    };
    const cancel = () => { off(); ended = true; token.current++; setSel(null); };
    dragEnd.current = off;
    read(i);
    pump();
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("blur", halt); // bırakma başka pencerede kalırsa kaydırma sürmesin
    canvas.addEventListener("scroll", scrolled);
  };
  const zoomBusy = () => preview !== null || !!pagesRef.current?.classList.contains("zflip"); // canlı Ctrl+tekerlek yakınlaştırması ya da bırakma animasyonu: sayfa dönüşümlü, imleç konumu pt'ye güvenle çevrilemez
  const [ghost, setGhost] = useState<{ page: number; p: PointPt } | null>(null);
  const onGhost = (e: React.PointerEvent) => {
    const pageEl = (e.target as Element).closest<HTMLElement>(".page[data-page]");
    setGhost(pageEl && !zoomBusy() && !fieldsLocked && !(e.target as Element).closest(".objui") ? { page: Number(pageEl.dataset.page), p: ptAt(pageEl, Number(pageEl.dataset.page), e) } : null);
  };
  useEffect(() => { if (!stampTool) setGhost(null); }, [stampTool]);
  useEffect(() => {
    if (!stampTool) return;
    // Yakalama aşaması: seçili nesne yokken Esc yerleştirmeyi bırakır (imza izindeki gibi).
    const key = (e: KeyboardEvent) => {
      const a = document.activeElement; // App'in Esc kuralı gibi: odak menü/pencere/açılır katmandaysa Esc onundur
      const free = !a || a === document.body || a === document.documentElement || !!a.closest(".canvas, .ann-stack, .rail, [data-nav-keys]");
      if (e.key === "Escape" && free && !L.current.blocked && !objRef.current.hasSelection && !(e.target instanceof Element && e.target.closest('input, textarea, select, [contenteditable]:not([contenteditable="false"])'))) { e.preventDefault(); e.stopImmediatePropagation(); L.current.onToolDone?.(); }
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, [stampTool]);
  const onSelDouble = (e: React.MouseEvent) => {
    const pageEl = (e.target as Element).closest<HTMLElement>(".page[data-page]");
    if (drafting || drawing || !pageEl || (e.target as Element).closest(".selcard, .objui") || marking.current) return;
    const i = Number(pageEl.dataset.page), p = ptAt(pageEl, i, e), key = baseKey(keyOf(i)), mine = ++token.current;
    if (objects.onDouble(i, p)) { setSel(null); return; }
    void textOf(i).then((l) => { const w = wordAt(l, p); if (w && mine === token.current) setSel({ pages: [{ page: i, key, s: w }], release: i, ready: true, dragging: false }); }).catch(() => {});
  };
  const canCopy = !!sel?.ready && sel.pages.some((p) => p.s.text); // metni bekleyen sayfa varken yarım metin kopyalanmaz
  const copySel = () => {
    if (!sel || !canCopy) return;
    if (sel.failed) { onNotice(t("error.internal")); return; } // okunamayan sayfa varken eksik metin kopyalanmaz
    navigator.clipboard.writeText(sel.pages.map((p) => p.s.text).join("\n").normalize("NFC")).then(() => onNotice(t("sel.copied"), { kind: "ok" }), () => onNotice(t("error.internal")));
  };
  const MARK_PAGE_LIMIT = 100; // her sayfa bir geri alma adımı: crates/core/src/edit.rs içindeki HISTORY_LIMIT ile aynı
  const markSel = async (markup: MarkupKind) => {
    if (!sel?.ready || marking.current || editLocked || book || doc.udf) return;
    const { pages } = sel, color = markup === "highlight" ? colorAt(HIGHLIGHT_RGB, selColor, mark.custom) : colorAt(LINE_COLORS, selColor, mark.custom);
    if (sel.failed) { onNotice(t("error.internal")); return; }
    if (pages.length > MARK_PAGE_LIMIT) { onNotice(t("sel.markLimit")); return; } // seçim kalır, kısaltılabilir
    marking.current = true;
    const done = trackEdit(doc.docId); // bütün sayfalar tek düzenleme sayılır: Kaydet/sekme kapatma hepsini bekler
    try {
      // Sayfa sırasıyla, her sayfa ayrı geri alma adımı; hata olursa kalan sayfalar seçili kalır, yeniden denenebilir.
      for (let n = 0; n < pages.length; n++) {
        const { page, s, key } = pages[n], rest = pages.slice(n + 1), now = live.current.keys[page];
        // Görünüm söküldü ya da sayfa değişti: eklenenler kalır. Uyarı yok, çünkü sayfa listesi altından değişti ve eklenen işaretler zaten görünür.
        if (!alive.current || !now || baseKey(now) !== key) break;
        const r = await withEdit(doc.docId, () => applyMark(doc.docId, page, { kind: "add", mark: { kind: "textMarkup", markup, quads: s.quads, color } }));
        setSel((cur) => (cur && rest.length ? { ...cur, pages: rest } : null));
        onMarkApplied?.(r);
        dropNotice(r);
      }
    } catch { onNotice(t("error.internal")); } finally { marking.current = false; done(); }
  };
  const ink = inkSpec(mark);
  // Sayfa listesi değişince (silme, sıralama, düzenleme) seçim bırakılır.
  useEffect(() => {
    setSel((s) => (s?.pages.some((p) => p.page >= doc.pageCount || baseKey(doc.keys[p.page]) !== p.key) ? null : s));
  }, [doc.keys, doc.pageCount]);
  const copyRef = useRef(copySel), blockedRef = useRef(blocked), objRef = useRef(objects);
  copyRef.current = copySel;
  blockedRef.current = blocked;
  objRef.current = objects;
  const hasText = useRef(false);
  hasText.current = canCopy;
  const anySel = !drafting && (sel !== null || objects.hasSelection);
  useEffect(() => {
    if (!anySel) return;
    // Yakalama aşaması: Esc seçim varken yalnız seçimi bırakır, tam ekran/ayarlar gibi üst dinleyicilere ulaşmaz.
    const key = (e: KeyboardEvent) => {
      // Odak görüntüleyicinin dışındaki bir alandaysa (arama kutusu, ad değiştirme, menü, panel, yazı alanı) tuş onundur.
      const a = document.activeElement;
      if (a?.closest(".k-pop")) return; // açık renk seçici / liste: Esc yalnız onu kapatır
      if (blockedRef.current || a instanceof HTMLInputElement || a instanceof HTMLTextAreaElement || (a && a !== document.body && a !== document.documentElement && !el.current?.contains(a) && !a.closest(".marktoolbar, .ann-stack"))) return;
      if (e.key === "Escape") { e.preventDefault(); e.stopImmediatePropagation(); token.current++; dragEnd.current?.(); setSel(null); objRef.current.clear(); }
      else if (objRef.current.onKey(e)) { e.preventDefault(); e.stopImmediatePropagation(); }
      else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "c" && hasText.current) { e.preventDefault(); copyRef.current(); }
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, [anySel]);

  // Sayfa tuşları (kitapta satır, tek sütunda sayfa): Shift+PageUp/Down sekme, Alt+←/→ geçmiş olduğundan değiştirici tuşlarda çalışmaz.
  const arrowsOff = useRef(false); // →/← başka bir işe aitken (çizim, taslak, alan, damga, seçim) bırakılır
  arrowsOff.current = drawing || drafting || fieldMode || !!stampTool || sel !== null || objects.hasSelection;
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      const tg = e.target, c = el.current, rs = rowsRef.current, l = live.current;
      const a = document.activeElement; // Esc kuralı gibi: odak panel/pencere/menüdeyse tuş onundur
      if (!c || e.defaultPrevented || rs.length === 0 || blockedRef.current || e.shiftKey || e.altKey || e.ctrlKey || e.metaKey) return;
      if (a && a !== document.body && a !== document.documentElement && !a.closest(".canvas, .rail, [data-nav-keys]")) return;
      if (tg instanceof Element && tg.closest('input, textarea, select, [contenteditable]:not([contenteditable="false"]), [role="menu"], [role="listbox"], .k-pop')) return;
      const arrow = e.key === "ArrowRight" || e.key === "ArrowLeft";
      if (arrow && (arrowsOff.current || l.contentW > l.areaW)) return; // yatay kaydırma varken ok tuşları yana kaydırır
      const next = e.key === "PageDown" || e.key === "ArrowRight", prev = e.key === "PageUp" || e.key === "ArrowLeft";
      const bx = boxesRef.current, top = c.scrollTop;
      let to: number;
      if (e.key === "Home") to = 0;
      else if (e.key === "End") to = rs.length - 1;
      else if (!next && !prev) return;
      else if (l.book) { // kitap: bulunulan satır pencerenin ortasından bulunur
        const cur = rs.findIndex((r) => r.includes(pageAtCenter(bx, top - topSpace.current, c.clientHeight)));
        to = cur + (next ? 1 : -1);
      } else if (next) { // tek sütun: pencerenin üstünden sonraki/önceki sayfa
        const k = rs.findIndex((r) => bx[r[0]].rowTop > top + 0.5);
        to = k < 0 ? rs.length - 1 : k;
      } else {
        let k = rs.length - 1;
        while (k > 0 && bx[rs[k][0]].rowTop >= top - 0.5) k--;
        to = k;
      }
      e.preventDefault();
      scrollTo(bx[rs[Math.min(rs.length - 1, Math.max(0, to))][0]].rowTop);
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, []);

  const shown = range.last < range.first ? [] : boxes.slice(from, to + 1);
  // Kart bir kez, bırakılan sayfada (orada seçili metin yoksa en yakın seçili sayfada) görünür.
  const cardAt = sel && sel.ready && !sel.dragging && sel.pages.length ? sel.pages.reduce((a, p) => (Math.abs(p.page - sel.release) < Math.abs(a.page - sel.release) ? p : a)) : null;
  const draftItems = draftOverlay?.drafts;
  const draftsByPage = useMemo(() => {
    const pages = new Map<number, DraftView[]>();
    for (const item of draftItems ?? NO_DRAFTS) {
      const drafts = pages.get(item.page);
      if (drafts) drafts.push(item);
      else pages.set(item.page, [item]);
    }
    return pages;
  }, [draftItems]);
  const bitmaps = shown.map((b) => cache.get(pageKey(doc.docId, renderKeyOf(b.index), b.scale)) ?? cache.get(pageKey(doc.docId, renderKeyOf(b.index), b.scale * COARSE_FACTOR)) ?? cache.getByPrefix(`${doc.docId}:${baseKey(keyOf(b.index))}:`) ?? null);
  // Yalnız bağlı (tuvali duran) sayfalar sayılır; ekrandan çıkan sayfanın tuvali gider.
  const nowDrawn = new Set<string>();
  shown.forEach((b, i) => { if (bitmaps[i] || drawn.current.has(pageKey(doc.docId, baseKey(keyOf(b.index)), 0))) nowDrawn.add(pageKey(doc.docId, baseKey(keyOf(b.index)), 0)); });
  drawn.current = nowDrawn;
  const marksByPage = new Map<number, HitMark[]>();
  hits.forEach((h, i) => {
    if (h.page < from || h.page > to) return;
    const l = marksByPage.get(h.page) ?? [];
    l.push({ rects: h.rects, cur: i === currentHit });
    marksByPage.set(h.page, l);
  });
  return (
    <div className="canvas" ref={el} onScroll={(e) => readScroll(e.currentTarget)}>
      <div className="area" ref={sentinel} />
      <div className="pages" style={{ height: totalHeight(boxes), width: contentW }} onPointerDown={onSelDown} onPointerMove={stampTool ? onGhost : undefined} onPointerLeave={stampTool ? () => setGhost(null) : undefined} onDoubleClick={onSelDouble}>
        <div className="zoomer" ref={pagesRef} style={preview ? { transform: `translate(${preview.tx}px, ${preview.ty}px) scale(${preview.s})` } : undefined} onTransitionEnd={(ev) => { if (ev.target === ev.currentTarget) endFlip(); }}>
        {shown.map((b, i) => <PageCanvas key={baseKey(keyOf(b.index))} current={(book ? b.rowTop === boxes[currentPage]?.rowTop : b.index === currentPage) && !editText} box={b} left={pageLeft(b, contentW, dpr)} bitmap={bitmaps[i]} size={doc.pages[b.index]} marks={marksByPage.get(b.index) ?? NO_MARKS} links={links.current.get(baseKey(keyOf(b.index))) ?? NO_LINKS} onLink={mark.open || editText ? NOOP : onLink} onHoverLink={onHoverLink} selQuads={sel?.pages.find((p) => p.page === b.index)?.s.quads}>
          {cardAt?.page === b.index && (() => {
            const bb = selectionBox(cardAt.s.quads), k = b.width / doc.pages[b.index].widthPt;
            return <SelectionCard custom={mark.custom} onCustom={onCustomColor} anchor={{ left: bb.x0 * k, top: bb.y0 * k, bottom: bb.y1 * k, pageW: b.width, pageH: b.height }} color={selColor} onColor={setSelColor} onCopy={copySel} onMark={(m) => void markSel(m)} copyOnly={book || !!doc.udf} />;
          })()}
          {drawing && <MarkLayer tool={mark.tool} docId={doc.docId} index={b.index} size={doc.pages[b.index]} k={b.width / doc.pages[b.index].widthPt} ink={ink} pageKey={keyOf(b.index)} bitmap={bitmaps[i]} onOp={(op) => applyOp(b.index, op).then((r) => !!r)} onPlace={(tool, p) => objects.place(b.index, tool, p)} stamp={stamp && mark.tool === "signature" ? stamp : null} onStamp={(p) => void stampAt(b.index, p)} />}
          {fieldMode && <FieldLayer locked={fieldsLocked} store={fieldStore} docId={doc.docId} index={b.index} size={doc.pages[b.index]} k={b.width / doc.pages[b.index].widthPt} pageKey={keyOf(b.index)} focusReq={fieldNav} onFocusDone={() => setFieldNav(null)} onNav={goFieldPage} onApplied={fieldApplied} onSkipped={() => onFieldsSkipped?.()} onError={(m) => (onError ?? onNotice)(m)} />}
          {draftOverlay && <DraftLayer index={b.index} size={doc.pages[b.index]} k={b.width / doc.pages[b.index].widthPt}
            state={draftOverlay.state} drafts={draftsByPage.get(b.index) ?? NO_DRAFTS}
            selected={draftOverlay.selected?.page === b.index ? draftOverlay.selected.id : undefined}
            locked={draftOverlay.locked || preview !== null} zooming={zoomBusy}
            cancelRef={draftOverlay.cancelRef} readText={() => textOf(b.index, false)}
            onSelect={draftOverlay.onSelect} onOp={draftOverlay.onOp} />}
          {correctionCache && <Suspense fallback={null}>
            <EditTextLayer key={keyOf(b.index)} docId={doc.docId} index={b.index} pageKey={keyOf(b.index)}
              size={doc.pages[b.index]} k={b.width / doc.pages[b.index].widthPt} current={b.index === currentPage}
              locked={fieldsLocked || blocked || preview !== null || !bitmaps[i]} cache={correctionCache} toolbarSlot={ctxSlot}
              activeEditor={activeCorrection} nextCorrection={nextCorrection} cancelSwitch={cancelSwitch}
              onSwitch={setNextCorrection}
              onEmptyHit={() => setEditPulse((n) => n + 1)} onEditorChange={lineEditorChange}
              onNotice={onNotice} onApplied={(r) => { onMarkApplied?.(r); dropNotice(r); }} />
          </Suspense>}
          {stampTool && !zoomBusy() && !fieldsLocked && ghost?.page === b.index && <StampGhost tool={stampTool} at={ghost.p} page={doc.pages[b.index]} k={b.width / doc.pages[b.index].widthPt} />}
          {objects.render(b.index, b.width, b.height)}
        </PageCanvas>)}
        </div>
      </div>
      {ctxSlot && objects.ctx && createPortal(objects.ctx, ctxSlot)}
      {ctxSlot && editText && lineEditors === 0 && createPortal(
        <div className={`edit-status glass${editPulse ? " is-highlighted" : ""}`} role="toolbar" aria-label={t("tools.editText")}>
          {editPulse !== 0 && <span key={editPulse} className="edit-status-pulse" aria-hidden="true"
            style={{ animationDuration: `${EDIT_STATUS_PULSE_MS}ms` }} />}
          <Icon name="editText" className="edit-status-ic" />
          <span className="edit-status-name">{t("tools.editText")}</span>
          <span className="edit-status-dot" aria-hidden="true" />
          <span className="edit-status-hint">{t("editText.pickLine")}</span>
          <span className="sr-only" role="status" aria-live="polite" aria-atomic="true" aria-relevant="additions">
            {editPulse !== 0 && <span key={editPulse}>{t("editText.pickLine")}</span>}
          </span>
          <button type="button" className="edit-status-x" onClick={onCloseEditText}
            aria-label={t("editText.close")} title={t("editText.close")}><Icon name="x" /></button>
        </div>, ctxSlot)}
      {stageSlot && createPortal(<div className="k-pop sig-stage-pill" role="status"><Icon name={stampTool ? { check: "checkMark", cross: "crossMark", date: "calendar" }[stampTool] as IconName : "signature"} /><span>{t("sig.placeHint")}</span></div>, stageSlot)}
      {sigOpen && createPortal(<SignatureDialog onPlace={(p) => void placePick(p)} onClose={() => { setSigOpen(false); L.current.onToolDone?.(); }} onError={(m) => L.current.fail(m)} />, document.querySelector(".app") ?? document.body)}
    </div>
  );
}
