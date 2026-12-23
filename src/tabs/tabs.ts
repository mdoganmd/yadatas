import type { CompressLevel, DocInfo, FileStamp, MdEncoding, MdLineEnding, MdOpen, RecoveryOpenDto, SaveOptions, Security } from "../api/core";
import type { ViewPos } from "../viewer/layout";
import { emptyNav, type NavHistory } from "./history";
import { t } from "../i18n";
import { clampZoom } from "../viewer/zoom";

export type { ViewPos };
export type RightPanel = "thumbs" | "none";
export type TabKind = "home" | "loading" | "password" | "doc" | "md";
export interface SearchUi { open: boolean; query: string; current: number }
export interface MdTab {
  text: string; savedText: string; encoding: MdEncoding; lineEnding: MdLineEnding; bom: boolean; stamp: FileStamp | null;
  mode: "read" | "edit"; fontScale: number; untitled: boolean; backupId: string | null; conflict: boolean; diskGone: boolean;
  kept: boolean; // "Benimkini koru" seçildi: dışarıdaki dosya farklı ya da yok, metin kaydedilene dek kirli sayılır
}
/** Kurtarılan Markdown kaydı (Rust `md_recovery_open` yanıtı). */
export interface MdRecoveredDoc {
  original: string | null; /* özgün dosya YOLU; null: adsız not */ fileName: string; text: string; lineEnding: MdLineEnding; bom: boolean; stamp: FileStamp | null; external: "same" | "changed" | "missing" | null;
}
const mdDirty = (m: MdTab) => m.text !== m.savedText || m.diskGone || m.kept || (m.untitled && m.text !== "");
export interface Tab {
  id: number; kind: TabKind; path: string | null; fileName: string; doc: DocInfo | null;
  zoom: number; book: boolean; preBookZoom: number | null; fitSpread: number; needsFit: boolean; pos: ViewPos; panel: RightPanel; dirty: boolean; wrongPassword: boolean; search: SearchUi;
  editRev: number; lastEditAt: number;
  documentDirty: boolean; saveOptions: SaveOptions | null; saveOptionsVersion: number;
  external: "changed" | "missing" | null;
  recovered: boolean; recoveryId?: string; recoveryOriginal?: string;
  md: MdTab | null;
  nav: NavHistory; firstSaveAsked: boolean; homeTool: HomeTool | null; // homeTool: ana sayfa sekmesinde açık araç penceresi
}
export type HomeTool = "merge" | "split" | "convert" | "compress" | "scan";
export const TAB_SOFT_LIMIT = 30; // bunun üstünde oturumda bir kez sessiz uyarı verilir; açmayı engellemez
export interface TabsState { tabs: Tab[]; activeId: number | null; nextId: number }
export const initialTabs: TabsState = { tabs: [], activeId: null, nextId: 1 };

