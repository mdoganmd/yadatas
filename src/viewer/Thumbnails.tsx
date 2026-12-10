import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { type DocInfo, type PageBitmap, renderPage } from "../api/core";
import { t } from "../i18n";
import { LruCache, pageKey } from "./cache";
import { visibleRange } from "./layout";
import { epochOf } from "./editEpoch";
import { limiter, THUMB_INFLIGHT } from "./queue";
import { clampThumbsWidth, layoutThumbs, THUMB_CACHE_BYTES, THUMB_GENERATION, THUMBS_W_DEFAULT, thumbScale, thumbWidth } from "./thumbs";

const SCROLL_MARGIN_PX = 8; // etkin küçük resim kenara yapışmasın

function Mini({ bitmap, width, height }: { bitmap: PageBitmap | null; width: number; height: number }) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const c = ref.current, ctx = c?.getContext("2d");
    if (!bitmap || !c || !ctx) return; // jsdom: tuval yok
    c.width = bitmap.width;
    c.height = bitmap.height;
    ctx.putImageData(bitmap.data, 0, 0);
  }, [bitmap]);
  return <canvas ref={ref} className="mini" style={{ width, height }} />;
}

interface Props { doc: DocInfo; page: number; hitPages: ReadonlySet<number>; onGoToPage(n: number): void; open?: boolean; ready?: boolean; width?: number; onResize?(w: number): void; onResizeEnd?(w: number | null): void }

export function Thumbnails({ doc, page, hitPages, onGoToPage, open = true, ready = true, width = THUMBS_W_DEFAULT, onResize, onResizeEnd }: Props) {
  const tw = thumbWidth(width); // yerleşim canlı genişlikle
  const [rw, setRw] = useState(width); // istekler yalnız onaylanan genişlikte; sürüklerken tuval CSS ile esner
  const rtw = thumbWidth(rw);
  const [hov, setHov] = useState(false);
  const drag = useRef<{ x: number; w: number; last: number } | null>(null);
  const el = useRef<HTMLElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportH, setViewportH] = useState(0);
  const [, setVersion] = useState(0);
  // Etki yeniden başlasa da (hızlı kaydırma) eski turun uçuştaki istekleri sınıra sayılır.
  const run = useMemo(() => limiter(THUMB_INFLIGHT), []);
  const cache = useMemo(() => new LruCache<PageBitmap>(THUMB_CACHE_BYTES), [doc.docId]);
  const liveKeys = useRef(doc.renderKeys);
  liveKeys.current = doc.renderKeys;
  const boxes = useMemo(() => layoutThumbs(doc.pages, tw), [doc, tw]);
  const dpr = window.devicePixelRatio || 1;
  const range = visibleRange(boxes, scrollTop, viewportH);
  const from = Math.max(0, range.first - 2), to = Math.min(doc.pageCount - 1, range.last + 2);
  const shown = range.last < range.first ? [] : boxes.slice(from, to + 1);

  useLayoutEffect(() => {
    const e = el.current;
    if (!e) return;
    const measure = () => setViewportH(e.clientHeight);
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(e);
    return () => ro.disconnect();
  }, []);

  // Sanallaştırma yüzünden scrollIntoView olmaz (öğe bağlı değilse yoktur): kaydırma kutudan hesaplanır, yalnız görünmüyorsa.
  useLayoutEffect(() => {
    const e = el.current, b = boxes[page - 1];
    if (!e || !b || !open) return;
    const h = e.clientHeight;
    let top = e.scrollTop;
    if (b.top < top) top = b.top - SCROLL_MARGIN_PX;
    else if (b.top + b.height > top + h) top = b.top + b.height - h + SCROLL_MARGIN_PX;
    if (top !== e.scrollTop) { e.scrollTop = Math.max(0, top); setScrollTop(e.scrollTop); }
  }, [page, open, boxes]);

  // Görünen küçük resimler sırayla, en çok THUMB_INFLIGHT tanesi aynı anda; kaydırınca bekleyen tur durur. Kapalı panel ve ana görünümün ilk çizimini bekleyen panel istek yapmaz (ilk sayfayla yarışmasın).
  useEffect(() => {
    if (!open || !ready || viewportH === 0 || shown.length === 0) return;
    let stop = false;
    void run(shown, async (b) => {
      const p = doc.pages[b.index], s = thumbScale(p, dpr, rtw), pageK = doc.renderKeys[b.index], key = pageKey(doc.docId, pageK, s);
      if (cache.has(key)) return;
      const epoch = epochOf(doc.docId);
      try {
        const bmp = await renderPage(doc.docId, b.index, s, THUMB_GENERATION, false, true);
        if (epochOf(doc.docId) !== epoch || liveKeys.current[b.index] !== pageK) return; // sayfa düzenlendi: o sıradaki içerik değişti, görüntü atılır
        cache.set(key, bmp, bmp.width * bmp.height * 4);
        if (stop) return;
        setVersion((v) => v + 1);
      } catch { /* küçük resmin yeri beyaz kalır */ }
    }, () => stop);
    return () => { stop = true; };
  }, [doc, cache, run, dpr, rtw, open, ready, viewportH, from, to]);

  const total = boxes.length ? boxes[boxes.length - 1].top + boxes[boxes.length - 1].height : 0;
  useEffect(() => { if (!drag.current) setRw(width); }, [width]);
  const onDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    drag.current = { x: e.clientX, w: width, last: width };
  };
  const onMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d) return;
    d.last = clampThumbsWidth(d.w + d.x - e.clientX); // panel sağda: sola çekmek genişletir
    onResize?.(d.last);
  };
  const onUp = (e: React.PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    drag.current = null;
    e.currentTarget.releasePointerCapture?.(e.pointerId);
    if (d && d.last !== d.w) { setRw(d.last); onResizeEnd?.(d.last); } // tıklama kaydetmez
  };
  return (<>
    <aside ref={el} className={`thumbs-panel glass${open ? " open" : ""}`} aria-label={t("rail.thumbs")} aria-hidden={!open} onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}>
      <div className="thumbs" style={{ height: total }}>
        {shown.map((b) => {
          const n = b.index + 1, hit = hitPages.has(b.index), cur = n === page;
          const p = doc.pages[b.index];
          return (
            <button key={doc.pageUids?.[b.index] ?? doc.keys[b.index]} type="button" className={`th${cur ? " on" : ""}`} style={{ top: b.top, height: b.height }} draggable={false} onDragStart={(e) => e.preventDefault()}
              aria-label={t(hit ? "thumbs.pageWithHits" : "thumbs.page", { n })} aria-current={cur ? "page" : undefined} tabIndex={open ? 0 : -1} onClick={() => onGoToPage(n)}>
              <Mini bitmap={cache.get(pageKey(doc.docId, doc.renderKeys[b.index], thumbScale(p, dpr, rtw))) ?? null} width={tw} height={(tw * p.heightPt) / p.widthPt} />
              <span className="tn">{n}</span>
              {hit && <i className="mk" aria-hidden="true" />}
            </button>
          );
        })}
      </div>
    </aside>
    {open && <div className={`te${hov || drag.current ? " hov" : ""}`} aria-hidden="true" onPointerEnter={() => setHov(true)} onPointerLeave={() => setHov(false)}
      onPointerDown={onDown} onPointerMove={onMove} onPointerUp={onUp} onPointerCancel={onUp} onDoubleClick={() => onResizeEnd?.(null)} />}
  </>);
}
