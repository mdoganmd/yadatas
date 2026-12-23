import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mdRecoveryDiscard, mdRecoveryWrite, recoveryWrite, type DocInfo, type RecoveryWriteDto } from "../api/core";
import { setLang } from "../i18n";
import { initialTabs, tabsReducer, type Tab } from "../tabs/tabs";
import { MdBackups } from "./mdBackups";
import { useRecovery } from "./useRecovery";

vi.mock("../api/core", async (original) => ({
  ...(await original<typeof import("../api/core")>()),
  recoveryWrite: vi.fn(),
  mdRecoveryWrite: vi.fn(),
  mdRecoveryDiscard: vi.fn(),
}));

const write = vi.mocked(recoveryWrite);
const doc: DocInfo = {
  docId: 7, fileName: "a.pdf", pageCount: 3, pages: [], keys: [], renderKeys: [], resume: null, signed: false,
  canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true },
};
const initial = tabsReducer(initialTabs, { type: "openStart", path: "a.pdf", fileName: "a.pdf" });
const opened = tabsReducer(initial, { type: "opened", tabId: 1, doc });
const dirty = (): Tab => tabsReducer(opened, { type: "edited", tabId: 1, doc }).tabs[0];
const nextEdit = (tab: Tab): Tab => ({ ...tab, editRev: tab.editRev + 1, lastEditAt: Date.now() });
const tick = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });

function setup(tabs = [dirty()], enabled = true, blocked = false) {
  const notice = vi.fn();
  const hook = renderHook((props) => useRecovery({ ...props, setNotice: notice }), {
    initialProps: { tabs, enabled, blocked },
  });
  return { ...hook, notice };
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(100_000);
  setLang("tr");
  write.mockReset().mockResolvedValue("written");
});
afterEach(() => vi.useRealTimers());

