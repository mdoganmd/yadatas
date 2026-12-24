import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { RecentDoc } from "../api/core";
import brandMark from "../assets/brand/yadatas-isaret.svg";
import { Home } from "./Home";

const rec: RecentDoc[] = [
  { path: "D:\\Belgeler\\Sözleşmeler\\sozlesme-taslagi.pdf", fileName: "sozlesme-taslagi.pdf", folder: "D:\\Belgeler\\Sözleşmeler", page: 12 },
  { path: "D:\\Belgeler\\Faturalar\\fatura-2026-03.pdf", fileName: "fatura-2026-03.pdf", folder: "D:\\Belgeler\\Faturalar", page: 3 },
  { path: "D:\\Belgeler\\Raporlar\\rapor.pdf", fileName: "rapor.pdf", folder: "D:\\Belgeler\\Raporlar", page: 27 },
  { path: "D:\\Belgeler\\Sözleşmeler\\kira-sozlesmesi-imzali.pdf", fileName: "kira-sozlesmesi-imzali.pdf", folder: "D:\\Belgeler\\Sözleşmeler", page: 1 },
  { path: "D:\\İndirilenler\\egitim-notlari.pdf", fileName: "egitim-notlari.pdf", folder: "D:\\İndirilenler", page: 8 },
];
const home = (over: { recent: RecentDoc[] | null }) => {
  const p = { onPick: vi.fn(), onMerge: vi.fn(), onSplit: vi.fn(), onConvert: vi.fn(), onScan: vi.fn(), onCompress: vi.fn(), onNewMarkdown: vi.fn(), onOpenRecent: vi.fn(), onClearHistory: vi.fn(async () => {}), ...over };
  render(<Home {...p} />);
  return p;
};

describe("Home", () => {
  it("puts the brand above the tools and the recent list", () => {
    home({ recent: rec });
    const brand = screen.getByRole("heading", { level: 1, name: "Yadataş" }).parentElement!;
    expect(brand.querySelector("img")).toHaveAttribute("src", brandMark);
    expect(brand).toHaveTextContent(/^Yadataş$/);
    expect(brand.nextElementSibling).toContainElement(screen.getByRole("button", { name: "Dosya seç" }));
    expect(brand.nextElementSibling!.nextElementSibling).toContainElement(screen.getByRole("heading", { name: "Son belgeler" }));
  });
  it("lists recent documents with folder, last page and a doc icon", () => {
    home({ recent: rec });
    const rows = screen.getAllByRole("button", { name: /sayfada kaldınız/ });
    expect(rows).toHaveLength(5);
    expect(rows[0]).toHaveTextContent("sozlesme-taslagi.pdf"); expect(rows[0].querySelector("small")).toHaveTextContent(/^Belgeler\\Sözleşmeler$/);
    expect(rows[0]).toHaveAttribute("title", "D:\\Belgeler\\Sözleşmeler\\sozlesme-taslagi.pdf");
    expect(rows[0]).toHaveTextContent("12. sayfada kaldınız"); expect(rows[0].querySelector("svg")).not.toBeNull();
  });
  it("clicking a row opens that path", async () => {
    const p = home({ recent: rec }); await userEvent.click(screen.getByText("sozlesme-taslagi.pdf"));
    expect(p.onOpenRecent).toHaveBeenCalledWith("D:\\Belgeler\\Sözleşmeler\\sozlesme-taslagi.pdf");
  });
  it("shows the six tools in reading order and wires each one", async () => {
    const p = home({ recent: rec });
    const tools = [["Birleştir", p.onMerge], ["Böl", p.onSplit], ["Sıkıştır", p.onCompress], ["Dönüştür", p.onConvert], ["Tara", p.onScan], ["Yeni Markdown", p.onNewMarkdown]] as const;
    const buttons = within(screen.getByRole("group")).getAllByRole("button");
    expect(buttons.map((b) => b.textContent)).toEqual(tools.map(([name]) => name));
    for (const [i, [, fn]] of tools.entries()) {
      expect(buttons[i].querySelector("svg")).not.toBeNull();
      await userEvent.click(buttons[i]);
      expect(fn).toHaveBeenCalledTimes(1);
    }
  });
  it("history off hides the whole section", () => {
    home({ recent: null }); expect(screen.queryByText("Son belgeler")).toBeNull(); expect(screen.queryByText("Geçmişi temizle")).toBeNull();
  });
  it("empty history shows a quiet line and no clear button", () => {
    home({ recent: [] }); expect(screen.getByText("Henüz belge açılmadı.")).toBeInTheDocument(); expect(screen.queryByText("Geçmişi temizle")).toBeNull();
  });
  it("clear history asks inline before deleting", async () => {
    const p = home({ recent: rec });
    await userEvent.click(screen.getByRole("button", { name: "Geçmişi temizle" }));
    await userEvent.click(screen.getByRole("button", { name: "Vazgeç" })); expect(p.onClearHistory).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Geçmişi temizle" })); await userEvent.click(screen.getByRole("button", { name: "Sil" }));
    expect(p.onClearHistory).toHaveBeenCalledTimes(1);
  });
  it("drop card offers file choice", async () => {
    const p = home({ recent: rec });
    expect(screen.getByText("PDF, UDF ya da Markdown dosyasını buraya sürükleyin ya da seçin")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Dosya seç" })); expect(p.onPick).toHaveBeenCalled();
  });
  it("no coming-soon text", () => {
    home({ recent: rec });
    expect(screen.queryByText(/yakında/i)).toBeNull();
  });
});