export type TabsAction =
  | { type: "newHome" }
  | { type: "openStart"; path: string; fileName: string; tabId?: number; recoveryId?: string; recoveryOriginal?: string }
  | { type: "opened"; tabId: number; doc: DocInfo }
  | { type: "recovered"; tabId: number; result: RecoveryOpenDto }
  | { type: "needsPassword"; tabId: number; wrong: boolean }
  | { type: "close"; tabId: number }
  | { type: "revertHome"; tabId: number }
  | { type: "activate"; tabId: number }
  | { type: "cycle"; dir: 1 | -1 }
  | { type: "move"; tabId: number; to: number } // to: taşımadan önceki listedeki ekleme konumu
  | { type: "zoom"; tabId: number; zoom: number; limit?: number }
  | { type: "book"; tabId: number; on: boolean }
  | { type: "refit" } // kitap modundaki sekmeler yeniden sığdırılmak üzere işaretlenir (needsFit)
  | { type: "fitDone"; tabId: number } // işaret tüketilir: fitSpread artar
  | { type: "pos"; tabId: number; pos: ViewPos }
  | { type: "nav"; tabId: number; nav: NavHistory }
  | { type: "panel"; tabId: number; panel: RightPanel }
  | { type: "search"; tabId: number; search: Partial<SearchUi> }
  | { type: "homeTool"; tabId: number; tool: HomeTool | null }
  | { type: "external"; tabId: number; status: "changed" | "missing" | null }
  | { type: "reloaded"; tabId: number; doc: DocInfo }
  | { type: "refreshDoc"; tabId: number; doc: DocInfo }
  | { type: "edited"; tabId: number; doc: DocInfo }
  | { type: "historyEdited"; tabId: number; doc: DocInfo }
  | { type: "setCompress"; tabId: number; level: CompressLevel | null }
  | { type: "setSecurity"; tabId: number; security: Security | null }
  | { type: "saved"; tabId: number; doc: DocInfo; path: string; fileName: string; saveOptionsVersion: number }
  | { type: "placedNotReopened"; tabId: number; saveOptionsVersion: number }
  | { type: "savedStale"; tabId: number; path: string; fileName: string } // kayıt sürerken başka düzenleme oldu: belge durumu ve kirli bayrağı kalır, yalnız yol/ad/ilk-kayıt bayrağı alınır
  | { type: "firstSaveAsked"; tabId: number }
  | { type: "mdOpened"; tabId: number; open: MdOpen }
  | { type: "mdNew"; tabId: number; fileName: string }
  | { type: "mdEdited"; tabId: number; text: string }
  | { type: "mdMode"; tabId: number; mode: "read" | "edit" }
  | { type: "mdSaved"; tabId: number; path: string; fileName: string; stamp: FileStamp; text?: string } // text: kayda giden metin (kayıt sürerken yazılanlar kirli kalsın); yoksa o anki metin
  | { type: "mdReloaded"; tabId: number; open: MdOpen }
  | { type: "mdZoom"; tabId: number; fontScale: number }
  | { type: "mdConflict"; tabId: number; on: boolean }
  | { type: "mdGone"; tabId: number; on: boolean } // dosya diskte yok: sekme kirli sayılır
  | { type: "mdKeep"; tabId: number; stamp: FileStamp | null } // "Benimkini koru": kartın gördüğü diskteki damga alınır (dosya yoksa null), çakışma kapanır
  | { type: "mdBackup"; tabId: number; id: string | null } // kurtarma kaydı kimliği
  | { type: "mdRecovered"; tabId: number; rec: MdRecoveredDoc; disk: MdOpen | null }; // disk: rec.original yolundaki dosya (varsa) mdOpen ile okunmuş hali

/** Açık sekmelerde kullanılmayan ilk "Adsız.md" / "Adsız 2.md" adı. */
export function newMdName(tabs: readonly Tab[]): string {
  const used = new Set(tabs.map((x) => x.fileName));
  for (let n = 1; ; n++) { const name = n === 1 ? t("md.untitled") : t("md.untitledN", { n }); if (!used.has(name)) return name; }
}

/** Editör, değişiklikten önceki metni `prevText` olarak bildirir; mağazadaki metin farklıysa araya yeniden yükleme/kurtarma girmiştir. */
export const mdEditorStale = (prevText: string, current: Tab | undefined) => !!current?.md && current.md.text !== prevText;

export function activeTab(s: TabsState): Tab | null {
  return s.tabs.find((t) => t.id === s.activeId) ?? null;
}

/** Id of the tab openStart will create or convert. */
export function openTargetId(s: TabsState): number {
  const a = activeTab(s);
  return a && a.kind === "home" && a.homeTool === null ? a.id : s.nextId; // araç penceresi açık ana sayfa meşgul sayılır
}

export function tabWithDoc(s: TabsState, docId: number): Tab | null {
  return s.tabs.find((t) => t.doc?.docId === docId) ?? null;
}

const blank = (id: number): Tab => ({
  id, kind: "home", path: null, fileName: "", doc: null, zoom: 1, book: false, preBookZoom: null, fitSpread: 0, needsFit: false,
  pos: { page: 1, offsetFrac: 0 }, panel: "thumbs", dirty: false, external: null, wrongPassword: false, recovered: false, md: null,
  editRev: 0, lastEditAt: 0,
  documentDirty: false, saveOptions: null, saveOptionsVersion: 0,
  search: { open: false, query: "", current: 0 }, nav: emptyNav, firstSaveAsked: false, homeTool: null,
});

