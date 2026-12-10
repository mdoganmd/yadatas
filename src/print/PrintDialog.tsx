import { useEffect, useMemo, useRef, useState } from "react";
import { cancelPrint, CoreError, documentProperties, listPrinters, onPrintProgress, printerCaps, printerPaper, printerSettings, printDocument, renderPage, type DocInfo, type PaperInfo, type PrinterCaps, type PrintRequest, type Settings } from "../api/core";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import { Dialog } from "../shell/Dialog";
import type { NoticeOpts } from "../shell/NoticeBar";
import { partsToText } from "../tools/ranges";
import { visibleRange } from "../viewer/layout";
import { THUMB_GENERATION } from "../viewer/thumbs";
import { defaultOrientation, PER_SHEET, printPages, sheetLandscape, sheetLayout, type PageMode, type PerSheet } from "./print";

const PREVIEW_LONG = 440, PREVIEW_PAD = 48; // longest paper side in px; side padding of the preview column (2 x --dlg-pad) and label row below each paper
const LABEL_ROW = 48;
const paperSizeLabel = (p: PaperInfo) => `${Math.round(p.widthPt * 25.4 / 72)} × ${Math.round(p.heightPt * 25.4 / 72)} mm`;

/** Segmented radios retain the house roving tabindex and arrow-key choices. */
function Radios<T extends string>({ label, value, options, onPick, disabled = false }: { label: string; value: T; options: { v: T; text: string }[]; onPick(v: T): void; disabled?: boolean }) {
  const onKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (disabled) return;
    const d = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (!d) return;
    e.preventDefault();
    const n = (options.findIndex((o) => o.v === value) + d + options.length) % options.length;
    onPick(options[n].v);
    e.currentTarget.querySelectorAll<HTMLElement>('[role="radio"]')[n].focus();
  };
  return <div className="pr-seg" role="radiogroup" aria-label={label} aria-disabled={disabled} onKeyDown={onKeyDown}>
    {options.map((o) => <button key={o.v} type="button" role="radio" disabled={disabled} aria-checked={o.v === value} tabIndex={o.v === value ? 0 : -1} onClick={() => onPick(o.v)}>{o.text}</button>)}
  </div>;
}

interface Props {
  doc: DocInfo; fileName: string; currentPage: number;
  printPrinter: Settings["printPrinter"]; printColor: Settings["printColor"];
  onPreferenceChange(patch: Partial<Pick<Settings, "printPrinter" | "printColor">>): void;
  onClose(): void; onNotice(text: string, opts?: NoticeOpts): void; onBusy(b: boolean): void;
}

type Rect = { x: number; y: number; w: number; h: number };

function PreviewPage({ doc, index, rect, ratio, clip, part }: { doc: DocInfo; index: number; rect: Rect; ratio: number; clip: Rect; part: boolean }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    let gone = false;
    // Separate thumbnail generation leaves the reader's pending renders intact.
    const scale = Math.min(1, rect.w * ratio / doc.pages[index].widthPt) * window.devicePixelRatio;
    void renderPage(doc.docId, index, scale, THUMB_GENERATION).then((bmp) => {
      if (gone || !canvas.current) return;
      canvas.current.width = bmp.width; canvas.current.height = bmp.height;
      canvas.current.getContext("2d")?.putImageData(bmp.data, 0, 0);
    }).catch(() => {});
    return () => { gone = true; };
  }, [doc, index, rect.w, ratio]);
  return <div className="pr-printable" style={{ left: (rect.x - clip.x) * ratio, top: (rect.y - clip.y) * ratio, width: rect.w * ratio, height: rect.h * ratio }}>
    <canvas ref={canvas} className={`pr-pg${part ? " part" : ""}`} style={{ width: "100%", height: "100%", left: 0, top: 0 }} />
  </div>;
}

