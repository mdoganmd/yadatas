import { open } from "@tauri-apps/plugin-dialog";
import { useEffect, useRef, useState } from "react";
import { CoreError, deleteSignature, imagePreview, listSignatures, renameSignature, type Rgb, type SavedSignature } from "../api/core";
import { t, type MessageKey } from "../i18n";
import { Icon, type IconName } from "../icons/Icon";
import { type Crop, clampView, cropOf, fitInk, frameBox, type Geo, inkBox, MAX_ZOOM, minZoom, scaleOf, type View } from "./cropFit";
import { SigLabel } from "./SigName";
import { usePopFocus } from "./popFocus";

export const SIGNATURE_LIMIT = 3; // saklanabilen en çok imza (K)
type Tab = "draw" | "image" | "saved";
interface Pt { x: number; y: number }
// İmza mürekkebi (K): siyah ya da mavi. PNG'ye yazılan renk bunlardır, temadan etkilenmez.
const INKS: { token: string; label: MessageKey }[] = [{ token: "--sig-ink-black", label: "sig.black" }, { token: "--sig-ink-blue", label: "sig.blue" }];
// Tuval ve PNG somut renk ister: renk tokens.css'ten (#rrggbb) okunur.
const inkRgb = (token: string): Rgb => {
  const h = getComputedStyle(document.documentElement).getPropertyValue(token).trim().replace("#", "");
  return [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16)) as Rgb;
};
const TABS: [Tab, IconName, MessageKey][] = [["draw", "pen", "sig.draw"], ["image", "image", "sig.image"], ["saved", "signature", "sig.saved"]];
const STROKE_PX = 2.5, EXPORT_SCALE = 2, EXPORT_PAD_PX = 6;
const FOCUSABLE = 'button:not(:disabled), input:not(:disabled)';

export type SigPick =
  | { kind: "draw"; png: string; keep: boolean }
  | { kind: "file"; path: string; preview: string; keep: boolean; crop?: Crop }
  | { kind: "saved"; png: string };

export const imageErrorText = (e: unknown) =>
  e instanceof CoreError && e.code === "image_too_large" ? t("img.tooLarge") : e instanceof CoreError && e.code === "image_invalid" ? t("img.invalid") : t("error.internal");

const rgb = (c: Rgb) => `rgb(${c.join(",")})`;
const pathOf = (s: Pt[]) => `M${s[0].x} ${s[0].y}` + (s.length === 1 ? `L${s[0].x} ${s[0].y}` : s.slice(1).map((p) => `L${p.x} ${p.y}`).join(""));

/** Çizilen çizgiler, çizimin sınırına kırpılmış saydam zeminli PNG olur (base64, önek yok); tuval yoksa null. */
export function strokesToPng(strokes: Pt[][], ink: Rgb): string | null {
  const pts = strokes.flat();
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (const p of pts) { x0 = Math.min(x0, p.x); y0 = Math.min(y0, p.y); x1 = Math.max(x1, p.x); y1 = Math.max(y1, p.y); }
  const pad = EXPORT_PAD_PX + STROKE_PX;
  x0 -= pad; y0 -= pad; x1 += pad; y1 += pad;
  const c = document.createElement("canvas");
  c.width = Math.ceil((x1 - x0) * EXPORT_SCALE);
  c.height = Math.ceil((y1 - y0) * EXPORT_SCALE);
  const g = c.getContext("2d");
  if (!g) return null;
  g.scale(EXPORT_SCALE, EXPORT_SCALE);
  g.translate(-x0, -y0);
  g.strokeStyle = rgb(ink);
  g.lineWidth = STROKE_PX;
  g.lineCap = "round";
  g.lineJoin = "round";
  for (const s of strokes) {
    g.beginPath();
    g.moveTo(s[0].x, s[0].y);
    if (s.length === 1) g.lineTo(s[0].x, s[0].y);
    for (const p of s.slice(1)) g.lineTo(p.x, p.y);
    g.stroke();
  }
  return c.toDataURL("image/png").split(",")[1] ?? null;
}

interface Props { onPlace(p: SigPick): void; onClose(): void; onError(message: string): void }

