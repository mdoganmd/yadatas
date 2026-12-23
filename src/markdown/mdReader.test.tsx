import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MdScreen } from "../api/core";
import { setLang, t } from "../i18n";
import type { MdTab } from "../tabs/tabs";

const api = vi.hoisted(() => ({ mdRender: vi.fn(), mdImage: vi.fn(), mdResolveLink: vi.fn(), openExternal: vi.fn() }));
vi.mock("../api/core", () => api);

import { MdReader, mdLeft } from "./MdReader";
import { previewDelay, useMdScreen } from "./useMdScreen";

const md = (over: Partial<MdTab> = {}): MdTab => ({ text: "x", savedText: "x", encoding: "utf8", lineEnding: "lf", bom: false, stamp: null, mode: "read", fontScale: 1, untitled: false, backupId: null, conflict: false, diskGone: false, kept: false, ...over });
const tab = (over: Partial<MdTab> = {}, path: string | null = "C:\\n\\a.md") => ({ id: 7, path, md: md(over) });
const screenOf = (over: Partial<MdScreen> = {}): MdScreen => ({ html: "<p>hi</p>", headings: [], images: [], webImages: 0, failedImages: 0, ...over });

let n = 0;
beforeEach(() => {
  setLang("tr");
  vi.clearAllMocks();
  n = 0;
  URL.createObjectURL = vi.fn(() => `blob:u${++n}`);
  URL.revokeObjectURL = vi.fn();
  api.mdImage.mockResolvedValue(new ArrayBuffer(4));
  api.mdResolveLink.mockResolvedValue(null);
});
afterEach(() => vi.useRealTimers());

const HTML = '<h1 id="a">Birinci</h1><p>x <a href="#b">in</a> <a href="https://e.com">web</a> <a href="n.md">rel</a></p><h2 id="b">Ikinci</h2>';
const HEADS = [{ level: 1, text: "Birinci", id: "a" }, { level: 2, text: "Ikinci", id: "b" }];

async function reader(s: Partial<MdScreen> = { html: HTML, headings: HEADS }, onOpenLink = vi.fn(), preview = false) {
  api.mdRender.mockResolvedValue(screenOf(s));
  const r = render(<MdReader tab={tab()} onOpenLink={onOpenLink} preview={preview} />);
  await waitFor(() => expect(document.querySelector(".md-card")!.innerHTML).not.toBe(""));
  return { ...r, onOpenLink };
}

describe("MdReader links", () => {
  it("anchor_clicks_never_navigate", async () => {
    await reader();
    const a = screen.getByText("web");
    for (const ev of [new MouseEvent("click", { bubbles: true, cancelable: true, button: 0 }), new MouseEvent("auxclick", { bubbles: true, cancelable: true, button: 1 }), new MouseEvent("click", { bubbles: true, cancelable: true, ctrlKey: true })]) {
      a.dispatchEvent(ev);
      expect(ev.defaultPrevented).toBe(true);
    }
    const key = new MouseEvent("click", { bubbles: true, cancelable: true }); // Enter'ın ürettiği tık
    screen.getByText("rel").dispatchEvent(key);
    expect(key.defaultPrevented).toBe(true);
    expect(a).toHaveAttribute("draggable", "false");
  });
  it("web_link_uses_openExternal", async () => {
    await reader();
    await userEvent.click(screen.getByText("web"));
    expect(api.openExternal).toHaveBeenCalledWith("https://e.com");
  });
  it("relative_link_opens_tab", async () => {
    api.mdResolveLink.mockResolvedValue("C:\\n\\n.md");
    const { onOpenLink } = await reader();
    await userEvent.click(screen.getByText("rel"));
    expect(api.mdResolveLink).toHaveBeenCalledWith("C:\\n\\a.md", "n.md");
    await waitFor(() => expect(onOpenLink).toHaveBeenCalledWith("C:\\n\\n.md"));
  });
  it("relative link that resolves to nothing does nothing", async () => {
    api.mdResolveLink.mockResolvedValue(null);
    const { onOpenLink } = await reader();
    await userEvent.click(screen.getByText("rel"));
    await waitFor(() => expect(api.mdResolveLink).toHaveBeenCalled());
    expect(onOpenLink).not.toHaveBeenCalled();
  });
});

