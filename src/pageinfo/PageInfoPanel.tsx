import { open } from "@tauri-apps/plugin-dialog";
import { useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { addImage, clearPageInfoPreview, CoreError, getPageInfo, imagePreview, previewPageInfo, setPageInfo, type DocInfo, type PageInfo, type PageInfoSlot } from "../api/core";
import { currentLang, t, type MessageKey } from "../i18n";
import { Icon } from "../icons/Icon";
import { fontLabel, OptionList } from "../marks/ContextRow";
import { imageErrorText } from "../marks/SignatureDialog";
import { FONT_FAMILY } from "../marks/TextBoxEditor";
import { RangeError } from "../tools/RangeError";
import { withEdit } from "../viewer/editEpoch";
import { availableNumberSlot, candidate, colors, editCell, emptyInfo, equalValue, localizeCell, makeForms, pageInfoRange, rangeText, sameCandidate, sections, slots, tokenLabel, tokenText, type Forms, type Section, type Token } from "./pageInfo";

interface Props {
  doc: DocInfo;
  onRendered(info: DocInfo | null): void;
  onApplied(info: DocInfo): void;
  onDirty(dirty: boolean): void;
  onError(text: string): void;
  onClose(): void;
}

// Belgeye yeniden dönüldüğünde de yeni istek önceki nesillerden büyük olmalı.
let generation = 0;
const latestByDoc = new Map<number, number>();
const nextGeneration = (id: number) => {
  latestByDoc.set(id, ++generation);
  return generation;
};

const sectionLabel = (id: Section) => t(`pageInfo.${id}`);
const slotLabel = (slot: PageInfoSlot) => {
  const index = slots.indexOf(slot);
  return `${t(index < 3 ? "pageInfo.top" : "pageInfo.bottom")} ${t((["pageInfo.left", "pageInfo.center", "pageInfo.right"] as const)[index % 3])}`;
};
const percent = (value: number) => t("pageInfo.percent", { value: Math.round(value * 100) });
const Row = ({ label, children }: { label: string; children: ReactNode }) =>
  <div className="pi-row"><span>{label}</span><div className="pi-controls">{children}</div></div>;
const Note = ({ children, warning = false }: { children: ReactNode; warning?: boolean }) =>
  <div className={`save-option-note pi-note${warning ? " pi-warning" : ""}`}><Icon name={warning ? "warnTriangle" : "info"} /><span>{children}</span></div>;

function moveRadio(e: ReactKeyboardEvent<HTMLDivElement>) {
  const direction = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
  if (!direction) return;
  const buttons = [...e.currentTarget.querySelectorAll<HTMLButtonElement>('[role="radio"]:enabled')];
  const index = buttons.indexOf(e.target as HTMLButtonElement);
  if (index < 0) return;
  e.preventDefault();
  const next = buttons[(index + direction + buttons.length) % buttons.length];
  next.focus();
  next.click();
}

function Options<T extends string>({ label, value, items, onChange, className = "" }: {
  label: string; value: T; items: readonly (readonly [T, string])[]; onChange(value: T): void; className?: string;
}) {
  return <div className={`pi-options ${className}`} role="radiogroup" aria-label={label} onKeyDown={moveRadio}>
    {items.map(([id, name]) => <button type="button" key={id} role="radio" aria-checked={value === id} tabIndex={value === id ? 0 : -1} onClick={() => onChange(id)}>{name}</button>)}
  </div>;
}

function Slider({ label, value, min, max, display, onChange }: {
  label: string; value: number; min: number; max: number; display: string; onChange(value: number): void;
}) {
  return <Row label={label}><input type="range" aria-label={label} aria-valuetext={display} min={min} max={max} value={value}
    onChange={(e) => onChange(Number(e.target.value))} /><span className="pi-value">{display}</span></Row>;
}

function TextStyle({ style, onChange, disabled }: { style: Forms["numbers"]["style"]; onChange(style: Forms["numbers"]["style"]): void; disabled: boolean }) {
  const [fontOpen, setFontOpen] = useState(false);
  const picker = useRef<HTMLDivElement>(null);
  const popup = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (disabled) { setFontOpen(false); return; }
    if (!fontOpen || !picker.current || !popup.current) return;
    const anchor = picker.current, layer = popup.current;
    const place = () => {
      const { left, top, bottom } = anchor.getBoundingClientRect();
      const above = top > window.innerHeight - bottom;
      layer.toggleAttribute("data-above", above);
      layer.style.left = `${Math.round(left)}px`;
      layer.style.top = `${Math.round(above ? top : bottom)}px`;
    };
    const closeOutside = (e: PointerEvent) => {
      const target = e.target as Node;
      if (!anchor.contains(target) && !layer.contains(target)) setFontOpen(false);
    };
    place();
    window.addEventListener("pointerdown", closeOutside);
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(place);
    observer?.observe(anchor);
    return () => {
      window.removeEventListener("pointerdown", closeOutside);
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
      observer?.disconnect();
    };
  }, [disabled, fontOpen]);
  const selectedColor = colors.findIndex((color) => color.every((v, j) => v === style.color[j]));
  const colorLabels = ["color.gray", "color.red", "color.blue", "color.green", "color.black"] as const;
  const fontName = fontLabel(style.font);
  return <>
    <Row label={t("mark.font")}>
      <div ref={picker} className="ctx-dropdown pi-font">
        <button type="button" className="ctx-select" aria-label={`${t("mark.font")}: ${fontName}`} aria-haspopup="listbox"
          aria-expanded={fontOpen && !disabled} onClick={() => setFontOpen(!fontOpen)}><span>{fontName}</span><Icon name="chevronDown" /></button>
        {fontOpen && !disabled && createPortal(<div className="pi-font-popup" ref={popup}><OptionList label={t("mark.font")} cls="font-pop" onClose={() => setFontOpen(false)}>
          {(Object.keys(FONT_FAMILY) as (keyof typeof FONT_FAMILY)[]).map((font) =>
            <button key={font} type="button" role="option" aria-selected={font === style.font} className={`thk-opt${font === style.font ? " on" : ""}`}
              style={{ fontFamily: FONT_FAMILY[font] }} onClick={() => { onChange({ ...style, font }); setFontOpen(false); }}>{fontLabel(font)}</button>)}
        </OptionList></div>, document.body)}
      </div>
      <input className="pi-size" type="number" aria-label={t("mark.size")} min={4} max={200} step="any" value={style.sizePt}
        onChange={(e) => onChange({ ...style, sizePt: e.target.value })} />
    </Row>
    <Row label={t("mark.color")}>
      <div className="pi-colors" role="radiogroup" aria-label={t("mark.color")} onKeyDown={moveRadio}>
        {colors.map((color, i) => {
          const label = colorLabels[i];
          return <button key={i} type="button" role="radio" className={`pi-color-${i}`}
            aria-label={t(label)}
            aria-checked={i === selectedColor} tabIndex={i === Math.max(0, selectedColor) ? 0 : -1} onClick={() => onChange({ ...style, color })} />;
        })}
      </div>
    </Row>
  </>;
}

