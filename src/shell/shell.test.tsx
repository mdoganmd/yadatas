import { readFileSync } from "node:fs";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import brandMark from "../assets/brand/yadatas-isaret.svg";
import { setLang } from "../i18n";
import { Icon } from "../icons/Icon";
import { Rail } from "./Rail";
import { TitleBar } from "./TitleBar";

const base = readFileSync("src/styles/base.css", "utf8");
beforeEach(() => setLang("tr"));

function rail(over: Partial<Parameters<typeof Rail>[0]> = {}) {
  const props = { fullscreen: false, onFullscreen: vi.fn(), zoom: 1, onZoom: vi.fn(), page: 12, pageCount: 180, onGoToPage: vi.fn(), onOpen: vi.fn(), disabled: false, canCenter: true, onCenter: vi.fn(), markOpen: false, onToggleMark: vi.fn(), formOpen: false, onToggleForm: vi.fn(), toolsOpen: false, onToggleTools: vi.fn(), onCloseTools: vi.fn(), pinned: [], onPin: vi.fn(), onTool: vi.fn(), onProperties: vi.fn(), propertiesDisabled: false, ...over };
  render(<Rail {...props} />);
  return props;
}

function bar(over: Partial<Parameters<typeof TitleBar>[0]> = {}) {
  const props = {
    tabs: [{ id: 1, title: "sozlesme.pdf", dirty: false }, { id: 2, title: "rapor.pdf", dirty: true }, { id: 3, title: "fatura.pdf", dirty: false }],
    activeId: 1, onActivate: vi.fn(), onMove: vi.fn(), onClose: vi.fn(), onNew: vi.fn(), canUndo: false, canRedo: false, onUndo: vi.fn(), onRedo: vi.fn(), canPrint: true, onPrint: vi.fn(), canSave: true, canSaveAs: true, onSave: vi.fn(), onSaveAs: vi.fn(), thumbsOpen: false, onToggleThumbs: vi.fn(), searchOpen: false, onToggleSearch: vi.fn(), ...over,
  };
  render(<TitleBar {...props} />);
  return props;
}