describe("MdReader toc", () => {
  it("toc_lists_headings_and_scrolls", async () => {
    await reader();
    const toc = screen.getByRole("navigation", { name: t("md.toc") });
    expect(toc).toHaveTextContent("Birinci");
    const target = document.getElementById("b")!;
    target.getBoundingClientRect = () => ({ top: 500, bottom: 520, left: 0, right: 0, width: 0, height: 20, x: 0, y: 500, toJSON() {} });
    const host = document.querySelector(".md-host") as HTMLElement;
    host.getBoundingClientRect = () => ({ top: 0, bottom: 800, left: 0, right: 0, width: 0, height: 800, x: 0, y: 0, toJSON() {} });
    await userEvent.click(screen.getByRole("button", { name: "Ikinci" }));
    expect(host.scrollTop).toBeGreaterThan(400);
  });
  it("toc_hidden_without_headings", async () => {
    await reader({ html: "<p>hi</p>", headings: [] });
    expect(screen.queryByRole("navigation", { name: t("md.toc") })).toBeNull();
  });
  it("hash link scrolls the same document", async () => {
    await reader();
    const host = document.querySelector(".md-host") as HTMLElement;
    document.getElementById("b")!.getBoundingClientRect = () => ({ top: 300, bottom: 320, left: 0, right: 0, width: 0, height: 20, x: 0, y: 300, toJSON() {} });
    await userEvent.click(screen.getByText("in"));
    expect(host.scrollTop).toBeGreaterThan(200);
    expect(api.mdResolveLink).not.toHaveBeenCalled();
  });
});

describe("MdReader images", () => {
  const imgScreen = { html: '<p><img src="img/0" alt="a"><img src="img/1" alt="b"></p>', images: [{ name: "a.png", key: "k1", mime: "image/png" }, { name: "b.png", key: "k2", mime: "image/png" }] };
  it("image_urls_replaced_and_revoked", async () => {
    const { unmount } = await reader(imgScreen);
    const srcs = [...document.querySelectorAll("img")].map((i) => i.getAttribute("src"));
    expect(srcs).toEqual(["blob:u1", "blob:u2"]);
    unmount();
    expect(URL.revokeObjectURL).toHaveBeenCalledWith("blob:u1");
    expect(URL.revokeObjectURL).toHaveBeenCalledWith("blob:u2");
  });
  it("broken image becomes a failed note", async () => {
    await reader(imgScreen);
    fireEvent.error(document.querySelector("img")!);
    const note = document.querySelector(".md-imgnote") as HTMLElement;
    expect(note).toHaveAttribute("data-kind", "failed");
    expect(note).toHaveAttribute("data-label", t("md.imageFailed"));
  });
  it("note spans get a localized label", async () => {
    await reader({ html: '<span class="md-imgnote" data-kind="web">w</span>' });
    expect(document.querySelector(".md-imgnote")).toHaveAttribute("data-label", t("md.imageWeb"));
  });
});

describe("previewDelay", () => {
  it("is 150 ms below 250,000 characters and 300 ms from there up", () => {
    expect([0, 249_999].map(previewDelay)).toEqual([150, 150]);
    expect([250_000, 5_000_000].map(previewDelay)).toEqual([300, 300]);
  });
});

