import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { setLang, t } from "../i18n";
import { Rail } from "./Rail";
import { TitleBar } from "./TitleBar";

beforeEach(() => setLang("tr"));

function rail(over: Partial<Parameters<typeof Rail>[0]> = {}) {
  const props = { fullscreen: false, onFullscreen: vi.fn(), zoom: 1, onZoom: vi.fn(), page: 1, pageCount: 0, onGoToPage: vi.fn(), onOpen: vi.fn(), disabled: false, canCenter: false, onCenter: vi.fn(), markOpen: false, onToggleMark: vi.fn(), formOpen: false, onToggleForm: vi.fn(), toolsOpen: false, onToggleTools: vi.fn(), onCloseTools: vi.fn(), pinned: ["redact", "ocr"], onPin: vi.fn(), onTool: vi.fn(), onProperties: vi.fn(), propertiesDisabled: false, markdown: { mode: "read" as const, onToggleMode: vi.fn() }, ...over };
  const r = render(<Rail {...props} />);
  return { ...props, ...r };
}

describe("rail on a Markdown tab", () => {
  it("rail_md_hides_pdf_buttons", () => {
    const { container } = rail();
    for (const k of ["rail.center", "book.mode", "mark.open", "form.open", "udf.signTip", "tools.redact", "ocr.tool"] as const) expect(screen.queryByRole("button", { name: t(k) })).toBeNull();
    expect(container.querySelector(".pagebox")).toBeNull();
    expect(screen.getByRole("button", { name: t("rail.open") })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("rail.fullscreen") })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: t("rail.zoomIn") })).toBeInTheDocument();
  });
  it("mode_button_icon_and_tip_follow_mode", async () => {
    const p = rail();
    const b = screen.getByRole("button", { name: t("md.edit") });
    expect(b).toHaveAttribute("data-tip", t("md.edit"));
    expect(b.querySelectorAll("path")[0]?.getAttribute("d")).toContain("M8 8l-4 4"); // code
    await userEvent.click(b);
    expect(p.markdown.onToggleMode).toHaveBeenCalled();
    p.unmount();
    rail({ markdown: { mode: "edit", onToggleMode: vi.fn() } });
    const e = screen.getByRole("button", { name: t("md.read") });
    expect(e).toHaveAttribute("data-tip", t("md.read"));
    expect(e.querySelector("circle")).not.toBeNull(); // eye
  });
  it("save_pdf_sits_under_mode_button_and_no_tools_button", async () => {
    const onSavePdf = vi.fn();
    const { container } = rail({ toolsOpen: true, markdown: { mode: "read", onToggleMode: vi.fn(), onSavePdf } });
    const mode = screen.getByRole("button", { name: t("md.edit") });
    const save = screen.getByRole("button", { name: t("md.savePdf") });
    expect(mode.nextElementSibling).toBe(save);
    expect(save).toHaveAttribute("data-tip", t("md.savePdf"));
    expect(screen.queryByRole("button", { name: t("rail.tools") })).toBeNull();
    expect(screen.queryByRole("menu")).toBeNull(); // açık kalmış menü durumu md sekmesinde çizilmez
    expect(container.querySelector(".railbox")!.lastElementChild!.getAttribute("aria-label")).toBe(t("rail.zoomOut")); // sonda boş ayraç yok
    await userEvent.click(save);
    expect(onSavePdf).toHaveBeenCalled();
  });
});

describe("Markdown tips", () => {
  it("button_only_in_edit_mode_and_card_lists_pairs", async () => {
    const read = rail();
    expect(screen.queryByRole("button", { name: t("md.tips") })).toBeNull();
    read.unmount();
    const onToggleTips = vi.fn();
    rail({ markdown: { mode: "edit", onToggleMode: vi.fn(), onSavePdf: vi.fn(), tips: true, onToggleTips } });
    const b = screen.getByRole("button", { name: t("md.tips") });
    expect(screen.getByRole("button", { name: t("md.savePdf") }).nextElementSibling).toBe(b);
    expect(b).toHaveAttribute("aria-expanded", "true");
    const card = await screen.findByRole("region", { name: t("md.tips") });
    const sources = [...card.querySelectorAll("dd")].map((x) => x.textContent);
    expect(sources).toEqual(["**kalın**", "*eğik*", "~~üstü çizili~~", "`kod`", "# Başlık", "## Alt başlık", "- madde", "1. sıralı madde", "- [ ] yapılacak", "> alıntı", "[metin](adres)", "![açıklama](resim.png)", "---"]);
    expect(card.querySelectorAll("button")).toHaveLength(0);
    await userEvent.click(b);
    expect(onToggleTips).toHaveBeenCalled();
  });
});

describe("tab mark", () => {
  const props = { activeId: 1, onActivate: vi.fn(), onMove: vi.fn(), onClose: vi.fn(), onNew: vi.fn(), canUndo: false, canRedo: false, onUndo: vi.fn(), onRedo: vi.fn(), canPrint: true, onPrint: vi.fn(), canSave: false, canSaveAs: true, onSave: vi.fn(), onSaveAs: vi.fn(), thumbsOpen: false, onToggleThumbs: vi.fn(), searchOpen: false, onToggleSearch: vi.fn(), onToggleSettings: vi.fn(), settingsOpen: false };
  it("tab_shows_md_mark", () => {
    const { container } = render(<TitleBar {...props} mdActive tabs={[{ id: 1, title: "a.md", dirty: false, md: true }, { id: 2, title: "b.pdf", dirty: false }]} />);
    const tabs = container.querySelectorAll(".tab");
    expect(tabs[0].querySelector(".tab-md")).not.toBeNull();
    expect(tabs[1].querySelector(".tab-md")).toBeNull();
    expect(screen.queryByRole("button", { name: t("print.title") })).toBeNull();
    expect(screen.queryByRole("button", { name: t("rail.thumbs") })).toBeNull();
    expect(screen.getByRole("button", { name: t("file.saveAs") })).toHaveAttribute("data-tip", t("file.saveAsTip"));
  });
});
