import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { CoreError, type DocInfo, type PageInfo } from "../api/core";
import { setLang } from "../i18n";
import { PageInfoPanel } from "./PageInfoPanel";

const api = vi.hoisted(() => ({
  open: vi.fn(),
  imagePreview: vi.fn<typeof import("../api/core").imagePreview>(),
  addImage: vi.fn<typeof import("../api/core").addImage>(),
  getPageInfo: vi.fn<typeof import("../api/core").getPageInfo>(),
  setPageInfo: vi.fn<typeof import("../api/core").setPageInfo>(),
  previewPageInfo: vi.fn<typeof import("../api/core").previewPageInfo>(),
  clearPageInfoPreview: vi.fn<typeof import("../api/core").clearPageInfoPreview>(),
}));
vi.mock("../api/core", async (original) => ({ ...(await original<typeof import("../api/core")>()), ...api }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: api.open }));

const empty: PageInfo = { watermark: null, numbers: null, headerFooter: null, foreignRemoval: false };
const style = { font: "segoeUi", sizePt: 64, color: [103, 112, 132] } as const;
const existing: PageInfo = {
  ...empty,
  watermark: {
    content: { kind: "text", text: "Örnek", style: { ...style, color: [...style.color] }, opacity: .25, angleDeg: -45 },
    anchor: { kind: "diagonal" }, placement: "front", scope: { kind: "all" }, keep: "removable",
  },
  numbers: {
    format: { kind: "plain" }, slot: "bottomCenter", start: 1,
    style: { font: "segoeUi", sizePt: 10, color: [13, 27, 42] }, scope: { kind: "all" }, keep: "removable",
  },
};
const doc: DocInfo = {
  docId: 7, fileName: "a.pdf", pageCount: 12, pageUids: [5, 9, 2, 3, 0, 1, 4, 6, 7, 8, 10, 11],
  pages: [], keys: [], renderKeys: [], resume: null, signed: false,
  canUndo: true, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0,
  encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true },
};
const tick = (ms = 0) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const click = (name: string, role = "button") => fireEvent.click(screen.getByRole(role, { name }));
const tab = (name: string) => click(name, "tab");
const radio = (name: string) => click(name, "radio");
const input = (name: string, value: string) => fireEvent.change(screen.getByRole("textbox", { name }), { target: { value } });
const apply = () => screen.queryByRole("button", { name: "Uygula" });

async function panel(info = empty) {
  api.getPageInfo.mockResolvedValue(info);
  const props = {
    doc, onRendered: vi.fn(), onApplied: vi.fn(), onDirty: vi.fn(),
    onError: vi.fn(), onClose: vi.fn(),
  };
  const view = render(<PageInfoPanel {...props} />);
  await tick();
  return { ...view, ...props };
}
beforeEach(() => {
  vi.useFakeTimers();
  setLang("tr");
  vi.resetAllMocks();
  api.previewPageInfo.mockResolvedValue(doc);
  api.setPageInfo.mockResolvedValue(doc);
  api.clearPageInfoPreview.mockResolvedValue(doc);
});
afterEach(() => vi.useRealTimers());

it("panel_tabs_keep_own_scope_and_keep", async () => {
  await panel();
  radio("Aralık"); input("Sayfa aralıkları", "1-3"); radio("Sayfaya işle");
  tab("Sayfa numarası");
  expect(screen.queryByRole("radio", { name: "Tümü" })).toBeChecked();
  expect(screen.getByRole("radio", { name: "Kaldırılabilir" })).toBeChecked();
  radio("Aralık"); input("Sayfa aralıkları", "2-10");
  tab("Filigran");
  expect(screen.getByRole("textbox", { name: "Sayfa aralıkları" })).toHaveValue("1-3");
  expect(screen.getByRole("radio", { name: "Sayfaya işle" })).toBeChecked();
  tab("Sayfa numarası");
  expect(screen.getByRole("textbox", { name: "Sayfa aralıkları" })).toHaveValue("2-10");
});