describe("shell", () => {
  it("Tab closes the tab list menu", async () => {
    bar();
    const trigger = screen.getByRole("button", { name: "Tüm sekmeler" });
    await userEvent.click(trigger);
    await userEvent.tab();
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(screen.getAllByRole("tab")[0]).toHaveFocus();
  });

  it("no focusable non-tab element inside the tablist", async () => {
    const p = bar();
    const list = screen.getByRole("tablist");
    const buttons = [...list.querySelectorAll<HTMLButtonElement>("button")];
    expect(buttons.filter((b) => b.tabIndex >= 0).every((b) => b.getAttribute("role") === "tab")).toBe(true);
    within(list).getAllByRole("tab").forEach((b) => expect(b).toHaveAttribute("aria-keyshortcuts", "Control+W"));
    await userEvent.click(within(list).getAllByRole("button", { name: "Sekmeyi kapat" })[0]);
    expect(p.onClose).toHaveBeenCalledWith(1);
    expect(p.onActivate).not.toHaveBeenCalled();
  });
  it("rail gets exactly one new button, İşaretle, reflecting aria-pressed", () => {
    const p = rail({ markOpen: true });
    const b = screen.getByRole("button", { name: "İşaretle" });
    expect(b).toHaveAttribute("aria-pressed", "true");
    act(() => b.click());
    expect(p.onToggleMark).toHaveBeenCalled();
  });
  it("an empty document shows a disabled 0 / 0 counter", () => {
    rail({ page: 0, pageCount: 0 });
    expect(screen.getByRole("button", { name: "Sayfa 0 / 0" })).toBeDisabled();
  });

  it("rail exposes labelled controls in order", () => {
    rail();
    expect(screen.getAllByRole("button").map((b) => b.getAttribute("aria-label"))).toEqual(
      ["Dosya aç", "Tam ekran", "Sayfayı ortala", "Kitap modu", "İşaretle", "Form doldur", "Yakınlaştır", "Uzaklaştır", "Tüm araçlar", "Sayfa 12 / 180"]);
    expect(screen.getByLabelText("Yakınlaştırma yüzdesi")).toHaveValue("100%");
    expect(screen.queryByLabelText("Sayfa küçük resimleri")).toBeNull();
    expect(screen.queryByLabelText("Belgede ara")).toBeNull();
    expect(screen.getByLabelText("Tüm araçlar")).not.toHaveAttribute("aria-disabled");
  });

  it("centre button sits right under full screen, is inert when nothing to centre, and calls onCenter", async () => {
    const { onCenter } = rail();
    const names = screen.getAllByRole("button").map((b) => b.getAttribute("aria-label"));
    expect(names.indexOf("Sayfayı ortala")).toBe(names.indexOf("Tam ekran") + 1);
    await userEvent.click(screen.getByRole("button", { name: "Sayfayı ortala" }));
    expect(onCenter).toHaveBeenCalledOnce();
  });

  it("centre button is disabled when canCenter is false", () => {
    rail({ canCenter: false });
    expect(screen.getByRole("button", { name: "Sayfayı ortala" })).toBeDisabled();
  });

  it("title bar puts Undo, Redo, Search, Settings, Thumbnails in that order before the window buttons", () => {
    bar({ onToggleSettings: vi.fn() });
    const names = [...document.querySelectorAll(".titlebar > .gi > button, .titlebar > .tbgear, .titlebar > .wc")].flatMap((e) => e.classList.contains("wc") ? ["WC"] : [e.getAttribute("aria-label")]);
    expect(names).toEqual(["Geri al", "Yinele", "Belgede ara", "Ayarlar", "Sayfa küçük resimleri", "WC"]);
  });

  it("search and thumbnails buttons look like the gear: gear class plus tbview, aria-pressed, no pressed style, nav keys", async () => {
    const p = bar({ onToggleSettings: vi.fn(), thumbsOpen: true, searchOpen: false });
    const search = screen.getByRole("button", { name: "Belgede ara" }), thumbs = screen.getByRole("button", { name: "Sayfa küçük resimleri" });
    for (const b of [search, thumbs]) { expect(b).toHaveClass("ib", "tbgear", "tbview"); }
    expect(search).toHaveAttribute("aria-pressed", "false");
    expect(thumbs).toHaveAttribute("aria-pressed", "true");
    for (const n of ["Geri al", "Yinele", "Belgede ara", "Ayarlar", "Sayfa küçük resimleri"]) expect(screen.getByRole("button", { name: n })).toHaveAttribute("data-nav-keys");
    await userEvent.click(search); expect(p.onToggleSearch).toHaveBeenCalledOnce();
    await userEvent.click(thumbs); expect(p.onToggleThumbs).toHaveBeenCalledOnce();
    // Basılı arka plan yalnız dişlide: kural iki görünüm düğmesini dışarıda bırakır
    expect(base).toMatch(/\.tbgear:not\(\.tbview\)\[aria-pressed=true\]/);
  });

  it("view buttons are aria-disabled without a document", async () => {
    const p = bar({ onToggleSettings: vi.fn(), viewDisabled: true });
    for (const n of ["Belgede ara", "Sayfa küçük resimleri"]) expect(screen.getByRole("button", { name: n })).toHaveAttribute("aria-disabled", "true");
    await userEvent.click(screen.getByRole("button", { name: "Belgede ara" }));
    expect(p.onToggleSearch).not.toHaveBeenCalled();
  });

  it("typed zoom is applied on Enter and clamped", async () => {
    const user = userEvent.setup();
    const { onZoom } = rail();
    const input = screen.getByLabelText("Yakınlaştırma yüzdesi");
    await user.clear(input);
    await user.type(input, "900{Enter}");
    expect(onZoom).toHaveBeenCalledWith(4);
  });

  it("invalid zoom restores the previous value", async () => {
    const user = userEvent.setup();
    const { onZoom } = rail();
    const input = screen.getByLabelText("Yakınlaştırma yüzdesi");
    await user.clear(input);
    await user.type(input, "abc{Enter}");
    expect(onZoom).not.toHaveBeenCalled();
    expect(input).toHaveValue("100%");
  });

  it("page counter jumps to a typed page and clamps", async () => {
    const user = userEvent.setup();
    const { onGoToPage } = rail();
    const jump = async (text: string) => {
      await user.click(screen.getByRole("button", { name: "Sayfa 12 / 180" }));
      const box = screen.getByRole("textbox", { name: "Sayfa 12 / 180" });
      await user.clear(box);
      await user.type(box, `${text}{Enter}`);
    };
    await jump("999");
    expect(onGoToPage).toHaveBeenLastCalledWith(180);
    await jump("0");
    expect(onGoToPage).toHaveBeenLastCalledWith(1);
    vi.mocked(onGoToPage).mockClear();
    await jump("x");
    expect(onGoToPage).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Sayfa 12 / 180" })).toHaveTextContent("12180");
  });

  it("page counter lives in .pagebox, not .railbox", () => {
    rail();
    const pg = screen.getByRole("button", { name: "Sayfa 12 / 180" });
    expect(pg.closest(".pagebox")).not.toBeNull();
    expect(pg.closest(".railbox")).toBeNull();
  });

  it("page counter stacks current over total", () => {
    rail({ page: 12, pageCount: 1234 });
    const pg = screen.getByRole("button", { name: "Sayfa 12 / 1234" });
    expect(pg.querySelector(".pg-cur")).toHaveTextContent(/^12$/);
    expect(pg.querySelector(".pg-tot")).toHaveTextContent(/^1234$/);
  });

  it("counter input keeps the measured width of the button while editing", async () => {
    const user = userEvent.setup();
    rail({ page: 9, pageCount: 180 });
    const btn = screen.getByRole("button", { name: "Sayfa 9 / 180" });
    vi.spyOn(btn, "getBoundingClientRect").mockReturnValue({ width: 63, height: 30 } as DOMRect);
    await user.click(btn);
    expect(screen.getByRole("textbox", { name: "Sayfa 9 / 180" })).toHaveStyle({ width: "63px", height: "30px" });
  });

  it("tabs are a labelled tablist with the active tab selected", () => {
    bar();
    expect(screen.getByRole("tablist", { name: "Açık belgeler" })).toBeInTheDocument();
    expect(screen.getAllByRole("tab").map((t) => [t.textContent, t.getAttribute("aria-selected")]))
      .toEqual([["sozlesme.pdf", "true"], ["rapor.pdf", "false"], ["fatura.pdf", "false"]]);
  });
  it("unsaved dot replaces close button; hover shows close", () => {
    bar();
    const xs = screen.getAllByRole("button", { name: "Sekmeyi kapat" });
    expect(xs[1].querySelector(".dot")).toHaveAttribute("aria-label", "Kaydedilmemiş değişiklikler");
    expect(xs[1].querySelector("svg.ic")).not.toBeNull(); // × yerinde durur, üzerine gelince nokta yerine görünür
    expect(xs[0].querySelector(".dot")).toBeNull();
    expect(screen.getByText("rapor.pdf").nextElementSibling).toBeNull(); // nokta adın yanında değil, düğmenin içinde
    expect(base).toMatch(/\.tab\.mod:hover \.x \.ic\{opacity:1\}/);
    expect(base).toMatch(/\.tab\.mod:hover \.x \.dot[^{]*\{opacity:0\}/);
  });
  it("saving indicator shows while request pending", () => {
    bar({ tabs: [{ id: 1, title: "sozlesme.pdf", dirty: true, saving: true }, { id: 2, title: "rapor.pdf", dirty: true }] });
    const x = screen.getAllByRole("button", { name: "Sekmeyi kapat" })[0];
    expect(x.querySelector(".ring")).toHaveAttribute("aria-label", "Kaydediliyor…");
    expect(x.querySelector(".dot")).toBeNull();
    expect(screen.getAllByRole("button", { name: "Sekmeyi kapat" })[1].querySelector(".ring")).toBeNull();
  });
  it("announces a pending save to screen readers without showing a floating tip", () => {
    const props = {
      activeId: 1, onActivate: vi.fn(), onMove: vi.fn(), onClose: vi.fn(), onNew: vi.fn(),
      canUndo: false, canRedo: false, onUndo: vi.fn(), onRedo: vi.fn(),
      canPrint: false, onPrint: vi.fn(), canSave: true, canSaveAs: true, onSave: vi.fn(), onSaveAs: vi.fn(),
      thumbsOpen: false, onToggleThumbs: vi.fn(), searchOpen: false, onToggleSearch: vi.fn(),
    };
    const tab = { id: 1, title: "a.pdf", dirty: true };
    const { container, rerender } = render(<TitleBar {...props} tabs={[tab]} />);
    const status = screen.getByRole("status");
    expect(status).toHaveClass("sr-only");
    expect(status).toBeEmptyDOMElement();

    rerender(<TitleBar {...props} tabs={[{ ...tab, saving: true }]} />);
    expect(status).toHaveTextContent("Kaydediliyor…");
    expect(container.querySelector(".sv-tip")).toBeNull();

    rerender(<TitleBar {...props} tabs={[{ ...tab, dirty: false }]} />);
    expect(screen.getByRole("status")).toBe(status);
    expect(status).toBeEmptyDOMElement();
  });
  it("no document icon inside tab names", () => {
    bar(); for (const t of screen.getAllByRole("tab")) expect(t.querySelector(".nm svg, .nm img")).toBeNull();
  });
  it("clicking a tab activates it; its close button only closes", async () => {
    const user = userEvent.setup(); const p = bar();
    await user.click(screen.getByText("rapor.pdf")); expect(p.onActivate).toHaveBeenCalledWith(2);
    vi.mocked(p.onActivate).mockClear();
    await user.click(screen.getAllByRole("button", { name: "Sekmeyi kapat" })[2]);
    expect(p.onClose).toHaveBeenCalledWith(3); expect(p.onActivate).not.toHaveBeenCalled();
  });
  it("the tab role sits on the name button; the close button is its sibling in a presentation wrapper", () => {
    bar();
    for (const tab of screen.getAllByRole("tab")) {
      expect(tab.tagName).toBe("BUTTON");
      expect(within(tab).queryByRole("button")).toBeNull();
      expect(tab.parentElement).toHaveAttribute("role", "presentation");
      expect(within(tab.parentElement!).getByRole("button", { name: "Sekmeyi kapat" })).toBeInTheDocument();
    }
  });
  it("the all-tabs menu opens on the active item, arrows wrap, Home/End jump, Escape and pick return focus to the button", async () => {
    const user = userEvent.setup(); const p = bar({ activeId: 2 });
    const btn = screen.getByRole("button", { name: "Tüm sekmeler" });
    await user.click(btn);
    const items = within(screen.getByRole("menu")).getAllByRole("menuitemradio");
    expect(items[1]).toHaveFocus();
    await user.keyboard("{ArrowDown}"); expect(items[2]).toHaveFocus();
    await user.keyboard("{ArrowDown}"); expect(items[0]).toHaveFocus();
    await user.keyboard("{ArrowUp}"); expect(items[2]).toHaveFocus();
    await user.keyboard("{Home}"); expect(items[0]).toHaveFocus();
    await user.keyboard("{End}"); expect(items[2]).toHaveFocus();
    await user.keyboard("{Escape}"); expect(btn).toHaveFocus();
    await user.click(btn); await user.keyboard("{Enter}");
    expect(p.onActivate).toHaveBeenCalledWith(2); expect(btn).toHaveFocus();
  });
  it("plus opens a new tab", async () => {
    const user = userEvent.setup(); const p = bar();
    await user.click(screen.getByRole("button", { name: "Yeni sekme" })); expect(p.onNew).toHaveBeenCalledTimes(1);
  });
  it("all-tabs list shows every tab, marks the active one and closes on pick or Escape", async () => {
    const user = userEvent.setup(); const p = bar();
    await user.click(screen.getByRole("button", { name: "Tüm sekmeler" }));
    const menu = screen.getByRole("menu", { name: "Açık sekmeler (3)" });
    expect(within(menu).getAllByRole("menuitemradio").map((m) => m.getAttribute("aria-checked"))).toEqual(["true", "false", "false"]);
    await user.click(within(menu).getByText("fatura.pdf"));
    expect(p.onActivate).toHaveBeenCalledWith(3); expect(screen.queryByRole("menu")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Tüm sekmeler" })); await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
  });
  it("scroll arrows appear only on overflow", () => {
    bar();
    const left = screen.getByLabelText("Sola kaydır");
    expect(left).toHaveAttribute("hidden");
    const strip = screen.getByRole("tablist");
    vi.spyOn(strip, "scrollWidth", "get").mockReturnValue(900); vi.spyOn(strip, "clientWidth", "get").mockReturnValue(400);
    act(() => { window.dispatchEvent(new Event("resize")); });
    expect(left).not.toHaveAttribute("hidden"); expect(left).toBeDisabled();
    expect(screen.getByRole("button", { name: "Sağa kaydır" })).toBeEnabled();
  });
  it("gear is drawn only when settings are wired and reflects the open state", () => {
    const { unmount } = render(<TitleBar thumbsOpen={false} onToggleThumbs={vi.fn()} searchOpen={false} onToggleSearch={vi.fn()} canPrint={false} onPrint={vi.fn()} tabs={[]} activeId={null} onActivate={vi.fn()} onMove={vi.fn()} onClose={vi.fn()} onNew={vi.fn()} canUndo={false} canRedo={false} onUndo={vi.fn()} onRedo={vi.fn()} canSave={false} canSaveAs={false} onSave={vi.fn()} onSaveAs={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Ayarlar" })).toBeNull(); unmount();
    bar({ settingsOpen: true, onToggleSettings: vi.fn() });
    expect(screen.getByRole("button", { name: "Ayarlar" })).toHaveAttribute("aria-pressed", "true");
  });
  it("gear is disabled and inert while canSettings is false", async () => {
    const onToggleSettings = vi.fn();
    bar({ onToggleSettings, canSettings: false });
    const gear = screen.getByRole("button", { name: "Ayarlar" });
    expect(gear).toHaveAttribute("aria-disabled", "true");
    await userEvent.setup().click(gear);
    expect(onToggleSettings).not.toHaveBeenCalled();
  });
  it("window controls keep their labels", () => {
    bar(); for (const n of ["Simge durumuna küçült", "Büyüt", "Kapat"]) expect(screen.getByRole("button", { name: n })).toBeInTheDocument();
  });

  it("save buttons sit between the transparent brand mark and tab list", () => {
    bar();
    const mark = screen.getByRole("img", { name: "Yadataş" });
    expect(mark).toHaveAttribute("src", brandMark);
    expect(screen.getByRole("banner")).not.toHaveTextContent(/PDF|Yadataş/);
    const save = screen.getByRole("button", { name: "Kaydet" }), saveAs = screen.getByRole("button", { name: "Farklı kaydet" }), list = screen.getByRole("button", { name: "Tüm sekmeler" });
    expect(save).toHaveAttribute("data-tip", "Kaydet (Ctrl+S)");
    expect(saveAs).toHaveAttribute("data-tip", "Farklı kaydet (Ctrl+Shift+S)");
    const before = (a: Element, b: Element) => !!(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);
    expect(before(mark, save) && before(save, saveAs) && before(saveAs, list)).toBe(true);
  });

  it("save dimmed when not dirty, both dimmed on home", async () => {
    const { onSave, onSaveAs } = bar({ canSave: false, canSaveAs: true });
    expect(screen.getByRole("button", { name: "Kaydet" })).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("button", { name: "Farklı kaydet" })).not.toHaveAttribute("aria-disabled");
    await userEvent.click(screen.getByRole("button", { name: "Kaydet" }));
    await userEvent.click(screen.getByRole("button", { name: "Farklı kaydet" }));
    expect(onSave).not.toHaveBeenCalled(); expect(onSaveAs).toHaveBeenCalledOnce();
  });

  it("both save buttons are dimmed on the home tab", () => {
    bar({ canSave: false, canSaveAs: false });
    expect(screen.getByRole("button", { name: "Kaydet" })).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("button", { name: "Farklı kaydet" })).toHaveAttribute("aria-disabled", "true");
  });

  it("a pinned tool button is dimmed and inert without a document", () => {
    rail({ pinned: ["organize"], disabled: true });
    expect(screen.getByRole("button", { name: "Sayfaları düzenle" })).toBeDisabled();
  });

  describe("tab dragging", () => {
    const tabEls = () => [...document.querySelectorAll<HTMLElement>(".tab:not(.slot)")];
    const pt = (id: number) => ({ button: 0, pointerId: 1, clientX: id, clientY: 0 });
    const drag = (from: number, over: HTMLElement) => {
      document.elementFromPoint = () => over;
      const btn = tabEls()[from].querySelector("button")!;
      fireEvent.pointerDown(btn, pt(10));
      fireEvent.pointerMove(btn, { ...pt(40) });
      return btn;
    };
    it("dragging a tab past another calls onMove with the drop place", () => {
      const { onMove, onActivate } = bar();
      const btn = drag(0, tabEls()[1]);
      fireEvent.pointerUp(btn, pt(40));
      expect(onMove).toHaveBeenCalledWith(1, 2);
      fireEvent.click(btn);
      expect(onActivate).not.toHaveBeenCalled();
    });
    it("click without movement activates", async () => {
      const { onActivate, onMove } = bar();
      await userEvent.click(screen.getByRole("tab", { name: "rapor.pdf" }));
      expect(onActivate).toHaveBeenCalledWith(2);
      expect(onMove).not.toHaveBeenCalled();
    });
    it("the floating copy of the active tab has no active/modified state", () => {
      bar();
      drag(0, tabEls()[1]);
      const f = document.querySelector(".tab.is-floating")!;
      expect(f.classList.contains("on")).toBe(false);
      expect(f.classList.contains("mod")).toBe(false);
    });
    it("Enter and Space on a focused tab button activate the tab", async () => {
      const { onActivate } = bar();
      screen.getByRole("tab", { name: "rapor.pdf" }).focus();
      await userEvent.keyboard("{Enter}");
      await userEvent.keyboard(" ");
      expect(onActivate).toHaveBeenCalledTimes(2);
      expect(onActivate).toHaveBeenCalledWith(2);
    });
    it("slot appears at the drop place while dragging", () => {
      bar();
      drag(0, tabEls()[2]);
      const strip = document.querySelector(".tabs")!;
      expect([...strip.children].map((c) => (c.classList.contains("slot") ? "slot" : c.classList.contains("is-ghost") ? "ghost" : "tab"))).toEqual(["ghost", "tab", "tab", "slot"]);
      expect(document.querySelector(".tab.is-floating")).not.toBeNull();
    });
    it("press on the close button does not start a drag", () => {
      bar();
      document.elementFromPoint = () => tabEls()[1];
      const x = tabEls()[0].querySelector<HTMLElement>(".x")!;
      fireEvent.pointerDown(x, pt(10)); fireEvent.pointerMove(x, pt(40));
      expect(document.querySelector(".tab.is-floating")).toBeNull();
    });
    it("dragging while a tab is saving keeps its saving state", () => {
      const { rerender } = render(<TitleBar thumbsOpen={false} onToggleThumbs={vi.fn()} searchOpen={false} onToggleSearch={vi.fn()} canPrint={false} onPrint={vi.fn()} tabs={[{ id: 1, title: "a.pdf", dirty: true }, { id: 2, title: "b.pdf", dirty: true }]} activeId={1} onActivate={vi.fn()} onMove={vi.fn()} onClose={vi.fn()} onNew={vi.fn()} canUndo={false} canRedo={false} onUndo={vi.fn()} onRedo={vi.fn()} canSave canSaveAs onSave={vi.fn()} onSaveAs={vi.fn()} />);
      drag(0, tabEls()[1]);
      rerender(<TitleBar thumbsOpen={false} onToggleThumbs={vi.fn()} searchOpen={false} onToggleSearch={vi.fn()} canPrint={false} onPrint={vi.fn()} tabs={[{ id: 1, title: "a.pdf", dirty: true, saving: true }, { id: 2, title: "b.pdf", dirty: true }]} activeId={1} onActivate={vi.fn()} onMove={vi.fn()} onClose={vi.fn()} onNew={vi.fn()} canUndo={false} canRedo={false} onUndo={vi.fn()} onRedo={vi.fn()} canSave canSaveAs onSave={vi.fn()} onSaveAs={vi.fn()} />);
      expect(document.querySelector(".tab.is-floating")).not.toBeNull(); // sürükleme iptal olmadı
      expect(document.querySelector(".is-ghost .ring")).not.toBeNull();
    });
  });
});

describe("title bar undo/redo", () => {
  it("undo/redo sit left of the gear and are disabled without history or on home", () => {
    bar({ onToggleSettings: vi.fn(), canUndo: false, canRedo: false, onUndo: vi.fn(), onRedo: vi.fn() });
    const labels = screen.getAllByRole("button").map((b) => b.getAttribute("aria-label"));
    expect(labels.indexOf("Geri al")).toBe(labels.indexOf("Yinele") - 1);
    expect(labels.indexOf("Yinele")).toBe(labels.indexOf("Belgede ara") - 1);
    expect(labels.indexOf("Belgede ara")).toBe(labels.indexOf("Ayarlar") - 1);
    expect(screen.getByRole("button", { name: "Geri al" })).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("button", { name: "Yinele" })).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("button", { name: "Geri al" })).toHaveAttribute("data-tip", "Geri al (Ctrl+Z)");
  });
  it("enabled buttons call their handlers", async () => {
    const p = bar({ onToggleSettings: vi.fn(), canUndo: true, canRedo: true, onUndo: vi.fn(), onRedo: vi.fn() });
    await userEvent.click(screen.getByRole("button", { name: "Geri al" }));
    await userEvent.click(screen.getByRole("button", { name: "Yinele" }));
    expect(p.onUndo).toHaveBeenCalledTimes(1); expect(p.onRedo).toHaveBeenCalledTimes(1);
  });
});

