import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_SETTINGS } from "../api/core";
import brandMark from "../assets/brand/yadatas-isaret.svg";
import { setLang } from "../i18n";
const dialogOpen = vi.fn();
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: (...a: unknown[]) => dialogOpen(...a) }));
const updateCheckNow = vi.fn();
const openSourceCode = vi.fn(), openLicense = vi.fn();
const listSignatures = vi.fn(), deleteSignature = vi.fn(), renameSignature = vi.fn();
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  listSignatures: () => listSignatures(),
  updateCheckNow: () => updateCheckNow(),
  openSourceCode: () => openSourceCode(),
  openLicense: () => openLicense(),
  deleteSignature: (...a: unknown[]) => deleteSignature(...a),
  renameSignature: (...a: unknown[]) => renameSignature(...a),
}));
import { SettingsPanel } from "./SettingsPanel";

beforeEach(() => { setLang("tr"); dialogOpen.mockReset(); listSignatures.mockReset().mockResolvedValue([]); deleteSignature.mockReset().mockResolvedValue(undefined); renameSignature.mockReset().mockResolvedValue(undefined); });
const panel = (over: Partial<Parameters<typeof SettingsPanel>[0]> = {}) => {
  const p = { settings: DEFAULT_SETTINGS, onChange: vi.fn(), onClearHistory: vi.fn(async () => {}), onClose: vi.fn(), version: "0.1.0", showLinks: false, ...over };
  render(<SettingsPanel {...p} />);
  return p;
};