// İmza penceresi (K: imza.html Seçenek C + Seçenek B'den Kapat düğmesi ve siyah/mavi mürekkep).
export function SignatureDialog({ onPlace, onClose, onError }: Props) {
  const box = useRef<HTMLDivElement>(null), pad = useRef<HTMLDivElement>(null), drawing = useRef(false);
  usePopFocus(box, ".sig-side-tab");
  const [tab, setTab] = useState<Tab>("draw");
  const [ink, setInk] = useState(0);
  const [strokes, setStrokes] = useState<Pt[][]>([]);
  const [file, setFile] = useState<{ path: string; preview: string; n: number } | null>(null);
  // Görsel sekmesi: sabit imza çerçevesi; görünüm null ise tüm görsel yerleşir.
  const stage = useRef<HTMLDivElement>(null), frameEl = useRef<HTMLDivElement>(null), photo = useRef<HTMLImageElement>(null);
  const [geo, setGeo] = useState<Geo | null>(null);
  const [view, setView] = useState<View | null>(null);
  const inkRef = useRef<ReturnType<typeof inkBox>>(null);
  const [saved, setSaved] = useState<SavedSignature[] | null>(null);
  const [listErr, setListErr] = useState(false); // liste okunamadı: "boş" değil hata gösterilir
  const [ask, setAsk] = useState<string | null>(null);
  const [sel, setSel] = useState<string | null>(null);
  const [keep, setKeep] = useState(false);
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    // Yakalama aşamasında: Esc yalnız pencereyi kapatır, altındaki işaretleme çubuğuna ulaşmaz.
    const key = (e: KeyboardEvent) => { if (e.key === "Escape" && !(e.target as Element | null)?.closest?.("[data-sig-edit]")) { e.preventDefault(); e.stopImmediatePropagation(); close.current(); } };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, []);
  useEffect(() => { listSignatures().then(setSaved, () => { setSaved([]); setListErr(true); }); }, []);

  const full = saved !== null && saved.length >= SIGNATURE_LIMIT;
  const pt = (e: { clientX: number; clientY: number }): Pt => { const r = pad.current!.getBoundingClientRect(); return { x: e.clientX - r.left, y: e.clientY - r.top }; };
  const down = (e: React.PointerEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    pad.current?.setPointerCapture?.(e.pointerId);
    drawing.current = true;
    const p = pt(e);
    setStrokes((s) => [...s, [p]]);
  };
  const move = (e: React.PointerEvent) => {
    if (!drawing.current) return;
    const p = pt(e);
    setStrokes((s) => s.map((x, i) => (i === s.length - 1 ? [...x, p] : x)));
  };
  const pick = async () => {
    try {
      const path = await open({ multiple: false, filters: [{ name: t("sig.image"), extensions: ["png", "jpg", "jpeg"] }] });
      if (typeof path === "string") { const preview = await imagePreview(path); setGeo(null); setView(null); inkRef.current = null; setFile((f) => ({ path, preview, n: (f?.n ?? 0) + 1 })); }
    } catch (e) { onError(imageErrorText(e)); }
  };
  // Silince odak gövdeye düşmesin: sonraki (yoksa önceki) satırın çöp düğmesine, liste boşsa Çiz sekmesine gider.
  const refocus = useRef<string | null>(null);
  useEffect(() => {
    if (refocus.current === null) return;
    const id = refocus.current;
    refocus.current = null;
    (box.current?.querySelector<HTMLElement>(`[data-sig="${id}"] .ib`) ?? box.current?.querySelector<HTMLElement>(".sig-side-tab.on"))?.focus();
  }, [saved]);
  const remove = (id: string) => {
    setAsk(null);
    const at = saved?.findIndex((x) => x.id === id) ?? -1;
    deleteSignature(id).then(() => { refocus.current = (saved?.[at + 1] ?? saved?.[at - 1])?.id ?? ""; setSaved((l) => l && l.filter((x) => x.id !== id)); setSel((s) => (s === id ? null : s)); }, () => onError(t("error.internal")));
  };
  const rename = (id: string, name: string) => {
    renameSignature(id, name).then(() => setSaved((l) => l && l.map((x) => (x.id === id ? { ...x, name } : x))), () => onError(t("error.internal")));
  };
  const chosen = saved?.find((x) => x.id === sel);
  const ready = tab === "draw" ? strokes.length > 0 : tab === "image" ? file !== null : !!chosen?.pngBase64;
  // Önizleme yüklenince: ölçüler alınır, mürekkep bulunur, çerçeveye sığdırılır (bulunamazsa tüm görsel).
  const loaded = (e: React.SyntheticEvent<HTMLImageElement>) => {
    const img = e.currentTarget, imgW = img.naturalWidth, imgH = img.naturalHeight, st = stage.current, fr = frameEl.current;
    if (!imgW || !imgH) return;
    const g: Geo = { imgW, imgH, stageW: st?.clientWidth || 390, stageH: st?.clientHeight || 180, frameW: fr?.offsetWidth || 280, frameH: fr?.offsetHeight || 112 };
    setGeo(g);
    try {
      const c = document.createElement("canvas");
      c.width = imgW; c.height = imgH;
      const cx = c.getContext("2d", { willReadFrequently: true });
      if (!cx) throw new Error("no canvas");
      cx.fillStyle = "#fff"; cx.fillRect(0, 0, imgW, imgH); cx.drawImage(img, 0, 0);
      inkRef.current = inkBox(cx.getImageData(0, 0, imgW, imgH).data, imgW, imgH);
    } catch { inkRef.current = null; }
    setView(inkRef.current ? fitInk(inkRef.current, g) : null);
  };
  const auto = () => { if (geo && inkRef.current) setView(fitInk(inkRef.current, geo)); };
  const zoomTo = (z: number) => { if (geo) setView((v) => clampView({ cx: v?.cx ?? geo.imgW / 2, cy: v?.cy ?? geo.imgH / 2, zoom: z }, geo)); };
  const drag = useRef<{ x: number; y: number; v: View } | null>(null);
  const panDown = (e: React.PointerEvent) => {
    if (e.button !== 0 || !geo) return;
    e.preventDefault();
    stage.current?.setPointerCapture?.(e.pointerId);
    drag.current = { x: e.clientX, y: e.clientY, v: view ?? { cx: geo.imgW / 2, cy: geo.imgH / 2, zoom: 1 } };
  };
  const panMove = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d || !geo) return;
    const s = scaleOf(geo, d.v);
    setView(clampView({ ...d.v, cx: d.v.cx - (e.clientX - d.x) / s, cy: d.v.cy - (e.clientY - d.y) / s }, geo));
  };
  // Çerçevenin içindeki alan: önizleme kutusu kaynak görsele oranlı kırpmaya, imleçteki önizleme de kırpılmış hale çevrilir.
  const framed = () => {
    if (!geo || !view) return { crop: undefined, preview: file?.preview ?? "" };
    const b = frameBox(view, geo), crop = cropOf(b, geo.imgW, geo.imgH) ?? undefined;
    let preview = file?.preview ?? "";
    try {
      const c = document.createElement("canvas");
      c.width = Math.max(1, Math.round(b.x1 - b.x0)); c.height = Math.max(1, Math.round(b.y1 - b.y0));
      c.getContext("2d")!.drawImage(photo.current!, b.x0, b.y0, b.x1 - b.x0, b.y1 - b.y0, 0, 0, c.width, c.height);
      preview = c.toDataURL("image/png").split(",")[1] ?? preview;
    } catch { /* kırpılmış önizleme çizilemezse tüm önizleme imleçte görünür; yerleşen yine kırpılmıştır */ }
    return { crop, preview };
  };
  const zmin = geo ? minZoom(geo) : 1, zoomOf = (pct: number) => zmin * (MAX_ZOOM / zmin) ** (pct / 100);
  const zoomPct = Math.round(Math.log((view?.zoom ?? 1) / zmin) / Math.log(MAX_ZOOM / zmin) * 100);
  const place = () => {
    const k = keep && !full;
    if (tab === "draw") {
      const png = strokesToPng(strokes, inkRgb(INKS[ink].token));
      if (png) onPlace({ kind: "draw", png, keep: k }); else onError(t("error.internal"));
    } else if (tab === "image" && file) { const f = framed(); onPlace({ kind: "file", path: file.path, preview: f.preview, keep: k, ...(f.crop ? { crop: f.crop } : {}) }); }
    else if (chosen?.pngBase64) onPlace({ kind: "saved", png: chosen.pngBase64 });
  };
  const trap = (e: React.KeyboardEvent) => {
    if (e.key !== "Tab") return;
    const items = [...e.currentTarget.querySelectorAll<HTMLElement>(FOCUSABLE)], first = items[0], last = items[items.length - 1], at = document.activeElement;
    if (!first) return;
    if (e.shiftKey && (at === first || !e.currentTarget.contains(at))) { e.preventDefault(); last.focus(); }
    else if (!e.shiftKey && (at === last || !e.currentTarget.contains(at))) { e.preventDefault(); first.focus(); }
  };

  return (
    <div className="dlg-scrim" role="presentation" onMouseDown={(e) => { if (e.target === e.currentTarget) e.preventDefault(); /* odak pencerenin içinde kalır */ }}>
      <div ref={box} className="sig-dlg split glass" role="dialog" aria-modal="true" aria-label={t("sig.title")} tabIndex={-1} onKeyDown={(e) => { trap(e); e.stopPropagation(); /* uygulama kısayolları (geri al, yakınlaştır) pencere açıkken çalışmaz */ }}>
        <div className="sig-split">
          <nav className="sig-side">
            <h2 className="dlg-t">{t("sig.title")}</h2>
            <div role="tablist" aria-orientation="vertical" className="sig-tabs">
              {TABS.map(([k, icon, label]) => (
                <button key={k} type="button" role="tab" aria-selected={tab === k} className={`sig-side-tab${tab === k ? " on" : ""}`} onClick={() => setTab(k)}><Icon name={icon} /><span>{t(label)}</span></button>
              ))}
            </div>
            <p className="sig-side-hint">{t("sig.sideHint")}</p>
          </nav>
          <div className="sig-main">
            <div className="sig-main-h"><button type="button" className="ib sig-x" aria-label={t("sig.close")} title={t("sig.close")} onClick={onClose}><Icon name="x" /></button></div>
            <div className="sig-body" role="tabpanel">
              {tab === "draw" && (
                <>
                  <div ref={pad} className="sig-pad" role="img" aria-label={t("sig.hint")} onPointerDown={down} onPointerMove={move} onPointerUp={() => { drawing.current = false; }} onPointerCancel={() => { drawing.current = false; }}>
                    <svg aria-hidden="true">{strokes.map((s, i) => <path key={i} d={pathOf(s)} fill="none" stroke={`var(${INKS[ink].token})`} strokeWidth={STROKE_PX} strokeLinecap="round" strokeLinejoin="round" />)}</svg>
                    <div className="sig-pad-line" />
                    {strokes.length === 0 && <span className="sig-pad-hint">{t("sig.hint")}</span>}
                  </div>
                  <div className="sig-pad-tools">
                    <div className="sig-inks">
                      <span>{t("sig.ink")}</span>
                      <div className="swatches" role="radiogroup" aria-label={t("sig.ink")}>
                        {INKS.map((c, i) => <button key={c.label} type="button" role="radio" aria-checked={i === ink} className={`swatch${i === ink ? " on" : ""}`} style={{ background: `var(${c.token})` }} aria-label={t(c.label)} title={t(c.label)} onClick={() => setInk(i)} />)}
                      </div>
                    </div>
                    <button type="button" className="btn sec" disabled={strokes.length === 0} onClick={() => setStrokes([])}>{t("sig.clear")}</button>
                  </div>
                </>
              )}
              {tab === "image" && (
                <>
                  {file ? (
                    <>
                      <div ref={stage} className="sig-crop-stage" onPointerDown={panDown} onPointerMove={panMove} onPointerUp={() => { drag.current = null; }} onPointerCancel={() => { drag.current = null; }}>
                        <img ref={photo} key={file.n} src={`data:image/png;base64,${file.preview}`} alt="" onLoad={loaded}
                          style={geo ? (() => { const v = view ?? { cx: geo.imgW / 2, cy: geo.imgH / 2, zoom: 1 }, s = scaleOf(geo, v); return { width: geo.imgW * s, height: geo.imgH * s, left: geo.stageW / 2 - v.cx * s, top: geo.stageH / 2 - v.cy * s }; })() : { opacity: 0 }} />
                        <div ref={frameEl} className={`sig-crop-frame${view ? "" : " off"}`} aria-hidden="true"><span className="sig-c tl" /><span className="sig-c tr" /><span className="sig-c bl" /><span className="sig-c br" /></div>
                      </div>
                      <div className="sig-crop-ctrl">
                        <div className="sig-zoom-wrap">
                          <button type="button" className="sig-zoom-btn" aria-label={t("rail.zoomOut")} title={t("rail.zoomOut")} disabled={!geo} onClick={() => zoomTo((view?.zoom ?? 1) / 1.25)}><Icon name="minus" /></button>
                          <input type="range" className="sig-zoom-range" min={0} max={100} aria-label={t("rail.zoomInput")} disabled={!geo} value={zoomPct} style={{ "--pct": `${zoomPct}%` } as React.CSSProperties} onChange={(e) => zoomTo(zoomOf(Number(e.target.value)))} />
                          <button type="button" className="sig-zoom-btn" aria-label={t("rail.zoomIn")} title={t("rail.zoomIn")} disabled={!geo} onClick={() => zoomTo((view?.zoom ?? 1) * 1.25)}><Icon name="plus" /></button>
                        </div>
                        <div className="sig-ctrl-acts">
                          <button type="button" className="sig-chip-btn" disabled={!geo || !inkRef.current} onClick={auto}>{t("sig.auto")}</button>
                          <button type="button" className="sig-quiet" disabled={view === null} onClick={() => setView(null)}>{t("sig.reset")}</button>
                        </div>
                      </div>
                    </>
                  ) : <div className="sig-prev-box" />}
                  <div className="sig-pad-tools">
                    <span className="sig-tools-hint">{t("sig.pickHint")}</span>
                    <button type="button" className="btn sec" onClick={() => void pick()}><Icon name="image" /><span>{t("sig.pick")}</span></button>
                  </div>
                </>
              )}
              {tab === "saved" && (
                <div className="sig-saved" role="listbox" aria-label={t("sig.saved")}>
                  {saved?.length === 0 && <p className="sig-empty">{t(listErr ? "error.internal" : "sigset.empty")}</p>}
                  {saved?.map((s) => (
                    <div key={s.id} role="presentation" data-sig={s.id}>
                    <div className={`sig-item${sel === s.id ? " on" : ""}`} role="option" aria-selected={sel === s.id} onClick={() => s.pngBase64 && setSel(s.id)}>
                      <div className="sig-thumb">{s.pngBase64 ? <img src={`data:image/png;base64,${s.pngBase64}`} alt="" /> : <Icon name="alert" />}</div>
                      <div className="sig-item-info"><SigLabel sig={s} onRename={rename} /></div>
                      <button type="button" className="ib" aria-label={t("common.delete")} title={t("common.delete")} onClick={(e) => { e.stopPropagation(); setAsk(s.id); }}><Icon name="trash" /></button>
                    </div>
                    {ask === s.id && (
                      <div className="set-sig-ask-row">
                        <span className="c-ask">{t("sigset.ask")}</span>
                        <div className="set-sig-ask-btns">
                          <button type="button" className="sbtn" onClick={() => setAsk(null)}>{t("common.cancel")}</button>
                          <button type="button" className="sbtn danger" onClick={() => remove(s.id)}>{t("common.delete")}</button>
                        </div>
                      </div>
                    )}
                    </div>
                  ))}
                </div>
              )}
            </div>
            <footer className="sig-foot">
              {tab !== "saved" ? (
                <div className="sig-keep">
                  <label className="sig-chk">
                    <input type="checkbox" checked={keep && !full} disabled={full} onChange={(e) => setKeep(e.target.checked)} />
                    <span className="sig-chk-box" aria-hidden="true"><Icon name="check" /></span>
                    <span>{t("sig.keep")}</span>
                  </label>
                  {full && <small className="sig-limit">{t("sig.limit")}</small>}
                </div>
              ) : <span />}
              <div className="dlg-btns">
                <button type="button" className="btn sec" onClick={onClose}>{t("sig.cancel")}</button>
                <button type="button" className="btn primary" disabled={!ready} onClick={place}>{t("sig.place")}</button>
              </div>
            </footer>
          </div>
        </div>
      </div>
    </div>
  );
}