export function PageInfoPanel(props: Props) {
  const { doc } = props;
  const id = doc.docId;
  const lang = currentLang();
  const [applied, setApplied] = useState<PageInfo | null>(null);
  const [forms, setForms] = useState(() => makeForms(emptyInfo, doc.pageUids));
  const [section, setSection] = useState<Section>("watermark");
  const [editing, setEditing] = useState<Partial<Record<Section, boolean>>>({});
  const [busy, setBusy] = useState(false);
  const [picking, setPicking] = useState(false);
  const callbacks = useRef(props);
  callbacks.current = props;
  const root = useRef<HTMLElement>(null);
  const live = useRef(false);
  const hasPreview = useRef(false);
  const clearedOnClose = useRef(false);
  const committing = useRef(false);
  const selectingImage = useRef(false);
  const [appliedDoc, setAppliedDoc] = useState<DocInfo | null>(null);
  const reading = appliedDoc !== doc;
  const appliedRef = useRef(applied);
  appliedRef.current = applied;
  const imageFiles = useRef(new Map<number, { name: string; preview: string }>());
  const cells = useRef<(HTMLInputElement | null)[]>([]);
  const lastCell = useRef<number | null>(null);
  const caret = useRef<{ index: number; start: number; end: number } | null>(null);

  const summary = !!applied?.[section] && !editing[section];
  const next = useMemo(() => {
    if (!applied || summary) return null;
    const info = candidate(applied, forms, section, doc);
    return info && !sameCandidate(applied, info, section, doc.pageUids) ? info : null;
  }, [applied, forms, section, doc, summary]);
  const baseline = useMemo(() => makeForms(applied ?? emptyInfo, doc.pageUids), [applied, doc.pageUids, lang]);
  const changed = (key: Section) => {
    if (!applied || (!editing[key] && applied[key]) || equalValue(forms[key], baseline[key])) return false;
    const info = candidate(applied, forms, key, doc);
    return !info || !sameCandidate(applied, info, key, doc.pageUids);
  };
  const dirty = busy || picking || sections.some(changed);
  const preview = changed(section) ? next : null;

  const clear = () => {
    hasPreview.current = false;
    const gen = nextGeneration(id);
    const notify = callbacks.current.onRendered;
    notify(null);
    void withEdit(id, () => clearPageInfoPreview(id, gen)).then((info) => {
      if (latestByDoc.get(id) === gen) notify(info);
    }).catch(() => {}).finally(() => {
      if (latestByDoc.get(id) === gen) latestByDoc.delete(id);
    });
  };
  const lifecycle = useRef({ clear });
  lifecycle.current = { clear };

  useLayoutEffect(() => {
    live.current = true;
    clearedOnClose.current = false;
    return () => {
      live.current = false;
      if (!clearedOnClose.current) lifecycle.current.clear();
      callbacks.current.onDirty(false);
    };
  }, [id]);

  useLayoutEffect(() => {
    if (appliedDoc === doc) return;
    const previousDoc = appliedDoc;
    let gone = false;
    void getPageInfo(id).then((info) => {
      if (gone) return;
      setAppliedDoc(doc);
      if (equalValue(info, appliedRef.current)) {
        if (previousDoc && !equalValue(previousDoc.pageUids, doc.pageUids)) {
          setForms((old) => {
            const updated = { ...old };
            for (const key of sections) {
              const stored = info[key];
              if (stored?.scope.kind === "pages" && old[key].range === rangeText(stored.scope, previousDoc.pageUids)) {
                Object.assign(updated, { [key]: { ...old[key], range: rangeText(stored.scope, doc.pageUids) } });
              }
            }
            return updated;
          });
        }
        return;
      }
      if (hasPreview.current) lifecycle.current.clear();
      setApplied(info);
      setForms(makeForms(info, doc.pageUids));
      setEditing({});
      lastCell.current = null;
    }).catch(() => { if (!gone) callbacks.current.onError(t("error.internal")); });
    return () => { gone = true; };
  }, [id, doc]);

  useLayoutEffect(() => {
    setForms((old) => {
      const cells = old.headerFooter.cells.map(localizeCell) as Forms["headerFooter"]["cells"];
      return equalValue(cells, old.headerFooter.cells) ? old : { ...old, headerFooter: { ...old.headerFooter, cells } };
    });
  }, [lang]);

  useLayoutEffect(() => { callbacks.current.onDirty(dirty); }, [dirty]);
  useLayoutEffect(() => {
    if (busy || reading) return;
    if (!preview) {
      if (hasPreview.current) lifecycle.current.clear();
      return;
    }
    const gen = nextGeneration(id);
    const notify = callbacks.current.onRendered;
    const timer = setTimeout(() => {
      hasPreview.current = true;
      void withEdit(id, () => previewPageInfo(id, preview, gen)).then((info) => {
        if (live.current && latestByDoc.get(id) === gen) notify(info);
      }).catch(() => {
        if (live.current && latestByDoc.get(id) === gen) {
          lifecycle.current.clear();
          callbacks.current.onError(t("error.internal"));
        }
      });
    }, 150);
    return () => clearTimeout(timer);
  }, [id, preview, busy, reading]);

  useLayoutEffect(() => {
    if (caret.current) {
      const { index, start, end } = caret.current;
      cells.current[index]?.focus();
      cells.current[index]?.setSelectionRange(start, end);
      caret.current = null;
    }
  }, [forms.headerFooter.cells]);

  const close = () => {
    clearedOnClose.current = true;
    clear();
    callbacks.current.onClose();
  };

  const closeRef = useRef(close);
  closeRef.current = close;
  useLayoutEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented && !committing.current && !selectingImage.current) closeRef.current();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  function update<K extends Section>(key: K, patch: Partial<Forms[K]>) {
    setForms((old) => ({ ...old, [key]: { ...old[key], ...patch } }));
  }

  async function commit(info: PageInfo, reset: readonly Section[]) {
    if (!applied || equalValue(applied, info) || committing.current) return;
    committing.current = true;
    setBusy(true);
    const gen = nextGeneration(id);
    try {
      const result = await withEdit(id, () => setPageInfo(id, info, gen));
      hasPreview.current = false;
      setAppliedDoc(result);
      callbacks.current.onApplied(result);
      if (!live.current) return;
      setApplied(info);
      const fresh = makeForms(info, result.pageUids);
      setForms((old) => {
        const updated = { ...old };
        for (const key of reset) Object.assign(updated, { [key]: fresh[key] });
        const slot = availableNumberSlot(updated.numbers.slot, info.headerFooter);
        if (slot !== updated.numbers.slot) updated.numbers = { ...updated.numbers, slot };
        return updated;
      });
      setEditing((old) => {
        const updated = { ...old };
        for (const key of reset) delete updated[key];
        return updated;
      });
      if (reset.includes("headerFooter")) lastCell.current = null;
    } catch (e) {
      if (live.current) callbacks.current.onError(t(e instanceof CoreError && e.code === "foreign_watermark_not_found" ? "pageInfo.foreignMissing" : "error.internal"));
    } finally {
      committing.current = false;
      if (live.current) setBusy(false);
    }
  }

  async function pickImage() {
    if (selectingImage.current) return;
    selectingImage.current = true;
    setPicking(true);
    try {
      const path = await open({ multiple: false, filters: [{ name: t("sig.image"), extensions: ["png", "jpg", "jpeg"] }] });
      if (!live.current || typeof path !== "string") return;
      const preview = await imagePreview(path);
      if (!live.current) return;
      const { imageId } = await addImage(id, path);
      if (!live.current) return;
      const name = path.split(/[\\/]/).pop() ?? "";
      imageFiles.current.set(imageId, { name, preview });
      update("watermark", { image: imageId });
    } catch (e) {
      if (live.current) callbacks.current.onError(imageErrorText(e));
    } finally {
      selectingImage.current = false;
      if (live.current) setPicking(false);
    }
  }

  const w = forms.watermark;
  const n = forms.numbers;
  const h = forms.headerFooter;
  const image = w.image !== null ? imageFiles.current.get(w.image) : undefined;
  const anchor = w.kind === "text" ? w.textAnchor : w.imageAnchor;
  const setAnchor = (anchor: typeof w.textAnchor) => update("watermark", w.kind === "text" ? { textAnchor: anchor } : { imageAnchor: anchor });
  const occupied = applied?.numbers ? slots.indexOf(applied.numbers.slot) : -1;
  const range = pageInfoRange(forms[section], doc.pageCount);
  const rangeProblem = range && !range.ok ? range : null;

  function insertToken(token: Token) {
    const index = lastCell.current !== null && lastCell.current !== occupied ? lastCell.current : h.cells.findIndex((cell, i) => i !== occupied && !cell);
    if (index < 0) return;
    const text = h.cells[index];
    const input = cells.current[index];
    const start = input?.selectionStart ?? text.length;
    const end = input?.selectionEnd ?? start;
    const inserted = tokenText(token);
    const after = start + inserted.length;
    caret.current = { index, start: after, end: after };
    update("headerFooter", editCell(h, index, text.slice(0, start) + inserted + text.slice(end)));
  }

  const foreignAction = applied && !applied.foreignRemoval &&
    <div className={`pi-quiet${summary ? "" : " pi-foreign-form"}`}><button type="button" className="btn" disabled={reading} onClick={() => void commit({ ...applied, foreignRemoval: true }, [])}>{t("pageInfo.foreign")}</button>
      {summary && <span>{t("pageInfo.foreignNote")}</span>}</div>;

  const storedW = applied?.watermark;
  const storedN = applied?.numbers;
  const storedH = applied?.headerFooter;
  const formatLabel = (kind: NonNullable<PageInfo["numbers"]>["format"]["kind"], word = t("pageInfo.page")) =>
    kind === "plain" ? "1" : kind === "ofTotal" ? "1 / 12" : `${word} 1`;
  const scopeSummary = (scope: NonNullable<PageInfo[Section]>["scope"]) => scope.kind === "all" ? t("pageInfo.all") : rangeText(scope, doc.pageUids);
  const styleSummary = (style: NonNullable<PageInfo["numbers"]>["style"]) => `${fontLabel(style.font)}, ${style.sizePt}`;
  const summaryRows: [string, ReactNode][] = section === "watermark" && storedW ? [
    storedW.content.kind === "text" ? [t("pageInfo.text"), storedW.content.text] : [t("pageInfo.file"), imageFiles.current.get(storedW.content.image)?.name ?? t("sig.image")],
    storedW.content.kind === "text" ? [t("mark.font"), styleSummary(storedW.content.style)] : [t("mark.size"), percent(storedW.content.scale)],
    [t("pageInfo.opacity"), percent(storedW.content.opacity)],
    [storedW.content.kind === "text" ? t("pageInfo.anglePosition") : t("pageInfo.position"),
      `${storedW.content.kind === "text" ? `${storedW.content.angleDeg}°, ` : ""}${storedW.anchor.kind === "diagonal" ? t("pageInfo.diagonalSummary") : t(`pageInfo.grid.${storedW.anchor.index}` as MessageKey).toLocaleLowerCase(lang)}`],
    [t("pageInfo.placement"), t(`pageInfo.${storedW.placement}`)], [t("pageInfo.pages"), scopeSummary(storedW.scope)],
  ] : section === "numbers" && storedN ? [
    [t("pageInfo.format"), formatLabel(storedN.format.kind, storedN.format.kind === "word" ? storedN.format.word : undefined)],
    [t("pageInfo.position"), slotLabel(storedN.slot)], [t("pageInfo.start"), storedN.start],
    [t("mark.font"), styleSummary(storedN.style)], [t("pageInfo.pages"), scopeSummary(storedN.scope)],
  ] : section === "headerFooter" && storedH ? [
    ...slots.flatMap((slot, i): [string, ReactNode][] => h.cells[i] ? [[slotLabel(slot), h.cells[i]]] : []),
    [t("mark.font"), styleSummary(storedH.style)], [t("pageInfo.pages"), scopeSummary(storedH.scope)],
  ] : [];

  return <aside ref={root} className="sset open glass pi-panel" aria-label={t("tools.pageInfo")}>
    <div className="sh-h pi-head">
      <h2>{t("tools.pageInfo")}</h2>
      <button type="button" className="ib" aria-label={t("settings.close")} disabled={busy || picking} onClick={close}><Icon name="x" /></button>
    </div>
    <div className="pi-tabs pi-options" role="tablist" aria-label={t("tools.pageInfo")}>
      {sections.map((key, i) => <button type="button" key={key} role="tab" id={`pi-tab-${key}`} aria-controls="pi-body"
        aria-selected={section === key} tabIndex={section === key ? 0 : -1} disabled={!applied || busy || picking} onClick={() => setSection(key)}
        onKeyDown={(e) => {
          if (e.key !== "ArrowLeft" && e.key !== "ArrowRight" && e.key !== "Home" && e.key !== "End") return;
          e.preventDefault();
          const index = e.key === "Home" ? 0 : e.key === "End" ? sections.length - 1 : (i + (e.key === "ArrowLeft" ? 2 : 1)) % sections.length;
          setSection(sections[index]);
          root.current?.querySelector<HTMLButtonElement>(`#pi-tab-${sections[index]}`)?.focus();
        }}>{sectionLabel(key)}</button>)}
    </div>
    <div className="pi-body" id="pi-body" role="tabpanel" aria-labelledby={`pi-tab-${section}`}>
      {applied && <fieldset disabled={busy || picking} className={`pi-stack${section !== "watermark" || summary ? " pi-roomy" : " pi-watermark-form"}`}>
        {summary ? <>
          <Note>{t(section === "watermark" ? "pageInfo.existingWatermark" : section === "numbers" ? "pageInfo.existingNumbers" : "pageInfo.existingHeaderFooter")}</Note>
          <dl className="pi-summary">{summaryRows.map(([label, value]) => <div key={label}><dt>{label}</dt><dd>{value}</dd></div>)}</dl>
          <div className="pi-summary-actions">
            <button type="button" className="btn sec" onClick={() => setEditing((old) => ({ ...old, [section]: true }))}>{t("pageInfo.change")}</button>
            <button type="button" className="btn dng" disabled={reading} onClick={() => void commit({ ...applied, [section]: null }, [section])}>{t("pageInfo.remove")}</button>
          </div>
          <div className={section === "watermark" ? "pi-more-actions" : undefined}>
            {section === "watermark" && <h3 className="lbl">{t("pageInfo.moreActions")}</h3>}
            <div className="pi-quiet"><button type="button" className="btn pi-remove-all" disabled={reading} onClick={() => void commit({ ...emptyInfo, foreignRemoval: applied.foreignRemoval }, sections)}>{t("pageInfo.removeAll")}</button>
              <span>{t("pageInfo.removeNote")}</span></div>
            {section === "watermark" && foreignAction}
          </div>
        </> : section === "watermark" ? <>
          <Options className="pi-kind" label={sectionLabel(section)} value={w.kind}
            items={[["text", t("pageInfo.text")], ["image", t("sig.image")]]} onChange={(kind) => update("watermark", { kind })} />
          {w.kind === "text" ? <>
            <Row label={t("pageInfo.text")}><input aria-label={t("pageInfo.text")} maxLength={500} value={w.text} onChange={(e) => update("watermark", { text: e.target.value })} /></Row>
            <TextStyle style={w.style} disabled={busy || picking} onChange={(style) => update("watermark", { style })} />
          </> : <>
            <Row label={t("pageInfo.file")}>
              {w.image !== null && <span className="pi-image">{image ? <img alt="" src={`data:image/png;base64,${image.preview}`} /> : <Icon name="image" />}</span>}
              {image && <span className="pi-filename" title={image.name}>{image.name}</span>}
              <button type="button" className="btn sec pi-pick-image" onClick={() => void pickImage()}>{t("home.choose")}</button>
            </Row>
            <Slider label={t("mark.size")} value={Math.round(w.scale * 100)} min={5} max={Math.max(100, Math.ceil(w.scale * 100))} display={percent(w.scale)} onChange={(scale) => update("watermark", { scale: scale / 100 })} />
          </>}
          <Slider label={t("pageInfo.opacity")} value={Math.round((w.kind === "text" ? w.textOpacity : w.imageOpacity) * 100)} min={0} max={100}
            display={percent(w.kind === "text" ? w.textOpacity : w.imageOpacity)} onChange={(opacity) => update("watermark", w.kind === "text" ? { textOpacity: opacity / 100 } : { imageOpacity: opacity / 100 })} />
          {w.kind === "text" && <Slider label={t("pageInfo.angle")} value={w.angleDeg} min={Math.min(-90, w.angleDeg)} max={Math.max(90, w.angleDeg)} display={`${w.angleDeg}°`} onChange={(angleDeg) => update("watermark", { angleDeg })} />}
          <Row label={t("pageInfo.placement")}><Options className="pi-placement-options" label={t("pageInfo.placement")} value={w.placement}
            items={[["front", t("pageInfo.front")], ["back", t("pageInfo.back")]]} onChange={(placement) => update("watermark", { placement })} /></Row>
          <div className="pi-row pi-anchor"><span>{t("pageInfo.position")}</span><div className="pi-controls">
            <div className="pi-grid" role="group" aria-label={t("pageInfo.position")}>
              {Array.from({ length: 9 }, (_, index) => <button type="button" key={index} aria-label={t(`pageInfo.grid.${index}` as MessageKey)}
                aria-pressed={anchor.kind === "grid" && anchor.index === index} data-diagonal={anchor.kind === "diagonal" && index === 4 ? "" : undefined}
                onClick={() => setAnchor({ kind: "grid", index })} />)}
            </div>
            <div className="pi-diagonal"><button type="button" className="pi-chip" aria-pressed={anchor.kind === "diagonal"} onClick={() => setAnchor({ kind: "diagonal" })}>{t("pageInfo.diagonal")}</button>
              {w.kind === "text" && <span>{t("pageInfo.diagonalNote")}</span>}</div>
          </div></div>
        </> : section === "numbers" ? <>
          <div className="pi-group"><span>{t("pageInfo.format")}</span>
            <Options className="pi-format" label={t("pageInfo.format")} value={n.format.kind}
              items={(["plain", "ofTotal", "word"] as const).map((kind) => [kind, formatLabel(kind)] as const)}
              onChange={(kind) => update("numbers", { format: kind === "word" ? { kind, word: t("pageInfo.page") } : { kind } })} />
          </div>
          <div className="pi-group"><span>{t("pageInfo.position")}</span><div className="pi-controls">
            <div className="pi-grid pi-grid-small" role="radiogroup" aria-label={t("pageInfo.position")} onKeyDown={moveRadio}>
              {slots.map((slot, index) => <button type="button" key={slot} role="radio" aria-checked={n.slot === slot} aria-label={slotLabel(slot)}
                disabled={!!applied.headerFooter?.cells[index].trim()} tabIndex={n.slot === slot ? 0 : -1} onClick={() => update("numbers", { slot })} />)}
            </div><span className="pi-placement-note">{t("pageInfo.numberPosition")}</span>
          </div></div>
          <Row label={t("pageInfo.start")}><input type="number" min={0} max={999999} step={1} aria-label={t("pageInfo.start")} value={n.start}
            onChange={(e) => update("numbers", { start: e.target.value })} /></Row>
          <TextStyle style={n.style} disabled={busy || picking} onChange={(style) => update("numbers", { style })} />
        </> : <>
          {[0, 3].map((start) => <div className="pi-group" key={start}><span>{t(start === 0 ? "pageInfo.top" : "pageInfo.bottom")}</span>
            <div className="pi-cells">
              {slots.slice(start, start + 3).map((slot, j) => {
                const index = start + j;
                return <input key={slot} ref={(element) => { cells.current[index] = element; }} value={h.cells[index]} aria-label={slotLabel(slot)}
                  placeholder={t(index === occupied ? "pageInfo.token.page" : "pageInfo.empty")} disabled={index === occupied}
                  onFocus={() => { lastCell.current = index; }} onChange={(e) => update("headerFooter", editCell(h, index, e.target.value))} />;
              })}
            </div></div>)}
          <div className="pi-group"><span>{t("pageInfo.insert")}</span><div className="pi-token-buttons">
            {(["page", "total", "date"] as const).map((token) => <button key={token} type="button" className="pi-chip" onClick={() => insertToken(token)}>+ {tokenLabel(token)}</button>)}
          </div></div>
          <TextStyle style={h.style} disabled={busy || picking} onChange={(style) => update("headerFooter", { style })} />
        </>}
        {section === "watermark" && !summary && foreignAction}
      </fieldset>}
    </div>
    {applied && !summary && <fieldset className="pi-common pi-stack" disabled={busy || picking}>
      <Row label={t("pageInfo.pages")}>
        <Options className="pi-scope-options" label={t("pageInfo.pages")} value={forms[section].scope}
          items={[["all", t("pageInfo.all")], ["pages", t("pageInfo.range")]]} onChange={(scope) => update(section, { scope })} />
        {forms[section].scope === "pages" && <input aria-label={t("split.rangesAria")} aria-invalid={rangeProblem && rangeProblem.error !== "empty" ? true : undefined} value={forms[section].range} spellCheck={false}
          onChange={(e) => update(section, { range: e.target.value })} />}
      </Row>
      {rangeProblem && <div className="pi-range-error"><RangeError problem={rangeProblem} pageCount={doc.pageCount} /></div>}
      <Row label={t("pageInfo.keep")}><Options className="pi-keep-options" label={t("pageInfo.keep")} value={forms[section].keep}
        items={[["removable", t("pageInfo.removable")], ["baked", t("pageInfo.baked")]]} onChange={(keep) => update(section, { keep })} /></Row>
      {forms[section].keep === "baked" && <Note warning>{t(`pageInfo.baked.${section}`)}</Note>}
    </fieldset>}
    <footer className="pi-footer">
      <button type="button" className="btn sec" disabled={busy || picking} onClick={close}>{t(summary ? "settings.close" : "common.cancel")}</button>
      <button type="button" className="btn primary" disabled={!next || reading || busy || picking} onClick={() => { if (next) void commit(next, [section]); }}>{t("organize.apply")}</button>
    </footer>
  </aside>;
}
