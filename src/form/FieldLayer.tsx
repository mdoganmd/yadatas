import { useEffect, useRef, useState } from "react";
import { CoreError, type FieldValue, type FieldView, type PageFields, type PageSizePt, pageFields, setField, type SetFieldResult } from "../api/core";
import { t } from "../i18n";
import { errorMessage } from "../tools/output";
import { registerFlush, trackEdit, withEdit } from "../viewer/editEpoch";
import { ChoiceList, optionId } from "./ChoiceList";
import { type EditEnd, FieldEditor, readonlyLabel } from "./FieldEditor";
import { clipText, combCells, fieldFontPt, navFields, scrollClear, toggleValue } from "./form";

export interface FocusReq { page: number; dir: 1 | -1 }
interface Props {
  docId: number; index: number; size: PageSizePt; store: FieldStore; locked: boolean; k: number; pageKey: string; // k: piksel / pt
  focusReq: FocusReq | null; onFocusDone(): void; onNav(page: number, dir: 1 | -1): void; // Tab sayfa sonuna varınca komşu sayfaya geçiş
  onApplied(r: SetFieldResult): void; onSkipped(): void; onError(message: string): void;
}

// Sayfa anahtarına göre önbellek (anahtar sayfa içeriğini tanımlar; geri al/yinele eski anahtara dönünce yeniden okunmaz). Sahibi Viewer: belgeyle ve çizim nesliyle (anahtarlar yeniden kullanılabilir) birlikte yenilenir.
export type FieldCache = Map<string, PageFields>;
const CACHE_MAX = 64;
/** Belge başına ortak durum (sahibi Viewer): sayfa önbelleği, sayfalar arası görünen tahmini değerler ve sıralı yazım kuyruğu. */
const stores = new Map<number, FieldStore>(); // belge başına etkin depo: geri al/yinele bekleyen değerleri atar
/** Geri al / yinele başlarken (kuyruk zaten boşaldı): bekleyen değerler eskidir, atılır. */
export const resetFieldOverlay = (docId: number) => { const st = stores.get(docId); if (st) { st.overlay.clear(); st.notify(); } };
export const registerFieldStore = (docId: number, st: FieldStore) => { stores.set(docId, st); return () => { if (stores.get(docId) === st) stores.delete(docId); }; };
export class FieldStore {
  cache: FieldCache = new Map();
  overlay = new Map<string, FieldValue>(); // işlenmemiş yazımların değeri: aynı adlı alan başka sayfada da bunu görür
  chain: Promise<unknown> = Promise.resolve();
  n = 0; // kuyrukta bekleyen ya da süren yazım sayısı
  subs = new Set<() => void>();
  lastKeys: string[] = []; // son yazımın sonucundaki sayfa anahtarları
  layers = new Set<{ index: number; holds(ov: Map<string, FieldValue>): boolean; loaded(): string | null }>();
  notify() { this.subs.forEach((f) => f()); }
  /** Bekleyen değerler, alanı tutan her sayfa son yazımdan sonraki anahtarıyla okunmuşsa (kesin değer bilinince) bırakılır. */
  check() {
    if (this.n > 0 || !this.overlay.size) return;
    for (const l of this.layers) if (l.holds(this.overlay) && l.loaded() !== (this.lastKeys[l.index] ?? l.loaded())) return;
    this.overlay.clear(); this.notify();
  }
}
const overlayKey = (f: FieldView) => `${f.name}|${f.kind.type}`;
// Bekleyen değerin bu kutudaki görünümü: onay kutusu ve seçenek düğmesi yalnız kendi açık durumuysa seçili.
const withOverlay = (f: FieldView, o: FieldValue): FieldView => ("toggle" in o ? (f.kind.type === "checkbox" || f.kind.type === "radio" ? { ...f, value: { toggle: o.toggle === f.kind.on ? o.toggle : null } } : f) : { ...f, value: o });
const putCache = (cache: FieldCache, k: string, v: PageFields) => { cache.delete(k); cache.set(k, v); if (cache.size > CACHE_MAX) cache.delete(cache.keys().next().value!); };

