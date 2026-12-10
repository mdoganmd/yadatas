import { useEffect, useRef, useState } from "react";
import { type ApplyMarkResult, type Mark, type MarkOp, type MarkView, type PageSizePt, type PointPt, type Rgb, pageMarks } from "../api/core";
import { t } from "../i18n";
import { LINE_COLORS } from "./ColorDots";
import { fontLabel, ObjectRow } from "./ContextRow";
import { type Corner, hitMark, isMovable, keepsRatio, type MarkState, markBox, moveMark, resizedBox, resizeMark, type Box } from "./marks";
import { NoteBadge, NoteCard, pinSize } from "./NoteCard";
import { registerFlush, trackEdit } from "../viewer/editEpoch";
import { TextBoxEditor } from "./TextBoxEditor";

interface Ref { page: number; id: number }
type TextBox = Extract<Mark, { kind: "textBox" }>;
type Editing = { page: number; draft: TextBox; id: number | null; originalId?: number; rotation?: number; restored?: boolean };
type Entry = { key: string; marks: MarkView[]; skipped: boolean; previousKeys?: Set<string> };
const NONE: MarkView[] = [];
const NEW_BOX_W = 200, NEW_BOX_SIZE = 14;
const CORNERS: Corner[] = ["tl", "tr", "bl", "br"];
const isBase = (m: MarkView) => m.mark.kind === "image" || m.mark.kind === "signature"; // görsel ve imza açıklamaların altında

interface Args {
  docId: number; keys: string[]; pages: PageSizePt[]; from: number; to: number;
  mark: MarkState; blocked: boolean;
  scaleOf(i: number): number; // piksel / pt
  apply(index: number, op: MarkOp): Promise<ApplyMarkResult | null>; // başarıda sonuç, hatada null
  onNotice(message: string | null): void; notified: Set<string>;
  onCustom?(c: Rgb): void;
  markTextTools: boolean;
  book?: boolean; // kitap modu: notlar yalnız okunur
  readOnly?: boolean; // UDF: Delete ve ok tuşları nesneye dokunmaz
}

