import { DEFAULT_SETTINGS, type Settings } from "../api/core";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { setLang, t } from "../i18n";

const updateSettings = vi.fn(async (patch: Partial<Settings>) => ({ ...DEFAULT_SETTINGS, ...patch }));
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  updateSettings: (patch: Partial<Settings>) => updateSettings(patch),
  listRecent: async () => [],
  takeStartupDocument: async () => null,
  takePendingPaths: async () => [],
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }) }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));

import App from "../App";
import { Rail } from "./Rail";
import { ToolsMenu } from "./ToolsMenu";

beforeEach(() => { setLang("tr"); updateSettings.mockClear(); });

function Harness({ onTool, onProperties = () => {}, propertiesDisabled = false, initialPinned = [] }: { onTool: () => void; onProperties?: () => void; propertiesDisabled?: boolean; initialPinned?: string[] }) {
  const [pinned, setPinned] = useState<string[]>(initialPinned);
  const [open, setOpen] = useState(true);
  return <Rail fullscreen={false} onFullscreen={() => {}} zoom={1} onZoom={() => {}} page={1} pageCount={3} onGoToPage={() => {}} onOpen={() => {}} disabled={false} canCenter onCenter={() => {}} markOpen={false} onToggleMark={() => {}} formOpen={false} onToggleForm={() => {}}
    toolsOpen={open} onToggleTools={() => setOpen((o) => !o)} onCloseTools={() => setOpen(false)} pinned={pinned} onPin={(id) => setPinned((p) => (p.includes(id) ? p.filter((x) => x !== id) : [...p, id]))} onTool={onTool} onProperties={onProperties} propertiesDisabled={propertiesDisabled} />;
}