export function PrintDialog({ doc, fileName, currentPage, printPrinter, printColor, onPreferenceChange, onClose, onNotice, onBusy }: Props) {
  const [rememberedPrinter] = useState(printPrinter);
  const [printers, setPrinters] = useState<string[] | null>(null), [printer, setPrinter] = useState("");
  const [paper, setPaper] = useState<PaperInfo | null>(null), [noPermission, setNoPermission] = useState(false);
  const [capabilities, setCapabilities] = useState<{ printer: string; data: PrinterCaps } | null>(null);
  const caps = capabilities?.printer === printer ? capabilities.data : null;
  const [paperId, setPaperId] = useState<number | undefined>();
  const [currentPaper, setCurrentPaper] = useState<PaperInfo | null>(null);
  const color = caps?.color ? printColor ?? caps.current.color : "mono";
  const [duplex, setDuplex] = useState<NonNullable<PrintRequest["duplex"]>>("simplex");
  const [settingsVersion, setSettingsVersion] = useState(0);
  const [copiesText, setCopiesText] = useState("1");
  const copies = Math.min(999, Math.max(1, Math.trunc(Number(copiesText) || 1)));
  const setCopies = (n: number) => setCopiesText(String(n));
  const [mode, setMode] = useState<PageMode>("all"), [rangeText, setRangeText] = useState("");
  const [orientation, setOrientation] = useState<PrintRequest["orientation"]>("auto");
  const [perSheet, setPerSheet] = useState<PerSheet>(1);
  const pickPerSheet = (n: PerSheet) => { setPerSheet(n); setOrientation(defaultOrientation(n)); };
  const [scaleMode, setScaleMode] = useState<"fit" | "actual" | "percent">("fit"), [percentText, setPercentText] = useState("100");
  const percent = Math.min(400, Math.max(10, Math.trunc(Number(percentText) || 100)));
  const [busy, setBusy] = useState(false), [settingsBusy, setSettingsBusy] = useState(false), [cancelling, setCancelling] = useState(false);
  const running = useRef(false);
  const [listenerReady, setListenerReady] = useState(false);
  const [progress, setProgress] = useState({ sent: 0, total: 0 });
  const progressRef = useRef(progress); progressRef.current = progress;
  const box = useRef<HTMLElement>(null), preview = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0), [viewH, setViewH] = useState(500);
  const [previewWidth, setPreviewWidth] = useState(600);
  const notice = useRef(onNotice); notice.current = onNotice;
  const fail = (e: unknown) => notice.current(t(e instanceof CoreError && e.code === "no_printer" ? "print.noPrinterHint" : "error.internal"), { kind: "error" });
  useEffect(() => {
    let gone = false;
    void listPrinters().then((r) => {
      if (gone) return;
      setPrinters(r.printers);
      setPrinter(rememberedPrinter && r.printers.includes(rememberedPrinter) ? rememberedPrinter : r.default ?? r.printers[0] ?? "");
    }).catch((e) => { if (!gone) { setPrinters([]); fail(e); } });
    void documentProperties(doc.docId).then((r) => !gone && setNoPermission(!r.canPrint)).catch((e) => !gone && fail(e));
    return () => { gone = true; };
  }, [doc.docId, rememberedPrinter]);
  useEffect(() => {
    let gone = false, off: (() => void) | undefined;
    void onPrintProgress((p) => { if (!gone && running.current && p.docId === doc.docId) { progressRef.current = p; setProgress(p); } })
      .then((u) => { if (gone) u(); else { off = u; setListenerReady(true); } })
      .catch((e) => !gone && fail(e));
    return () => { gone = true; off?.(); };
  }, [doc.docId]);
  useEffect(() => {
    let gone = false;
    setCapabilities(null); setPaper(null); setCurrentPaper(null);
    if (printer) void printerCaps(printer).then((data) => {
      if (gone) return;
      if (settingsVersion > 0 && data.color) onPreferenceChange({ printColor: data.current.color });
      setDuplex(data.duplex ? data.current.duplex : "simplex");
      setPaperId(data.papers.some((p) => p.id === data.current.paper) ? data.current.paper ?? undefined : undefined);
      setCapabilities({ printer, data });
    }).catch((e) => !gone && fail(e));
    return () => { gone = true; };
  }, [printer, settingsVersion, onPreferenceChange]);
  useEffect(() => {
    let gone = false; setPaper(null);
    if (caps) void printerPaper(printer, paperId).then((p) => { if (!gone) { setPaper(p); if (paperId === undefined) setCurrentPaper(p); } }).catch((e) => !gone && fail(e));
    return () => { gone = true; };
  }, [printer, capabilities, paperId]);
  const selected = useMemo(() => printPages(mode, rangeText, currentPage, doc.pageCount), [mode, rangeText, currentPage, doc.pageCount]);
  const pages = selected.ok ? selected.pages : [];
  const scale = useMemo(() => perSheet > 1 ? "fit" as const : scaleMode === "percent" ? { percent } : scaleMode, [perSheet, scaleMode, percent]);
  const boxes = useMemo(() => {
    let top = 0;
    return paper ? Array.from({ length: Math.ceil(pages.length / perSheet) }, (_, n) => {
      const idx = pages.slice(n * perSheet, (n + 1) * perSheet), sizes = idx.map((i) => doc.pages[i]);
      const layout = sheetLayout(paper, perSheet, sheetLandscape(perSheet, sizes[0], orientation), sizes, scale);
      const ratio = Math.min(PREVIEW_LONG, Math.max(1, previewWidth - PREVIEW_PAD)) / Math.max(layout.paperW, layout.paperH);
      const height = layout.paperH * ratio + LABEL_ROW;
      const b = { n, index: n, idx, layout, top, height, rowTop: top, rowH: height, width: layout.paperW * ratio, ratio }; top += height; return b;
    }) : [];
  }, [paper, pages.join(), doc, orientation, scale, perSheet, previewWidth]);
  const stack = useRef<HTMLDivElement>(null);
  const range = visibleRange(boxes, scrollTop - (stack.current?.offsetTop ?? 0), viewH); // stack starts below the column padding
  // busy: meşgul görünümünden dönünce önizleme yeniden kurulur, eski kaydırma konumu boş alan gösterir.
  useEffect(() => { setScrollTop(0); if (preview.current) preview.current.scrollTop = 0; }, [mode, rangeText, orientation, scale, perSheet, busy]);
  useEffect(() => {
    const el = preview.current;
    if (!el) return;
    const measure = () => { if (el.clientHeight) setViewH(el.clientHeight); if (el.clientWidth) setPreviewWidth(el.clientWidth); };
    measure(); const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure); ro?.observe(el);
    return () => ro?.disconnect();
  }, [busy]);
  const closeRef = useRef<() => void>(() => {});
  closeRef.current = () => {
    if (!running.current) { onClose(); return; }
    if (cancelling) return;
    setCancelling(true);
    void cancelPrint(doc.docId).catch(fail).finally(() => setCancelling(false));
  };
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") { e.preventDefault(); e.stopImmediatePropagation(); closeRef.current(); } };
    window.addEventListener("keydown", key, true);
    return () => { window.removeEventListener("keydown", key, true); before?.focus?.(); };
  }, []);
  useEffect(() => { if (!busy) box.current?.focus(); }, [busy]);
  const settings = async () => {
    setSettingsBusy(true);
    try { if (await printerSettings(printer, { color, duplex, paper: paperId })) setSettingsVersion((v) => v + 1); } catch (e) { fail(e); }
    finally { setSettingsBusy(false); }
  };
  const pickPrinter = (name: string) => {
    setSettingsVersion(0);
    setPrinter(name);
    onPreferenceChange({ printPrinter: name });
  };
  const start = async () => {
    if (!listenerReady || running.current || !selected.ok || !pages.length || !paper || !printer) return;
    running.current = true; setBusy(true); onBusy(true);
    const total = pages.length * copies;
    setProgress({ sent: 0, total }); progressRef.current = { sent: 0, total };
    let retry = false;
    try {
      const r = await printDocument(doc.docId, { printer, pages, copies, orientation, scale, pagesPerSheet: perSheet, color, duplex, paper: paperId, jobName: fileName });
      if (r.error) onNotice(t("print.failed", { sent: r.sent, total: r.total }), { kind: "error" });
    } catch (e) {
      if (e instanceof CoreError && e.code === "no_printer") fail(e);
      else if (e instanceof CoreError && e.code === "print_busy") {
        retry = true;
        onNotice(t("print.busyOther"), { kind: "error" });
      }
      else onNotice(t("print.failed", progressRef.current), { kind: "error" });
    } finally {
      running.current = false;
      if (retry) setBusy(false); else onClose();
      onBusy(false);
    }
  };
  if (busy) {
    const p = progress.total ? Math.floor(progress.sent * 100 / progress.total) : 0;
    return <Dialog title={t("print.printing")} onCancel={() => closeRef.current()} actions={[{ label: t("print.cancel"), kind: "secondary", onClick: () => closeRef.current() }]}>
      <p className="dlg-p">{t("print.progressInfo", { name: fileName, printer })}</p>
      <div className="pr-prog-row"><b>{t("print.progress", progress)}</b><span>{t("print.percentDone", { p })}</span></div>
      <div className="pbar" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={p}><i style={{ width: `${p}%` }} /></div>
      <p className="dlg-p">{t("print.cancelNote")}</p>
    </Dialog>;
  }
  const disabled = !listenerReady || !printer || !paper || !selected.ok || !pages.length || !caps || settingsBusy;
  return <div className="dlg-scrim pr-scrim"><section className="pr-dlg glass" role="dialog" aria-modal="true" aria-label={t("print.title")} ref={box} tabIndex={-1} onKeyDown={(e) => {
    if (e.key !== "Tab") return;
    const items = [...e.currentTarget.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled),select:not(:disabled),[role="radio"][tabindex="0"]')];
    const first = items[0], last = items[items.length - 1];
    if (e.shiftKey && (document.activeElement === first || document.activeElement === box.current)) { e.preventDefault(); last?.focus(); }
    else if (!e.shiftKey && (document.activeElement === last || document.activeElement === box.current)) { e.preventDefault(); first?.focus(); }
  }}>
    <header className="pr-head"><h2>{t("print.title")}</h2><span className="pr-file">{t("print.fileInfo", { name: fileName, count: doc.pageCount })}</span><button className="ib" aria-label={t("win.close")} onClick={onClose}><Icon name="x" /></button></header>
    <div className="pr-body"><div className="pr-preview-wrap"><div className="pr-prev" ref={preview} onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}>
      <div className="pr-stack" ref={stack} style={{ height: boxes.length ? boxes[boxes.length - 1].top + boxes[boxes.length - 1].height : 0 }}>
        {boxes.slice(range.first, range.last + 1).map((b) => <div key={b.n} className="pr-sh" style={{ top: b.top }}>
          <div className="pr-paper" style={{ width: b.layout.paperW * b.ratio, height: b.layout.paperH * b.ratio }}>
            <div className="pr-clip" style={{ left: b.layout.clip.x * b.ratio, top: b.layout.clip.y * b.ratio, width: b.layout.clip.w * b.ratio, height: b.layout.clip.h * b.ratio }}>
              {b.idx.map((index, i) => {
                const r = b.layout.items[i];
                return <PreviewPage key={index} doc={doc} index={index} rect={r} ratio={b.ratio} clip={b.layout.clip}
                  part={perSheet === 1 && (r.w * b.ratio < b.layout.paperW * b.ratio - 1 || r.h * b.ratio < b.layout.paperH * b.ratio - 1)} />; // page does not fill the paper
              })}
            </div>
          </div>
          <span className="pr-shl">{perSheet === 1 ? t("thumbs.page", { n: b.idx[0] + 1 }) : t(b.idx.length === 1 ? "print.sheetLabelOne" : "print.sheetLabel", { n: b.n + 1, pages: partsToText([b.idx]) })}</span>
        </div>)}
      </div>
    </div><div className="pr-counter sv-tip glass">{perSheet === 1 ? t("rail.pageCounter", { current: pages.length ? range.first + 1 : 0, total: pages.length }) : t("print.sheetCounter", { n: boxes.length ? range.first + 1 : 0, total: boxes.length })}</div></div>
    <div className="pr-opts">
      {noPermission && <div className="pr-note"><Icon name="info" /><span>{t("print.noPermission")}</span></div>}
      <div className="pr-printer">
        <label className="pw-l" htmlFor="print-printer">{t("print.printer")}</label>
        <div className="pr-printer-row">
          {printers?.length === 0
            ? <div className="field pr-sel bad"><Icon name="print" /><span>{t("print.noPrinter")}</span><Icon name="chevronDown" /></div>
            : <div className="field pr-sel"><Icon name="print" /><select id="print-printer" value={printer} disabled={!printers || settingsBusy} onChange={(e) => pickPrinter(e.target.value)}>{printers?.map((p) => <option key={p}>{p}</option>)}</select><Icon name="chevronDown" /></div>}
          <button className="btn sec pr-settings" title={t("print.settings")} aria-label={t("print.settings")} disabled={!printer || settingsBusy} onClick={() => void settings()}>
            <Icon name="gear" /><span className="pr-settings-label">{t("print.settings")}</span>
          </button>
        </div>
        {printers?.length === 0 && <p className="pr-err">{t("print.noPrinterHint")}</p>}
      </div>
      <div className="pr-grid">
        <div className="pr-f"><label className="pw-l" htmlFor="print-paper">{t("print.paperSize")}</label>
          <div className="field pr-sel"><select id="print-paper" value={paperId ?? ""} disabled={!caps || !caps.papers.length || settingsBusy} onChange={(e) => setPaperId(e.target.value === "" ? undefined : Number(e.target.value))}>
            {(paperId === undefined || currentPaper) && <option value="">{currentPaper ? paperSizeLabel(currentPaper) : ""}</option>}
            {caps?.papers.map((p) => <option key={p.id} value={p.id}>{t("print.paperName", { name: p.name, w: p.widthMm, h: p.heightMm })}</option>)}
          </select><Icon name="chevronDown" /></div>
        </div>
        <div className="pr-f"><label className="pw-l" htmlFor="print-copies">{t("print.copies")}</label><div className="field pr-step">
          <button className="ib" aria-label={t("print.decrease")} disabled={copies <= 1} onClick={() => setCopies(copies - 1)}><Icon name="minus" /></button>
          <input id="print-copies" type="number" min={1} max={999} value={copiesText} onChange={(e) => setCopiesText(e.target.value)} onBlur={() => setCopies(copies)} />
          <button className="ib" aria-label={t("print.increase")} disabled={copies >= 999} onClick={() => setCopies(copies + 1)}><Icon name="plus" /></button>
        </div></div>
        <div className="pr-f"><label className="pw-l" htmlFor="print-pages">{t("print.pages")}</label>
          <div className="field pr-sel"><select id="print-pages" value={mode} onChange={(e) => setMode(e.target.value as PageMode)}>
            <option value="all">{t("print.allOption", { count: doc.pageCount })}</option>
            <option value="current">{t("print.currentOption", { n: currentPage })}</option>
            <option value="range">{t("print.range")}</option><option value="odd">{t("print.odd")}</option><option value="even">{t("print.even")}</option>
          </select><Icon name="chevronDown" /></div>
        </div>
        <div className="pr-f"><label className="pw-l" htmlFor="print-range">{t("print.rangeLabel")}</label>
          <div className={`field pr-in${mode === "range" ? "" : " off"}`}><input id="print-range" value={rangeText} placeholder={t("print.rangePlaceholder")} onChange={(e) => { setRangeText(e.target.value); setMode("range"); }} /></div>
          {!selected.ok && selected.error !== "empty" && <p className="pr-err" role="alert">{t(`split.err.${selected.error}`, { at: selected.at, pages: doc.pageCount })}</p>}
        </div>
        <div className="pr-f"><label className="pw-l" htmlFor="print-persheet">{t("print.perSheet")}</label>
          <div className="field pr-sel"><select id="print-persheet" value={perSheet} onChange={(e) => pickPerSheet(Number(e.target.value) as PerSheet)}>
            {PER_SHEET.map((n) => <option key={n} value={n}>{n}</option>)}
          </select><Icon name="chevronDown" /></div>
        </div>
        <div className="pr-f"><label className="pw-l" htmlFor="print-orientation">{t("print.orientation")}</label>
          <div className="field pr-sel"><select id="print-orientation" value={orientation} onChange={(e) => setOrientation(e.target.value as PrintRequest["orientation"])}>
            <option value="auto">{t("print.auto")}</option><option value="portrait">{t("print.portrait")}</option><option value="landscape">{t("print.landscape")}</option>
          </select><Icon name="chevronDown" /></div>
        </div>
        {perSheet > 1 && <p className="pr-hint pr-wide pr-hint-tight">{t("print.perSheetHint")}</p>}
        <div className="pr-f pr-wide"><span className="pw-l">{t("print.scale")}</span><div className="pr-scale-row">
          <Radios<"fit" | "actual" | "percent"> label={t("print.scale")} value={scaleMode} onPick={setScaleMode} disabled={perSheet > 1} options={[
            { v: "fit", text: t("print.fit") }, { v: "actual", text: t("print.actual") }, { v: "percent", text: t("print.percent") }]} />
          {scaleMode === "percent" && <div className={`field pr-in pr-percent${perSheet > 1 ? " off" : ""}`}><input disabled={perSheet > 1} inputMode="numeric" aria-label={t("print.percent")} value={percentText} onChange={(e) => setPercentText(e.target.value)} onBlur={() => setPercentText(String(percent))} /><span>%</span></div>}
        </div></div>
        <div className="pr-f"><span className="pw-l">{t("print.color")}</span>
          <Radios<NonNullable<PrintRequest["color"]>> label={t("print.color")} value={color} onPick={(value) => onPreferenceChange({ printColor: value })} disabled={!caps?.color || settingsBusy} options={[
            { v: "color", text: t("print.colorOn") }, { v: "mono", text: t("print.mono") }]} />
          {caps && !caps.color && <span className="pr-hint">{t("print.monoOnly")}</span>}
        </div>
        <div className="pr-f"><label className="pw-l" htmlFor="print-duplex">{t("print.duplex")}</label>
          <div className="field pr-sel"><select id="print-duplex" value={duplex} disabled={!caps?.duplex || settingsBusy} onChange={(e) => setDuplex(e.target.value as NonNullable<PrintRequest["duplex"]>)}>
            <option value="simplex">{t("print.simplex")}</option><option value="long">{t("print.longEdge")}</option><option value="short">{t("print.shortEdge")}</option>
          </select><Icon name="chevronDown" /></div>
          {caps && !caps.duplex && <span className="pr-hint">{t("print.noDuplex")}</span>}
        </div>
      </div>
    </div></div>
    <footer className="pr-foot"><span className="org-sum">{perSheet === 1 ? t("print.summary", { pages: pages.length, copies }) : t("print.summarySheets", { p: pages.length, s: boxes.length || Math.ceil(pages.length / perSheet), k: copies })}</span><div className="org-mfoot-grp"><button className="btn sec" onClick={onClose}>{t("print.cancel")}</button><button className="btn primary" disabled={disabled} onClick={() => void start()}><Icon name="print" />{t("print.print")}</button></div></footer>
  </section></div>;
}