const textOf = (f: FieldView) => (f.value && "text" in f.value ? f.value.text : f.value && "choice" in f.value ? (f.value.choice[0] ?? "") : "");
const chosen = (f: FieldView) => (f.value && "choice" in f.value ? f.value.choice : []);
const typed = (f: FieldView) => f.kind.type === "text" || (f.kind.type === "combo" && f.kind.editable);
const toggleOn = (f: FieldView) => (f.kind.type === "checkbox" || f.kind.type === "radio") && !!f.value && "toggle" in f.value && f.value.toggle === f.kind.on;
const sameChoice = (a: string[], b: string[]) => a.length === b.length && a.every((x, i) => x === b[i]);
const popup = (f: FieldView) => f.kind.type === "combo" || f.kind.type === "list";

// Yazılan değerin çekirdek sonucu gelmeden ekranda görünen tahmini: aynı adlı alanlar değeri paylaşır; seçenek grubunda tek seçenek kalır.
const guess = (list: FieldView[], f: FieldView, v: FieldValue): FieldView[] => list.map((x) => {
  if (x.obj === f.obj) return { ...x, value: v };
  if (x.name !== f.name) return x;
  if (("text" in v || "choice" in v) && x.kind.type === f.kind.type) return { ...x, value: v };
  if ("toggle" in v && v.toggle && f.kind.type === "radio" && x.kind.type === "radio") return { ...x, value: { toggle: x.kind.on === v.toggle ? v.toggle : null } };
  return x;
});

