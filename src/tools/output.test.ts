import { beforeEach, describe, expect, it, vi } from "vitest";
import { CoreError, DEFAULT_SETTINGS } from "../api/core";
import { setLang, t } from "../i18n";

const open = vi.fn();
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: (...a: unknown[]) => open(...a) }));
import { errorMessage, joinPath, resolveOutputDir } from "./output";

beforeEach(() => open.mockReset());

describe("resolveOutputDir", () => {
  it("ask opens the folder picker at the source folder; cancel gives null", async () => {
    open.mockResolvedValueOnce("D:\\Out");
    expect(await resolveOutputDir(DEFAULT_SETTINGS, "C:\\docs\\a.pdf")).toBe("D:\\Out");
    expect(open).toHaveBeenCalledWith({ directory: true, defaultPath: "C:\\docs" });
    open.mockResolvedValueOnce(null);
    expect(await resolveOutputDir(DEFAULT_SETTINGS, "C:\\docs\\a.pdf")).toBeNull();
  });
  it("source uses the source file's folder without asking", async () => {
    expect(await resolveOutputDir({ ...DEFAULT_SETTINGS, outputMode: "source" }, "C:\\docs\\a.pdf")).toBe("C:\\docs");
    expect(open).not.toHaveBeenCalled();
  });
  it("fixed uses outputDir; empty outputDir behaves like ask", async () => {
    expect(await resolveOutputDir({ ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "E:\\Fixed" }, "C:\\docs\\a.pdf")).toBe("E:\\Fixed");
    expect(open).not.toHaveBeenCalled();
    open.mockResolvedValueOnce("D:\\Out");
    expect(await resolveOutputDir({ ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "" }, "C:\\docs\\a.pdf")).toBe("D:\\Out");
  });
  it("joinPath keeps the folder's separator", () => {
    expect(joinPath("C:\\a", "x.pdf")).toBe("C:\\a\\x.pdf");
    expect(joinPath("/a/b", "x.pdf")).toBe("/a/b/x.pdf");
  });
});

describe("errorMessage", () => {
  it("read_only stays neutral for Extract (no Save As to suggest)", async () => {
    const { CoreError } = await import("../api/core");
    const { errorMessage } = await import("./output");
    expect(errorMessage(new CoreError("read_only"))).toBe("Kaydedilemedi: bu konuma yazma izni yok.");
  });
  it("mark write errors keep their own text for Extract too", async () => {
    const { CoreError } = await import("../api/core");
    const { errorMessage } = await import("./output");
    expect(errorMessage(new CoreError("marks_verify_failed"))).toBe("Eklemeler dosyaya doğru yazılamadı; dosya değiştirilmedi.");
    expect(errorMessage(new CoreError("mark_write_failed", undefined, 2))).toBe("2. sayfadaki bir ekleme dosyaya yazılamadı; dosya değiştirilmedi.");
  });
});

describe("openErrorMessage / warningNotices", () => {
  it("locked on open uses the open text; other codes fall through to errorMessage", async () => {
    const { CoreError } = await import("../api/core");
    const { openErrorMessage, errorMessage } = await import("./output");
    expect(openErrorMessage(new CoreError("locked"))).toBe("Açılamadı: dosya başka bir programda kilitli.");
    expect(openErrorMessage(new CoreError("corrupt"))).toBe(errorMessage(new CoreError("corrupt")));
  });
  it("encryption_removed shows its notice", async () => {
    const { warningNotices } = await import("./output");
    expect(warningNotices(["encryption_removed"])).toEqual(["Yeni dosya şifresiz kaydedildi."]);
  });
  it("shows the compression failure notice in English", async () => {
    const { warningNotices } = await import("./output");
    setLang("en");
    try {
      expect(warningNotices(["compression_failed"])).toEqual(["Couldn't compress; saved without compression."]);
    } finally {
      setLang("tr");
    }
  });
});

describe("errorMessage", () => {
  it("maps the Tara busy answer to the convert-busy text", () => {
    setLang("tr");
    expect(errorMessage(new CoreError("busy"))).toBe(t("error.convert_busy"));
  });
});