it("baked_shows_warning", async () => {
  await panel();
  expect(screen.queryByText(/sonradan kaldırılamaz/)).toBeNull();
  radio("Sayfaya işle");
  expect(screen.queryByText("Sayfaya işlenen filigran sonradan kaldırılamaz.")).toBeInTheDocument();
});

it("range_parse_like_split", async () => {
  await panel();
  input("Metin", "Gizli"); radio("Aralık"); input("Sayfa aralıkları", "1-3,2");
  expect(apply()).toBeDisabled();
  expect(screen.getByRole("alert")).toHaveTextContent("2");
  input("Sayfa aralıkları", "1–3, 5, 11-,");
  await tick(150);
  expect(api.previewPageInfo.mock.lastCall?.[1].watermark?.scope).toEqual({ kind: "pages", pages: [5, 9, 2, 0, 10, 11] });
  click("Uygula"); await tick();
  expect(api.setPageInfo.mock.lastCall?.[1].watermark?.scope).toEqual({ kind: "pages", pages: [5, 9, 2, 0, 10, 11] });
});

it("empty_range_uses_a_neutral_hint", async () => {
  await panel();
  radio("Aralık");
  const range = screen.getByRole("textbox", { name: "Sayfa aralıkları" });
  expect(range).not.toHaveAttribute("aria-invalid", "true");
  expect(screen.queryByRole("alert")).toBeNull();
  expect(document.querySelector(".pi-range-error .bs-hint")).toBeVisible();
  input("Sayfa aralıkları", "0");
  expect(range).toHaveAttribute("aria-invalid", "true");
  expect(screen.getByRole("alert")).toBeVisible();
});

it("range_after_reorder_maps_uids", async () => {
  const saved: PageInfo = { ...empty, watermark: { ...existing.watermark!, scope: { kind: "pages", pages: [9, 99, 5] } } };
  const p = await panel(saved);
  expect(screen.getByText("1-2")).toBeInTheDocument();
  click("Değiştir");
  const reordered = { ...doc, pageUids: [2, 5, 9, ...doc.pageUids!.slice(3)] };
  api.setPageInfo.mockResolvedValue(reordered);
  p.rerender(<PageInfoPanel {...p} doc={reordered} />);
  await tick();
  expect(screen.getByRole("textbox", { name: "Sayfa aralıkları" })).toHaveValue("2-3");
  expect(apply()).toBeDisabled();
  input("Sayfa aralıkları", "1-2");
  expect(screen.getByRole("textbox", { name: "Sayfa aralıkları" })).toHaveValue("1-2");
  click("Uygula"); await tick();
  expect(api.setPageInfo.mock.lastCall?.[1].watermark?.scope).toEqual({ kind: "pages", pages: [2, 5] });
});

it("range_without_page_uids_is_not_sent", async () => {
  const p = await panel();
  p.rerender(<PageInfoPanel {...p} doc={{ ...doc, pageUids: undefined }} />);
  await tick();
  input("Metin", "Gizli"); radio("Aralık");
  input("Sayfa aralıkları", "1");
  await tick(150);
  expect(apply()).toBeDisabled();
  expect(api.previewPageInfo).not.toHaveBeenCalled();
});

it("apply_pushes_history_cancel_restores", async () => {
  const p = await panel();
  expect(apply()).toBeDisabled();
  input("Metin", "Önizleme");
  await tick(150);
  click("Vazgeç");
  expect(api.clearPageInfoPreview).toHaveBeenCalledTimes(1);
  expect(api.setPageInfo).not.toHaveBeenCalled();
  input("Metin", "Uygulanan");
  await tick(150);
  click("Uygula");
  await tick();
  expect(api.setPageInfo).toHaveBeenCalledTimes(1);
  expect(api.setPageInfo.mock.lastCall![2]).toBeGreaterThan(api.previewPageInfo.mock.lastCall![2]);
  expect(api.setPageInfo.mock.lastCall?.[1].watermark?.content).toMatchObject({ text: "Uygulanan" });
  expect(p.onApplied).toHaveBeenCalledWith(doc);
});

