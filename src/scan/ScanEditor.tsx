import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { scanPreview, scanSource } from "../api/core";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import { fullQuad, quadValid, type ScanPage, type ScanQuad } from "./scanState";

export type ScanView = "corners" | "result";
export const PREVIEW_DELAY_MS = 100;
/** Büyüteç ölçüleri tokens.css'ten okunur (JS'te ikinci kopya yok). */
const cssPx = (name: string) => parseFloat(getComputedStyle(document.documentElement).getPropertyValue(name)) || 0;
const FALLBACK = { w: 440, h: 330 }; // ölçüm yoksa (yerleşimsiz ortam)
const IMG = (color: string) => (color === "bw" ? "image/png" : "image/jpeg");

/** Tam piksel kutu: ölçek kesirli olsa da kutu tam sayıya yuvarlanır. */
export const fitBox = (availW: number, availH: number, w: number, h: number) => {
  const s = Math.min(availW / w, availH / h);
  return { w: Math.max(1, Math.floor(w * s)), h: Math.max(1, Math.floor(h * s)) };
};

/** Bayt dizisinden blob adresi; yeni adres gelince ya da bileşen kalkınca eskisi bırakılır. */
function useBlobUrl() {
  const [url, setUrl] = useState<string | null>(null);
  const last = useRef<string | null>(null);
  const set = (u: string | null) => { if (last.current) URL.revokeObjectURL(last.current); last.current = u; setUrl(u); };
  useEffect(() => () => { if (last.current) URL.revokeObjectURL(last.current); }, []);
  return [url, set] as const;
}
export const blobUrl = (buf: ArrayBuffer, mime: string) => URL.createObjectURL(new Blob([buf], { type: mime }));

interface Props {
  page: ScanPage;
  view: ScanView;
  onView(v: ScanView): void;
  onQuad(key: number, quad: ScanQuad, tag?: string): void;
  onSeal(): void;
  onError(e: unknown): void;
}