describe("MdReader preview patch", () => {
  const preview = (s: Partial<MdScreen>) => reader(s, vi.fn(), true);
  const show = async (r: ReturnType<typeof render>, text: string, html: string, marker: string) => {
    api.mdRender.mockResolvedValue(screenOf({ html }));
    r.rerender(<MdReader tab={tab({ text })} onOpenLink={vi.fn()} preview />);
    await waitFor(() => expect(document.querySelector(".md-card")!.textContent).toContain(marker));
  };
  const nodes = () => [...document.querySelector(".md-card")!.children];

  it("a changed paragraph keeps the other nodes; new nodes get the fix-ups", async () => {
    const r = await preview({ html: '<h1 id="a">A</h1>\n<p>eski</p>\n<p><a href="n.md">son</a></p>\n' });
    const [h, , last] = nodes();
    await show(r, "2", '<h1 id="a">A</h1>\n<p><a href="m.md">yeni</a> <span class="md-imgnote" data-kind="web">w</span></p>\n<p><a href="n.md">son</a></p>\n', "yeni");
    expect(nodes()[0]).toBe(h);
    expect(nodes()[2]).toBe(last);
    expect(screen.getByText("yeni")).toHaveAttribute("draggable", "false");
    expect(document.querySelector(".md-imgnote")).toHaveAttribute("data-label", t("md.imageWeb"));
  });
  it("a failed image note and a focused heading do not get replaced on the next refresh", async () => {
    const html = (x: string) => `<h1 id="a">A <a href="#a">git</a></h1>\n<p><img src="blob:kirik" alt="k"></p>\n<p>${x}</p>\n`;
    const r = await preview({ html: html("bir") });
    fireEvent.error(document.querySelector("img")!);
    await userEvent.click(screen.getByText("git"));
    const [h, img] = nodes();
    await show(r, "2", html("iki"), "iki");
    expect(nodes()[0]).toBe(h);
    expect(nodes()[1]).toBe(img);
    expect(document.querySelector("img")).toBeNull();
    expect(document.querySelector(".md-imgnote")).toHaveAttribute("data-kind", "failed");
  });
  it("an image on a newly inserted block still gets its error listener", async () => {
    const r = await preview({ html: "<p>bir</p>\n" });
    await show(r, "2", '<p>bir</p>\n<p>iki<img src="blob:yeni" alt="k"></p>\n', "iki");
    fireEvent.error(document.querySelector("img")!);
    expect(document.querySelector(".md-imgnote")).toHaveAttribute("data-kind", "failed");
  });
  it("the first good render after an error replaces the error note", async () => {
    const r = await preview({ html: "<p>bir</p>\n" });
    api.mdRender.mockRejectedValue(new Error("x"));
    r.rerender(<MdReader tab={tab({ text: "2" })} onOpenLink={vi.fn()} preview />);
    await screen.findByText(t("md.renderFailed"));
    await show(r, "3", "<p>bir</p>\n", "bir");
    expect(document.querySelector(".md-card")!.innerHTML).toBe("<p>bir</p>\n");
  });
});