it("image_pick_path_reaches_preview", async () => {
  const path = "C:/Belgeler/logo.png";
  api.open.mockResolvedValue(path);
  api.imagePreview.mockResolvedValue("cG5n");
  api.addImage.mockResolvedValue({ imageId: 42, widthPt: 50, heightPt: 20 });
  await panel();
  radio("Görsel"); click("Dosya seç");
  await tick(); await tick(150);
  expect(api.imagePreview).toHaveBeenCalledWith(path);
  expect(api.addImage).toHaveBeenCalledWith(doc.docId, path);
  expect(screen.getByText("logo.png")).toBeInTheDocument();
  expect(api.previewPageInfo.mock.lastCall?.[1].watermark?.content).toMatchObject({ kind: "image", image: 42 });
});

it.each(["×", "Escape"])("close clears the preview (%s)", async (method) => {
  const p = await panel();
  input("Metin", "Önizleme"); await tick(150);
  if (method === "×") click("Kapat");
  else fireEvent.keyDown(window, { key: "Escape" });
  expect(api.clearPageInfoPreview).toHaveBeenCalledWith(doc.docId, expect.any(Number));
  expect(api.clearPageInfoPreview.mock.lastCall![1]).toBeGreaterThan(api.previewPageInfo.mock.lastCall![2]);
  expect(p.onClose).toHaveBeenCalledOnce();
  p.unmount();
  expect(api.clearPageInfoPreview).toHaveBeenCalledOnce();
  await tick();
});

it.each([false, true])("remove_active_vs_remove_all (all=%s)", async (all) => {
  await panel(existing);
  expect(screen.queryByRole("button", { name: "Kaldır" })).toBeEnabled();
  click(all ? "Tümünü kaldır" : "Kaldır");
  await tick();
  expect(api.setPageInfo).toHaveBeenCalledTimes(1);
  expect(api.setPageInfo.mock.lastCall?.[1]).toEqual({ ...empty, numbers: all ? null : existing.numbers });
  expect(screen.getByRole("textbox", { name: "Metin" })).toHaveValue("");
});

it("groups both watermark removal actions under the quiet heading", async () => {
  await panel(existing);
  const group = screen.getByRole("heading", { name: "Diğer işlemler" }).parentElement!;
  expect(group).toContainElement(screen.getByRole("button", { name: "Tümünü kaldır" }));
  expect(group).toContainElement(screen.getByRole("button", { name: "Başka programın filigranını kaldırmayı dene" }));
});

it("foreign_not_found_notice", async () => {
  const p = await panel(existing);
  api.setPageInfo.mockRejectedValueOnce(new CoreError("foreign_watermark_not_found"));
  expect(screen.queryByRole("button", { name: /Başka programın/ })).toBeEnabled();
  click("Başka programın filigranını kaldırmayı dene");
  await tick();
  expect(p.onError).toHaveBeenCalledWith("Bu filigran kaldırılamadı; başka bir programla eklenmiş olabilir.");
});

it("foreign_action_on_empty_form", async () => {
  await panel();
  expect(screen.queryByText("Her zaman başarılı olmayabilir; belge değişmeden kalır.")).toBeNull();
  expect(screen.queryByRole("button", { name: /Başka programın/ })).toBeEnabled();
  click("Başka programın filigranını kaldırmayı dene");
  await tick();
  expect(api.setPageInfo.mock.lastCall?.[1]).toEqual({ ...empty, foreignRemoval: true });
  expect(screen.queryByRole("button", { name: /Başka programın/ })).toBeNull();
});

it("existing_page_info_loaded_on_open", async () => {
  await panel(existing);
  expect(api.getPageInfo).toHaveBeenCalledWith(doc.docId);
  expect(screen.getByText("Bu belgede bu programın eklediği bir filigran var.")).toBeInTheDocument();
  expect(screen.getByText("-45°, çapraz")).toBeInTheDocument();
  expect(screen.getByText("Her zaman başarılı olmayabilir; belge değişmeden kalır.")).toBeInTheDocument();
  click("Değiştir");
  expect(screen.getByRole("textbox", { name: "Metin" })).toHaveValue("Örnek");
});

