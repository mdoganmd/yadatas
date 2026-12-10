import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { CoreError, DEFAULT_SETTINGS, type DocInfo, type Settings } from "../api/core";
import { setLang, t } from "../i18n";

const A4 = { widthPt: 595, heightPt: 842 };
const info = (n: number): DocInfo => ({ docId: 1, pageCount: n, pages: Array.from({ length: n }, () => A4), fileName: "a.pdf", resume: null, keys: [], renderKeys: [], signed: false, canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0, encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true } });
const openWorkspace = vi.fn(async (_p: string, _pw?: string) => info(3));
let nextSource = 1;
const addSource = vi.fn(async (_id: number, p: string, _pw?: string) => ({ source: nextSource++, pages: [A4, A4], fileName: p }));
const renderRef = vi.fn(() => new Promise<never>(() => {})); // küçük resimler beklemede: testler act dışı güncelleme görmez
const mergePdfs = vi.fn(async (_id: number, _o: number[], _dir: string, _name: string) => ({ fileName: "birlesik.pdf", warnings: [] as string[] }));
const closeDocument = vi.fn(async (_id: number) => {});
const dialogOpen = vi.fn();
vi.mock("../api/core", async (orig) => ({
  ...(await orig<typeof import("../api/core")>()),
  openWorkspace: (p: string, pw?: string) => openWorkspace(p, pw),
  addSource: (id: number, p: string, pw?: string) => addSource(id, p, pw),
  renderRef: () => renderRef(),
  mergePdfs: (id: number, o: number[], d: string, n: string) => mergePdfs(id, o, d, n),
  closeDocument: (id: number) => closeDocument(id),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: (...a: unknown[]) => dialogOpen(...a) }));

import { MergeSheet } from "./MergeSheet";

const FIXED: Settings = { ...DEFAULT_SETTINGS, outputMode: "fixed", outputDir: "D:\\Out" };
const onClose = vi.fn(), onNotice = vi.fn(), onResult = vi.fn();
const addRef: { current: ((paths: string[]) => void) | null } = { current: null };
const onBusy = vi.fn();
const el = (settings: Settings, hidden: boolean, take?: () => string[]) => <MergeSheet settings={settings} addRef={addRef} hidden={hidden} takePendingPaths={take} onBusy={onBusy} onClose={onClose} onNotice={onNotice} onResult={onResult} />;
const show = (settings: Settings = FIXED) => render(el(settings, false));

it("updates the default merge filename with the language and keeps a typed name", () => {
  const { rerender } = show();
  expect(screen.getByDisplayValue("birlesik.pdf")).toBeInTheDocument();
  setLang("en");
  rerender(el(FIXED, false));
  expect(screen.getByDisplayValue("merged.pdf")).toBeInTheDocument();
  fireEvent.change(screen.getByDisplayValue("merged.pdf"), { target: { value: "custom.pdf" } });
  setLang("tr");
  rerender(el(FIXED, false));
  expect(screen.getByDisplayValue("custom.pdf")).toBeInTheDocument();
});
const btn = (name: string) => screen.getByRole("button", { name });
const cards = () => screen.queryAllByRole("listitem");
/** Dosya ekle düğmesiyle yollar eklenir ve kartların oluşması beklenir. */
const add = async (paths: string[], total = paths.length) => {
  dialogOpen.mockResolvedValueOnce(paths);
  await userEvent.click(btn(t("merge.add")));
  await waitFor(() => expect(cards()).toHaveLength(total));
  await waitFor(() => expect(document.querySelector('[aria-busy="true"]')).toBeNull()); // yüklemeler bitti
};
const names = () => cards().map((c) => within(c).getByText(/\.pdf$/).textContent);
/** Basar, eşiği aşıp `over` kartının üstüne sürükler; bırakma işlevini döndürür (jsdom'da yerleşim yok: kutular 0 genişlikli, x>0 sağ yarı, x<=0 sol yarıdır). */
const dragTo = (from: HTMLElement, over: HTMLElement, x = 60, upY = 0) => {
  document.elementFromPoint = () => over;
  fireEvent.pointerDown(from, { button: 0, pointerId: 1, clientX: 50, clientY: 0 });
  fireEvent.pointerMove(from, { pointerId: 1, clientX: x, clientY: 0 });
  return () => fireEvent.pointerUp(from, { pointerId: 1, clientX: x, clientY: upY });
};
const three = ["C:\\docs\\a.pdf", "C:\\docs\\b.pdf", "C:\\docs\\c.pdf"];