const patch = (s: TabsState, id: number, f: (t: Tab) => Tab): TabsState =>
  s.tabs.some((t) => t.id === id) ? { ...s, tabs: s.tabs.map((t) => (t.id === id ? f(t) : t)) } : s;

const editRevision = (t: Tab) => ({ editRev: t.editRev + 1, lastEditAt: Date.now() });
const baseMd = (m: Partial<MdTab>): MdTab => ({
  text: "", savedText: "", encoding: "utf8", lineEnding: "lf", bom: false, stamp: null, mode: "read", fontScale: 1,
  untitled: false, backupId: null, conflict: false, diskGone: false, kept: false, ...m,
});
const withMd = (t: Tab, f: (m: MdTab) => MdTab): Tab => {
  if (!t.md) return t;
  const md = f(t.md);
  return { ...t, md, dirty: mdDirty(md) };
};
const mdFromOpen = (o: MdOpen, keep?: Partial<MdTab>) => baseMd({ ...keep, text: o.text, savedText: o.text, encoding: o.encoding, lineEnding: o.lineEnding, bom: o.encoding === "utf8bom", stamp: o.stamp });
const documentEdit = (t: Tab) => ({ ...editRevision(t), documentDirty: true, dirty: true });

function setSaveOptions(t: Tab, compress?: CompressLevel, security?: Security): Tab {
  if (t.kind !== "doc") return t;
  const options = compress || security ? { ...(compress && { compress }), ...(security && { security }) } : null;
  return { ...t, saveOptions: options, saveOptionsVersion: t.saveOptionsVersion + 1, dirty: t.documentDirty || options !== null };
}