it("tokens_roundtrip_plain_text", async () => {
  const saved: PageInfo = {
    ...empty, headerFooter: {
      cells: ["{page} [Rapor] metin", "", "", "", "", ""],
      date: "", style: existing.numbers!.style, scope: { kind: "all" }, keep: "removable",
    },
  };
  vi.setSystemTime(new Date(2026, 11, 2, 10));
  await panel(saved);
  tab("Üst/alt bilgi"); click("Değiştir");
  const box = screen.queryByDisplayValue("[Sayfa no] [Rapor] metin") as HTMLInputElement;
  expect(box).toBeInTheDocument();
  fireEvent.focus(box); box.setSelectionRange(10, 10); click("+ Toplam sayfa");
  expect(box).toHaveValue("[Sayfa no][Toplam sayfa] [Rapor] metin");
  click("+ Tarih");
  vi.setSystemTime(new Date(2026, 11, 3, 10));
  click("Uygula"); await tick();
  expect(api.setPageInfo.mock.lastCall?.[1].headerFooter).toMatchObject({
    cells: ["{page}{total}{date} [Rapor] metin", "", "", "", "", ""], date: "02.12.2026",
  });
});

it("tokens_survive_language_switch", async () => {
  const p = await panel();
  tab("Üst/alt bilgi"); click("+ Sayfa no");
  setLang("en");
  p.rerender(<PageInfoPanel {...p} />);
  expect(screen.getByRole("textbox", { name: "Header left" })).toHaveValue("[Page no]");
  fireEvent.change(screen.getByRole("textbox", { name: "Header left" }), { target: { value: "[Sayfa no] / [Total pages]" } });
  click("Apply"); await tick();
  expect(api.setPageInfo.mock.lastCall?.[1].headerFooter?.cells[0]).toBe("{page} / {total}");
});

it("unapplied_changes_survive_save", async () => {
  const p = await panel(existing);
  click("Değiştir"); input("Metin", "Taslak");
  await tick(150);
  api.getPageInfo.mockResolvedValue(structuredClone(existing));
  const text = screen.getByRole("textbox", { name: "Metin" });
  act(() => text.focus());
  p.rerender(<PageInfoPanel {...p} doc={{ ...doc }} />);
  expect(text).toBeEnabled();
  expect(text).toHaveFocus();
  expect(apply()).toBeDisabled();
  expect(screen.getByRole("button", { name: "Başka programın filigranını kaldırmayı dene" })).toBeDisabled();
  await tick(150);
  expect(api.getPageInfo).toHaveBeenCalledTimes(2);
  expect(screen.getByRole("textbox", { name: "Metin" })).toHaveValue("Taslak");
  expect(apply()).toBeEnabled();
});

it("slot_exclusive_disabled", async () => {
  await panel({
    ...existing, headerFooter: {
      cells: ["Rapor", "", "", "", "", ""],
      date: "", style: existing.numbers!.style, scope: { kind: "all" }, keep: "removable",
    },
  });
  tab("Üst/alt bilgi");
  expect(screen.getByText("Bu belgede bu programın eklediği üst/alt bilgi var.")).toBeInTheDocument();
  click("Değiştir");
  expect(screen.queryByPlaceholderText("Sayfa no")).toBeDisabled();
  tab("Sayfa numarası");
  expect(screen.getByText("Bu belgede bu programın eklediği sayfa numarası var.")).toBeInTheDocument();
  click("Değiştir");
  expect(screen.getByRole("radio", { name: "Üst bilgi sol" })).toBeDisabled();
});

it("number_position_skips_occupied_slots", async () => {
  await panel({
    ...empty, headerFooter: {
      cells: ["Rapor", "", "", "", "Alt", ""], date: "", style: existing.numbers!.style,
      scope: { kind: "all" }, keep: "removable",
    },
  });
  tab("Sayfa numarası");
  const selected = screen.getByRole("radio", { name: "Üst bilgi orta" });
  expect(selected).toBeChecked();
  expect(selected).toHaveAttribute("tabindex", "0");
  fireEvent.keyDown(selected, { key: "ArrowLeft" });
  const last = screen.getByRole("radio", { name: "Alt bilgi sağ" });
  expect(last).toBeChecked();
  expect(last).toHaveFocus();
});

