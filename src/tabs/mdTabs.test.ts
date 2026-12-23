import type { MdOpen } from "../api/core";
import { activeTab, initialTabs, mdEditorStale, newMdName, tabsReducer, type MdRecoveredDoc, type TabsAction } from "./tabs";

const mdOpen = (text = "# a"): MdOpen => ({ path: "D:\\n\\a.md", fileName: "a.md", text, encoding: "utf8", lineEnding: "lf", stamp: { size: 3, mtimeMs: 1 } });
const run = (...actions: TabsAction[]) => actions.reduce(tabsReducer, initialTabs);
const opened = () => run({ type: "openStart", path: "D:\\n\\a.md", fileName: "a.md" }, { type: "mdOpened", tabId: 1, open: mdOpen() });

describe("md tabs", () => {
  it("md_open_starts_in_read_mode", () => {
    const t = activeTab(opened())!;
    expect(t).toMatchObject({ kind: "md", fileName: "a.md", dirty: false, md: { text: "# a", savedText: "# a", mode: "read", bom: false, untitled: false, conflict: false, diskGone: false, backupId: null, fontScale: 1 } });
  });
  it("edit_sets_dirty_and_back_clears", () => {
    let s = tabsReducer(opened(), { type: "mdEdited", tabId: 1, text: "# b" });
    expect(activeTab(s)).toMatchObject({ dirty: true, editRev: 1 });
    expect(activeTab(s)!.lastEditAt).toBeGreaterThan(0);
    s = tabsReducer(s, { type: "mdEdited", tabId: 1, text: "# a" });
    expect(activeTab(s)).toMatchObject({ dirty: false, editRev: 2 });
  });
  it("mode_change_does_not_dirty", () => {
    const s = tabsReducer(opened(), { type: "mdMode", tabId: 1, mode: "edit" });
    expect(activeTab(s)).toMatchObject({ dirty: false, editRev: 0, md: { mode: "edit" } });
  });
  it("recovered_md_tab_is_dirty", () => {
    const P = "D:\\n\\a.md", start = (path: string | null) => run({ type: "openStart", path: path ?? "", fileName: "a.md", recoveryId: "r1" });
    const rec: MdRecoveredDoc = { original: P, fileName: "a.md", text: "kurtarilan", lineEnding: "crlf", bom: true, stamp: { size: 1, mtimeMs: 5 }, external: "changed" };
    const named = tabsReducer(start(P), { type: "mdRecovered", tabId: 1, rec, disk: mdOpen("disk") });
    expect(activeTab(named)).toMatchObject({ kind: "md", dirty: true, recovered: true, path: P, md: { text: "kurtarilan", savedText: "disk", diskGone: false, untitled: false, conflict: true, bom: true, lineEnding: "crlf", encoding: "utf8bom", stamp: { size: 3, mtimeMs: 1 }, backupId: "r1" } });
    const missing = tabsReducer(start(P), { type: "mdRecovered", tabId: 1, rec: { ...rec, external: "missing" }, disk: null });
    expect(activeTab(missing)).toMatchObject({ dirty: true, path: P, md: { savedText: "", diskGone: true, untitled: false, conflict: false, stamp: { size: 1, mtimeMs: 5 } } });
    const note = tabsReducer(start(null), { type: "mdRecovered", tabId: 1, rec: { ...rec, original: null, fileName: "Adsız.md", stamp: null, external: null }, disk: null });
    expect(activeTab(note)).toMatchObject({ dirty: true, path: null, fileName: "Adsız.md", md: { untitled: true, diskGone: false, conflict: false, savedText: "" } });
  });
  it("new, saved, reloaded, zoom, conflict", () => {
    let s = run({ type: "newHome" }, { type: "mdNew", tabId: 1, fileName: "Adsız.md" });
    expect(activeTab(s)).toMatchObject({ kind: "md", path: null, dirty: false, md: { untitled: true, mode: "edit" } });
    s = tabsReducer(s, { type: "mdEdited", tabId: 1, text: "x" });
    expect(activeTab(s)!.dirty).toBe(true);
    s = tabsReducer(s, { type: "mdSaved", tabId: 1, path: "D:\\n\\b.md", fileName: "b.md", stamp: { size: 1, mtimeMs: 2 } });
    expect(activeTab(s)).toMatchObject({ recovered: false, path: "D:\\n\\b.md", fileName: "b.md", dirty: false, md: { untitled: false, savedText: "x", stamp: { size: 1, mtimeMs: 2 } } });
    s = tabsReducer(s, { type: "mdConflict", tabId: 1, on: true });
    s = tabsReducer(s, { type: "mdZoom", tabId: 1, fontScale: 1.25 });
    expect(activeTab(s)!.md).toMatchObject({ conflict: true, fontScale: 1.25 });
    s = tabsReducer(s, { type: "mdReloaded", tabId: 1, open: mdOpen("yeni") });
    expect(activeTab(s)).toMatchObject({ dirty: false, md: { text: "yeni", savedText: "yeni", conflict: false } });
  });
  it("saved_clears_non_utf8_encoding_and_new_actions", () => {
    let s = run({ type: "openStart", path: "D:\n\a.md", fileName: "a.md" }, { type: "mdOpened", tabId: 1, open: { ...mdOpen(), encoding: "win1254" } });
    s = tabsReducer(s, { type: "mdSaved", tabId: 1, path: "D:\n\a.md", fileName: "a.md", stamp: { size: 1, mtimeMs: 2 } });
    expect(activeTab(s)!.md).toMatchObject({ encoding: "utf8", bom: false });
    s = tabsReducer(s, { type: "mdGone", tabId: 1, on: true });
    expect(activeTab(s)).toMatchObject({ dirty: true, editRev: 1, md: { diskGone: true } }); // sayaç ilerler: kurtarma kopyası yazılır
    s = tabsReducer(s, { type: "mdGone", tabId: 1, on: false });
    s = tabsReducer(s, { type: "mdKeep", tabId: 1, stamp: { size: 9, mtimeMs: 9 } });
    expect(activeTab(s)).toMatchObject({ dirty: true, md: { stamp: { size: 9, mtimeMs: 9 }, conflict: false, kept: true } }); // Benimkini koru: dosya silinmiş/farklıyken sekme kirli kalır
    s = tabsReducer(s, { type: "mdSaved", tabId: 1, path: "D:\\n\\a.md", fileName: "a.md", stamp: { size: 1, mtimeMs: 2 } });
    expect(activeTab(s)).toMatchObject({ dirty: false, md: { kept: false } });
    s = tabsReducer(s, { type: "mdKeep", tabId: 1, stamp: null });
    expect(activeTab(s)).toMatchObject({ dirty: true, md: { kept: true } });
    s = tabsReducer(s, { type: "mdReloaded", tabId: 1, open: mdOpen() });
    expect(activeTab(s)).toMatchObject({ dirty: false, md: { kept: false } });
    s = tabsReducer(s, { type: "mdBackup", tabId: 1, id: "b1" });
    expect(activeTab(s)!.md!.backupId).toBe("b1");
    expect(newMdName([])).toBe("Adsız.md");
    const two = run({ type: "newHome" }, { type: "mdNew", tabId: 1, fileName: "Adsız.md" });
    expect(newMdName(two.tabs)).toBe("Adsız 2.md");
  });
  it("editor_stale_after_reload_flags_conflict", () => {
    const typed = tabsReducer(opened(), { type: "mdEdited", tabId: 1, text: "# b" });
    expect(mdEditorStale("# b", activeTab(typed)!)).toBe(false); // editörün gördüğü metin mağazadakiyle aynı
    const reloaded = tabsReducer(typed, { type: "mdReloaded", tabId: 1, open: mdOpen("disk") });
    expect(mdEditorStale("# b", activeTab(reloaded)!)).toBe(true); // mağaza metni editörün önceki metninden farklı: yeniden yükleme araya girdi
    // App'in onChange kuralı: bayrak mdEdited'den önce kalkar
    let s = reloaded;
    if (mdEditorStale("# b", activeTab(s)!)) s = tabsReducer(s, { type: "mdConflict", tabId: 1, on: true });
    s = tabsReducer(s, { type: "mdEdited", tabId: 1, text: "# bc" });
    expect(activeTab(s)!.md!.conflict).toBe(true);
    expect(mdEditorStale("x", undefined)).toBe(false);
  });
});