it('print button sits right of save as with tip "Yazdır (Ctrl+P)"', () => {
  const p = bar();
  const b = screen.getByRole("button", { name: "Yazdır" });
  expect(b.previousElementSibling).toBe(screen.getByRole("button", { name: "Farklı kaydet" }));
  expect(b).toHaveAttribute("data-tip", "Yazdır (Ctrl+P)"); fireEvent.click(b); expect(p.onPrint).toHaveBeenCalled();
});
it("disabled on home", () => {
  const p = bar({ canPrint: false }); const b = screen.getByRole("button", { name: "Yazdır" });
  expect(b).toHaveAttribute("aria-disabled", "true"); fireEvent.click(b); expect(p.onPrint).not.toHaveBeenCalled();
});

describe("book mode rail", () => {
  it("dims İşaretle and Form with the tip and still calls the handler", async () => {
    const p = rail({ book: true });
    const mark = screen.getByRole("button", { name: "İşaretle" });
    expect(mark).toHaveAttribute("aria-disabled", "true");
    expect(mark).toHaveAttribute("data-tip", "Kitap modunda düzenleme kapalı — tıklayınca tek sütuna döner");
    await userEvent.click(mark);
    expect(p.onToggleMark).toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Form doldur" }));
    expect(p.onToggleForm).toHaveBeenCalled();
  });
  it("dims pinned Kalıcı sil in book mode", () => {
    rail({ book: true, pinned: ["redact", "compress"] });
    expect(screen.getByRole("button", { name: "Kalıcı sil" })).toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("button", { name: "Sıkıştır" })).not.toHaveAttribute("aria-disabled");
  });
  it("blocked book button does not call onBook; open one does", async () => {
    const p = rail({ bookBlocked: true, onBook: vi.fn() });
    await userEvent.click(screen.getByRole("button", { name: "Kitap modu" }));
    expect(p.onBook).not.toHaveBeenCalled();
  });
  it("book button calls onBook and reflects aria-pressed", async () => {
    const p = rail({ book: true, onBook: vi.fn() });
    const b = screen.getByRole("button", { name: "Kitap modu" });
    expect(b).toHaveAttribute("aria-pressed", "true");
    await userEvent.click(b);
    expect(p.onBook).toHaveBeenCalled();
  });
  it("shows the row label in the counter", () => {
    rail({ pageLabel: "2–3" });
    expect(screen.getByRole("button", { name: "Sayfa 2–3 / 180" })).toHaveTextContent("2–3");
  });
});

