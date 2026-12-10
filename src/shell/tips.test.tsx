import { readFileSync } from "node:fs";
import { fireEvent, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setLang } from "../i18n";
import { TitleBar } from "./TitleBar";

beforeEach(() => setLang("tr"));
afterEach(() => vi.restoreAllMocks());

function bar() {
  const long = "çok-uzun-bir-sözleşme-adı-kısaltılacak-kadar-uzun.pdf";
  return render(
    <TitleBar tabs={[{ id: 1, title: long, dirty: true }, { id: 2, title: "b.pdf", dirty: false, saving: true }]} activeId={1}
      onActivate={vi.fn()} onMove={vi.fn()} onClose={vi.fn()} onNew={vi.fn()} onToggleSettings={vi.fn()} canUndo canRedo onUndo={vi.fn()} onRedo={vi.fn()}
      canPrint onPrint={vi.fn()} canSave canSaveAs onSave={vi.fn()} onSaveAs={vi.fn()} thumbsOpen={false} onToggleThumbs={vi.fn()} searchOpen={false} onToggleSearch={vi.fn()} />,
  );
}

describe("ipuçları", () => {
  it("titlebar_buttons_have_no_native_title", () => {
    const { container } = bar();
    expect(container.querySelectorAll("[title]")).toHaveLength(0);
    container.querySelectorAll("button").forEach((b) => {
      if (!b.closest(".wc")) { expect(b.getAttribute("data-tip")).toBeTruthy(); expect(b.getAttribute("aria-label") ?? b.textContent).toBeTruthy(); }
    });
  });

  it("tab_name_tip_is_full_name", () => {
    const { container } = bar();
    const btn = container.querySelector(".tabbtn")!;
    expect(btn.getAttribute("data-tip")).toBe("çok-uzun-bir-sözleşme-adı-kısaltılacak-kadar-uzun.pdf");
    expect(readFileSync("src/styles/base.css", "utf8")).toMatch(/\.tabbtn::after[^{]*\{content:attr\(data-tip\)/);
  });

  it("tab_tip_x_comes_from_the_tab_rect_clamped_in_window", () => {
    const { container } = bar();
    const tab = container.querySelector<HTMLElement>(".tab")!, btn = container.querySelector<HTMLElement>(".tabbtn")!, x = container.querySelector<HTMLElement>(".x")!;
    vi.spyOn(window, "getComputedStyle").mockReturnValue({ width: "200px" } as CSSStyleDeclaration);
    const at = (left: number, el = btn, fire: (n: Element) => void = fireEvent.pointerOver) => { tab.getBoundingClientRect = () => ({ left } as DOMRect); fire(el); return el.style.getPropertyValue("--tip-x"); };
    expect(at(325.4)).toBe("325px"); // sekmenin sol kenarı, tam piksel
    expect(at(window.innerWidth + 400)).toBe(`${window.innerWidth - 200}px`); // pencere dışına taşmaz
    expect(at(-30)).toBe("0px");
    expect(at(77.6, btn, fireEvent.focus)).toBe("78px"); // klavye odağı
    x.getBoundingClientRect = () => ({ left: 41.2 } as DOMRect); // kapat düğmesi kendi kenarından
    expect(at(0, x)).toBe("41px");
  });

  it("tab_tip_is_replaced_when_the_strip_scrolls_under_hover_or_focus", () => {
    const { container } = bar();
    const tab = container.querySelector<HTMLElement>(".tab")!, btn = container.querySelector<HTMLElement>(".tabbtn")!, x = container.querySelector<HTMLElement>(".x")!;
    vi.spyOn(window, "getComputedStyle").mockReturnValue({ width: "100px" } as CSSStyleDeclaration);
    const strip = container.querySelector<HTMLElement>(".tabs")!;
    const rect = (left: number) => { tab.getBoundingClientRect = () => ({ left } as DOMRect); x.getBoundingClientRect = () => ({ left } as DOMRect); };
    for (const el of [btn, x]) {
      rect(200); fireEvent.pointerOver(el);
      expect(el.style.getPropertyValue("--tip-x")).toBe("200px");
      rect(150); // şerit kaydı; imleç/odak aynı öğede
      vi.spyOn(strip, "querySelectorAll").mockReturnValue([el] as unknown as NodeListOf<HTMLElement>);
      fireEvent.scroll(strip);
      expect(el.style.getPropertyValue("--tip-x")).toBe("150px");
    }
  });

  it("md_split_rows_are_bounded_so_the_editor_scrolls", () => {
    const css = readFileSync("src/markdown/md.css", "utf8");
    expect(css).toMatch(/\.md-split\{[^}]*grid-template-rows:minmax\(0,1fr\)/);
    expect(css).toMatch(/\.md-editor-pane\{[^}]*min-height:0/);
  });

  it("mk_ring_token_is_1px", () => {
    const tokens = readFileSync("src/styles/tokens.css", "utf8");
    expect(tokens).toMatch(/--mk-size:\s*7px/);
    expect(tokens).toMatch(/--mk-ring:\s*1px/);
    expect(tokens).toMatch(/--thumb-outline:\s*2px/);
    expect(readFileSync("src/styles/base.css", "utf8")).toMatch(/\.th \.mk\{[^}]*0 0 0 var\(--mk-ring\)/);
  });

  it("fmain_dim_is_on_children_not_parent", () => {
    const css = readFileSync("src/styles/base.css", "utf8");
    expect(css).not.toMatch(/\.fly \.fmain\[aria-disabled=true\]\{[^}]*opacity/);
    expect(css).toMatch(/\.fly \.fmain\[aria-disabled=true\]>\*\{opacity:var\(--opacity-disabled\)/);
  });
});