// Form doldur: sayfanın üstündeki alan kutuları ve düzenleme. Değeri sayfa görüntüsü çizer; katman yalnız tıklanır kutuyu ve düzenleyiciyi çizer.
export function FieldLayer({ docId, index, size, store, locked, k, pageKey, focusReq, onFocusDone, onNav, onApplied, onSkipped, onError }: Props) {
  const [fields, setFields] = useState<FieldView[] | null>(() => store.cache.get(`${docId}:${pageKey}`)?.fields ?? null);
  const [active, setActive] = useState<number | null>(null); // düzenleyicisi açık alan
  const [open, setOpen] = useState<number | null>(null); // açılır listesi açık alan
  const [act, setAct] = useState(0); // açık listede klavyeyle işaretli seçeneğin sırası
  const [tip, setTip] = useState<number | null>(null);
  const [, bump] = useState(0);
  const root = useRef<HTMLDivElement>(null);
  const edRef = useRef<{ cancel(): void } | null>(null);
  const refocus = useRef<number | null>(null), quiet = useRef(false); // Enter/Esc sonrası odak alanın kutusuna döner (Tab form sırasında sürer); odaklama düzenleyiciyi yeniden açmaz
  useEffect(() => { // her çizimden sonra
    const o = refocus.current;
    if (o === null) return;
    refocus.current = null;
    const e = root.current?.querySelector<HTMLElement>(`[data-obj="${o}"]`);
    if (e && !L.current.locked) { quiet.current = true; e.focus({ preventScroll: true }); quiet.current = false; }
  });
  const loadedKey = useRef<string | null>(store.cache.has(`${docId}:${pageKey}`) ? pageKey : null); // alanların okunduğu sayfa anahtarı
  const fieldsRef = useRef(fields); // en güncel (tahmini dahil) değerler: art arda tıklamalar bunun üstüne biner
  const L = useRef({ onSkipped, onError, onApplied, locked, pageKey });
  L.current = { onSkipped, onError, onApplied, locked, pageKey };
  const upd = (next: FieldView[]) => { fieldsRef.current = next; setFields(next); };
  useEffect(() => { const f = () => bump((x) => x + 1); store.subs.add(f); return () => { store.subs.delete(f); }; }, [store]);
  // Başka sayfadaki işlenmemiş yazımın değeri bu sayfadaki aynı adlı alanda da görünür.
  const eff = (list: FieldView[]) => (store.overlay.size ? list.map((f) => { const o = store.overlay.get(overlayKey(f)); return o ? withOverlay(f, o) : f; }) : list);

  useEffect(() => {
    const reg = { index, holds: (ov: Map<string, FieldValue>) => (fieldsRef.current ?? []).some((f) => ov.has(overlayKey(f))), loaded: () => loadedKey.current };
    store.layers.add(reg);
    return () => { store.layers.delete(reg); store.check(); };
  }, [store, index]);

  useEffect(() => {
    const ck = `${docId}:${pageKey}`, hit = store.cache.get(ck);
    if (hit) { upd(hit.fields); loadedKey.current = pageKey; store.check(); if (hit.skipped) L.current.onSkipped(); return; }
    let gone = false;
    pageFields(docId, index).then((r) => {
      if (gone) return;
      putCache(store.cache, ck, r); upd(r.fields); loadedKey.current = pageKey; store.check();
      if (r.skipped) L.current.onSkipped();
    }).catch((e) => { if (!gone) L.current.onError(errorMessage(e)); });
    return () => { gone = true; };
  }, [docId, index, pageKey]); // eslint-disable-line react-hooks/exhaustive-deps

  const byObj = (obj: number) => eff(fieldsRef.current ?? []).find((f) => f.obj === obj);
  // Değer işlenir: bir setField = bir geri alma adımı. Değer hemen ekrana (sonraki düzenleyiciye, başka sayfaya da) yansır; çekirdek sonucu gelince kesinleşir.
  // Yazımlar belge başına sırayla gider; sıraya girer girmez "düzenleme sürüyor" sayılır, böylece Kaydet kuyruğun hepsini bekler.
  const apply = (f: FieldView, value: FieldValue) => {
    if (L.current.locked) return; // kayıt sürerken yazım yok
    const before = fieldsRef.current ?? [];
    upd(guess(before, f, value));
    store.overlay.set(overlayKey(f), value); store.notify();
    store.n++;
    const done = trackEdit(docId);
    store.chain = store.chain.then(async () => {
      try {
        const r = await withEdit(docId, async () => { const x = await setField(docId, index, f.obj, value, f.name, f.kind.type); L.current.onApplied(x); return x; });
        store.lastKeys = r.info.keys;
        const nk = r.info.keys[index];
        if (nk) putCache(store.cache, `${docId}:${nk}`, { fields: r.fields, skipped: false });
        if (store.n === 1) upd(r.fields);
      } catch (e) {
        if (store.n === 1) upd(before);
        store.overlay.delete(overlayKey(f)); if (store.n === 1) store.notify(); // başarısız yazımın tahmini değeri bekleyenlerden düşer
        L.current.onError(errorMessage(e));
        if (e instanceof CoreError && e.code === "field_not_found") { // nesne numarası eskimiş (kayıt yeniden numaralamış olabilir): sayfa yeniden okunur
          const ck = `${docId}:${L.current.pageKey}`;
          void pageFields(docId, index).then((r) => { putCache(store.cache, ck, r); upd(r.fields); loadedKey.current = L.current.pageKey; store.check(); }).catch(() => {});
        }
      } finally {
        if (--store.n === 0) store.check();
        done();
      }
    });
  };

  const focusField = (f: FieldView) => {
    if (L.current.locked) return;
    setOpen(null);
    if (typed(f)) { setActive(f.obj); return; }
    setActive(null);
    const e = root.current?.querySelector<HTMLElement>(`[data-obj="${f.obj}"]`);
    e?.focus({ preventScroll: true }); scrollClear(e ?? null);
  };
  const go = (from: number, dir: 1 | -1) => {
    if (L.current.locked) return;
    const nav = navFields(eff(fieldsRef.current ?? [])), n = nav[nav.findIndex((f) => f.obj === from) + dir];
    if (n) focusField(n); else onNav(index, dir);
  };
  // Başka sayfadan gelen Tab: alanlar okununca ilk (ya da son) alana odaklanılır; alansız sayfa isteği komşuya iletir.
  useEffect(() => {
    if (!focusReq || focusReq.page !== index || !fields || locked) return; // kayıt sürerken Tab isteği yerine getirilmez
    const nav = navFields(fields);
    if (!nav.length) { onNav(index, focusReq.dir); return; }
    focusField(focusReq.dir > 0 ? nav[0] : nav[nav.length - 1]);
    onFocusDone();
  }, [focusReq, fields, locked]); // eslint-disable-line react-hooks/exhaustive-deps

  // Kayıt başlarken açık düzenleyici ve liste kapanır (yazılanlar kayıttan önce işlenmişti).
  useEffect(() => { if (locked) { setActive(null); setOpen(null); } }, [locked]);

  // Liste açılınca işaret seçili seçeneğe (yoksa ilkine) konur.
  useEffect(() => {
    const f = open === null ? undefined : byObj(open);
    if (f && (f.kind.type === "combo" || f.kind.type === "list")) setAct(Math.max(0, f.kind.options.findIndex((o) => chosen(f).includes(o.export))));
  }, [open]); // eslint-disable-line react-hooks/exhaustive-deps

  // Dışarı basış açık listeyi kapatır.
  useEffect(() => {
    if (open === null) return;
    const down = (e: PointerEvent) => {
      if (!(e.target instanceof Element) || !e.target.closest(".ff-choice, .ff-combo, .ff-list, .ff-edit")) {
        setOpen((current) => current === open ? null : current);
      }
    };
    window.addEventListener("pointerdown", down);
    return () => window.removeEventListener("pointerdown", down);
  }, [open]);

  const editorDone = (f: FieldView, v: string, how: EditEnd, changed: boolean) => {
    // Değişmeyen değer çekirdeğe gitmez (geçerli boş dışa aktarma değeri de silinmez).
    if (changed) { if (f.kind.type === "text") apply(f, { text: clipText(v, f.kind.maxLen) }); else apply(f, { choice: v === "" ? [] : [v] }); }
    setActive(null);
    keyboardCombo.current = null;
    setOpen((current) => current === f.obj ? null : current);
    if (how === "enter" || how === "esc") refocus.current = f.obj;
    if (how === "tab" || how === "shiftTab") go(f.obj, how === "tab" ? 1 : -1);
  };
  const pickCombo = (f: FieldView, exp: string) => { if (L.current.locked) return; edRef.current?.cancel(); keyboardCombo.current = null; setOpen(null); setActive(null); if (!sameChoice([exp], chosen(f))) apply(f, { choice: [exp] }); };
  const pickList = (f: FieldView, exp: string, ctrl: boolean) => {
    if (L.current.locked) return;
    const cur = f.kind.type === "list" ? chosen(byObj(f.obj) ?? f) : [];
    if (f.kind.type !== "list") return;
    const multi = f.kind.multi && ctrl, next = multi ? (cur.includes(exp) ? cur.filter((x) => x !== exp) : [...cur, exp]) : [exp];
    if (!f.kind.multi) setOpen(null);
    if (!sameChoice(next, cur)) apply(f, { choice: next });
  };
  const toggle = (f: FieldView) => { if (f.readonly) return; const v = toggleValue(f); if (v) apply(f, v); };

  const moveActive = (key: string, count: number) => {
    if (!count || !["ArrowDown", "ArrowUp", "Home", "End"].includes(key)) return false;
    setAct((a) => key === "Home" ? 0 : key === "End" ? count - 1 : Math.min(count - 1, Math.max(0, a + (key === "ArrowDown" ? 1 : -1))));
    return true;
  };

  const keyboardCombo = useRef<number | null>(null);
  const openComboByMouse = (obj: number) => {
    if (locked || open === obj) return;
    keyboardCombo.current = null;
    setOpen(obj);
  };
  const editableComboKey = (e: React.KeyboardEvent, f: FieldView) => {
    if (locked || f.kind.type !== "combo") return false;
    const expanded = open === f.obj;
    if ((e.altKey && e.key === "ArrowDown") || e.key === "F4") {
      keyboardCombo.current = f.obj;
      setActive(f.obj);
      setOpen(f.obj);
      return true;
    }
    if (!expanded) return false;
    if (e.key === "Escape") { keyboardCombo.current = null; setOpen(null); return true; }
    const options = f.kind.options;
    if ((e.key === "ArrowDown" || e.key === "ArrowUp") && moveActive(e.key, options.length)) { keyboardCombo.current = f.obj; return true; }
    if (e.key === "Enter" && keyboardCombo.current === f.obj && options[act]) { pickCombo(f, options[act].export); refocus.current = f.obj; return true; }
    return false;
  };

  const onKey = (e: React.KeyboardEvent) => {
    if (locked) return;
    const tg = e.target as Element, el = tg.closest<HTMLElement>("[data-obj]"), f = el ? byObj(Number(el.dataset.obj)) : undefined;
    if (!f || f.readonly || tg.closest(".ff-edit")) return; // salt okunur alan tuşları yok sayar; düzenleyici kendi tuşlarını işler
    if (f.kind.type === "combo" && f.kind.editable && editableComboKey(e, f)) {
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    const opts = open === f.obj && popup(f) && !typed(f) && (f.kind.type === "combo" || f.kind.type === "list") ? f.kind.options : null;
    if (e.key === "Tab") { e.preventDefault(); e.stopPropagation(); go(f.obj, e.shiftKey ? -1 : 1); }
    else if (opts && moveActive(e.key, opts.length)) e.preventDefault();
    else if (opts && opts.length && (e.key === " " || e.key === "Enter")) { e.preventDefault(); const x = opts[Math.min(act, opts.length - 1)].export; if (f.kind.type === "list") pickList(f, x, e.ctrlKey && e.key === " "); else pickCombo(f, x); }
    else if ((e.key === " " || e.key === "Enter") && (f.kind.type === "checkbox" || f.kind.type === "radio")) { e.preventDefault(); toggle(f); }
    else if (popup(f) && (e.key === " " || e.key === "Enter" || e.key === "ArrowDown")) { e.preventDefault(); setOpen(f.obj); }
    else if (e.key === "Escape" && open !== null) { e.preventDefault(); e.stopPropagation(); setOpen(null); }
  };

  const render = (f: FieldView) => {
    const kd = f.kind, st = { left: f.rect.x * k, top: f.rect.y * k, width: f.rect.w * k, height: f.rect.h * k };
    if (kd.type === "button" || kd.type === "signature") {
      const sig = kd.type === "signature";
      return (
        <div key={f.obj} data-obj={f.obj} className={`ff ff-inert objui${sig ? " ff-sig" : ""}`} role="button" aria-disabled="true" aria-label={sig ? t("form.sigLabel") : f.name} style={st}
          onMouseEnter={() => setTip(f.obj)} onMouseLeave={() => setTip((x) => (x === f.obj ? null : x))}>
          {sig && st.height >= 34 && <><b>{t("form.sigLabel")}</b><span>{t("form.sigHint")}</span></>}
          {tip === f.obj && <div className="ff-tip" role="tooltip">{t(sig ? "form.sigTip" : "form.buttonTip")}</div>}
        </div>
      );
    }
    const isToggle = kd.type === "checkbox" || kd.type === "radio";
    const base = { "data-obj": f.obj, "aria-label": f.readonly ? readonlyLabel(f.name) : f.name, style: st } as const;
    // Salt okunur kutu odaklanamaz (tabIndex yok) ve tuş almaz.
    if (f.readonly) return <div key={f.obj} {...base} className="ff ff-ro objui" role={isToggle ? kd.type : "textbox"} aria-readonly="true" aria-checked={isToggle ? toggleOn(f) : undefined} />;
    if (isToggle) return <div key={f.obj} {...base} className={`ff ff-${kd.type} objui`} role={kd.type} aria-checked={toggleOn(f)} tabIndex={locked ? -1 : 0} onClick={() => toggle(f)} />;
    if (popup(f) && !(kd.type === "combo" && kd.editable)) {
      const list = kd.type === "list" ? kd : null, opts = kd.type === "combo" || kd.type === "list" ? kd.options : [];
      return (
        <div key={f.obj} {...base} className={`ff ${list ? "ff-list" : "ff-combo"} objui`} role={list ? "listbox" : "combobox"} aria-expanded={open === f.obj} aria-activedescendant={open === f.obj ? optionId(`ff${f.obj}`, act) : undefined} tabIndex={locked ? -1 : 0} onClick={() => !locked && setOpen(open === f.obj ? null : f.obj)}>
          {open === f.obj && <ChoiceList options={opts} selected={chosen(f)} label={f.name} multi={list?.multi} idBase={`ff${f.obj}`} active={act} style={{ left: 0, top: "100%", minWidth: "100%", fontSize: fieldFontPt(f) * k }} onPick={(x, ctrl) => (list ? pickList(f, x, ctrl) : pickCombo(f, x))} />}
        </div>
      );
    }
    // yazı alanı ve yazılabilir açılır liste: tıklanınca (ya da Tab ile gelince) düzenleyici açılır
    const cells = combCells(f, k);
    return (
      <div key={f.obj} {...base} className="ff ff-text objui" role="textbox" aria-multiline={kd.type === "text" && kd.multiline ? true : undefined} tabIndex={locked ? -1 : 0} onFocus={() => !locked && !quiet.current && active === null && setActive(f.obj)}
        onPointerDown={kd.type === "combo" ? () => openComboByMouse(f.obj) : undefined}
        onClick={() => !locked && setActive(f.obj)}>
        {cells ? <span className="ff-comb-lines" style={{ gridTemplateColumns: `repeat(${cells}, 1fr)` }} aria-hidden="true">{Array.from({ length: cells }, (_, i) => <i key={i} />)}</span> : null}
      </div>
    );
  };

  const af = active !== null ? byObj(active) : undefined, ed = af && typed(af) && !af.readonly ? af : undefined;
  return (
    <div ref={root} className={locked ? "fieldlayer locked" : "fieldlayer"} data-page-size={`${size.widthPt}x${size.heightPt}`} onKeyDown={onKey} onMouseDownCapture={(e) => { if (locked) e.preventDefault(); }} onDoubleClick={(e) => e.stopPropagation()}>
      {eff(fields ?? []).filter((f) => f.obj !== ed?.obj).map(render)}
      {ed && (
        <>
          <FieldEditor key={ed.obj} field={ed} k={k} label={ed.name} initial={textOf(ed)}
            maxLen={ed.kind.type === "text" ? ed.kind.maxLen : null} comb={combCells(ed, k) !== null} multiline={ed.kind.type === "text" && ed.kind.multiline} password={ed.kind.type === "text" && ed.kind.password}
            combo={ed.kind.type === "combo" ? {
              expanded: open === ed.obj,
              listId: "ff" + ed.obj,
              activeId: open === ed.obj && keyboardCombo.current === ed.obj && ed.kind.options[act] ? optionId("ff" + ed.obj, act) : undefined,
              onClick: () => openComboByMouse(ed.obj),
              onKeyDown: (e) => editableComboKey(e, ed),
            } : undefined}
            handle={edRef} reg={(fn) => registerFlush(docId, fn)} onDone={(v, how, changed) => editorDone(ed, v, how, changed)} />
          {ed.kind.type === "combo" && open === ed.obj && (
            <ChoiceList options={ed.kind.options} selected={chosen(ed)} label={ed.name} idBase={"ff" + ed.obj} active={keyboardCombo.current === ed.obj ? act : undefined} style={{ left: ed.rect.x * k, top: (ed.rect.y + ed.rect.h) * k, minWidth: ed.rect.w * k, fontSize: fieldFontPt(ed) * k }} onPick={(x) => pickCombo(ed, x)} />
          )}
        </>
      )}
    </div>
  );
}