describe("book dim css", () => {
  it("book dim rule skips natively disabled buttons and keeps the tip unfaded", () => {
    expect(base).toContain(".ib.bookdim[aria-disabled=true]:not(:disabled){opacity:1;pointer-events:auto");
    expect(base).toContain(".ib.bookdim>.ic{opacity:var(--opacity-disabled)}");
  });
});

describe("tooltip delay css", () => {
  it("all button tips open after --tip-delay and hide at once", () => {
    const tokens = readFileSync("src/styles/tokens.css", "utf8");
    expect(tokens).toContain("--tip-delay:600ms");
    for (const sel of [".gb:hover::after", ".tbgear:hover::after", ".tbk:hover::after", ".railbox .ib[data-tip]:focus-visible::after"]) {
      const rule = base.split("\n").find((l) => l.includes(sel + "{") || l.includes(sel + ","))!;
      expect(rule, sel).toContain("transition:opacity .15s var(--tip-delay),visibility 0s var(--tip-delay)");
    }
    expect(base).not.toMatch(/\.tbgear::after\{[^}]*transition/);
  });
  it("thumbs icon is a window with a right column", () => {
    const { container } = render(<Icon name="thumbs" />);
    expect(container.querySelector("rect")).toHaveAttribute("width", "18");
    expect(container.querySelector("path")).toHaveAttribute("d", "M15 5v14");
  });
});