it("diagonal_is_the_only_pressed_position_and_font_has_a_popup", async () => {
  await panel();
  expect(screen.getByRole("textbox", { name: "Metin" })).toHaveAttribute("maxlength", "500");
  expect(screen.getByRole("button", { name: "Çapraz" })).toHaveAttribute("aria-pressed", "true");
  expect(screen.getByRole("button", { name: "Orta" })).toHaveAttribute("aria-pressed", "false");
  click("Yazı tipi: Segoe UI");
  const list = screen.getByRole("listbox", { name: "Yazı tipi" });
  expect(list.closest(".pi-body")).toBeNull();
  const option = screen.getByRole("option", { name: "Arial" });
  fireEvent.pointerDown(option);
  fireEvent.click(option);
  expect(screen.getByRole("button", { name: "Yazı tipi: Arial" })).toBeInTheDocument();
});

it("escape_in_font_list_only_closes_the_list", async () => {
  const p = await panel();
  const trigger = screen.getByRole("button", { name: "Yazı tipi: Segoe UI" });
  trigger.focus();
  fireEvent.click(trigger);
  const option = screen.getByRole("option", { name: "Segoe UI" });
  expect(option).toHaveFocus();
  fireEvent.keyDown(option, { key: "Escape" });
  expect(screen.queryByRole("listbox")).toBeNull();
  expect(p.onClose).not.toHaveBeenCalled();
  expect(trigger).toHaveFocus();
  fireEvent.keyDown(trigger, { key: "Escape" });
  expect(p.onClose).toHaveBeenCalledTimes(1);
});

it("outside_click_closes_the_font_list", async () => {
  const p = await panel();
  click("Yazı tipi: Segoe UI");
  const text = screen.getByRole("textbox", { name: "Metin" });
  fireEvent.pointerDown(text);
  fireEvent.click(text);
  expect(screen.queryByRole("listbox")).toBeNull();
  expect(screen.getByRole("button", { name: "Yazı tipi: Segoe UI" })).toHaveAttribute("aria-expanded", "false");
  expect(p.onClose).not.toHaveBeenCalled();
});

it("preview_debounced_and_late_ignored", async () => {
  const p = await panel();
  let resolve!: (value: DocInfo) => void;
  api.previewPageInfo.mockImplementationOnce(() => new Promise((r) => { resolve = r; }));
  expect(apply()).toBeDisabled();
  input("Metin", "Eski");
  await tick(149);
  expect(api.previewPageInfo).not.toHaveBeenCalled();
  await tick(1);
  input("Metin", "Yeni"); await tick(150);
  const calls = api.previewPageInfo.mock.calls;
  expect(calls[1][2]).toBeGreaterThan(calls[0][2]);
  expect(p.onRendered).toHaveBeenLastCalledWith(doc);
  await act(async () => { resolve({ ...doc, renderKeys: ["eski"] }); });
  expect(p.onRendered).toHaveBeenLastCalledWith(doc);
});

it("identical_apply_disabled", async () => {
  await panel(existing);
  expect(apply()).toBeDisabled();
  click("Değiştir");
  expect(apply()).toBeDisabled();
  input("Metin", "Farklı"); expect(apply()).toBeEnabled();
  input("Metin", "Örnek"); expect(apply()).toBeDisabled();
});

it("undo_disabled_with_unapplied_changes", async () => {
  const p = await panel(existing);
  expect(apply()).toBeDisabled();
  click("Değiştir");
  input("Metin", "Farklı");
  expect(p.onDirty).toHaveBeenLastCalledWith(true);
  input("Metin", "Örnek");
  expect(p.onDirty).toHaveBeenLastCalledWith(false);
  api.getPageInfo.mockResolvedValue(empty);
  p.rerender(<PageInfoPanel doc={{ ...doc, canUndo: false }} onRendered={p.onRendered} onApplied={p.onApplied}
    onDirty={p.onDirty} onError={p.onError} onClose={p.onClose} />);
  await tick();
  expect(api.getPageInfo).toHaveBeenCalledTimes(2);
  expect(screen.getByRole("textbox", { name: "Metin" })).toHaveValue("");
});