describe("tools menu", () => {
  it("Tab closes the tools menu", async () => {
    render(<Harness onTool={() => {}} />);
    await screen.findByRole("menu", { name: "Araçlar" });
    await userEvent.tab();
    expect(screen.queryByRole("menu", { name: "Araçlar" })).toBeNull();
    expect(screen.getByRole("button", { name: "Sayfa 1 / 3" })).toHaveFocus();
  });
  it("pin adds tool to rail above tools button", async () => {
    render(<Harness onTool={() => {}} />);
    const menu = await screen.findByRole("menu", { name: "Araçlar" });
    const organize = within(menu).getByRole("menuitem", { name: "Sayfaları düzenle" });
    const pin = within(organize.parentElement!).getByRole("menuitemcheckbox", { name: "Rayda sabitle" });
    await userEvent.click(pin);
    const pinned = screen.getAllByRole("button", { name: "Sayfaları düzenle" }).find((b) => !menu.contains(b))!;
    expect(pinned).toBeTruthy();
    const all = screen.getByRole("button", { name: "Tüm araçlar" });
    expect(pinned.compareDocumentPosition(all) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(pin).toHaveAttribute("aria-checked", "true");
  });

  it("choosing a tool reports it", async () => {
    const onTool = vi.fn();
    render(<Harness onTool={onTool} />);
    await userEvent.click(within(await screen.findByRole("menu")).getByRole("menuitem", { name: "Sayfaları düzenle" }));
    expect(onTool).toHaveBeenCalledWith("organize");
  });

  it("pinned tools persist via settings", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />);
    await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
    const organize = await screen.findByRole("menuitem", { name: "Sayfaları düzenle" });
    await userEvent.click(within(organize.parentElement!).getByRole("menuitemcheckbox", { name: "Rayda sabitle" }));
    expect(updateSettings).toHaveBeenCalledWith({ pinnedTools: ["organize"] });
  });

  it("Escape closes the menu", async () => {
    render(<App initialSettings={DEFAULT_SETTINGS} />);
    await userEvent.click(screen.getByRole("button", { name: "Tüm araçlar" }));
    expect(await screen.findByRole("menu", { name: "Araçlar" })).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("menu", { name: "Araçlar" })).toBeNull();
  });

  it("Belge özellikleri is last, below a separator, without a pin", async () => {
    const onProperties = vi.fn();
    render(<Harness onTool={() => {}} onProperties={onProperties} />);
    const menu = await screen.findByRole("menu", { name: "Araçlar" });
    const items = within(menu).getAllByRole("menuitem");
    const last = items[items.length - 1];
    expect(last).toHaveAccessibleName(/Belge özellikleri/);
    const sep = within(menu).getByRole("separator");
    expect(sep.compareDocumentPosition(last) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(last.closest(".frow")!.querySelector(".pin")).toBeNull();
    expect(within(menu).getAllByRole("menuitemcheckbox")).toHaveLength(7);
    expect(items[1]).toHaveAccessibleName("Kalıcı sil");
    expect(items[2]).toHaveAccessibleName("Metni düzenle");
    expect(items[3]).toHaveAccessibleName("Filigran ve sayfa bilgisi");
    expect(items[4]).toHaveAccessibleName("Sıkıştır");
    expect(items[5]).toHaveAccessibleName("Şifre ve izinler");
    expect(items[6]).toHaveAccessibleName("Metni tanı (OCR)"); // listenin sonunda, Belge özellikleri'nden önce
    expect(within(menu).getByText("Alt+Enter")).toBeInTheDocument();
    await userEvent.click(last);
    expect(onProperties).toHaveBeenCalled();
  });

  it("it stays last when tools are pinned", async () => {
    render(<Harness onTool={() => {}} initialPinned={["organize"]} />);
    const items = within(await screen.findByRole("menu")).getAllByRole("menuitem");
    expect(items[items.length - 1]).toHaveAccessibleName(/Belge özellikleri/);
  });

  it("arrow keys reach it", async () => {
    render(<Harness onTool={() => {}} />);
    const menu = await screen.findByRole("menu");
    within(menu).getByRole("menuitem", { name: "Sayfaları düzenle" }).focus();
    await userEvent.keyboard("{ArrowDown>14/}");
    expect(within(menu).getByRole("menuitem", { name: /Belge özellikleri/ })).toHaveFocus();
  });

  it("disabled on home", async () => {
    const onProperties = vi.fn();
    render(<Harness onTool={() => {}} onProperties={onProperties} propertiesDisabled />);
    const row = await screen.findByRole("menuitem", { name: /Belge özellikleri/ });
    expect(row).toHaveAttribute("aria-disabled", "true");
    await userEvent.click(row);
    expect(onProperties).not.toHaveBeenCalled();
  });
});

describe("ToolsMenu book mode", () => {
  it("dims redact, editText and pageInfo but still calls onTool", async () => {
    const onTool = vi.fn();
    render(<ToolsMenu open onClose={() => {}} pinned={[]} onPin={() => {}} onTool={onTool} onProperties={() => {}} propertiesDisabled={false} book />);
    for (const name of ["Kalıcı sil", "Metni düzenle", "Filigran ve sayfa bilgisi"]) {
      const item = screen.getByRole("menuitem", { name });
      expect(item).toHaveAttribute("aria-disabled", "true");
      await userEvent.click(item);
    }
    expect(onTool.mock.calls.map((c) => c[0])).toEqual(["redact", "editText", "pageInfo"]);
    expect(screen.getByRole("menuitem", { name: "Sıkıştır" })).not.toHaveAttribute("aria-disabled", "true");
  });
  it("explains the dimmed rows with the book.editOff tip and leaves the others without", () => {
    render(<ToolsMenu open onClose={() => {}} pinned={[]} onPin={() => {}} onTool={() => {}} onProperties={() => {}} propertiesDisabled={false} book />);
    expect(screen.getByRole("menuitem", { name: "Kalıcı sil" })).toHaveAttribute("data-tip", t("book.editOff"));
    expect(screen.getByRole("menuitem", { name: "Sıkıştır" })).not.toHaveAttribute("data-tip");
  });
});