describe("useRecovery", () => {
  it("does not write a recovery copy for next-save options after a document was saved", async () => {
    const saved = tabsReducer({ ...opened, tabs: [dirty()] }, { type: "saved", tabId: 1, path: "a.pdf", fileName: "a.pdf", doc, saveOptionsVersion: 0 });
    const pending = tabsReducer(saved, { type: "setSecurity", tabId: 1, security: { kind: "remove" } });
    expect(pending.tabs[0]).toMatchObject({ dirty: true, documentDirty: false, editRev: 1 });
    setup(pending.tabs);
    await tick(5_000);
    expect(write).not.toHaveBeenCalled();
  });

  it("writes the revision, last edit timestamp and current page after five seconds", async () => {
    const { rerender } = setup();
    await tick(4_999);
    expect(write).not.toHaveBeenCalled();
    rerender({ tabs: [{ ...dirty(), lastEditAt: 100_000, pos: { page: 3, offsetFrac: 0 } }], enabled: true, blocked: false });
    await tick(1);
    expect(write).toHaveBeenCalledExactlyOnceWith(7, 1, 100_000, 3);
    await tick(300_000);
    expect(write).toHaveBeenCalledOnce();
  });

  it("waits two seconds after the last view movement", async () => {
    const { result } = setup();
    await tick(4_500);
    result.current.noteViewActivity();
    await tick(1_500);
    result.current.noteViewActivity();
    await tick(1_999);
    expect(write).not.toHaveBeenCalled();
    await tick(1);
    expect(write).toHaveBeenCalledOnce();
  });

  it("reaches the five-minute deadline during continuous edits and waits for a quiet view", async () => {
    let tab = dirty();
    const { rerender, result } = setup([tab]);
    for (let i = 0; i < 74; i++) {
      await tick(4_000);
      tab = nextEdit(tab);
      rerender({ tabs: [tab], enabled: true, blocked: false });
    }
    await tick(3_500);
    tab = nextEdit(tab);
    rerender({ tabs: [tab], enabled: true, blocked: false });
    result.current.noteViewActivity();
    await tick(500);
    expect(write).not.toHaveBeenCalled();
    result.current.noteViewActivity();
    await tick(1_999);
    expect(write).not.toHaveBeenCalled();
    await tick(1);
    expect(write).toHaveBeenCalledExactlyOnceWith(7, tab.editRev, tab.lastEditAt, 1);
  });

  it("allows one write per document and schedules edits received during a write", async () => {
    let finish!: (value: RecoveryWriteDto) => void;
    write.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    let tab = dirty();
    const { rerender } = setup([tab]);
    await tick(5_000);
    tab = nextEdit(tab);
    const second = { ...dirty(), id: 2, doc: { ...doc, docId: 8 } };
    rerender({ tabs: [tab, second], enabled: true, blocked: false });
    await tick(5_000);
    expect(write.mock.calls.map(([id, rev]) => [id, rev])).toEqual([[7, 1], [8, 1]]);
    await act(async () => finish("written"));
    await tick(1);
    expect(write).toHaveBeenLastCalledWith(7, 2, tab.lastEditAt, 1);
  });

  it("drains an in-flight write at shutdown and never starts the next revision", async () => {
    let finish!: (value: RecoveryWriteDto) => void;
    write.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const tab = dirty();
    const { rerender, result } = setup([tab]);
    await tick(5_000);
    rerender({ tabs: [nextEdit(tab)], enabled: true, blocked: false });
    const drained = vi.fn();
    const closing = result.current.pauseForClose()!.pending!.then(drained);
    await tick(60_000);
    expect(drained).not.toHaveBeenCalled();
    await act(async () => { finish("written"); await closing; });
    expect(drained).toHaveBeenCalledOnce();
    await tick(60_000);
    expect(write).toHaveBeenCalledOnce();
  });

  it("postpones writes while blocked by saving, printing, or organizing", async () => {
    const tab = dirty();
    const { rerender } = setup([tab]);
    await tick(4_999);
    rerender({ tabs: [tab], enabled: true, blocked: true });
    await tick(300_000);
    expect(write).not.toHaveBeenCalled();
    rerender({ tabs: [tab], enabled: true, blocked: false });
    await tick(1);
    expect(write).toHaveBeenCalledOnce();
  });

  it("writes a new revision after savedStale and cancels pending work when clean", async () => {
    const tab = dirty();
    const { rerender } = setup([tab]);
    await tick(5_000);
    const state = { ...opened, tabs: [tab] };
    const savedAs = { tabId: tab.id, path: "b.pdf", fileName: "b.pdf" };
    const stale = tabsReducer(state, { type: "savedStale", ...savedAs });
    rerender({ tabs: stale.tabs, enabled: true, blocked: false });
    await tick(5_000);
    expect(write).toHaveBeenLastCalledWith(7, 2, 105_000, 1);
    rerender({ tabs: [nextEdit(stale.tabs[0])], enabled: true, blocked: false });
    rerender({ tabs: tabsReducer(stale, { type: "saved", saveOptionsVersion: 0, ...savedAs, doc }).tabs, enabled: true, blocked: false });
    await tick(300_000);
    expect(write).toHaveBeenCalledTimes(2);
  });

  it("reports an error once per document, retrying after 60 seconds or on the next edit", async () => {
    write.mockRejectedValue(new Error("locked"));
    const tab = dirty();
    const { notice, rerender } = setup([tab]);
    await tick(5_000);
    expect(notice).toHaveBeenCalledExactlyOnceWith("Kurtarma kopyası yazılamadı.", { kind: "error" });
    await tick(59_999);
    expect(write).toHaveBeenCalledOnce();
    await tick(1);
    expect(write).toHaveBeenCalledTimes(2);
    rerender({ tabs: [nextEdit(tab)], enabled: true, blocked: false });
    await tick(5_000);
    expect(write).toHaveBeenCalledTimes(3);
    expect(notice).toHaveBeenCalledOnce();
  });

  it.each(["skipped", "mixed"] as const)("retries %s only after a new edit", async (outcome) => {
    write.mockResolvedValue(outcome);
    const tab = dirty();
    const { notice, rerender } = setup([tab]);
    await tick(5_000);
    await tick(300_000);
    expect(write).toHaveBeenCalledOnce();
    rerender({ tabs: [nextEdit(tab)], enabled: true, blocked: false });
    await tick(5_000);
    expect(write).toHaveBeenCalledTimes(2);
    if (outcome === "mixed") {
      expect(notice).toHaveBeenCalledExactlyOnceWith("Bu belgede kurtarma kopyası tutulamıyor (şifreli sayfa içeriyor).");
    } else {
      expect(notice).not.toHaveBeenCalled();
    }
  });

  it("schedules existing dirty tabs when enabled and writes fresh copies after re-enabling", async () => {
    const tab = dirty();
    const { rerender } = setup([tab], false);
    await tick(300_000);
    expect(write).not.toHaveBeenCalled();
    rerender({ tabs: [tab], enabled: true, blocked: false });
    await tick(5_000);
    expect(write).toHaveBeenCalledOnce();
    rerender({ tabs: [tab], enabled: false, blocked: false });
    await tick(300_000);
    expect(write).toHaveBeenCalledOnce();
    rerender({ tabs: [tab], enabled: true, blocked: false });
    await tick(5_000);
    expect(write).toHaveBeenCalledTimes(2);
  });

  it("ignores clean documents and home tabs with tools", async () => {
    setup([opened.tabs[0], { ...dirty(), id: 2, kind: "home", homeTool: "merge" }]);
    await tick(300_000);
    expect(write).not.toHaveBeenCalled();
  });

  it("md_tab_is_written_after_idle_with_the_same_timing_and_backup_id_is_kept", async () => {
    const mdWrite = vi.mocked(mdRecoveryWrite).mockReset().mockResolvedValue("bk1");
    vi.mocked(mdRecoveryDiscard).mockReset().mockResolvedValue();
    const ids: (string | null)[] = [];
    const backups = new MdBackups((_t, id) => ids.push(id));
    let s = tabsReducer(initialTabs, { type: "openStart", path: "D:\n\a.md", fileName: "a.md" });
    s = tabsReducer(s, { type: "mdOpened", tabId: 1, open: { path: "D:\n\a.md", fileName: "a.md", text: "# a", encoding: "utf8", lineEnding: "crlf", stamp: { size: 3, mtimeMs: 1 } } });
    s = tabsReducer(s, { type: "mdEdited", tabId: 1, text: "# b" });
    const notice = vi.fn();
    const hook = renderHook((props) => useRecovery({ ...props, setNotice: notice, mdBackups: backups }), { initialProps: { tabs: s.tabs, enabled: true, blocked: false } });
    await tick(4_999);
    expect(mdWrite).not.toHaveBeenCalled();
    await tick(1);
    expect(mdWrite).toHaveBeenCalledExactlyOnceWith({ id: null, original: "D:\n\a.md", fileName: "a.md", text: "# b", lineEnding: "crlf", bom: false, editedAt: s.tabs[0].lastEditAt, stamp: { size: 3, mtimeMs: 1 } });
    expect(write).not.toHaveBeenCalled(); // PDF yolu çalışmaz
    expect(ids).toEqual(["bk1"]);
    const again = tabsReducer(s, { type: "mdEdited", tabId: 1, text: "# c" }).tabs;
    hook.rerender({ tabs: again, enabled: true, blocked: false });
    await tick(5_000);
    expect(mdWrite).toHaveBeenLastCalledWith(expect.objectContaining({ id: "bk1", text: "# c" })); // aynı kayıt güncellenir
    // temize dönünce (geri alındı) eski kopya silinir
    const clean = tabsReducer(tabsReducer(s, { type: "mdEdited", tabId: 1, text: "# c" }), { type: "mdEdited", tabId: 1, text: "# a" }).tabs;
    hook.rerender({ tabs: clean, enabled: true, blocked: false });
    await tick(0);
    expect(vi.mocked(mdRecoveryDiscard)).toHaveBeenCalledWith("bk1");
  });

  it("writes an unedited md tab once when its file is deleted and discards the copy when the file returns", async () => {
    const mdWrite = vi.mocked(mdRecoveryWrite).mockReset().mockResolvedValue("bk1");
    vi.mocked(mdRecoveryDiscard).mockReset().mockResolvedValue();
    const backups = new MdBackups(() => {});
    let s = tabsReducer(initialTabs, { type: "openStart", path: "a.md", fileName: "a.md" });
    s = tabsReducer(s, { type: "mdOpened", tabId: 1, open: { path: "a.md", fileName: "a.md", text: "# a", encoding: "utf8", lineEnding: "lf", stamp: { size: 3, mtimeMs: 1 } } });
    const hook = renderHook((tabs) => useRecovery({ tabs, enabled: true, blocked: false, setNotice: vi.fn(), mdBackups: backups }), { initialProps: s.tabs });
    const gone = tabsReducer(s, { type: "mdGone", tabId: 1, on: true });
    hook.rerender(gone.tabs);
    await tick(300_000);
    expect(mdWrite).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ original: "a.md", text: "# a" }));
    hook.rerender(tabsReducer(gone, { type: "mdGone", tabId: 1, on: false }).tabs);
    await tick(0);
    expect(vi.mocked(mdRecoveryDiscard)).toHaveBeenCalledExactlyOnceWith("bk1");
  });
});