describe("useMdScreen", () => {
  it("identical output keeps the same screen object (no DOM rebuild)", async () => {
    api.mdRender.mockResolvedValue(screenOf({ html: "<p>same</p>" }));
    const seen: unknown[] = [];
    function P({ text }: { text: string }) { const { screen: s } = useMdScreen(text, "p.md", 0); if (s) seen.push(s); return <div data-testid="o">{s?.html}</div>; }
    const { rerender } = render(<P text="1" />);
    await waitFor(() => expect(screen.getByTestId("o").textContent).toBe("<p>same</p>"));
    rerender(<P text="2" />);
    await waitFor(() => expect(api.mdRender).toHaveBeenCalledTimes(2));
    await act(async () => {});
    expect(new Set(seen).size).toBe(1);
  });
  function Probe({ text, k }: { text: string; k?: string }) {
    const { screen: s } = useMdScreen(text, "p.md", 0);
    return <div data-testid="o" data-k={k}>{s?.html}</div>;
  }
  it("image_fetched_once_per_key", async () => {
    api.mdRender.mockResolvedValue(screenOf({ html: '<img src="img/0" alt="a">', images: [{ name: "a", key: "k1", mime: "image/png" }] }));
    const { rerender } = render(<Probe text="1" />);
    await waitFor(() => expect(screen.getByTestId("o").textContent).toContain("blob:u1"));
    rerender(<Probe text="2" />);
    await waitFor(() => expect(api.mdRender).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.getByTestId("o").textContent).toContain("blob:u1"));
    expect(api.mdImage).toHaveBeenCalledTimes(1);
    expect(URL.createObjectURL).toHaveBeenCalledTimes(1);
  });
  it("unused urls are revoked when a newer screen drops the image", async () => {
    api.mdRender.mockResolvedValueOnce(screenOf({ html: '<img src="img/0">', images: [{ name: "a", key: "k1", mime: "image/png" }] })).mockResolvedValueOnce(screenOf({ html: "<p>none</p>" }));
    const { rerender } = render(<Probe text="1" />);
    await waitFor(() => expect(screen.getByTestId("o").textContent).toContain("blob:u1"));
    rerender(<Probe text="2" />);
    await waitFor(() => expect(screen.getByTestId("o").textContent).toContain("none"));
    expect(URL.revokeObjectURL).toHaveBeenCalledWith("blob:u1");
  });
  it("a stale response is ignored", async () => {
    let first!: (s: MdScreen) => void;
    api.mdRender.mockReturnValueOnce(new Promise<MdScreen>((r) => { first = r; })).mockResolvedValueOnce(screenOf({ html: "<p>new</p>" }));
    const { rerender } = render(<Probe text="1" />);
    await waitFor(() => expect(api.mdRender).toHaveBeenCalledTimes(1));
    rerender(<Probe text="2" />);
    await waitFor(() => expect(screen.getByTestId("o").textContent).toBe("<p>new</p>"));
    await act(async () => first(screenOf({ html: "<p>old</p>" })));
    expect(screen.getByTestId("o").textContent).toBe("<p>new</p>");
  });
});

describe("MdReader fixes", () => {
  it("restores scroll after remount and does not store 0 on mount", async () => {
    const { unmount } = await reader();
    const h = document.querySelector(".md-host") as HTMLElement;
    h.scrollTop = 300;
    fireEvent.scroll(h);
    unmount();
    await reader();
    expect((document.querySelector(".md-host") as HTMLElement).scrollTop).toBe(300);
  });
  it("font size variables are whole pixels at scale 1.1", async () => {
    api.mdRender.mockResolvedValue(screenOf());
    render(<MdReader tab={{ id: 9, path: null, md: md({ fontScale: 1.1 }) }} onOpenLink={vi.fn()} />);
    const st = (document.querySelector(".md-host") as HTMLElement).style;
    const vars = ["--md-fs", "--md-lh", "--md-h1-fs", "--md-h1-lh", "--md-h2-fs", "--md-h2-lh", "--md-h3-fs", "--md-h3-lh", "--md-code-fs", "--md-code-lh"];
    for (const v of vars) expect(st.getPropertyValue(v)).toMatch(/^\d+px$/);
    expect(st.getPropertyValue("--md-fs")).toBe("15px");
  });
  it("context menu on a link is prevented", async () => {
    await reader();
    const ev = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
    screen.getByText("web").dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(true);
    const other = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
    document.getElementById("a")!.dispatchEvent(other);
    expect(other.defaultPrevented).toBe(false);
  });
  it("hash link moves focus to the heading", async () => {
    await reader();
    await userEvent.click(screen.getByText("in"));
    expect(document.activeElement).toBe(document.getElementById("b"));
  });
  it("shows an error note when render fails", async () => {
    api.mdRender.mockRejectedValue(new Error("x"));
    render(<MdReader tab={tab()} onOpenLink={vi.fn()} />);
    expect(await screen.findByText(t("md.renderFailed"))).toBeInTheDocument();
  });
  it("revokes an image that resolves after unmount", async () => {
    let res!: (b: ArrayBuffer) => void;
    api.mdImage.mockReturnValue(new Promise<ArrayBuffer>((r) => { res = r; }));
    api.mdRender.mockResolvedValue(screenOf({ html: '<img src="img/0">', images: [{ name: "a", key: "k", mime: "image/png" }] }));
    const { unmount } = render(<MdReader tab={tab()} onOpenLink={vi.fn()} />);
    await waitFor(() => expect(api.mdImage).toHaveBeenCalled());
    unmount();
    await act(async () => res(new ArrayBuffer(1)));
    expect(URL.revokeObjectURL).toHaveBeenCalledWith("blob:u1");
  });
});

