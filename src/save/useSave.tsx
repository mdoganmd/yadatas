import { save as saveFileDialog } from "@tauri-apps/plugin-dialog";
import { type ReactNode, lazy, Suspense, useEffect, useRef, useState } from "react";
import { CoreError, type FileStamp, mdOpen, mdSave, mdSavePdf, mdStatus, saveDocument, saveFlattened, saveUdfPdf } from "../api/core";
import { currentLang, t } from "../i18n";
import type { MdBackups } from "../recovery/mdBackups";
import type { TabsAction, TabsState } from "../tabs/tabs";
import type { NoticeOpts } from "../shell/NoticeBar";
import { errorMessage, warningNotices } from "../tools/output";
import { epochOf, needsSettle, settle, withEdit } from "../viewer/editEpoch";

interface Deps {
  get(): TabsState;
  dispatch(a: TabsAction): void;
  setNotice(text: string | null, opts?: NoticeOpts): void;
  closeTab(id: number): void; // sekmeyi ve belgesini sorusuz kapatır
  closeApp(): void | Promise<void>; // pencereyi sorusuz kapatır
  stopOcr?(tabId: number): Promise<void> | undefined; // sekme kapanmadan önce süren OCR iptal edilir ve beklenir
  saveBlocked?(tabId: number): boolean; // OCR sürerken kayıt yok (arka uç `ocr_busy` döner)
  toolDirty?(tabId: number): boolean; // ana sayfa sekmesindeki araç (Tara) kaydedilmemiş taslak tutuyor: kapatma önce sorar
  onHistoryCleared(docId: number): void; // geçmiş temizlendi: belgenin görüntü/küçük resim/bağlantı önbellekleri sıfırlanır
  waitForRedact?(docId: number): Promise<void> | undefined;
  /** Kaydedilmemiş silmesi olan belge kaydedilirken: sekmeyi etkinleştirip onay kartını açar; null: vazgeçildi. release: kayıt bitince çağrılır. */
  openFile?(path: string): unknown; // "PDF kaydedildi" bildirimindeki Aç
  mdBackups?: MdBackups; // Markdown kurtarma kayıtları: kayıt/kapatma yollarında silinir
  confirmRedact(tabId: number): Promise<{ cleanMetadata: boolean; release(): void } | null>;
}
type Choice = "over" | "as";
type Outcome = { ok: true } | { ok: false; reason: string; sourceChanged?: boolean }; // reason boş: kullanıcı vazgeçti
export interface Prompt {
  seq: number; title: string; body: string;
  actions: { id: string; label: string; kind: "primary" | "secondary" | "danger" }[];
  snap?: boolean; // kart tam piksele oturtulur (Dialog snapCenter)
  className?: string; // kart sınıfı (ör. tam sayı satır yükseklikleri için)
  files?: { tabId: number; name: string; choosable: boolean }[]; // choosable: ilk kaydı henüz sorulmamış
  resolve(id: string | null): void;
}

const SavePrompt = lazy(() => import("./SavePrompt").then((m) => ({ default: m.SavePrompt })));

const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;
const GAVE_UP: Outcome = { ok: false, reason: "" };

