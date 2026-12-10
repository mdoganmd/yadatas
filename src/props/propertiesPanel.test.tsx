import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { CoreError, type DocInfo, type DocProperties, type FontInfo } from "../api/core";
import { setLang } from "../i18n";

const documentProperties = vi.fn();
const documentFonts = vi.fn();
const revealInFolder = vi.fn(async (_p: string) => {});
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  documentProperties: (id: number) => documentProperties(id),
  documentFonts: (id: number) => documentFonts(id),
  revealInFolder: (p: string) => revealInFolder(p),
}));

import { PropertiesPanel } from "./PropertiesPanel";

const PROPS: DocProperties = {
  fileName: "rapor.pdf", path: "D:\\Belgeler\\rapor.pdf", folder: "D:\\Belgeler", fileSize: 2_516_582,
  title: "Çeyrek Raporu", author: null, subject: null, keywords: null, creator: "Word", producer: null,
  created: "2026-10-14T09:42:00+03:00", modified: null, pdfVersion: "1.7", encrypted: false, signed: false, canPrint: true, canCopy: false, canAnnotate: true, canFillForms: true, canModify: true,
};
const FONTS: FontInfo[] = [{ name: "Calibri", kind: "TrueType", embedded: true }, { name: "Wingdings", kind: "TrueType", embedded: false }];
const doc = (n = 3): DocInfo => ({ docId: 1, pageCount: n, pages: Array.from({ length: n }, () => ({ widthPt: 595, heightPt: 842 })), fileName: "rapor.pdf", resume: null, keys: [], renderKeys: [], signed: false, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true } });
const onError = vi.fn();
const ui = (d: DocInfo) => <PropertiesPanel open doc={d} path="D:\\Belgeler\\rapor.pdf" onClose={() => {}} onError={onError} />;

beforeEach(() => {
  setLang("tr");
  documentProperties.mockReset(); documentProperties.mockResolvedValue(PROPS);
  documentFonts.mockReset(); documentFonts.mockResolvedValue(FONTS);
  revealInFolder.mockClear(); onError.mockClear();
});

describe("properties panel", () => {
  it("missing fields are not shown", async () => {
    render(ui(doc()));
    await screen.findByText("Çeyrek Raporu");
    expect(screen.getByText("Oluşturan program")).toBeInTheDocument();
    for (const k of ["Yazar", "Konu", "Anahtar kelimeler", "PDF üreticisi", "Değiştirme tarihi"]) expect(screen.queryByText(k)).toBeNull();
    expect(screen.getByText("A4 (210 × 297 mm), dikey")).toBeInTheDocument();
    expect(screen.getByText("2,4 MB")).toBeInTheDocument();
    expect(screen.getByText("Yok")).toBeInTheDocument(); // kopyalama izni
  });

  it("fonts are fetched once however often the section is toggled", async () => {
    render(ui(doc()));
    await screen.findByText("Çeyrek Raporu");
    const head = screen.getByRole("button", { name: /Yazı tipleri/ });
    expect(head).toHaveAttribute("aria-expanded", "false");
    await userEvent.click(head);
    expect(await screen.findByText("Calibri")).toBeInTheDocument();
    expect(screen.getByText("gömülü değil")).toBeInTheDocument();
    expect(screen.getByText(/benzerleriyle gösterilir/)).toBeInTheDocument();
    await userEvent.click(head);
    await userEvent.click(head);
    expect(documentFonts).toHaveBeenCalledTimes(1);
  });

  it("location click reveals the folder", async () => {
    render(ui(doc()));
    await userEvent.click(await screen.findByRole("button", { name: /D:\\Belgeler/ }));
    expect(revealInFolder).toHaveBeenCalledWith("D:\\Belgeler\\rapor.pdf");
    revealInFolder.mockClear();
    revealInFolder.mockRejectedValueOnce(new CoreError("not_found"));
    await userEvent.click(screen.getByRole("button", { name: /D:\\Belgeler/ }));
    await waitFor(() => expect(revealInFolder).toHaveBeenLastCalledWith("D:\\Belgeler"));
    expect(onError).not.toHaveBeenCalled();
    revealInFolder.mockRejectedValueOnce(new Error("x"));
    await userEvent.click(screen.getByRole("button", { name: /D:\\Belgeler/ }));
    await waitFor(() => expect(onError).toHaveBeenCalled());
  });

  it("panel refreshes after an edit", async () => {
    const { rerender } = render(ui(doc(3)));
    await screen.findByText("Çeyrek Raporu");
    expect(screen.getByText("3")).toBeInTheDocument();
    documentProperties.mockResolvedValue({ ...PROPS, title: "Yeni" });
    rerender(ui(doc(5)));
    expect(await screen.findByText("Yeni")).toBeInTheDocument();
    expect(documentProperties).toHaveBeenCalledTimes(2);
    expect(within(screen.getByRole("complementary")).getByText("5")).toBeInTheDocument();
  });
});

it("reload refreshes fonts without closing the mounted panel", async () => {
  const first = doc();
  const { rerender } = render(ui(first));
  await screen.findByText("Çeyrek Raporu");
  await userEvent.click(screen.getByRole("button", { name: /Yazı tipleri/ }));
  expect(await screen.findByText("Calibri")).toBeInTheDocument();
  documentFonts.mockResolvedValue([{ name: "ReloadFont", kind: "Type1", embedded: true }]);
  rerender(ui({ ...first }));
  expect(await screen.findByText("ReloadFont")).toBeInTheDocument();
  expect(screen.queryByText("Calibri")).toBeNull();
  expect(screen.getByRole("button", { name: /Yazı tipleri/ })).toHaveAttribute("aria-expanded", "true");
});