export function tabsReducer(s: TabsState, a: TabsAction): TabsState {
  switch (a.type) {
    case "newHome": {
      const h = s.tabs.find((t) => t.kind === "home" && t.homeTool === null);
      if (h) return { ...s, activeId: h.id };
      return { tabs: [...s.tabs, blank(s.nextId)], activeId: s.nextId, nextId: s.nextId + 1 };
    }
    case "openStart": {
      // Sekme bu arada kapandıysa olmayan sekmeye işaret etmek yerine olağan hedef kullanılır.
      const id = a.tabId !== undefined && s.tabs.some((t) => t.id === a.tabId) ? a.tabId : openTargetId(s);
      const fresh: Tab = { ...blank(id), kind: "loading", path: a.path, fileName: a.fileName, recoveryId: a.recoveryId, recoveryOriginal: a.recoveryOriginal };
      const reuse = id !== s.nextId;
      return {
        tabs: reuse ? s.tabs.map((t) => (t.id === id ? fresh : t)) : [...s.tabs, fresh],
        activeId: id,
        nextId: reuse ? s.nextId : s.nextId + 1,
      };
    }
    case "opened": {
      if (!s.tabs.some((t) => t.id === a.tabId)) return s;
      const other = tabWithDoc(s, a.doc.docId);
      if (other && other.id !== a.tabId) return { ...s, tabs: s.tabs.filter((t) => t.id !== a.tabId), activeId: other.id };
      const r = a.doc.resume;
      return patch(s, a.tabId, (t) => ({
        ...t, kind: "doc", doc: a.doc, fileName: a.doc.fileName, wrongPassword: false, documentDirty: false, dirty: t.saveOptions !== null,
        ...(r ? { zoom: clampZoom(r.zoom), book: r.book, preBookZoom: null, pos: { page: r.page, offsetFrac: r.offsetFrac } } : {}),
      }));
    }
    case "needsPassword":
      return patch(s, a.tabId, (t) => ({ ...t, kind: "password", wrongPassword: a.wrong }));
    case "recovered": {
      const { doc, path, external, resumePage } = a.result;
      return patch(s, a.tabId, (t) => ({
        ...t, kind: "doc", doc, path, fileName: doc.fileName, documentDirty: true, dirty: true, recovered: true,
        recoveryId: undefined, recoveryOriginal: undefined, wrongPassword: false, external: external === "same" ? null : external,
        pos: { page: resumePage, offsetFrac: 0 },
      }));
    }
    case "revertHome":
      return patch(s, a.tabId, (t) => blank(t.id));
    case "close": {
      const i = s.tabs.findIndex((t) => t.id === a.tabId);
      if (i < 0) return s;
      const tabs = s.tabs.filter((t) => t.id !== a.tabId);
      const activeId = s.activeId !== a.tabId ? s.activeId : (tabs[i] ?? tabs[i - 1])?.id ?? null;
      return { ...s, tabs, activeId };
    }
    case "activate":
      return s.tabs.some((t) => t.id === a.tabId) ? { ...s, activeId: a.tabId } : s;
    case "cycle": {
      const n = s.tabs.length;
      if (n === 0) return s;
      const i = s.tabs.findIndex((t) => t.id === s.activeId);
      return { ...s, activeId: s.tabs[(i + a.dir + n) % n].id };
    }
    case "move": {
      const from = s.tabs.findIndex((t) => t.id === a.tabId);
      const to = Math.min(Math.max(a.to, 0), s.tabs.length), at = to > from ? to - 1 : to;
      if (from < 0 || at === from) return s;
      const tabs = s.tabs.filter((t) => t.id !== a.tabId);
      tabs.splice(at, 0, s.tabs[from]);
      return { ...s, tabs };
    }
    case "zoom":
      return patch(s, a.tabId, (t) => ({ ...t, zoom: Math.min(clampZoom(a.zoom), a.limit ?? Infinity) }));
    case "book":
      // Açarken önceki zoom saklanır ve sığdırma tetiklenir; kapatırken geri gelir (yoksa 1).
      return patch(s, a.tabId, (t) => t.kind !== "doc" || t.book === a.on ? t : a.on
        ? { ...t, book: true, preBookZoom: t.zoom, fitSpread: t.fitSpread + 1, needsFit: false }
        : { ...t, book: false, zoom: clampZoom(t.preBookZoom ?? 1), preBookZoom: null, needsFit: false });
    case "refit":
      return { ...s, tabs: s.tabs.map((t) => (t.book ? { ...t, needsFit: true } : t)) };
    case "fitDone":
      return patch(s, a.tabId, (t) => (t.needsFit ? { ...t, needsFit: false, fitSpread: t.fitSpread + 1 } : t));
    case "pos":
      return patch(s, a.tabId, (t) => ({ ...t, pos: a.pos }));
    case "nav":
      return patch(s, a.tabId, (t) => ({ ...t, nav: a.nav }));
    case "panel":
      return patch(s, a.tabId, (t) => ({ ...t, panel: a.panel }));
    case "search":
      return patch(s, a.tabId, (t) => ({ ...t, search: { ...t.search, ...a.search } }));
    case "homeTool":
      return patch(s, a.tabId, (t) => ({ ...t, homeTool: a.tool }));
    case "external":
      return patch(s, a.tabId, (t) => ({ ...t, external: a.status }));
    case "reloaded":
      return patch(s, a.tabId, (t) => ({
        ...t, doc: a.doc, documentDirty: false, dirty: t.saveOptions !== null, recovered: false, external: null, nav: emptyNav,
        pos: { ...t.pos, page: Math.max(1, Math.min(t.pos.page, a.doc.pageCount)) },
        search: { ...t.search, current: 0 },
      }));
    case "refreshDoc":
      return patch(s, a.tabId, (t) => t.doc?.docId === a.doc.docId ? { ...t, doc: a.doc } : t);
    case "edited":
      return patch(s, a.tabId, (t) => ({ ...t, ...documentEdit(t), doc: a.doc }));
    case "historyEdited":
      return patch(s, a.tabId, (t) => {
        const before = t.doc;
        if (!before || before.docId !== a.doc.docId) return t;
        const after = a.doc;
        // Taslak adımları düzenleme sayacını değiştirmez.
        const draftOnly = (before.drafts > 0 || after.drafts > 0)
          && before.pageCount === after.pageCount && before.hasMarks === after.hasMarks
          && before.redacted === after.redacted && before.redactedObjects === after.redactedObjects
          && before.keys.every((key, i) => key === after.keys[i])
          && before.renderKeys.every((key, i) => key === after.renderKeys[i]);
        return draftOnly ? { ...t, doc: after } : { ...t, ...documentEdit(t), doc: after };
      });
    case "setCompress":
      return patch(s, a.tabId, (t) => setSaveOptions(t, a.level ?? undefined, t.saveOptions?.security));
    case "setSecurity":
      return patch(s, a.tabId, (t) => setSaveOptions(t, t.saveOptions?.compress, a.security ?? undefined));
    case "saved":
    case "placedNotReopened":
      return patch(s, a.tabId, (t) => {
        const saveOptions = t.saveOptionsVersion === a.saveOptionsVersion ? null : t.saveOptions;
        if (a.type === "placedNotReopened") {
          return { ...t, saveOptions, dirty: t.documentDirty || saveOptions !== null };
        }
        return { ...t, doc: a.doc, documentDirty: false, dirty: saveOptions !== null, saveOptions, recovered: false, external: t.recovered ? null : t.external, firstSaveAsked: true, path: a.path, fileName: a.fileName };
      });
    case "savedStale":
      return patch(s, a.tabId, (t) => ({ ...t, ...documentEdit(t), recovered: false, external: t.recovered ? null : t.external, firstSaveAsked: true, path: a.path, fileName: a.fileName }));
    case "firstSaveAsked":
      return patch(s, a.tabId, (t) => ({ ...t, firstSaveAsked: true }));
    case "mdOpened":
      return patch(s, a.tabId, (t) => ({ ...t, kind: "md", path: a.open.path, fileName: a.open.fileName, md: mdFromOpen(a.open), dirty: false }));
    case "mdNew":
      return patch(s, a.tabId, (t) => ({ ...t, kind: "md", path: null, fileName: a.fileName, md: baseMd({ mode: "edit", untitled: true }), dirty: false }));
    case "mdEdited":
      return patch(s, a.tabId, (t) => t.md ? withMd({ ...t, ...editRevision(t) }, (m) => ({ ...m, text: a.text })) : t);
    case "mdMode":
      return patch(s, a.tabId, (t) => withMd(t, (m) => ({ ...m, mode: a.mode })));
    case "mdSaved":
      return patch(s, a.tabId, (t) => withMd({ ...t, path: a.path, fileName: a.fileName, recovered: false }, (m) => ({ ...m, savedText: a.text ?? m.text, stamp: a.stamp, untitled: false, diskGone: false, conflict: false, kept: false, encoding: m.bom ? "utf8bom" : "utf8" })));
    case "mdReloaded":
      return patch(s, a.tabId, (t) => withMd({ ...t, recovered: false }, (m) => mdFromOpen(a.open, { mode: m.mode, fontScale: m.fontScale, backupId: m.backupId })));
    case "mdZoom":
      return patch(s, a.tabId, (t) => withMd(t, (m) => ({ ...m, fontScale: a.fontScale })));
    case "mdConflict":
      return patch(s, a.tabId, (t) => withMd(t, (m) => ({ ...m, conflict: a.on })));
    case "mdGone":
      // Sayaç ilerler ki düzenlenmemiş sekme de (artık tek kopya olabilir) kurtarma kopyasına yazılsın.
      return patch(s, a.tabId, (t) => withMd(a.on ? { ...t, ...editRevision(t) } : t, (m) => ({ ...m, diskGone: a.on })));
    case "mdKeep":
      return patch(s, a.tabId, (t) => withMd(t, (m) => ({ ...m, stamp: a.stamp ?? m.stamp, conflict: false, kept: true })));
    case "mdBackup":
      return patch(s, a.tabId, (t) => t.md ? { ...t, md: { ...t.md, backupId: a.id } } : t);
    case "mdRecovered":
      return patch(s, a.tabId, (t) => {
        const { rec, disk } = a, md = baseMd({
          text: rec.text, savedText: disk?.text ?? "", untitled: rec.original === null,
          diskGone: rec.original !== null && (disk === null || rec.external === "missing"), conflict: rec.external === "changed",
          lineEnding: rec.lineEnding, bom: rec.bom, encoding: rec.bom ? "utf8bom" : "utf8", stamp: disk?.stamp ?? rec.stamp, backupId: t.recoveryId ?? null,
        });
        return { ...t, kind: "md", path: rec.original, fileName: rec.fileName, md, dirty: true, recovered: true, recoveryId: undefined, recoveryOriginal: undefined };
      });
  }
}