describe("mdLeft", () => {
  it("centres the card, pushing right only as far as the TOC needs", () => {
    expect(mdLeft(1180, 848, 196)).toBe(0); // 166 boş yer < İçindekiler: kart sağa itilmez, sola yaslı grup
    expect(mdLeft(1400, 848, 196)).toBe(80); // kart: 80+196 = 276 = floor((1400-848)/2)
    expect(mdLeft(1181, 848, 0)).toBe(166); // İçindekiler yok: grup yerine kart ortalanır, aşağı yuvarlanır
  });
});

/** jsdom'da CSS Custom Highlight API yok: Map + basit Highlight sınıfı. */
class FakeHighlight { ranges: Range[]; constructor(...r: Range[]) { this.ranges = r; } }
describe("MdReader search", () => {
  const hl = new Map<string, FakeHighlight>();
  beforeEach(() => {
    hl.clear();
    (globalThis as { CSS?: unknown }).CSS = { highlights: hl };
    (globalThis as { Highlight?: unknown }).Highlight = FakeHighlight;
  });
  it("reader_highlights_and_steps", async () => {
    api.mdRender.mockResolvedValue(screenOf({ html: "<h1>Ab</h1><p>ab <b>AB</b> x</p>", headings: [{ level: 1, text: "Ab", id: "a" }] }));
    const onTotal = vi.fn();
    const r = render(<MdReader tab={tab()} onOpenLink={vi.fn()} query="ab" current={0} onTotal={onTotal} />);
    await waitFor(() => expect(onTotal).toHaveBeenLastCalledWith(3));
    expect(hl.get("md-hit")!.ranges).toHaveLength(3);
    expect(hl.get("md-hit-cur")!.ranges).toHaveLength(1);
    const first = hl.get("md-hit-cur")!.ranges[0];
    expect(first.startContainer.parentElement!.tagName).toBe("H1");
    r.rerender(<MdReader tab={tab()} onOpenLink={vi.fn()} query="ab" current={2} onTotal={onTotal} />);
    expect(hl.get("md-hit-cur")!.ranges[0].startContainer.parentElement!.tagName).toBe("B");
    r.rerender(<MdReader tab={tab()} onOpenLink={vi.fn()} query="" current={0} onTotal={onTotal} />);
    expect(hl.has("md-hit")).toBe(false);
    expect(hl.has("md-hit-cur")).toBe(false);
    expect(onTotal).toHaveBeenLastCalledWith(0);
  });
  it("reload replaces the card, rebuilds the ranges and updates the counter", async () => {
    api.mdRender.mockResolvedValue(screenOf({ html: "<p>ab</p>\n<p>son</p>\n" }));
    const onTotal = vi.fn();
    const r = render(<MdReader tab={tab()} onOpenLink={vi.fn()} query="ab" current={0} onTotal={onTotal} />);
    await waitFor(() => expect(onTotal).toHaveBeenLastCalledWith(1));
    const kept = document.querySelector(".md-card")!.lastElementChild;
    api.mdRender.mockResolvedValue(screenOf({ html: "<p>ab ab</p>\n<p>son</p>\n" }));
    r.rerender(<MdReader tab={tab({ text: "2" })} onOpenLink={vi.fn()} query="ab" current={0} onTotal={onTotal} />);
    await waitFor(() => expect(onTotal).toHaveBeenLastCalledWith(2));
    const card = document.querySelector(".md-card")!;
    expect(card.innerHTML).toBe("<p>ab ab</p>\n<p>son</p>\n");
    expect(card.lastElementChild).not.toBe(kept); // okuma görünümü toptan değiştirir
    expect(hl.get("md-hit")!.ranges).toHaveLength(2);
    for (const range of hl.get("md-hit")!.ranges) expect(card.contains(range.startContainer)).toBe(true);
  });
  it("reader_matches_across_inline_nodes_and_whitespace", async () => {
    api.mdRender.mockResolvedValue(screenOf({ html: "<p><b>Yada</b>taş</p><p>foo\nbar</p><p>x<br>y</p><p>foo</p><p>bar</p><pre>a\n\nb</pre>" }));
    const total = async (query: string) => {
      const onTotal = vi.fn();
      const r = render(<MdReader tab={tab()} onOpenLink={vi.fn()} query={query} current={0} onTotal={onTotal} />);
      await waitFor(() => expect(document.querySelector(".md-card")!.innerHTML).not.toBe(""));
      await new Promise((res) => setTimeout(res, 250)); // arama gecikmesi
      const n = onTotal.mock.calls.at(-1)![0] as number;
      r.unmount();
      return n;
    };
    expect(await total("yadataş")).toBe(1); // <b> sınırını aşar
    expect(await total("foo bar")).toBe(1); // \n tek boşluk
    expect(await total("x y")).toBe(1); // <br> tek boşluk
    expect(await total("foobar")).toBe(0); // bloklar arası eşleşme yok
    expect(await total("a b")).toBe(0); // <pre> içinde boşluk korunur
    expect(await total("a\n\nb")).toBe(1);
  });
  it("reader_search_ignores_toc", async () => {
    api.mdRender.mockResolvedValue(screenOf({ html: '<h1 id="a">Ab</h1>', headings: [{ level: 1, text: "Ab", id: "a" }] }));
    const onTotal = vi.fn();
    render(<MdReader tab={tab()} onOpenLink={vi.fn()} query="ab" current={0} onTotal={onTotal} />);
    await waitFor(() => expect(onTotal).toHaveBeenLastCalledWith(1)); // içindekiler listesindeki "Ab" sayılmaz
  });
});