beforeEach(() => {
  setLang("tr"); nextSource = 1; addRef.current = null;
  for (const m of [openWorkspace, addSource, mergePdfs, closeDocument, dialogOpen, onClose, onNotice, onResult, onBusy]) m.mockClear();
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});

describe("MergeSheet", () => {
  it("the empty area is a button that opens the file picker and has an accessible name", async () => {
    show();
    const area = btn(`${t("merge.emptyTitle")} ${t("merge.emptyHint")}`);
    dialogOpen.mockResolvedValueOnce(three.slice(0, 2));
    await userEvent.click(area);
    expect(dialogOpen).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(cards()).toHaveLength(2));
  });

  it("adding files opens workspace then add_source", async () => {
    show();
    expect(screen.getByText(t("merge.emptyTitle"))).toBeInTheDocument();
    expect(btn(t("merge.run"))).toBeDisabled();
    await add(three.slice(0, 2));
    expect(openWorkspace).toHaveBeenCalledTimes(1);
    expect(openWorkspace).toHaveBeenCalledWith(three[0], undefined);
    expect(addSource).toHaveBeenCalledTimes(1);
    expect(addSource).toHaveBeenCalledWith(1, three[1], undefined);
    expect(screen.getByText(t("merge.summary", { files: 2, pages: 5 }))).toBeInTheDocument();
    expect(btn(t("merge.run"))).toBeEnabled();
  });

  it("locked file shows password field and turns into a card", async () => {
    addSource.mockRejectedValueOnce(new CoreError("needs_password"));
    show();
    await add(three.slice(0, 2));
    const field = await screen.findByLabelText(t("merge.passwordOf", { name: "b.pdf" }));
    expect(btn(t("merge.run"))).toBeDisabled(); // kilitli dosya sayılmaz: tek hazır dosya var
    addSource.mockRejectedValueOnce(new CoreError("wrong_password"));
    await userEvent.type(field, "yanlis{Enter}");
    await waitFor(() => expect(addSource).toHaveBeenLastCalledWith(1, three[1], "yanlis"));
    expect(await screen.findByText(t("error.wrong_password"))).toBeInTheDocument();
    await userEvent.type(screen.getByLabelText(t("merge.passwordOf", { name: "b.pdf" })), "dogru");
    await userEvent.click(btn(t("merge.unlock")));
    await waitFor(() => expect(screen.queryByLabelText(t("merge.passwordOf", { name: "b.pdf" }))).toBeNull());
    expect(addSource).toHaveBeenLastCalledWith(1, three[1], "dogru");
    expect(btn(t("merge.run"))).toBeEnabled();
  });

  it("a locked first file joins once its password is right", async () => {
    openWorkspace.mockRejectedValueOnce(new CoreError("needs_password"));
    show();
    await add(three.slice(0, 2));
    expect(openWorkspace).toHaveBeenLastCalledWith(three[1], undefined); // sıra bozulmadan: ikinci dosya çalışma alanını kurar
    await userEvent.type(await screen.findByLabelText(t("merge.passwordOf", { name: "a.pdf" })), "pw{Enter}");
    await waitFor(() => expect(addSource).toHaveBeenCalledWith(1, three[0], "pw"));
    await waitFor(() => expect(btn(t("merge.run"))).toBeEnabled());
    await userEvent.click(btn(t("merge.run")));
    await waitFor(() => expect(mergePdfs).toHaveBeenCalledWith(1, [1, 0], "D:\\Out", t("merge.defaultName"))); // kart sırası a, b; kaynak sırası b=0, a=1
  });

  it("pointer drag reorders and order is sent", async () => {
    show();
    await add(three);
    const [c0, , c2] = cards();
    const up = dragTo(c0, c2);
    expect(document.querySelector(".is-floating")).not.toBeNull();
    up();
    expect(document.querySelector(".is-floating")).toBeNull();
    expect(names()).toEqual(["b.pdf", "c.pdf", "a.pdf"]);
    await userEvent.click(btn(t("merge.run")));
    await waitFor(() => expect(mergePdfs).toHaveBeenCalledTimes(1));
    expect(mergePdfs).toHaveBeenCalledWith(1, [1, 2, 0], "D:\\Out", t("merge.defaultName"));
  });

  it("a move under the threshold is not a drag", async () => {
    show();
    await add(three);
    const [c0, , c2] = cards();
    dragTo(c0, c2, 53)();
    expect(document.querySelector(".is-floating")).toBeNull();
    expect(names()).toEqual(["a.pdf", "b.pdf", "c.pdf"]);
  });

  it("Escape cancels a drag without closing the sheet", async () => {
    show();
    await add(three);
    const [c0, , c2] = cards();
    const up = dragTo(c0, c2);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(document.querySelector(".is-floating")).toBeNull();
    up();
    expect(names()).toEqual(["a.pdf", "b.pdf", "c.pdf"]);
    expect(onClose).not.toHaveBeenCalled();
  });

  it("releasing outside the window cancels", async () => {
    show();
    await add(three);
    const [c0, , c2] = cards();
    dragTo(c0, c2, 60, -5)();
    expect(names()).toEqual(["a.pdf", "b.pdf", "c.pdf"]);
  });

  it("a press on the remove button does not start a drag", async () => {
    show();
    await add(three);
    const [c0, , c2] = cards();
    dragTo(within(c0).getByRole("button", { name: t("merge.remove", { name: "a.pdf" }) }), c2)();
    expect(document.querySelector(".is-floating")).toBeNull();
    expect(names()).toEqual(["a.pdf", "b.pdf", "c.pdf"]);
  });

  it("Ctrl+arrow moves a card from the keyboard", async () => {
    show();
    await add(three);
    await userEvent.click(cards()[0]);
    cards()[0].focus();
    await userEvent.keyboard("{Control>}{ArrowRight}{/Control}");
    expect(cards().map((c) => within(c).getByText(/\.pdf$/).textContent)).toEqual(["b.pdf", "a.pdf", "c.pdf"]);
  });

  it("removed file is not merged", async () => {
    show();
    await add(three);
    await userEvent.click(btn(t("merge.remove", { name: "b.pdf" })));
    expect(cards()).toHaveLength(2);
    await userEvent.click(btn(t("merge.run")));
    await waitFor(() => expect(mergePdfs).toHaveBeenCalled());
    expect(mergePdfs.mock.calls[0][1]).toEqual([0, 2]);
  });

  it("long names are truncated with full name in title", async () => {
    const long = "C:\\docs\\IMG_4471_compressed_final_version_2_with_a_very_long_name.pdf";
    show();
    await add([long, three[1]]);
    const el = screen.getByText("IMG_4471_compressed_final_version_2_with_a_very_long_name.pdf");
    expect(el.closest(".bb-name")).toHaveAttribute("title", "IMG_4471_compressed_final_version_2_with_a_very_long_name.pdf");
  });

  it("success calls onResult with dir, files and warnings, then closes the workspace", async () => {
    mergePdfs.mockResolvedValueOnce({ fileName: "birlesik (2).pdf", warnings: ["tags_removed"] });
    show();
    await add(three.slice(0, 2));
    await userEvent.click(btn(t("merge.run")));
    await waitFor(() => expect(onResult).toHaveBeenCalledTimes(1));
    expect(onResult).toHaveBeenCalledWith({ kind: "merge", dir: "D:\\Out", files: ["birlesik (2).pdf"], warnings: ["tags_removed"] });
    expect(onNotice).not.toHaveBeenCalled();
    expect(closeDocument).toHaveBeenCalledWith(1);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("uses the typed output name and the one-off folder from the folder button", async () => {
    show(DEFAULT_SETTINGS); // ask: seçici açılırdı
    await add(three.slice(0, 2));
    dialogOpen.mockResolvedValueOnce("E:\\Bu seferlik");
    await userEvent.click(btn(t("merge.folder")));
    const name = screen.getByLabelText(t("merge.nameAria"));
    await userEvent.clear(name); await userEvent.type(name, "rapor.pdf");
    dialogOpen.mockClear();
    await userEvent.click(btn(t("merge.run")));
    await waitFor(() => expect(mergePdfs).toHaveBeenCalledWith(1, [0, 1], "E:\\Bu seferlik", "rapor.pdf"));
    expect(dialogOpen).not.toHaveBeenCalled();
  });

  it("cancelling the folder picker merges nothing and keeps the sheet", async () => {
    show(DEFAULT_SETTINGS);
    await add(three.slice(0, 2));
    dialogOpen.mockResolvedValueOnce(null);
    await userEvent.click(btn(t("merge.run")));
    expect(mergePdfs).not.toHaveBeenCalled();
    expect(onNotice).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("a failed merge keeps the sheet open with the error", async () => {
    mergePdfs.mockRejectedValueOnce(new CoreError("invalid_name"));
    show();
    await add(three.slice(0, 2));
    await userEvent.click(btn(t("merge.run")));
    await waitFor(() => expect(onNotice).toHaveBeenCalledWith(t("error.invalid_name"), { kind: "error" }));
    expect(onClose).not.toHaveBeenCalled();
    expect(closeDocument).not.toHaveBeenCalled();
  });

  it("cancel and Escape close the workspace", async () => {
    show();
    await add(three.slice(0, 2));
    await userEvent.click(btn(t("common.cancel")));
    expect(closeDocument).toHaveBeenCalledTimes(1);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("closes the workspace also when adding failed half-way", async () => {
    addSource.mockRejectedValueOnce(new CoreError("corrupt"));
    show();
    await add(three.slice(0, 2), 1); // bozuk dosyanın kartı kalkar
    expect(onNotice).toHaveBeenCalledWith(t("error.corrupt"), { kind: "error" });
    await userEvent.keyboard("{Escape}");
    expect(closeDocument).toHaveBeenCalledWith(1);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("unmounting releases the workspace and ignores a late open", async () => {
    const { unmount } = show();
    await add(three.slice(0, 1));
    unmount();
    expect(closeDocument).toHaveBeenCalledWith(1);
    // Kapanışı bekleyen açma: sonuç geldiğinde çalışma alanı hemen bırakılır.
    let release: (d: DocInfo) => void = () => {};
    openWorkspace.mockImplementationOnce(() => new Promise<DocInfo>((r) => { release = r; }));
    closeDocument.mockClear();
    const second = show();
    dialogOpen.mockResolvedValueOnce([three[0]]);
    await userEvent.click(btn(t("merge.add")));
    await waitFor(() => expect(openWorkspace).toHaveBeenCalledTimes(2));
    second.unmount();
    await act(async () => { release({ ...info(3), docId: 9 }); });
    expect(closeDocument).toHaveBeenCalledWith(9);
  });

  it("close buttons are inert while merging", async () => {
    let done: (v: { fileName: string; warnings: string[] }) => void = () => {};
    mergePdfs.mockImplementationOnce(() => new Promise((r) => { done = r; }));
    show();
    await add(three.slice(0, 2));
    await userEvent.click(btn(t("merge.run")));
    await waitFor(() => expect(mergePdfs).toHaveBeenCalled());
    await userEvent.click(btn(t("common.cancel")));
    await userEvent.keyboard("{Escape}");
    expect(onClose).not.toHaveBeenCalled();
    expect(closeDocument).not.toHaveBeenCalled();
    await act(async () => { done({ fileName: "birlesik.pdf", warnings: [] }); });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("files dropped on the window are added through addRef", async () => {
    show();
    await waitFor(() => expect(addRef.current).not.toBeNull());
    act(() => addRef.current!(three.slice(0, 2)));
    await waitFor(() => expect(cards()).toHaveLength(2));
  });

  it("Merge stays disabled while any card is locked or loading", async () => {
    addSource.mockRejectedValueOnce(new CoreError("needs_password"));
    show();
    await add(three);
    await screen.findByLabelText(t("merge.passwordOf", { name: "b.pdf" }));
    expect(btn(t("merge.run"))).toBeDisabled(); // a ve c hazır, b kilitli: sessizce atlanmaz
    expect(screen.getByText(t("merge.summary", { files: 2, pages: 5 }))).toBeInTheDocument();
    expect(screen.getByPlaceholderText(t("password.label"))).toBeInTheDocument();
    await userEvent.type(screen.getByLabelText(t("merge.passwordOf", { name: "b.pdf" })), "pw{Enter}");
    await waitFor(() => expect(btn(t("merge.run"))).toBeEnabled());
    await userEvent.click(btn(t("merge.run")));
    await waitFor(() => expect(mergePdfs).toHaveBeenCalledWith(1, [0, 2, 1], "D:\\Out", t("merge.defaultName"))); // kart sırası a,b,c; kaynak sırası a=0, c=1, b=2 (b sonradan açıldı)
  });

  it("undo and redo restore removed cards and order; Ctrl+Z works outside text fields only", async () => {
    show();
    await add(three);
    const names = () => cards().map((c) => within(c).getByText(/\.pdf$/).textContent);
    expect(btn(t("organize.undo"))).toBeEnabled();
    await userEvent.click(btn(t("merge.remove", { name: "b.pdf" })));
    expect(names()).toEqual(["a.pdf", "c.pdf"]);
    await userEvent.click(btn(t("organize.undo")));
    expect(names()).toEqual(["a.pdf", "b.pdf", "c.pdf"]);
    await userEvent.click(btn(t("organize.redo")));
    expect(names()).toEqual(["a.pdf", "c.pdf"]);
    await userEvent.keyboard("{Control>}z{/Control}");
    expect(names()).toEqual(["a.pdf", "b.pdf", "c.pdf"]);
    await userEvent.keyboard("{Control>}y{/Control}");
    expect(names()).toEqual(["a.pdf", "c.pdf"]);
    await userEvent.click(screen.getByLabelText(t("merge.nameAria")));
    await userEvent.keyboard("{Control>}z{/Control}");
    expect(names()).toEqual(["a.pdf", "c.pdf"]); // alan odaktayken kart listesi geri alınmaz
  });

  it("hiding keeps the draft and the workspace; unmounting releases it", async () => {
    const { rerender, unmount } = show();
    await add(three.slice(0, 2));
    rerender(el(FIXED, true));
    expect(document.querySelector(".org-scrim")).toHaveAttribute("hidden");
    expect(closeDocument).not.toHaveBeenCalled();
    expect(addRef.current).toBeNull(); // gizliyken bırakılan dosyalar almaz
    await userEvent.keyboard("{Escape}");
    expect(onClose).not.toHaveBeenCalled();
    rerender(el(FIXED, false));
    expect(cards()).toHaveLength(2);
    expect(addRef.current).not.toBeNull();
    unmount();
    expect(closeDocument).toHaveBeenCalledWith(1);
  });

  it("reports busy while merging", async () => {
    let done: (v: { fileName: string; warnings: string[] }) => void = () => {};
    mergePdfs.mockImplementationOnce(() => new Promise((r) => { done = r; }));
    show();
    await add(three.slice(0, 2));
    await userEvent.click(btn(t("merge.run")));
    await waitFor(() => expect(onBusy).toHaveBeenLastCalledWith(true));
    await act(async () => { done({ fileName: "birlesik.pdf", warnings: [] }); });
    expect(onBusy).toHaveBeenLastCalledWith(false);
  });

  it("a failed file leaves no empty undo step", async () => {
    openWorkspace.mockRejectedValueOnce(new CoreError("corrupt"));
    show();
    await add([three[0]], 0);
    expect(btn(t("organize.undo"))).toBeDisabled();
  });
});

it("MergeSheet takes pending paths once", async () => {
  const take = vi.fn(() => three.slice(0, 2));
  render(<StrictMode>{el(FIXED, false, take)}</StrictMode>);
  await waitFor(() => expect(cards()).toHaveLength(2));
  expect(names()).toEqual(["a.pdf", "b.pdf"]);
  expect(take).toHaveBeenCalledTimes(1);
});