describe("SettingsPanel", () => {
  it("update switch writes consent; Check now reports every outcome", async () => {
    const p = panel();
    const sw = screen.getByRole("switch", { name: "Yeni sürümleri denetle" });
    expect(sw).toHaveAttribute("aria-checked", "false");
    await userEvent.click(sw);
    expect(p.onChange).toHaveBeenCalledWith({ updateConsent: true });
    for (const [result, text] of [[{ result: "current" }, "Güncel sürümdesiniz."], [{ result: "available", version: "1.1.0" }, "Yeni sürüm var: 1.1.0"], [{ result: "unreachable" }, "Bağlanılamadı."]] as const) {
      updateCheckNow.mockResolvedValueOnce(result);
      await userEvent.click(screen.getByRole("button", { name: "Şimdi denetle" }));
      expect(screen.getByText(text)).toBeInTheDocument();
    }
  });
  it.each([
    ["tr", "Taranmış belgeleri arka planda oku", "Metin seçilebilir ve aranabilir olur; dosya değişmez.", "OCR dili", "Türkçe", "İngilizce"],
    ["en", "Read scanned documents in the background", "Text becomes selectable and searchable; the file is not changed.", "OCR language", "Turkish", "English"],
  ] as const)("document group has the OCR switch and language choice and sends their patches (%s)", async (lang, label, hint, choice, turkish, english) => {
    setLang(lang);
    const p = panel();
    const sw = screen.getByRole("switch", { name: label });
    expect(sw).toHaveAttribute("aria-checked", "true");
    expect(sw).toHaveAccessibleDescription(hint);
    await userEvent.click(sw);
    expect(p.onChange).toHaveBeenLastCalledWith({ ocrBackground: false });
    const group = within(screen.getByRole("radiogroup", { name: choice }));
    expect(group.getByRole("radio", { name: turkish })).toHaveAttribute("aria-checked", "true");
    await userEvent.click(group.getByRole("radio", { name: english }));
    expect(p.onChange).toHaveBeenLastCalledWith({ ocrLang: "en" });
  });
  it("Check now shows the own version first, keeps it while busy and replaces it with the announced result", async () => {
    let done!: (r: unknown) => void, fail!: (e: unknown) => void;
    updateCheckNow.mockReset()
      .mockReturnValueOnce(new Promise((r) => { done = r; }))
      .mockReturnValueOnce(new Promise((_, r) => { fail = r; }));
    panel({ version: "1.0.7" });
    const button = screen.getByRole("button", { name: "Şimdi denetle" });
    const row = button.parentElement!;
    const status = within(row).getByRole("status");
    expect(row.lastElementChild).toBe(button);
    expect(row).toHaveTextContent("Sizdeki sürüm: 1.0.7");
    expect(status).toBeEmptyDOMElement(); // açılışta bildirilecek bir şey yok
    await userEvent.click(button);
    expect(button).toHaveAttribute("aria-disabled", "true");
    expect(row).toHaveTextContent("Sizdeki sürüm: 1.0.7");
    await userEvent.click(button);
    expect(updateCheckNow).toHaveBeenCalledTimes(1);
    await act(async () => done({ result: "current" }));
    expect(status).toHaveTextContent("Güncel sürümdesiniz.");
    expect(row).not.toHaveTextContent("Sizdeki sürüm");
    await userEvent.click(button);
    await act(async () => fail(new Error("x")));
    expect(status).toHaveTextContent("Bağlanılamadı.");
  });
  it("shows automatic recovery even when external links are hidden", async () => {
    const p = panel();
    expect(screen.getAllByRole("heading", { level: 3 }).map((h) => h.textContent)).toEqual(["Görünüm", "Kitap modu", "Gizlilik", "Saklanan imzalar", "Çıktı", "Belge", "Hakkında"]);
    expect(screen.queryByText("Dış bağlantıları tarayıcıda aç")).toBeNull();
    const toggle = screen.getByRole("switch", { name: "Otomatik kurtarma" });
    expect(toggle).toHaveAccessibleDescription("Açıkken kaydedilmemiş değişiklikler bu bilgisayarda saklanır. Kapatınca kurtarma kopyaları silinir.");
    expect(toggle).toHaveAttribute("aria-checked", "false");
    await userEvent.click(toggle);
    expect(p.onChange).toHaveBeenCalledWith({ autoRecovery: true });
  });
  it("book mode section writes bookCoverAlone and bookGap", async () => {
    const p = panel();
    const sw = screen.getByRole("switch", { name: "Kapak ayrı" });
    expect(sw).toHaveAttribute("aria-checked", "true");
    await userEvent.click(sw);
    expect(p.onChange).toHaveBeenCalledWith({ bookCoverAlone: false });
    const g = screen.getByRole("radiogroup", { name: "Sayfa arası" });
    expect(within(g).getByRole("radio", { name: "Bitişik" })).toHaveAttribute("aria-checked", "true");
    await userEvent.click(within(g).getByRole("radio", { name: "Boşluklu" }));
    expect(p.onChange).toHaveBeenCalledWith({ bookGap: "gap" });
  });
  it("theme defaults to Sistem and changes apply immediately", async () => {
    const p = panel(); const g = screen.getByRole("radiogroup", { name: "Tema" });
    expect(within(g).getByRole("radio", { name: "Sistem" })).toHaveAttribute("aria-checked", "true");
    await userEvent.click(within(g).getByRole("radio", { name: "Koyu" }));
    expect(p.onChange).toHaveBeenCalledWith({ theme: "dark" });
  });
  it.each([
    ["tr", "Açık tema zemini", "Sıcak kırık beyaz", "Serin gri-mavi"],
    ["en", "Light theme surface", "Warm off-white", "Cool grey-blue"],
  ] as const)("shows two named surface swatches and defaults to C (%s)", async (lang, label, warm, cool) => {
    setLang(lang);
    const p = panel();
    const group = within(screen.getByRole("radiogroup", { name: label }));
    const a = group.getByRole("radio", { name: warm });
    const c = group.getByRole("radio", { name: cool });
    expect(group.getAllByRole("radio")).toEqual([a, c]);
    for (const [button, name] of [[a, warm], [c, cool]] as const) {
      expect(button).toHaveAttribute("title", name);
      expect(button).toHaveTextContent(/^$/);
      expect(button).toHaveAttribute("data-surface-swatch");
      expect(button.firstElementChild).toHaveAttribute("aria-hidden", "true");
    }
    expect(c).toHaveAttribute("aria-checked", "true");
    await userEvent.click(a);
    expect(p.onChange).toHaveBeenCalledWith({ lightSurface: "a" });
  });
  it.each([
    ["tr", "Pencere zemini", "Opak"],
    ["en", "Window backdrop", "Opaque"],
  ] as const)("shows the backdrop options and reports a new choice (%s)", async (lang, label, opaque) => {
    setLang(lang);
    const p = panel();
    const radios = within(screen.getByRole("radiogroup", { name: label })).getAllByRole("radio");
    expect(radios.map((radio) => radio.textContent)).toEqual([opaque, "Acrylic"]);
    expect(radios[0]).toHaveAttribute("aria-checked", "true");
    await userEvent.click(radios[1]);
    expect(p.onChange).toHaveBeenCalledWith({ backdrop: "acrylic" });
  });
  it("radio groups use a roving tabindex and arrow keys change the choice", async () => {
    const user = userEvent.setup(); const p = panel(); const g = screen.getByRole("radiogroup", { name: "Tema" });
    const r = within(g).getAllByRole("radio");
    expect(r.map((x) => x.tabIndex)).toEqual([0, -1, -1]);
    r[0].focus();
    await user.keyboard("{ArrowRight}");
    expect(p.onChange).toHaveBeenLastCalledWith({ theme: "light" }); expect(r[1]).toHaveFocus();
    await user.keyboard("{ArrowLeft}{ArrowLeft}");
    expect(p.onChange).toHaveBeenLastCalledWith({ theme: "dark" }); expect(r[2]).toHaveFocus();
  });
  it("language and history switches call onChange", async () => {
    const p = panel();
    await userEvent.click(screen.getByRole("radio", { name: "English" }));
    expect(p.onChange).toHaveBeenLastCalledWith({ lang: "en" });
    const sw = screen.getByRole("switch", { name: "Son belgeleri hatırla" }); expect(sw).toHaveAttribute("aria-checked", "true");
    await userEvent.click(sw); expect(p.onChange).toHaveBeenLastCalledWith({ rememberHistory: false });
  });
  it("clear history asks inline, can be cancelled, then confirms", async () => {
    const p = panel();
    await userEvent.click(screen.getByRole("button", { name: "Temizle" }));
    expect(screen.getByText("Son belgeler silinsin mi?")).toBeInTheDocument(); expect(screen.queryByRole("dialog")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Vazgeç" })); expect(p.onClearHistory).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Temizle" })); await userEvent.click(screen.getByRole("button", { name: "Sil" }));
    expect(p.onClearHistory).toHaveBeenCalledTimes(1); expect(await screen.findByText("Temizlendi")).toBeInTheDocument();
  });
  it("a failed clear returns to the first state", async () => {
    panel({ onClearHistory: vi.fn(async () => { throw new Error("x"); }) });
    await userEvent.click(screen.getByRole("button", { name: "Temizle" })); await userEvent.click(screen.getByRole("button", { name: "Sil" }));
    expect(await screen.findByRole("button", { name: "Temizle" })).toBeInTheDocument(); expect(screen.queryByText("Temizlendi")).toBeNull();
  });
  it.each([
    ["tr", "Hakkında", "Sürüm 1.2.3 · AGPL-3.0", "İzin verirseniz yalnız yeni sürüm olup olmadığına bakar ve siz isterseniz indirir; belgeleriniz hiçbir yere gönderilmez."],
    ["en", "About", "Version 1.2.3 · AGPL-3.0", "If you allow it, it only checks whether there is a new version and downloads it if you choose; your documents are never sent anywhere."],
  ] as const)("shows the brand and version details in About (%s)", async (lang, heading, version, privacy) => {
    setLang(lang);
    await act(async () => { panel({ version: "1.2.3" }); });
    const about = within(screen.getByRole("heading", { name: heading }).parentElement!);
    expect(about.getByText("Yadataş")).toBeInTheDocument();
    expect(about.getByText(version)).toBeInTheDocument();
    expect(about.getByText(privacy)).toBeInTheDocument();
    expect(about.getByAltText("")).toHaveAttribute("src", brandMark);
  });
  it.each([
    ["tr", "© 2026 mdoganmd. Özgür yazılımdır: AGPL-3.0 koşullarıyla kopyalayabilir, değiştirebilir ve dağıtabilirsiniz. Garanti verilmez.", "Kaynak kodu", "Lisans metni"],
    ["en", "© 2026 mdoganmd. Free software: you may copy, change and share it under the AGPL-3.0. No warranty.", "Source code", "License text"],
  ] as const)("About shows the licence notice and opens source and licence, reporting failures (%s)", async (lang, notice, source, licence) => {
    setLang(lang);
    openSourceCode.mockReset().mockResolvedValue(undefined);
    openLicense.mockReset().mockResolvedValue(undefined);
    const onError = vi.fn();
    panel({ onError });
    expect(screen.getByText(notice)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: source }));
    expect(openSourceCode).toHaveBeenCalledTimes(1);
    expect(openLicense).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: licence }));
    expect(openLicense).toHaveBeenCalledTimes(1);
    expect(onError).not.toHaveBeenCalled();
    openLicense.mockRejectedValueOnce(new Error("x"));
    await userEvent.click(screen.getByRole("button", { name: licence }));
    expect(onError).toHaveBeenCalledTimes(1);
  });
  it("links setting appears when enabled", () => {
    panel({ showLinks: true });
    expect(screen.getByRole("switch", { name: "Dış bağlantıları tarayıcıda aç" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByText("Kapalıyken bağlantılara tıklamak hiçbir şey yapmaz.")).toBeInTheDocument();
  });
  it("closing the panel resets a pending clear confirmation", async () => {
    const p = { settings: DEFAULT_SETTINGS, onChange: vi.fn(), onClearHistory: vi.fn(async () => {}), onClose: vi.fn(), version: "0.1.0", showLinks: false };
    const { rerender } = render(<SettingsPanel {...p} open />);
    await userEvent.click(screen.getByRole("button", { name: "Temizle" }));
    expect(screen.getByText("Son belgeler silinsin mi?")).toBeInTheDocument();
    rerender(<SettingsPanel {...p} open={false} />); rerender(<SettingsPanel {...p} open />);
    expect(screen.queryByText("Son belgeler silinsin mi?")).toBeNull(); expect(screen.getByRole("button", { name: "Temizle" })).toBeInTheDocument();
  });
  it("output folder options and pick folder", async () => {
    const p = panel(); const g = screen.getByRole("radiogroup", { name: "Çıktı klasörü" });
    expect(within(g).getAllByRole("radio").map((r) => r.textContent)).toEqual(["Her seferinde sor", "Kaynak dosyanın klasörü", "Sabit klasör"]);
    expect(within(g).getByRole("radio", { name: "Her seferinde sor" })).toHaveAttribute("aria-checked", "true");
    expect(screen.queryByRole("button", { name: "Klasör seç" })).toBeNull(); // yol satırı yalnız Sabit klasör için
    await userEvent.click(within(g).getByRole("radio", { name: "Kaynak dosyanın klasörü" }));
    expect(p.onChange).toHaveBeenLastCalledWith({ outputMode: "source" });
  });
  it("fixed folder shows the path and the picker stores the chosen folder", async () => {
    const s = { ...DEFAULT_SETTINGS, outputMode: "fixed" as const, outputDir: "D:\\Çıktı" };
    const onChange = vi.fn(); const p = panel({ settings: s, onChange });
    expect(screen.getByText("D:\\Çıktı")).toBeInTheDocument();
    dialogOpen.mockResolvedValueOnce("E:\\Yeni");
    await userEvent.click(screen.getByRole("button", { name: "Klasör seç" }));
    expect(dialogOpen).toHaveBeenCalledWith({ directory: true, defaultPath: "D:\\Çıktı" });
    expect(p.onChange).toHaveBeenLastCalledWith({ outputDir: "E:\\Yeni" });
    dialogOpen.mockResolvedValueOnce(null); onChange.mockClear();
    await userEvent.click(screen.getByRole("button", { name: "Klasör seç" }));
    expect(p.onChange).not.toHaveBeenCalled(); // seçici kapatılırsa ayar değişmez
  });
  it("settings lists and deletes saved signatures", async () => {
    const day = Date.UTC(2026, 10, 18);
    listSignatures.mockResolvedValue([{ id: "1", created: day, pngBase64: "AA", name: null, defaultN: 1 }, { id: "2", created: day, pngBase64: null, broken: true, name: null, defaultN: 2 }]);
    panel();
    const list = await screen.findByRole("list", { name: "Saklanan imzalar" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(2); // bozuk kayıt da listelenir
    expect(screen.getByText("İmza açılamadı")).toBeInTheDocument();
    await userEvent.click(within(within(list).getAllByRole("listitem")[0]).getByRole("button", { name: "Sil" }));
    expect(screen.getByText("İmza silinsin mi?")).toBeInTheDocument();
    expect(deleteSignature).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Vazgeç" }));
    expect(screen.queryByText("İmza silinsin mi?")).toBeNull();
    await userEvent.click(within(within(list).getAllByRole("listitem")[0]).getByRole("button", { name: "Sil" }));
    const ask = screen.getByText("İmza silinsin mi?").parentElement!;
    await userEvent.click(within(ask).getByRole("button", { name: "Sil" }));
    expect(deleteSignature).toHaveBeenCalledWith("1");
    expect(await screen.findAllByRole("listitem")).toHaveLength(1);
  });
  it("settings renames a saved signature (name first, date second; Esc cancels)", async () => {
    listSignatures.mockResolvedValue([{ id: "1", created: Date.UTC(2026, 10, 18), pngBase64: "AA", name: null, defaultN: 1 }]);
    panel();
    const row = (await screen.findAllByRole("listitem"))[0];
    expect(row.textContent).toMatch(/^İmza 1.*2026/);
    await userEvent.click(within(row).getByRole("button", { name: "Adı değiştir" }));
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("textbox", { name: "İmza adı" })).toBeNull();
    expect(renameSignature).not.toHaveBeenCalled();
    await userEvent.click(within(row).getByRole("button", { name: "Adı değiştir" }));
    await userEvent.keyboard("Banka{Enter}");
    expect(renameSignature).toHaveBeenCalledWith("1", "Banka");
    expect(await screen.findByText("Banka")).toBeInTheDocument();
  });
  it("a failed list read shows the generic error instead of the empty text", async () => {
    listSignatures.mockRejectedValue(new Error("x"));
    panel();
    expect(await screen.findByText("Beklenmeyen bir hata oluştu.")).toBeInTheDocument();
    expect(screen.queryByText(/Henüz saklanan imza yok/)).toBeNull();
  });
  it("shows the empty text and the privacy sentence when nothing is saved", async () => {
    panel();
    expect(await screen.findByText(/Henüz saklanan imza yok/)).toBeInTheDocument();
    expect(screen.getByText("İmzalar yalnız bu bilgisayarda, uygulamanın klasöründe saklanır; hiçbir yere gönderilmez.")).toBeInTheDocument();
  });
});