export function useSave({ stopOcr, saveBlocked, toolDirty, get, dispatch, setNotice, closeTab, closeApp, onHistoryCleared, waitForRedact, confirmRedact, openFile, mdBackups }: Deps) {
  useEffect(() => {
    const warm = () => { void import("./SavePrompt").catch(() => {}); };
    if (typeof requestIdleCallback === "function") {
      const id = requestIdleCallback(warm);
      return () => cancelIdleCallback(id);
    }
    const id = setTimeout(warm, 0);
    return () => clearTimeout(id);
  }, []);
  const [prompt, setPrompt] = useState<Prompt | null>(null);
  const promptRef = useRef<Prompt | null>(null);
  const seq = useRef(0);
  const [choices, setChoices] = useState<Record<number, Choice>>({});
  const choicesRef = useRef(choices);
  const [saving, setSaving] = useState<ReadonlySet<number>>(new Set()); // kaydı süren sekmeler
  const pending = useRef(new Map<number, Promise<Outcome>>()); // kaydı süren sekmeler
  const pickerFlows = useRef(0);
  const openPickers = useRef(0);
  const [pickerOpen, setPickerOpen] = useState(false);
  const recoverySaveAs = useRef(new Map<number, Promise<Outcome>>());
  const [closing, setClosing] = useState(false); // "Tümünü kaydet" sürerken yeni kapatma isteği ve kısayollar yok sayılır
  const closingRef = useRef(false);
  const signedAsked = useRef(new Set<number>()); // imza sorusu bu belgede onaylandı (oturumda bir kez)

  const cancelBtn = { id: "cancel", label: t("save.cancel"), kind: "secondary" } as const;
  const ask = (p: Omit<Prompt, "seq" | "resolve">) => new Promise<string | null>((resolve) => {
    if (promptRef.current) { resolve(null); return; }
    promptRef.current = { ...p, seq: ++seq.current, resolve };
    setPrompt(promptRef.current);
  });
  const answer = (id: string | null) => {
    const p = promptRef.current;
    promptRef.current = null; // eşzamanlı: ardışık sorular yeni soruyu açabilsin
    setPrompt(null);
    p?.resolve(id);
  };
  const choose = (tabId: number, c: Choice) => { choicesRef.current = { ...choicesRef.current, [tabId]: c }; setChoices(choicesRef.current); };

  const saveError = (e: unknown) => {
    if (e instanceof CoreError) {
      if (e.code === "read_only") return t("save.error.read_only");
      if (e.code === "password_too_long") return t("security.tooLong");
    }
    return errorMessage(e);
  }; // Çıkar'da Farklı kaydet yok: ayrı metin
  const docTab = (id: number) => { const x = get().tabs.find((v) => v.id === id); return x?.kind === "doc" && x.doc ? x : null; };

  const confirmSignedFiles = async (names: string[]) => {
    const name = names.join(", ");
    return (await ask({
      title: t("save.signedTitle"),
      body: t(names.length === 1 ? "save.signedBody" : "save.signedFilesBody", { name }),
      actions: [cancelBtn, { id: "save", label: t("file.save"), kind: "primary" }],
    })) === "save";
  };
  const confirmSigned = (x: NonNullable<ReturnType<typeof docTab>>): Promise<boolean> | undefined => {
    const docId = x.doc!.docId;
    if (!x.doc!.signed || signedAsked.current.has(docId)) return;
    return confirmSignedFiles([x.fileName]).then((approved) => {
      if (approved) signedAsked.current.add(docId);
      return approved;
    });
  };

  const externalError = (x: NonNullable<ReturnType<typeof docTab>>): Outcome | null =>
    x.external === null || x.recovered ? null : { ok: false, reason: t(x.external === "missing" ? "external.missing" : x.dirty ? "external.changedDirty" : "external.changed") };

  /** `path` null: kendi yolunun üzerine yaz. Hata metnini döndürür; bildirim göstermez. */
  const saveSeq = useRef(new Map<number, { n: number; o: Outcome }>()); // kayıt başına son tamamlanan yazım
  const write = async (id: number, path: string | null, cleanMetadata: boolean): Promise<Outcome> => {
    let settled = false;
    const seen = saveSeq.current.get(id)?.n ?? 0;
    for (;;) {
      for (let inflight = pending.current.get(id); inflight; inflight = pending.current.get(id)) { // süren kaydı bekle; kaydedilmişse (Kaydet) ve sonra değişiklik yoksa biter, değilse sıra yeniden bakılır
        const o = await inflight;
        if (o.ok && path === null && !docTab(id)?.dirty) return o;
        if (!o.ok && o.sourceChanged && path === null) return o;
      }
      // Dosyaya yazmadan hemen önce bekleyen alan yazımları bitmiş olsun; beklerken başka kayıt başladıysa ona katılınır (aynı yeniden deneme iki kez yazılmaz).
      const d = docTab(id)?.doc;
      if (settled || !(d && needsSettle(d.docId))) break;
      settled = true;
      if (!(await settle(d.docId, undefined, { allowTimeout: true }))) return GAVE_UP;
      const done = saveSeq.current.get(id);
      if (path === null && done && done.n > seen && done.o.ok && !docTab(id)?.dirty) return done.o;
    }
    const x = docTab(id);
    if (!x) return GAVE_UP;
    const refused = externalError(x);
    if (refused) return refused;
    const p = doWrite(x, id, path, cleanMetadata);
    pending.current.set(id, p); setSaving(new Set(pending.current.keys()));
    try { const o = await p; saveSeq.current.set(id, { n: (saveSeq.current.get(id)?.n ?? 0) + 1, o }); return o; } finally { if (pending.current.get(id) === p) pending.current.delete(id); setSaving(new Set(pending.current.keys())); }
  };
  const doWrite = async (x: NonNullable<ReturnType<typeof docTab>>, id: number, path: string | null, cleanMetadata: boolean): Promise<Outcome> => {
    const docId = x.doc!.docId;
    try {
      // Kayıt sürerken başka bir düzenleme (işaret, alan, geri al) olduysa onun sonucu daha yenidir: kayıt yanıtı belge durumunu ezmez, sekme kirli kalır.
      const { r, stale } = await withEdit(docId, async () => {
        const e0 = epochOf(docId);
        const r = x.saveOptions
          ? await saveDocument(docId, path ?? undefined, cleanMetadata, x.saveOptions)
          : await saveDocument(docId, path ?? undefined, cleanMetadata);
        return { r, stale: epochOf(docId) !== e0 };
      });
      const to = path ?? x.path!;
      dispatch(stale ? { type: "savedStale", tabId: id, path: to, fileName: baseName(to) } : { type: "saved", tabId: id, doc: r.doc, path: to, fileName: baseName(to), saveOptionsVersion: x.saveOptionsVersion });
      if (r.historyCleared) onHistoryCleared(docId);
      const parts = warningNotices(r.warnings);
      if (r.redactionVerified) parts.unshift(t("redact.verified"));
      else if (r.historyCleared) parts.unshift(t("save.historyCleared"));
      if (parts.length) setNotice(parts.join(" · "), r.redactionVerified && !r.warnings.length ? { kind: "ok" } : undefined);
      return { ok: true };
    } catch (e) {
      if (e instanceof CoreError && e.doc?.docId === docId) {
        dispatch({ type: "refreshDoc", tabId: id, doc: e.doc });
        if ((x.doc!.canUndo || x.doc!.canRedo) && !e.doc.canUndo && !e.doc.canRedo) onHistoryCleared(docId);
      }
      if (x.recovered && path === null && e instanceof CoreError && e.code === "source_changed") {
        return { ok: false, reason: "", sourceChanged: true };
      }
      if (e instanceof CoreError && e.code === "placed_not_reopened") {
        dispatch({ type: "placedNotReopened", tabId: id, saveOptionsVersion: x.saveOptionsVersion });
      }
      return { ok: false, reason: saveError(e) };
    }
  };

  // Seçici ile yazım arasındaki beklemede kapatma isteği tekrar verilmemeli.
  const withPicker = async (run: () => Promise<Outcome>): Promise<Outcome> => {
    pickerFlows.current++;
    try { return await run(); }
    finally {
      pickerFlows.current--;
      setSaving(new Set(pending.current.keys()));
    }
  };
  const pickFile: typeof saveFileDialog = async (options) => {
    openPickers.current++;
    setPickerOpen(true);
    try { return await saveFileDialog(options); }
    finally { if (--openPickers.current === 0) setPickerOpen(false); }
  };

  const runSaveAs = async (id: number, cleanMetadata = false): Promise<Outcome> => {
    const x = docTab(id);
    if (!x) return GAVE_UP;
    const refused = externalError(x);
    if (refused) return refused;
    const signed = confirmSigned(x);
    if (signed && !(await signed)) return GAVE_UP;
    return withPicker(async () => {
      try {
        const path = await pickFile({ defaultPath: x.path ?? x.fileName, filters: [{ name: t("dialog.pdfFilter"), extensions: ["pdf"] }] });
        return path ? await write(id, path, cleanMetadata) : GAVE_UP;
      } catch (e) {
        return { ok: false, reason: saveError(e) };
      }
    });
  };

  const runRecoverySaveAs = async (id: number, cleanMetadata: boolean): Promise<Outcome> => {
    const current = recoverySaveAs.current.get(id);
    if (current) return current;
    const next = runSaveAs(id, cleanMetadata);
    recoverySaveAs.current.set(id, next);
    try { return await next; }
    finally { recoverySaveAs.current.delete(id); }
  };

  /** Sabitleyerek kaydet: her zaman yeni dosya; sekme özgün belgede ve kirli kalır, yeni dosya açılmaz. */
  const runFlatten = async (id: number, cleanMetadata = false): Promise<Outcome> => {
    const x = docTab(id);
    if (!x) return GAVE_UP;
    const refused = externalError(x);
    if (refused) return refused;
    const signed = confirmSigned(x);
    if (signed && !(await signed)) return GAVE_UP;
    return withPicker(async () => {
      try {
        const cut = Math.max(x.path?.lastIndexOf("\\") ?? -1, x.path?.lastIndexOf("/") ?? -1);
        const name = `${t("form.flattenName", { name: x.fileName.replace(/\.pdf$/i, "") })}.pdf`;
        const path = await pickFile({ defaultPath: x.path && cut > 0 ? `${x.path.slice(0, cut + 1)}${name}` : name, filters: [{ name: t("dialog.pdfFilter"), extensions: ["pdf"] }] });
        if (!path) return GAVE_UP;
        // Dosyaya yazmadan önce süren kayıt ve bekleyen alan yazımları bitsin; yazım sürerken alanlar kilitli kalsın (pending).
        for (let settled = false; ;) {
          const inflight = pending.current.get(id);
          if (inflight) { await inflight; continue; }
          const d = docTab(id)?.doc;
          if (settled || !(d && needsSettle(d.docId))) break;
          settled = true;
          if (!(await settle(d.docId, undefined, { allowTimeout: true }))) return GAVE_UP;
        }
        const y = docTab(id);
        if (!y) return GAVE_UP;
        const again = externalError(y);
        if (again) return again;
        const p = (async (): Promise<Outcome> => {
          try {
            const r = await saveFlattened(y.doc!.docId, path, cleanMetadata);
            const parts = [t("form.flattenDone", { name: baseName(path) }), ...warningNotices(r.warnings)];
            setNotice(parts.join(" · "), r.warnings.length ? undefined : { kind: "ok" });
            return { ok: true };
          } catch (e) { return { ok: false, reason: saveError(e) }; }
        })();
        pending.current.set(id, p); setSaving(new Set(pending.current.keys()));
        try { return await p; } finally { if (pending.current.get(id) === p) pending.current.delete(id); setSaving(new Set(pending.current.keys())); }
      } catch (e) {
        return { ok: false, reason: saveError(e) };
      }
    });
  };

  /** UDF sekmesi: PDF olarak kaydet. Sekme olduğu gibi kalır (yol, ad, salt okunurluk); kaydedilen PDF "Aç" ile açılır. */
  const runUdfSaveAs = (id: number): Promise<Outcome> => withPicker(async () => {
    const x = docTab(id);
    if (!x) return GAVE_UP;
    try {
      const cut = Math.max(x.path?.lastIndexOf("\\") ?? -1, x.path?.lastIndexOf("/") ?? -1);
      const name = `${x.fileName.replace(/\.udf$/i, "")}.pdf`;
      const path = await pickFile({ defaultPath: x.path && cut > 0 ? `${x.path.slice(0, cut + 1)}${name}` : name, filters: [{ name: t("dialog.pdfFilter"), extensions: ["pdf"] }] });
      if (!path) return GAVE_UP;
      await saveUdfPdf(x.doc!.docId, path);
      setNotice(t("udf.savedPdf"), { kind: "ok", closable: true, sub: x.doc!.udf?.incomplete ? [t("udf.incomplete")] : undefined, action: { label: t("udf.open"), run: () => { void openFile?.(path); } } });
      return { ok: true };
    } catch (e) { return { ok: false, reason: saveError(e) }; }
  });

  // ---- Markdown sekmeleri ----
  const mdTab = (id: number) => { const x = get().tabs.find((v) => v.id === id); return x?.kind === "md" && x.md ? x : null; };
  const samePath = (a: string | null, b: string | null) => a !== null && b !== null && a.toLowerCase().replace(/\//g, "\\") === b.toLowerCase().replace(/\//g, "\\");
  const discardBackup = async (id: number) => { // kurtarma kaydı silinir; hata kaydı ya da kapatmayı engellemez
    if (!mdBackups) return;
    try { await mdBackups.discard(id, mdTab(id)?.md?.backupId ?? null); } catch { /* kopya en geç 7 günde silinir */ }
  };

  /** Dosya dışarıda değişti sorusu. "load": yeni hal yüklendi; "keep": sonraki kayıt üzerine yazar (disk: yanıttaki yeni damga); null: karar verilmedi. */
  const resolveMdConflict = async (id: number, disk?: FileStamp | null): Promise<"load" | "keep" | null> => {
    const x = mdTab(id);
    if (!x?.path) return null;
    const a = await ask({ title: t("md.changedTitle"), body: x.fileName, actions: [{ id: "load", label: t("md.loadNew"), kind: "secondary" }, { id: "keep", label: t("md.keepMine"), kind: "primary" }] });
    if (a === "load") {
      try {
        const o = await mdOpen(x.path);
        dispatch({ type: "mdReloaded", tabId: id, open: o });
        void discardBackup(id);
        return "load";
      } catch (e) { setNotice(errorMessage(e), { kind: "error" }); return null; }
    }
    if (a === "keep") {
      // Yalnız kartın gördüğü değişiklik korunur: o anki disk damgası alınır, sonraki kayıt onu bekler; daha yeni değişiklik kartı yeniden açar.
      let seen = disk ?? null;
      if (!seen && x.md!.stamp) { try { seen = (await mdStatus(x.path, x.md!.stamp)).stamp; } catch { /* damga alınamadı: eski damga kalır, kayıt yine sorar */ } }
      dispatch({ type: "mdKeep", tabId: id, stamp: seen });
      return "keep";
    }
    dispatch({ type: "mdConflict", tabId: id, on: true });
    return null;
  };

  const mdWrite = async (id: number, path: string): Promise<Outcome> => {
    const x = mdTab(id);
    if (!x) return GAVE_UP;
    const m = x.md!, text = m.text, same = samePath(path, x.path);
    if (same && m.conflict) { // dışarıda değiştiği bilinen dosya (ör. kurtarılan sekme): sormadan yazılmaz
      return (await resolveMdConflict(id)) === "keep" ? mdWrite(id, path) : GAVE_UP;
    }
    const p = (async (): Promise<Outcome> => {
      try {
        const stamp = await mdSave(path, text, m.lineEnding, m.bom, same ? m.stamp : null);
        dispatch({ type: "mdSaved", tabId: id, path, fileName: baseName(path), stamp, text });
        if (m.encoding !== "utf8" && m.encoding !== "utf8bom") setNotice(t("md.savedUtf8"));
        void discardBackup(id);
        return { ok: true };
      } catch (e) {
        if (e instanceof CoreError && e.code === "changed_on_disk") return { ok: false, reason: "", sourceChanged: true }; // dosyaya yazılmadı
        return { ok: false, reason: saveError(e) };
      }
    })();
    pending.current.set(id, p); setSaving(new Set(pending.current.keys()));
    let o: Outcome;
    try { o = await p; } finally { if (pending.current.get(id) === p) pending.current.delete(id); setSaving(new Set(pending.current.keys())); }
    if (o.ok || !o.sourceChanged) return o;
    const c = await resolveMdConflict(id);
    return c === "keep" ? mdWrite(id, path) : GAVE_UP; // "Benimkini koru": şimdi üzerine yazılır
  };

  /** asNew: Farklı kaydet. Adsız sekme kendiliğinden seçici açar. */
  const runMdSave = (id: number, asNew = false): Promise<Outcome> => withPicker(async () => {
    for (let f = pending.current.get(id); f; f = pending.current.get(id)) { // süren kaydı bekle; temiz kaldıysa sonucu geçerlidir
      const o = await f;
      if (o.ok && !asNew && !mdTab(id)?.dirty) return o;
    }
    const x = mdTab(id);
    if (!x) return GAVE_UP;
    let path = asNew ? null : x.path;
    if (path === null) {
      try { path = await pickFile({ defaultPath: x.path ?? x.fileName, filters: [{ name: t("dialog.mdFilter"), extensions: ["md"] }] }); }
      catch (e) { return { ok: false, reason: saveError(e) }; }
      if (!path) return GAVE_UP;
      if (get().tabs.some((v) => v.id !== id && v.kind === "md" && samePath(v.path, path))) return { ok: false, reason: t("error.target_open") };
    }
    return mdWrite(id, path);
  });

  /** PDF olarak kaydet: ekrandaki metin çevrilir, `.md` kaydedilmez; sekme olduğu gibi kalır. */
  const savePdf = (id: number): Promise<boolean> => withPicker(async () => {
    const x = mdTab(id);
    if (!x) return GAVE_UP;
    try {
      const cut = Math.max(x.path?.lastIndexOf("\\") ?? -1, x.path?.lastIndexOf("/") ?? -1);
      const name = `${x.fileName.replace(/\.(md|markdown)$/i, "")}.pdf`;
      const out = await pickFile({ defaultPath: x.path && cut > 0 ? `${x.path.slice(0, cut + 1)}${name}` : name, filters: [{ name: t("dialog.pdfFilter"), extensions: ["pdf"] }] });
      if (!out) return GAVE_UP;
      const r = await mdSavePdf(x.md!.text, x.path, out, currentLang() === "en" ? "letter" : "a4");
      const sub = [r.failedImages > 0 && t("convert.mdFailedImages", { n: r.failedImages }), r.webImages > 0 && t("convert.mdWebImages", { n: r.webImages })].filter((v): v is string => !!v);
      setNotice(t("udf.savedPdf"), { kind: "ok", closable: true, ...(sub.length ? { sub } : {}), action: { label: t("udf.open"), run: () => { void openFile?.(out); } } });
      return { ok: true };
    } catch (e) { return { ok: false, reason: saveError(e) }; }
  }).then(finish);

  /** forced: uygulama kapanırken önceden seçilmiş ilk kayıt yanıtı (soru sorulmaz). */
  const runSave = async (id: number, forced?: Choice, cleanMetadata = false): Promise<Outcome> => {
    const x = docTab(id);
    if (!x) return GAVE_UP;
    const rerouted = recoverySaveAs.current.get(id);
    if (rerouted) return rerouted;
    if (x.recovered && x.external !== null) return runRecoverySaveAs(id, cleanMetadata);
    const refused = externalError(x);
    if (refused) return refused;
    const signed = confirmSigned(x);
    if (signed && !(await signed)) return GAVE_UP;
    let choice: Choice | null = forced ?? (x.firstSaveAsked ? "over" : null);
    if (!choice) {
      const a = await ask({ title: t("save.askTitle", { name: x.fileName }), body: t("save.askBody"), actions: [cancelBtn, { id: "as", label: t("file.saveAs"), kind: "secondary" }, { id: "over", label: t("save.overwrite"), kind: "primary" }] });
      if (!a) return GAVE_UP;
      choice = a as Choice;
    }
    if (choice === "as") return runSaveAs(id, cleanMetadata);
    dispatch({ type: "firstSaveAsked", tabId: id });
    const outcome = await write(id, null, cleanMetadata);
    return !outcome.ok && outcome.sourceChanged ? runRecoverySaveAs(id, cleanMetadata) : outcome;
  };

  // Kaydedilmemiş silme varsa kayıt (Kaydet, Farklı kaydet, Tümünü kaydet) önce onay kartından geçer.
  const withCard = async <T,>(id: number, run: (cleanMetadata?: boolean) => Promise<T>, declined: T): Promise<T> => {
    const docId = docTab(id)?.doc?.docId;
    const edits = docId === undefined ? undefined : waitForRedact?.(docId);
    if (edits) {
      await edits;
      if (docTab(id)?.doc?.docId !== docId) return declined;
    }
    if (!docTab(id)?.doc?.redacted) return run();
    const c = await confirmRedact(id);
    if (!c) return declined;
    try { return await run(c.cleanMetadata); } finally { c.release(); }
  };
  const finish = (o: Outcome) => { if (!o.ok && o.reason) setNotice(o.reason, { kind: "error" }); return o.ok; };
  // Bekleyen alan yazımı ya da açık düzenleyici yoksa hiç beklemeden (eşzamanlı) sürer.
  const afterSettle = <T,>(id: number, run: () => Promise<T>): Promise<T> => { const d = docTab(id)?.doc; return d && needsSettle(d.docId) ? settle(d.docId).then(run) : run(); };
  // Süren kayıt varken istenen kayıt önce onu bekler, sonra bekleyen alan yazımlarını bekler; sekme temizse (araya düzenleme girmediyse) önceki sonuç geçerlidir, kirliyse yeniden yazar.
  const save = (id: number, { cleanMetadata = false, confirmed = false, onlyIfDirty = false } = {}): Promise<boolean> => {
    if (closingRef.current || saveBlocked?.(id)) return Promise.resolve(false);
    const md = mdTab(id);
    if (md) return onlyIfDirty && !md.dirty && !md.md!.untitled && !pending.current.has(id) ? Promise.resolve(false) : runMdSave(id).then(finish);
    if (!confirmed) return withCard(id, (c) => {
      if (onlyIfDirty && !docTab(id)?.dirty && !pending.current.has(id)) return Promise.resolve(false);
      return save(id, { cleanMetadata: c ?? cleanMetadata, confirmed: true });
    }, false);
    const had = pending.current.get(id), d = docTab(id)?.doc;
    if (!had && !(d && needsSettle(d.docId))) return runSave(id, undefined, cleanMetadata).then(finish);
    return (async () => {
      const prior = had ? await had : null;
      if (prior && !prior.ok && prior.sourceChanged) return finish(await runRecoverySaveAs(id, cleanMetadata));
      const dd = docTab(id)?.doc;
      if (dd && (!prior || prior.ok) && needsSettle(dd.docId)) await settle(dd.docId); // başarısız önceki kayıtta yeniden deneme zaten write sırasında bekler (başka bekleyenin kaydını bir kez daha yazmasın)
      if (prior?.ok && !docTab(id)?.dirty) return finish(prior);
      return runSave(id, undefined, cleanMetadata).then(finish);
    })();
  };
  const saveAs = (id: number) => (closingRef.current || saveBlocked?.(id) ? Promise.resolve(false) : mdTab(id) ? runMdSave(id, true).then(finish) : docTab(id)?.doc?.udf ? runUdfSaveAs(id).then(finish) : withCard(id, (c) => afterSettle(id, () => runSaveAs(id, c)), GAVE_UP).then(finish));

  const saveFlat = (id: number) => (closingRef.current || saveBlocked?.(id) ? Promise.resolve(false) : withCard(id, (c) => runFlatten(id, c), GAVE_UP).then(finish));

  /** Tara taslağı kaybolacak: sekme ✕, Tara ✕, pencere ve uygulama kapatma tek soruyu paylaşır. */
  const confirmCloseTool = async () => (await ask({
    title: t("scan.closeTitle"), body: t("scan.closeBody"), snap: true, className: "scan-close",
    actions: [cancelBtn, { id: "close", label: t("win.close"), kind: "danger" }],
  })) === "close";

  const requestCloseTab = async (id: number) => {
    if (closingRef.current) return;
    const stopping = stopOcr?.(id);
    if (stopping) await stopping;
    let x = get().tabs.find((v) => v.id === id);
    if (!x) return;
    const docId = x.kind === "doc" ? x.doc?.docId : undefined;
    const settled = docId === undefined || await settle(docId);
    x = get().tabs.find((v) => v.id === id);
    if (!x) return;
    while (x.kind === "doc" && (x.dirty || (!settled && x.doc?.docId === docId))) {
      const a = await ask({ title: t("save.askTitle", { name: x.fileName }), body: t("save.closeTabBody"), actions: [cancelBtn, { id: "dont", label: t("save.dontSave"), kind: "danger" }, { id: "save", label: t("file.save"), kind: "primary" }] });
      if (a === null) return;
      if (a !== "save") break;
      if (!(await save(id))) return;
      x = docTab(id) ?? undefined;
      if (!x || x.doc?.docId !== docId) return;
      if (!x.documentDirty) {
        if (x.saveOptions) return;
        break;
      }
    }
    while (x.kind === "md" && x.dirty) {
      const a = await ask({ title: t("save.askTitle", { name: x.fileName }), body: t("save.closeTabBody"), actions: [cancelBtn, { id: "dont", label: t("save.dontSave"), kind: "danger" }, { id: "save", label: t("file.save"), kind: "primary" }] });
      if (a === null) return;
      if (a !== "save") break;
      if (!(await save(id))) return;
      x = mdTab(id) ?? undefined;
      if (!x) return;
    }
    if (x.kind === "md") { mdBackups?.close(id, x.md?.backupId ?? null); await discardBackup(id); } // önce kapanış işareti: sıradaki yazma kaydı yeniden oluşturamaz // kaydet, Kaydetme ya da temiz: kopya kalmaz
    if (x.kind === "home" && toolDirty?.(id)) {
      dispatch({ type: "activate", tabId: id }); // gizli Tara sekmesi soruyla birlikte görünür olur
      if (!(await confirmCloseTool())) return;
    }
    closeTab(id);
  };

  const requestCloseApp = async () => {
    if (closingRef.current || promptRef.current) return; // ikinci kapatma isteği açık pencerenin seçimlerini bozmaz
    const timedOut = new Set<number>();
    await Promise.all(get().tabs.map(async (x) => {
      if (x.kind === "doc" && x.doc && !(await settle(x.doc.docId))) timedOut.add(x.doc.docId);
    }));
    while (promptRef.current) await new Promise((r) => setTimeout(r, 50)); // beklerken açılan soru bitsin; kapatma sessizce düşmesin
    const scanTab = toolDirty && get().tabs.find((x) => toolDirty(x.id));
    if (scanTab) {
      dispatch({ type: "activate", tabId: scanTab.id });
      if (!(await confirmCloseTool())) return;
    }
    const dirty = get().tabs.filter((x) => (x.kind === "doc" && (x.dirty || (x.doc && timedOut.has(x.doc.docId)))) || (x.kind === "md" && x.dirty));
    if (dirty.length === 0) { await closeApp(); return; }
    choicesRef.current = {}; setChoices({}); // yalnız bu pencere açılırken sıfırlanır
    const a = await ask({
      title: t("save.closeAppTitle", { count: dirty.length }), body: t("save.closeAppBody"),
      files: dirty.map((x) => ({ tabId: x.id, name: x.fileName, choosable: x.kind === "doc" && !x.firstSaveAsked })),
      actions: [cancelBtn, { id: "discard", label: t("save.discardAll"), kind: "danger" }, { id: "all", label: t("save.saveAll"), kind: "primary" }],
    });
    if (a === null) return;
    if (a === "all") {
      const picked = { ...choicesRef.current }; // sıra içindeki imza soruları seçimleri bozamaz
      closingRef.current = true; setClosing(true);
      try {
        for (const x of dirty) {
          const o = x.kind === "md" ? await runMdSave(x.id) : await withCard(x.id, (c) => runSave(x.id, picked[x.id] ?? "over", c), GAVE_UP);
          if (!o.ok) { setNotice(t("save.notClosed", { name: x.fileName, reason: o.reason }).trim(), { kind: "error" }); return; } // kapanmaz; hangi dosya olduğu söylenir
        }
      } finally { closingRef.current = false; setClosing(false); }
    }
    await closeApp();
  };

  const dialog: ReactNode = prompt && (
    <Suspense fallback={null}>
      <SavePrompt key={prompt.seq} prompt={prompt} choices={choices} choose={choose} answer={answer} />
    </Suspense>
  );

  return { save, saveAs, saveFlat, savePdf, resolveMdConflict, isTabSaving: (id: number) => pending.current.has(id), confirmSignedFiles, confirmCloseTool, requestCloseTab, requestCloseApp, saving, isSaving: () => pickerFlows.current > 0 || pending.current.size > 0, isWriting: () => pending.current.size > 0, isPicking: () => openPickers.current > 0, pickerOpen, dialog, dialogOpen: prompt !== null || closing };
}
