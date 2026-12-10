import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { setLang, t } from "../i18n";

const revealInFolder = vi.fn(async (_p: string) => {});
vi.mock("../api/core", async (orig) => ({ ...(await orig<typeof import("../api/core")>()), revealInFolder: (p: string) => revealInFolder(p) }));

import { ResultCard, type ResultInfo } from "./ResultCard";

const onOpenFile = vi.fn(), onClose = vi.fn(), onError = vi.fn();
const show = (r: Partial<Exclude<ResultInfo, { kind: "convert" }>> = {}) => render(<ResultCard result={{ kind: "split", dir: "D:\\Belgeler\\Çıktı", files: ["a-1.pdf", "a-2.pdf", "a-3.pdf", "a-4.pdf", "a-5.pdf"], warnings: [], ...r }} onOpenFile={onOpenFile} onClose={onClose} onError={onError} />);
beforeEach(() => { setLang("tr"); for (const m of [revealInFolder, onOpenFile, onClose, onError]) m.mockClear(); });

describe("ResultCard", () => {
  it("split card shows 3 names and \"+2 dosya daha\"", () => {
    show();
    expect(screen.getByText(t("result.split"))).toBeInTheDocument();
    expect(screen.getByText(t("result.info", { count: 5, dir: "Belgeler\\Çıktı" }))).toBeInTheDocument();
    expect(screen.getAllByText(/^a-\d\.pdf$/).map((e) => e.textContent)).toEqual(["a-1.pdf", "a-2.pdf", "a-3.pdf"]);
    expect(screen.getByText("+2 dosya daha")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: t("result.openFile") })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: t("organize.revealFolder") }));
    expect(revealInFolder).toHaveBeenCalledWith("D:\\Belgeler\\Çıktı\\a-1.pdf");
  });
  it("scan card says Tarama tamamlandı and offers Dosyayı aç and Klasörü aç", async () => {
    show({ kind: "scan", files: ["Tarama.pdf"] });
    expect(screen.getByText("Tarama tamamlandı")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: t("result.openFile") }));
    expect(onOpenFile).toHaveBeenCalledWith("D:\\Belgeler\\Çıktı\\Tarama.pdf");
    fireEvent.click(screen.getByRole("button", { name: t("organize.revealFolder") }));
    expect(revealInFolder).toHaveBeenCalledWith("D:\\Belgeler\\Çıktı\\Tarama.pdf");
  });
  it("merge card has Dosyayı aç and opens the file in a new tab", async () => {
    show({ kind: "merge", files: ["birlesik.pdf"] });
    await userEvent.click(screen.getByRole("button", { name: t("result.openFile") }));
    expect(onOpenFile).toHaveBeenCalledWith("D:\\Belgeler\\Çıktı\\birlesik.pdf");
  });
  it("uses one separator for Merge and Split results at a drive root", () => {
    const merge = show({ kind: "merge", dir: "C:\\", files: ["a.pdf"] });
    fireEvent.click(screen.getByRole("button", { name: t("result.openFile") }));
    expect(onOpenFile).toHaveBeenCalledWith("C:\\a.pdf");
    merge.unmount();
    show({ kind: "split", dir: "C:/", files: ["a-1.pdf"] });
    fireEvent.click(screen.getByRole("button", { name: t("organize.revealFolder") }));
    expect(revealInFolder).toHaveBeenCalledWith("C:/a-1.pdf");
  });
  it("extract card shows the encryption warning", () => {
    show({ kind: "extract", files: ["x.pdf"], warnings: ["encryption_removed", "tags_removed"] });
    expect(screen.getByText(t("result.extract"))).toBeInTheDocument();
    expect(screen.getByText(t("notice.encryption_removed"))).toBeInTheDocument();
    expect(screen.getByText(t("notice.tags_removed"))).toBeInTheDocument();
  });
  it("unknown warning codes are not shown", () => {
    const { container } = show({ warnings: ["something_new" as never] });
    expect(container.querySelector(".rk-warn")).toBeNull();
  });
  it("card stays until Tamam", async () => {
    show();
    await userEvent.click(screen.getByRole("button", { name: t("organize.revealFolder") }));
    expect(onClose).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: t("result.ok") }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });
  it("a failed Klasörü aç reports error.internal", async () => {
    revealInFolder.mockRejectedValueOnce(new Error("x"));
    show();
    await userEvent.click(screen.getByRole("button", { name: t("organize.revealFolder") }));
    await vi.waitFor(() => expect(onError).toHaveBeenCalledWith(t("error.internal")));
  });
  it("Escape closes", () => {
    show();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
  it("uses dlg spacing classes", () => {
    const { container } = show({ warnings: ["tags_removed"] });
    expect(container.querySelector(".dlg .rk-head")).not.toBeNull();
    expect(container.querySelector(".dlg .dlg-files")).not.toBeNull();
    expect(container.querySelector(".dlg .rk-warn")).not.toBeNull();
    expect(container.querySelector(".dlg .dlg-btns")).not.toBeNull();
  });
});
