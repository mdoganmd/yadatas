import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { setLang, t } from "../i18n";
import { Rail } from "./Rail";
import { TitleBar } from "./TitleBar";

beforeEach(() => setLang("tr"));

function rail(over: Partial<Parameters<typeof Rail>[0]> = {}) {
  const props = { fullscreen: false, onFullscreen: vi.fn(), zoom: 1, onZoom: vi.fn(), page: 1, pageCount: 3, onGoToPage: vi.fn(), onOpen: vi.fn(), disabled: false, canCenter: true, onCenter: vi.fn(), markOpen: false, onToggleMark: vi.fn(), formOpen: false, onToggleForm: vi.fn(), toolsOpen: false, onToggleTools: vi.fn(), onCloseTools: vi.fn(), pinned: ["redact", "ocr"], onPin: vi.fn(), onTool: vi.fn(), onProperties: vi.fn(), propertiesDisabled: false, ...over };
  render(<Rail {...props} />);
  return props;
}

describe("rail on a UDF tab", () => {
  it("hides Mark and Form and puts the certificate button right under Book mode", () => {
    rail({ readOnly: true, udfSigned: true });
    expect(screen.queryByRole("button", { name: t("mark.open") })).toBeNull();
    expect(screen.queryByRole("button", { name: t("form.open") })).toBeNull();
    const book = screen.getByRole("button", { name: t("book.mode") });
    expect(book.nextElementSibling).toBe(screen.getByRole("button", { name: t("udf.signTip") }));
  });
  it("dims the certificate button when there is no signature and opens the card when there is", async () => {
    const p = rail({ readOnly: true, udfSigned: false, onSignatures: vi.fn() });
    const dim = screen.getByRole("button", { name: t("udf.signTip") });
    expect(dim).toHaveAttribute("aria-disabled", "true");
    expect(dim).toHaveAttribute("data-tip", t("udf.noSign"));
    await userEvent.click(dim);
    expect(p.onSignatures).not.toHaveBeenCalled();
  });
  it("calls onSignatures for a signed document", async () => {
    const p = rail({ readOnly: true, udfSigned: true, onSignatures: vi.fn() });
    const b = screen.getByRole("button", { name: t("udf.signTip") });
    expect(b).toHaveAttribute("data-tip", t("udf.signTip"));
    await userEvent.click(b);
    expect(p.onSignatures).toHaveBeenCalled();
  });
  it("keeps Mark and has no certificate button on a PDF tab", () => {
    rail();
    expect(screen.getByRole("button", { name: t("mark.open") })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: t("udf.signTip") })).toBeNull();
  });
  it("hides pinned document-changing tools", () => {
    rail({ readOnly: true });
    expect(screen.queryByRole("button", { name: t("tools.redact") })).toBeNull();
    expect(screen.queryByRole("button", { name: t("ocr.tool") })).toBeNull();
  });
  it("leaves only Belge özellikleri in the Tools menu", async () => {
    rail({ readOnly: true, toolsOpen: true });
    expect(await screen.findByRole("menuitem", { name: t("props.title") })).toBeInTheDocument();
    expect(screen.queryByRole("menuitem", { name: t("tools.organize") })).toBeNull();
    expect(screen.queryByRole("menuitem", { name: t("tools.redact") })).toBeNull();
  });
});

describe("tab seal", () => {
  const props = { activeId: 1, onActivate: vi.fn(), onMove: vi.fn(), onClose: vi.fn(), onNew: vi.fn(), canUndo: false, canRedo: false, onUndo: vi.fn(), onRedo: vi.fn(), canPrint: true, onPrint: vi.fn(), canSave: false, canSaveAs: true, onSave: vi.fn(), onSaveAs: vi.fn(), thumbsOpen: false, onToggleThumbs: vi.fn(), searchOpen: false, onToggleSearch: vi.fn(), onToggleSettings: vi.fn(), settingsOpen: false };
  it("shows the seal on a UDF tab only and relabels Save as", () => {
    const { container } = render(<TitleBar {...props} saveAsLabel={t("udf.saveAsPdf")} tabs={[{ id: 1, title: "a.udf", dirty: false, udf: true }, { id: 2, title: "b.pdf", dirty: false }]} />);
    const tabs = container.querySelectorAll("[data-tab]");
    expect(tabs[0].querySelector(".tab-udf")).not.toBeNull();
    expect(tabs[1].querySelector(".tab-udf")).toBeNull();
    expect(screen.getByRole("button", { name: t("udf.saveAsPdf") })).toBeInTheDocument();
  });
});