describe("MdReader code copy", () => {
  const CODE = '<p>x</p><pre><code>a = 1\n  b\n</code></pre>';
  const writeText = vi.fn(async (_: string) => {});
  beforeEach(() => Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true }));

  it("copies the exact text, adds none to the article and does not change after the click", async () => {
    await reader({ html: CODE });
    const card = document.querySelector(".md-card")!, btn = screen.getByRole("button", { name: t("md.copyCode") });
    expect(card.textContent).toBe("xa = 1\n  b\n");
    const before = btn.outerHTML;
    await act(async () => { fireEvent.click(btn); });
    expect(writeText).toHaveBeenCalledWith("a = 1\n  b");
    expect(btn.outerHTML).toBe(before);
  });
  it("each button copies its own block", async () => {
    await reader({ html: '<pre><code>one\n</code></pre><pre><code>two\n</code></pre>' });
    const [first, second] = screen.getAllByRole("button", { name: t("md.copyCode") });
    await act(async () => { fireEvent.click(second); });
    expect(writeText).toHaveBeenLastCalledWith("two");
    await act(async () => { fireEvent.click(first); });
    expect(writeText).toHaveBeenLastCalledWith("one");
  });
  it("is absent in the preview", async () => {
    await reader({ html: CODE }, vi.fn(), true);
    expect(screen.queryByRole("button", { name: t("md.copyCode") })).toBeNull();
  });
});
