import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { DraftView } from "../api/core";
import { setLang } from "../i18n";
import { RedactToolbar } from "./RedactToolbar";
import { initialRedactState } from "./redact";

function setup(overrides: Partial<Pick<React.ComponentProps<typeof RedactToolbar>, "s" | "drafts" | "redacted" | "saving" | "selectedDraft">> = {}) {
  const props = {
    s: initialRedactState, drafts: 0, redacted: 0, saving: false,
    onChange: vi.fn(), onRecolor: vi.fn(), onRecolorAll: vi.fn(), onErase: vi.fn(), onApply: vi.fn(), onClose: vi.fn(),
    ...overrides,
  };
  const view = render(<RedactToolbar {...props} />);
  return { ...props, update: (changes: typeof overrides) => view.rerender(<RedactToolbar {...props} {...changes} />) };
}

const button = (name: string) => screen.getByRole("button", { name });

beforeEach(() => setLang("tr"));

describe("redaction toolbar", () => {
  it("toolbar matches mockup order and tips", () => {
    setup();
    const toolbar = screen.getByRole("toolbar", { name: "Kalıcı sil araçları" });
    expect([...toolbar.querySelectorAll("button, .ann-vsep")].map((el) =>
      el.matches(".ann-vsep") ? "|" : [el.getAttribute("aria-label") ?? el.textContent, el.getAttribute("title")],
    )).toEqual([
      ["Alan", "Alan (dikdörtgen taslak çiz)"],
      ["Metin seç", "Metin seç (metin seçerek taslak ekle)"],
      ["Ara", "Belgede ara"],
      "|",
      ["Beyaz dolgu", "Beyaz dolgu"],
      ["Siyah dolgu", "Siyah dolgu"],
      ["Yalnız metin", "Görsel ve arka plan kalır, yalnız metin silinir. Metin olan filigranlar da silinir."],
      "|",
      ["Sil", "İşaretli yerleri sil"],
      ["Uygula", "Dosyaya yazılacak silme yok"],
      "|",
      ["Kapat (Esc)", "Kapat (Esc)"],
    ]);
    expect(button("Alan")).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("radio", { name: "Beyaz dolgu" })).toHaveAttribute("aria-checked", "true");
  });

  it("erase disabled without drafts", () => {
    const { onErase, update } = setup({ redacted: 2 });
    expect(button("Sil")).toBeDisabled();
    fireEvent.click(button("Sil"));
    expect(onErase).not.toHaveBeenCalled();
    update({ drafts: 1 });
    fireEvent.click(button("Sil"));
    expect(onErase).toHaveBeenCalledOnce();
  });

  it("apply enabled with drafts only, disabled with neither drafts nor redacted", () => {
    const { onApply, update } = setup();
    expect(button("Uygula")).toBeDisabled();
    fireEvent.click(button("Uygula"));
    expect(onApply).not.toHaveBeenCalled();
    update({ drafts: 1 });
    expect(button("Uygula · 1")).toBeEnabled();
    fireEvent.click(button("Uygula · 1"));
    expect(onApply).toHaveBeenCalledOnce();
    update({ redacted: 2 });
    expect(button("Uygula · 2")).toBeEnabled();
  });

  it("apply count is redacted plus drafts", () => {
    setup({ drafts: 3, redacted: 2 });
    expect(button("Uygula · 5")).toBeEnabled();
  });

  it("apply shows count", () => {
    setup({ redacted: 4 });
    expect(button("Uygula · 4")).toHaveTextContent("Uygula · 4");
    expect(button("Uygula · 4")).toHaveAttribute("title", "Silmeleri dosyaya kalıcı olarak kaydet");
  });

  it("recolours all unselected drafts even when the chosen colour matches the toolbar", () => {
    const { onChange, onRecolor, onRecolorAll } = setup({ drafts: 2 });
    fireEvent.click(screen.getByRole("radio", { name: "Siyah dolgu" }));
    fireEvent.click(screen.getByRole("radio", { name: "Beyaz dolgu" }));
    expect(onRecolorAll.mock.calls).toEqual([["black"], ["white"]]);
    expect(onChange).not.toHaveBeenCalled();
    expect(onRecolor).not.toHaveBeenCalled();
  });

  it("fill dot recolours selected draft or sets new draft colour", () => {
    const { onChange, onRecolor, onRecolorAll, update } = setup();
    const black = screen.getByRole("radio", { name: "Siyah dolgu" });
    fireEvent.click(black);
    expect(onChange).toHaveBeenCalledWith({ fill: "black" });
    expect(onRecolor).not.toHaveBeenCalled();
    expect(onRecolorAll).not.toHaveBeenCalled();

    const selectedDraft: DraftView = { page: 1, id: 7, rect: { x: 20, y: 30, w: 40, h: 50 }, fill: "black" };
    onChange.mockClear();
    update({ selectedDraft });
    expect(black).toHaveAttribute("aria-checked", "true");
    fireEvent.click(screen.getByRole("radio", { name: "Beyaz dolgu" }));
    expect(onRecolor).toHaveBeenCalledWith({ update: { ...selectedDraft, fill: "white" } });
    expect(onChange).not.toHaveBeenCalled();
    expect(onRecolorAll).not.toHaveBeenCalled();
  });

  it("text-only fill sets the next draft fill, recolours a selection or converts all drafts", () => {
    const { onChange, onRecolor, onRecolorAll, update } = setup();
    const textOnly = screen.getByRole("radio", { name: "Yalnız metin" });
    fireEvent.click(textOnly);
    expect(onChange).toHaveBeenCalledExactlyOnceWith({ fill: "textOnly" });
    expect(onRecolorAll).not.toHaveBeenCalled();
    expect(onRecolor).not.toHaveBeenCalled();

    const selectedDraft: DraftView = { page: 1, id: 7, rect: { x: 20, y: 30, w: 40, h: 50 }, fill: "black" };
    update({ drafts: 2, selectedDraft });
    fireEvent.click(textOnly);
    expect(onRecolor).toHaveBeenCalledExactlyOnceWith({ update: { ...selectedDraft, fill: "textOnly" } });
    expect(onRecolorAll).not.toHaveBeenCalled();

    update({ drafts: 2, s: { ...initialRedactState, fill: "textOnly" } });
    expect(textOnly).toBeChecked();
    fireEvent.click(textOnly);
    expect(onRecolorAll).toHaveBeenCalledExactlyOnceWith("textOnly");
    expect(onChange).toHaveBeenCalledOnce();
  });
});