export function ScanEditor({ page, view, onView, onQuad, onSeal, onError }: Props) {
  const stage = useRef<HTMLDivElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const [avail, setAvail] = useState(FALLBACK);
  useLayoutEffect(() => {
    const el = stage.current;
    if (!el) return;
    const measure = () => { if (el.clientWidth > 0 && el.clientHeight > 0) setAvail((a) => (a.w === el.clientWidth && a.h === el.clientHeight ? a : { w: el.clientWidth, h: el.clientHeight })); };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const [source, setSource] = useBlobUrl();
  const [preview, setPreview] = useBlobUrl();
  const [dims, setDims] = useState<{ url: string; w: number; h: number } | null>(null); // son yüklenen önizlemenin ölçüsü

  // Çalışma kopyası yalnız seçili sayfa değişince alınır (Köşeler↔Sonuç geçişi yeniden almaz).
  useEffect(() => {
    let stale = false;
    setSource(null);
    scanSource(page.id).then((b) => { if (!stale) setSource(blobUrl(b, "image/jpeg")); }).catch((e) => { if (!stale) onError(e); });
    return () => { stale = true; };
  }, [page.id]); // eslint-disable-line react-hooks/exhaustive-deps

  // Sonuç görünümü: ≈100 ms gecikmeli; eski isteğin yanıtı yeni durumu ezmez (istek sırası).
  const seq = useRef(0);
  const dpr = typeof window !== "undefined" ? window.devicePixelRatio || 1 : 1;
  const maxEdge = Math.max(avail.w, avail.h) * dpr;
  const sig = JSON.stringify([page.id, page.quad, page.adjust]);
  useEffect(() => {
    if (view !== "result") return;
    const mine = ++seq.current;
    const h = setTimeout(() => {
      scanPreview(page.id, page.quad, page.adjust, maxEdge).then((b) => {
        if (mine !== seq.current) return;
        setPreview(blobUrl(b, IMG(page.adjust.color)));
      }).catch(() => {});
    }, PREVIEW_DELAY_MS);
    return () => { clearTimeout(h); seq.current++; };
  }, [view, sig, maxEdge]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { setPreview(null); setDims(null); }, [page.key]); // eslint-disable-line react-hooks/exhaustive-deps -- önceki sayfanın görüntüsü kalmaz; seq'e dokunmaz: yeni sayfanın isteği aynı işlemede kuruldu, eski yanıtı yukarıdaki temizlik zaten eler
  useEffect(() => { if (view === "corners") { seq.current++; setPreview(null); } }, [view]); // eslint-disable-line react-hooks/exhaustive-deps

  const [live, setLive] = useState<{ i: number; quad: ScanQuad } | null>(null);
  const shown = live?.quad ?? page.quad;
  const photo = fitBox(avail.w, avail.h, page.w, page.h);
  const sx = photo.w / page.w, sy = photo.h / page.h;
  const shownBox = view === "corners" ? photo : dims ? fitBox(avail.w, avail.h, dims.w, dims.h) : null;
  const place = (b: { w: number; h: number }) => ({ width: b.w, height: b.h, left: Math.floor((avail.w - b.w) / 2), top: Math.floor((avail.h - b.h) / 2) });

  const clamp = (v: number, max: number) => Math.min(Math.max(v, 0), max);
  const replace = (i: number, x: number, y: number): ScanQuad => page.quad.map((p, j) => (j === i ? [clamp(x, page.w), clamp(y, page.h)] : p)) as ScanQuad;
  const dragStop = useRef<(() => void) | null>(null);
  const cancelDrag = () => { dragStop.current?.(); };
  // Sayfa ya da köşe dışarıdan değişince (geri al, sayfa seçimi) ve kalkarken sürükleme kapanır; eski kapanış onQuad çağırmaz.
  useEffect(() => cancelDrag, [page.key, page.quad]); // eslint-disable-line react-hooks/exhaustive-deps
  const startDrag = (i: number, e: React.PointerEvent) => {
    if (e.button !== 0) return;
    cancelDrag();
    e.preventDefault();
    const r = box.current?.getBoundingClientRect() ?? { left: 0, top: 0 };
    const [hx, hy] = page.quad[i];
    const offX = e.clientX - r.left - hx * sx, offY = e.clientY - r.top - hy * sy; // tutamağı kavrayış ofseti: sıçrama olmaz
    let cur: ScanQuad = page.quad;
    const move = (ev: PointerEvent) => {
      cur = replace(i, (ev.clientX - r.left - offX) / sx, (ev.clientY - r.top - offY) / sy);
      setLive({ i, quad: cur });
    };
    const end = () => {
      document.removeEventListener("pointermove", move); document.removeEventListener("pointerup", up); document.removeEventListener("pointercancel", cancel);
      window.removeEventListener("keydown", esc, true);
      dragStop.current = null;
      setLive(null);
    };
    const up = () => {
      end();
      if (cur !== page.quad && quadValid(cur, page.w, page.h)) onQuad(page.key, cur); // geçersizse son geçerli konumda kalır
    };
    const cancel = () => end();
    const esc = (ev: KeyboardEvent) => { if (ev.key === "Escape") { ev.stopPropagation(); ev.preventDefault(); end(); } }; // yalnız sürüklemeyi bırakır, sayfayı kapatmaz
    dragStop.current = cancel;
    document.addEventListener("pointermove", move); document.addEventListener("pointerup", up); document.addEventListener("pointercancel", cancel);
    window.addEventListener("keydown", esc, true);
    setLive({ i, quad: page.quad });
  };
  const arrow = (i: number, e: React.KeyboardEvent) => {
    const d = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
    if (!d) return;
    e.preventDefault();
    const step = e.shiftKey ? 10 : 1; // ekran pikseli; görüntü pikseline çevrilir
    const [x, y] = page.quad[i];
    const next = replace(i, x + (d[0] * step) / sx, y + (d[1] * step) / sy);
    if (quadValid(next, page.w, page.h)) onQuad(page.key, next, `quad:${page.key}:${i}`);
  };

  const cornerNames = [0, 1, 2, 3].map((i) => `${t("scan.corners")} ${i + 1}`);
  const viewName = useId();
  const pts = (q: ScanQuad) => q.map(([x, y]) => `${Math.round(x * sx)},${Math.round(y * sy)}`).join(" ");
  const loupe = live && source ? (() => {
    const size = cssPx("--sc-loupe"), gap = cssPx("--sc-loupe-gap"), edge = cssPx("--sc-loupe-edge"), zoom = cssPx("--sc-loupe-zoom"), inner = size - 2 * cssPx("--sc-loupe-bw");
    const [hx, hy] = live.quad[live.i].map((v, k) => Math.round(v * (k ? sy : sx)));
    const left = hx > photo.w / 2 ? hx - size - gap : hx + gap;
    const top = hy - size - gap < edge ? hy + gap : hy - size - gap;
    const fit = (v: number, box: number) => Math.min(Math.max(v, 0), Math.max(0, box - size - edge)); // fotoğraf kutusunun içinde kalır
    return {
      left: fit(left, photo.w), top: fit(top, photo.h),
      backgroundImage: `url(${source})`, backgroundSize: `${photo.w * zoom}px ${photo.h * zoom}px`,
      backgroundPosition: `${Math.round(inner / 2 - hx * zoom)}px ${Math.round(inner / 2 - hy * zoom)}px`,
    };
  })() : null;

  return <div className="sc-editor">
    <div className="sc-ed-top">
      <div className="dlg-choice" role="radiogroup" aria-label={t("scan.title")}>
        {(["corners", "result"] as const).map((v) => <label key={v}>
          <input type="radio" name={viewName} checked={view === v} onChange={() => onView(v)} />{t(v === "corners" ? "scan.corners" : "scan.result")}
        </label>)}
      </div>
    </div>
    <div className="sc-stage"><div className="sc-stage-in" ref={stage}>
      {view === "corners" ? (
        <div className="sc-box" ref={box} style={place(photo)}>
          {source && <img src={source} alt={t("scan.corners")} draggable={false} />}
          <svg className="sc-outline" viewBox={`0 0 ${photo.w} ${photo.h}`} aria-hidden="true">
            <path className="sc-dim" d={`M0 0H${photo.w}V${photo.h}H0ZM${shown.map(([x, y], i) => `${i ? "L" : ""}${Math.round(x * sx)} ${Math.round(y * sy)}`).join("")}Z`} />
            <polygon className="sc-quad" points={pts(shown)} />
          </svg>
          {shown.map(([x, y], i) => (
            <button key={i} type="button" className={`sc-handle${live?.i === i ? " is-active" : ""}`} aria-label={cornerNames[i]} title={cornerNames[i]}
              style={{ left: Math.round(x * sx), top: Math.round(y * sy) }}
              onPointerDown={(e) => startDrag(i, e)} onKeyDown={(e) => arrow(i, e)} onKeyUp={onSeal} onBlur={onSeal} />
          ))}
          {loupe && <div className="sc-loupe" style={loupe} aria-hidden="true"><span className="sc-cross" /></div>}
        </div>
      ) : (
        <div className={`sc-box${shownBox ? " is-page" : ""}`} style={place(shownBox ?? photo)}>
          {preview && <img src={preview} alt={t("scan.result")} draggable={false} style={dims?.url === preview ? undefined : { visibility: "hidden" }}
            onLoad={(e) => setDims({ url: preview, w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })} />}
        </div>
      )}
    </div></div>
    <div className="sc-ed-bottom">
      <button type="button" className="btn sec" disabled={!page.autoQuad} onClick={() => page.autoQuad && onQuad(page.key, page.autoQuad)}><Icon name="autoCorners" />{t("scan.autoCorners")}</button>
      <button type="button" className="btn sec" onClick={() => onQuad(page.key, fullQuad(page.w, page.h))}><Icon name="fullPhoto" />{t("scan.fullPhoto")}</button>
    </div>
  </div>;
}
