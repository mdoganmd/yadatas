import { render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MdOpen, MdRecoveryOpenDto, RecoveryItemDto } from "../api/core";
import { setLang } from "../i18n";
import { activeTab, initialTabs, tabsReducer, type TabsAction, type TabsState } from "../tabs/tabs";

const mdRecoveryOpen = vi.fn<(id: string) => Promise<MdRecoveryOpenDto>>();
const mdOpen = vi.fn<(p: string) => Promise<MdOpen>>();
vi.mock("../api/core", async (orig) => ({ ...(await orig<typeof import("../api/core")>()), mdRecoveryOpen: (id: string) => mdRecoveryOpen(id), mdOpen: (p: string) => mdOpen(p) }));

import { RecoveryCard } from "./RecoveryCard";
import { recoverMd } from "./mdRecover";

const row = (over: Partial<RecoveryItemDto>): RecoveryItemDto => ({ kind: "md", id: "r1", fileName: "Adsız.md", folder: "", original: null, editedAt: Date.now(), encrypted: false, broken: false, ...over });
beforeEach(() => { setLang("tr"); mdRecoveryOpen.mockReset(); mdOpen.mockReset(); });

describe("recovery card md rows", () => {
  it("recovery_card_lists_untitled_md", () => {
    render(<RecoveryCard rows={[row({}), row({ id: "r2", fileName: "", original: null }), row({ id: "r3", fileName: "n.md", original: "D:\\n\\n.md", folder: "D:\\n" })]} busy={false} onRecover={vi.fn()} onDelete={vi.fn()} onLater={vi.fn()} />);
    expect(screen.getAllByText("Adsız.md")).toHaveLength(2); // adı yazılmış olan ve adı boş kalan adsız not
    expect(screen.getByText("n.md")).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: "Kurtar: Adsız.md" })).toHaveLength(2);
  });
});

describe("recoverMd", () => {
  const harness = (s: TabsState) => { const st = { s }; return { st, get: () => st.s, dispatch: (a: TabsAction) => { st.s = tabsReducer(st.s, a); } }; };
  const rec = (over: Partial<MdRecoveryOpenDto> = {}): MdRecoveryOpenDto => ({ original: "D:\\n\\a.md", fileName: "a.md", text: "kurtarilan", lineEnding: "lf", bom: false, stamp: { size: 3, mtimeMs: 1 }, external: "same", ...over });

  it("recovered_md_opens_dirty", async () => {
    mdRecoveryOpen.mockResolvedValue(rec());
    mdOpen.mockResolvedValue({ path: "D:\\n\\a.md", fileName: "a.md", text: "diskteki", encoding: "utf8", lineEnding: "lf", stamp: { size: 3, mtimeMs: 1 } });
    const h = harness(initialTabs);
    expect(await recoverMd(row({ original: "D:\\n\\a.md", fileName: "a.md" }), h)).toBe("opened");
    expect(activeTab(h.st.s)).toMatchObject({ kind: "md", dirty: true, recovered: true, path: "D:\\n\\a.md", md: { text: "kurtarilan", savedText: "diskteki", backupId: "r1", untitled: false } });
  });
  it("untitled_note_opens_dirty_without_reading_disk", async () => {
    mdRecoveryOpen.mockResolvedValue(rec({ original: null, fileName: "Adsız.md", stamp: null, external: null }));
    const h = harness(initialTabs);
    await recoverMd(row({}), h);
    expect(mdOpen).not.toHaveBeenCalled();
    expect(activeTab(h.st.s)).toMatchObject({ kind: "md", dirty: true, path: null, fileName: "Adsız.md", md: { untitled: true, backupId: "r1" } });
  });
  it("missing_original_opens_with_disk_gone_and_same_path_tab_blocks", async () => {
    mdRecoveryOpen.mockResolvedValue(rec({ external: "missing" }));
    const h = harness(initialTabs);
    await recoverMd(row({ original: "D:\\n\\a.md" }), h);
    expect(mdOpen).not.toHaveBeenCalled();
    expect(activeTab(h.st.s)).toMatchObject({ dirty: true, md: { diskGone: true } });
    mdRecoveryOpen.mockClear();
    expect(await recoverMd(row({ original: "d:/n/A.md" }), h)).toBe("already"); // aynı yol zaten açık: kayıt bağlanmaz
    expect(mdRecoveryOpen).not.toHaveBeenCalled();
  });
});