// Sayfa eklemelerinin okunması (belge başına bir kez "okunamadı" bildirimi), nesne seçme/taşıma/boyutlama, metin kutusu yazma ve not kartı.
export function useObjects(a: Args) {
  const { docId, keys, mark } = a;
  const store = useRef(new Map<number, Entry>());
  const asked = useRef(new Map<string, Promise<Entry | undefined>>());
  const [, bump] = useState(0);
  const [selected, setSelected] = useState<Ref | null>(null);
  const [editing, setEditing] = useState<Editing | null>(null);
  const textToolbar = useRef<HTMLDivElement>(null);
  const textInput = useRef<HTMLTextAreaElement>(null);
  const textDraft = useRef<string | undefined>(undefined);
  const readFailed = useRef(false);
  const nextBox = useRef<Ref | null>(null);
  const endText = useRef<(text?: string, escaped?: boolean) => void | Promise<boolean>>(() => {});
  const [openNote, setOpenNote] = useState<Ref | null>(null);
  const [live, setLive] = useState<{ page: number; id: number; mark: Mark } | null>(null);
  const L = useRef({ ...a, selected, openNote });
  L.current = { ...a, selected, openNote };
  const active = mark.open && mark.tool === "select"; // nesne seçme yalnız "Seç" aracında (§5.1a)
  const drawing = mark.open && mark.tool !== "select";
  const off = useRef<(() => void) | null>(null);
  useEffect(() => () => off.current?.(), []);

  // Uygulama ara bir anahtarı gösteriyorsa aynı sayfanın son işlem sonucu kullanılır.
  const entryFor = (i: number, key: string | undefined) => {
    const entry = store.current.get(i);
    if (key !== undefined && (entry?.key === key || entry?.previousKeys?.has(key))) return entry;
  };
  const marksOf = (i: number) => entryFor(i, keys[i])?.marks ?? NONE;
  const byRef = (r: Ref | null) => (r ? marksOf(r.page).find((m) => m.id === r.id) : undefined);

  const read = (i: number, key: string) => {
    const request = docId + ":" + i + ":" + key;
    const pending = asked.current.get(request);
    if (pending) return pending;
    const promise = Promise.resolve().then(() => pageMarks(docId, i)).then((r) => {
      if (L.current.docId !== docId || L.current.keys[i] !== key) return;
      const existing = entryFor(i, key);
      if (existing) return existing;
      const entry = { key, ...r };
      store.current.set(i, entry);
      bump((v) => v + 1);
      setSelected((s) => (s && s.page === i && !r.marks.some((m) => m.id === s.id) ? null : s));
      setOpenNote((n) => (n && n.page === i && !r.marks.some((m) => m.id === n.id) ? null : n));
      setEditing((ed) => {
        if (ed?.page !== i || ed.id === null) return ed;
        const latest = r.marks.find((m) => m.id === ed.id);
        return latest?.mark.kind === "textBox"
          ? { ...ed, draft: latest.mark, rotation: latest.viewRotation }
          : { ...ed, id: null, restored: true };
      });
      return entry;
    }).catch(() => undefined).finally(() => { asked.current.delete(request); });
    asked.current.set(request, promise);
    return promise;
  };

  // Görünen sayfaları ve düzenleyicinin bağlı olduğu sayfayı güncel tut.
  const editingPage = editing?.page;
  useEffect(() => {
    const refresh = (i: number) => {
      const key = keys[i];
      if (key === undefined) return;
      const entry = entryFor(i, key);
      if (!entry) void read(i, key);
      else if (entry.key === key) entry.previousKeys?.clear();
    };
    for (let i = a.from; i <= a.to; i++) refresh(i);
    if (editingPage !== undefined && (editingPage < a.from || editingPage > a.to)) refresh(editingPage);
  }, [docId, keys, a.from, a.to, editingPage]);

  // Çekirdeğe giden işlemler sırayla çalışır; her biri en güncel eklemeleri görür.
  const chain = useRef<Promise<unknown>>(Promise.resolve());
  const exec = (page: number, build: (marks: MarkView[], loaded: boolean) => MarkOp | null): Promise<ApplyMarkResult | null> => {
    const run = async () => {
      let previousKey: string | undefined, entry: Entry | undefined;
      do {
        previousKey = L.current.keys[page];
        entry = entryFor(page, previousKey);
        if (!entry && previousKey !== undefined) entry = await read(page, previousKey);
      } while (previousKey !== L.current.keys[page]);
      const op = build(entry?.marks ?? NONE, entry !== undefined);
      if (!op) return null;
      const l = L.current, notice = docId + ":annotSkipped";
      if (entry?.skipped && op.kind !== "add" && !l.notified.has(notice)) {
        l.notified.add(notice);
        l.onNotice(t("mark.annotSkipped"));
      }
      const r = await L.current.apply(page, op);
      if (r) {
        // App ara anahtarlardan birini çizse de sıradaki işlem son çekirdek sonucunu görür.
        const previousKeys = entry?.previousKeys ?? new Set<string>();
        if (previousKey !== undefined) previousKeys.add(previousKey);
        if (entry) previousKeys.add(entry.key);
        store.current.set(page, { key: r.info.keys[page], marks: r.marks, skipped: entry?.skipped ?? false, previousKeys });
        bump((v) => v + 1);
      }
      return r;
    };
    const done = trackEdit(L.current.docId); // sıradaki (henüz başlamamış) işlem de kapatma/kaydetme beklemesine sayılır
    const p = chain.current.then(run, run);
    chain.current = p.catch(() => null);
    void p.then(done, done);
    return p;
  };
  const send = (page: number, op: MarkOp) => exec(page, () => op);
  // Açık yazı alanı/not kartı kendi bitirme işlevini buraya bırakır; kapatma ve kaydetme önce bunu çağırır.
  const reg = (f: () => void | Promise<boolean>) => registerFlush(L.current.docId, async () => {
    const finished = f();
    await chain.current;
    return (await finished) === false && textDraft.current !== undefined ? false : undefined;
  });

  // Yazılan metin burada silinmez: yazı alanı kendi odak/dışarı basış kuralıyla bitirir ve metni verir.
  const clear = () => setSelected(null);
  useEffect(() => { if (!active) { setSelected(null); setLive(null); } }, [active]);
  // Açık not kartı kapanırken yazılanı kendi söküm temizliği kaydeder (closeNote).
  useEffect(() => { if (a.blocked) { clear(); setOpenNote(null); } }, [a.blocked]);
  useEffect(() => { nextBox.current = null; }, [active, a.blocked, docId]);
  useEffect(() => () => { nextBox.current = null; }, []);

  const topHit = (i: number, p: PointPt) => {
    const all = marksOf(i), order = [...all.filter(isBase), ...all.filter((m) => !isBase(m))];
    for (let j = order.length - 1; j >= 0; j--) if (hitMark(order[j].mark, p)) return order[j];
    return null;
  };

  // Sürükleme: 3 pikseli geçince başlar; her harekette dx, dy (pt) ile önizleme, bırakınca kesinleşir.
  const track = (e: { clientX: number; clientY: number }, i: number, step: (dx: number, dy: number) => void, end: (dx: number, dy: number, moved: boolean) => void) => {
    off.current?.();
    const k = a.scaleOf(i), x0 = e.clientX, y0 = e.clientY;
    let moved = false, dx = 0, dy = 0;
    const move = (ev: PointerEvent) => {
      if (!moved && Math.hypot(ev.clientX - x0, ev.clientY - y0) < 3) return;
      moved = true; dx = Math.round((ev.clientX - x0) / k * 100) / 100; dy = Math.round((ev.clientY - y0) / k * 100) / 100; // 0,01 pt: kayan nokta artığı dosyaya girmesin
      step(dx, dy);
    };
    const stop = () => { window.removeEventListener("pointermove", move); window.removeEventListener("pointerup", up); window.removeEventListener("pointercancel", cancel); off.current = null; };
    const up = () => { stop(); end(dx, dy, moved); };
    const cancel = () => { stop(); end(0, 0, false); };
    off.current = stop;
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", cancel);
  };
  const commit = (i: number, id: number, m: Mark) => { void send(i, { kind: "update", id, mark: m }).finally(() => setLive(null)); };
  // Satır düzenlemeleri tıklama anındaki değil, işlem sırasındaki güncel nesneye uygulanır.
  // Dosyadaki yazı tipi listede yoksa kutu düzenlenirken belge başına bir kez bildirilir.
  const noteReplaced = (m: Mark | undefined) => {
    const l = L.current, k = `${l.docId}:fontReplaced`;
    if (m?.kind === "textBox" && m.fontReplaced && !l.notified.has(k)) { l.notified.add(k); l.onNotice(t("mark.fontReplaced", { font: fontLabel(m.font) })); }
  };
  const patch = (r: Ref, p: Partial<TextBox> & { color?: Rgb }) => { if (!("font" in p) && ("size" in p || "bold" in p || "italic" in p)) noteReplaced(byRef(r)?.mark); void exec(r.page, (marks) => { const v = marks.find((m) => m.id === r.id); return v ? { kind: "update", id: r.id, mark: { ...v.mark, ...p } as Mark } : null; }).finally(() => setLive(null)); };
  const remove = (r: Ref) => { void exec(r.page, (marks) => (marks.some((m) => m.id === r.id) ? { kind: "delete", id: r.id } : null)).then((r2) => { if (r2) setSelected(null); }); };

  // Yalnız dışarı doğru kısıtlanır: sayfa dışına taşmış nesne içeri doğru serbestçe hareket eder.
  const clamp1 = (d: number, lo: number, hi: number, size: number) => (d > 0 ? Math.max(0, Math.min(d, size - hi)) : Math.min(0, Math.max(d, -lo)));
  const clampMove = (b: Box, dx: number, dy: number, size: PageSizePt) => [clamp1(dx, b.x0, b.x1, size.widthPt), clamp1(dy, b.y0, b.y1, size.heightPt)] as const;
  const startMove = (e: { clientX: number; clientY: number }, i: number, v: MarkView) => {
    const m0 = v.mark, b = markBox(m0);
    if (!b || !isMovable(m0)) return;
    track(e, i, (dx, dy) => { const [x, y] = clampMove(b, dx, dy, a.pages[i]); setLive({ page: i, id: v.id, mark: moveMark(m0, x, y) }); },
      (dx, dy, moved) => { if (!moved) { setLive(null); return; } const [x, y] = clampMove(b, dx, dy, a.pages[i]); commit(i, v.id, moveMark(m0, x, y)); });
  };
  const startResize = (e: React.PointerEvent, corner: Corner) => {
    e.stopPropagation(); e.preventDefault();
    const s = selected, v = byRef(s);
    if (!s || !v) return;
    const m0 = v.mark, b = markBox(m0)!, lock = keepsRatio(m0);
    track(e, s.page, (dx, dy) => setLive({ page: s.page, id: s.id, mark: resizeMark(m0, resizedBox(b, corner, dx, dy, lock, a.pages[s.page])) }),
      (dx, dy, moved) => { if (!moved) { setLive(null); return; } commit(s.page, s.id, resizeMark(m0, resizedBox(b, corner, dx, dy, lock, a.pages[s.page]))); });
  };

  // Viewer'ın sayfa üstü basış işleyicisi: nesneye bastıysa true (metin seçimi başlamaz).
  const onDown = (e: { clientX: number; clientY: number }, i: number, p: PointPt): boolean => {
    if (!active) return false;
    const h = topHit(i, p);
    if (!h) { clear(); return false; }
    setSelected({ page: i, id: h.id });
    startMove(e, i, h);
    return true;
  };
  const openBox = (r: Ref) => {
    const v = entryFor(r.page, L.current.keys[r.page])?.marks.find((m) => m.id === r.id);
    if (v?.mark.kind !== "textBox") return;
    setSelected(r);
    textDraft.current = undefined;
    readFailed.current = false;
    setEditing({ page: r.page, id: r.id, originalId: r.id, draft: v.mark, rotation: v.viewRotation });
    noteReplaced(v.mark);
  };
  const onDouble = (i: number, p: PointPt): boolean => {
    if (!active) return false;
    const h = topHit(i, p);
    if (!h) return false;
    if (h.mark.kind === "textBox") {
      const target = { page: i, id: h.id };
      if (!editing) openBox(target);
      else if (editing.page !== i || editing.id !== h.id) {
        nextBox.current = target;
        void Promise.resolve(endText.current()).then((accepted) => {
          if (nextBox.current !== target) return;
          nextBox.current = null;
          const l = L.current;
          if (accepted !== false && l.docId === docId && l.mark.open && l.mark.tool === "select" && !l.blocked) openBox(target);
        });
      }
    }
    return true;
  };

  // Metin ve not araçları: tıklanan yere yeni kutu/not.
  const place = (i: number, tool: "text" | "note", p: PointPt) => {
    if (openNote || editing) return; // açık kart ya da yazı varken tıklama yalnız onu bitirir
    if (tool === "text") {
      const s = a.pages[i];
      const h = NEW_BOX_SIZE * 1.4;
      const rect = { x: Math.max(0, Math.min(p.x, s.widthPt - NEW_BOX_W)), y: Math.max(0, Math.min(p.y, s.heightPt - h)), w: NEW_BOX_W, h };
      textDraft.current = undefined;
      readFailed.current = false;
      setEditing({ page: i, id: null, draft: { kind: "textBox", rect, text: "", font: "arial",
        size: NEW_BOX_SIZE, bold: false, italic: false, color: LINE_COLORS[0], bake: false } });
      return;
    }
    void send(i, { kind: "add", mark: { kind: "note", at: p, text: "", created: "" } }).then((r) => {
      const n = r && [...r.marks].reverse().find((m) => m.mark.kind === "note");
      if (n) setOpenNote({ page: i, id: n.id });
    });
  };

  const finishText = (ed: Editing, text: string, escaped = false): void | Promise<boolean> => {
    const empty = text.trim() === "";
    const typed = textDraft.current !== undefined;
    const id = ed.id;
    if (escaped && readFailed.current && !entryFor(ed.page, L.current.keys[ed.page])) {
      setEditing(null);
      return;
    }
    if (id === null) {
      setEditing(null);
      if (!empty && (!ed.restored || (typed && !escaped))) void send(ed.page, { kind: "add", mark: { ...ed.draft, text } });
      return;
    }
    // Anahtar değişirken gelen yazıyı güncel kutuya uygula veya geri alınmışsa yeni kutu olarak bitir.
    let loaded = false;
    return exec(ed.page, (marks, ready) => {
      loaded = ready;
      if (!loaded) return null;
      const v = marks.find((m) => m.id === id);
      if (v?.mark.kind !== "textBox") return empty || escaped || !typed ? null : { kind: "add", mark: { ...ed.draft, text } };
      if (empty) return { kind: "delete", id };
      return typed && text !== v.mark.text ? { kind: "update", id, mark: { ...v.mark, text } } : null;
    }).then((r) => {
      if (loaded || escaped) setEditing(null);
      else if (!readFailed.current) {
        readFailed.current = true;
        L.current.onNotice(t("error.internal"));
      }
      if (r && empty) setSelected((s) => s?.id === id && s.page === ed.page ? null : s);
      return loaded || escaped;
    });
  };
  const closeNote = (r: Ref, text: string) => {
    setOpenNote((n) => (n && n.page === r.page && n.id === r.id ? null : n)); // başka rozete geçilmişse yenisi açık kalır
    if (!L.current.book) {
    const v = byRef(r);
    if (v && v.mark.kind === "note") {
      if (text.trim() === "" && (v.origin.kind === "new" || v.mark.text.trim() !== "")) void send(r.page, { kind: "delete", id: r.id }); // boşaltılan not silinir; dosyadaki zaten boş not yalnız bakıldı diye silinmez
      else if (v.mark.text !== text) void send(r.page, { kind: "update", id: r.id, mark: { ...v.mark, text } });
    }
    }
    // Kart kapanınca odak kendi rozetine döner; odak başka bir alana geçmişse dokunulmaz.
    queueMicrotask(() => { const a = document.activeElement; if (!a || a === document.body) document.querySelector<HTMLElement>(`[data-note="${r.page}:${r.id}"]`)?.focus(); });
  };

  // Klavye (Viewer'ın odak kuralından sonra): Esc seçimi bırakır, Delete siler, oklar 1 pt (Shift: 10 pt) kaydırır.
  const onKey = (e: KeyboardEvent): boolean => {
    const s = L.current.selected;
    if (!s || L.current.readOnly) return false;
    if (e.key === "Escape") { clear(); return true; }
    if (e.key === "Delete") { if (!e.repeat) remove(s); return true; }
    const d = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
    if (!d || e.ctrlKey || e.altKey || e.metaKey) return false;
    const step = e.shiftKey ? 10 : 1;
    void exec(s.page, (marks) => {
      const v = marks.find((m) => m.id === s.id);
      if (!v || !isMovable(v.mark)) return null;
      const b = markBox(v.mark)!, size = L.current.pages[s.page], [x, y] = clampMove(b, d[0] * step, d[1] * step, size);
      return x === 0 && y === 0 ? null : { kind: "update", id: s.id, mark: moveMark(v.mark, x, y) };
    });
    return true;
  };

  const sel = byRef(selected);
  const editedRef = editing?.id == null ? null : { page: editing.page, id: editing.id };
  const edited = byRef(editedRef);
  const editedMark = edited?.mark.kind === "textBox" ? edited.mark : editing?.draft ?? null;
  const typing = mark.open && !a.blocked && a.markTextTools && editedMark !== null;
  const target = typing ? editedRef : active ? selected : null;
  const view = typing ? edited : target ? sel : undefined;
  const rowMark = typing ? editedMark : view && (live?.id === view.id ? live.mark : view.mark);
  const ctx = rowMark ? (
    <ObjectRow mark={rowMark} custom={mark.custom} onCustom={a.onCustom} behind={view?.behind}
      rowRef={typing ? textToolbar : undefined}
      onResume={typing ? () => textInput.current?.focus({ preventScroll: true }) : undefined}
      onEscape={typing ? () => void endText.current(undefined, true) : undefined}
      onChange={(p) => {
        if (target) patch(target, p);
        else setEditing((ed) => ed?.id === null ? { ...ed, draft: { ...ed.draft, ...p } } : ed);
      }}
      onRaise={target ? () => void send(target.page, { kind: "raise", id: target.id }) : undefined}
      onLower={target ? () => void send(target.page, { kind: "lower", id: target.id }).then((r) => { if (r?.behindHidden) L.current.onNotice(t("mark.behindHidden")); }) : undefined}
      stackingDisabled={!target}
      onDelete={() => { if (typing) void endText.current(""); else if (target) remove(target); }} />
  ) : null;

  /** Sayfa üstündeki parçalar: not rozetleri ve kartı, seçili nesnenin çerçevesi, yazılan metin kutusu. */
  const render = (i: number, pageW: number, pageH: number) => {
    const k = a.scaleOf(i);
    const notes = marksOf(i).filter((m) => m.mark.kind === "note");
    const opened = openNote?.page === i ? byRef(openNote) : undefined;
    const fr = selected?.page === i && active && sel ? (live?.id === sel.id ? live.mark : sel.mark) : null, fb = fr && markBox(fr);
    const ed = editing?.page === i ? editing : null;
    const pad = fr?.kind === "ink" ? fr.width / 2 : 0;
    return (
      <>
        {notes.map((n) => {
          const m = n.mark as Extract<Mark, { kind: "note" }>;
          // Açık kart varken başka (ya da aynı) rozete basmak kartı söker; yazılan metin sökümde kaydedilir.
          return <NoteBadge key={n.id} id={`${i}:${n.id}`} at={m.at} k={k} text={m.text} open={opened?.id === n.id} inert={drawing}
            onToggle={() => setOpenNote(opened?.id === n.id ? null : { page: i, id: n.id })} />;
        })}
        {opened && opened.mark.kind === "note" && (
          <NoteCard key={opened.id} anchor={{ left: opened.mark.at.x * k, top: opened.mark.at.y * k, size: pinSize(k), pageW, pageH }} text={opened.mark.text} created={opened.mark.created} readOnly={a.book}
            onClose={(text) => closeNote({ page: i, id: opened.id }, text)} reg={reg} onDelete={() => { const r = openNote!; setOpenNote(null); void send(r.page, { kind: "delete", id: r.id }); }} />
        )}
        {fb && !ed && (
          <div className="obj-frame objui" style={{ left: (fb.x0 - pad) * k, top: (fb.y0 - pad) * k, width: (fb.x1 - fb.x0 + 2 * pad) * k, height: (fb.y1 - fb.y0 + 2 * pad) * k }}>
            {fr && isMovable(fr) && CORNERS.map((c) => <span key={c} className="obj-handle" data-corner={c} onPointerDown={(e) => startResize(e, c)} />)}
          </div>
        )}
        {ed && editedMark && <TextBoxEditor key={ed.originalId} mark={editedMark} k={k} onDone={(text, escaped) => finishText(ed, text, escaped)}
          rotation={edited?.viewRotation ?? ed.rotation}
          inputRef={textInput} initialText={textDraft.current} onChange={(text) => { textDraft.current = text; }}
          toolbar={a.markTextTools ? textToolbar : undefined}
          reg={(f) => { endText.current = f; return reg(f); }} />}
      </>
    );
  };

  return { render, ctx, onDown, onDouble, place, onKey, hasSelection: selected !== null, clear, scaleOf: a.scaleOf };
}
