import { act, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { useSnapCenter } from "./useSnapCenter";

function Stack({ showCard }: { showCard: boolean }) {
  const ref = useSnapCenter<HTMLDivElement>();
  return <div data-testid="parent"><div ref={ref} data-testid="stack">
    <div data-testid="toolbar" />
    {showCard && <div data-testid="card" />}
  </div></div>;
}

it("recentres a resized toolbar inside an unchanged stack and releases removed children", async () => {
  let toolbarWidth = 300;
  const widths: Record<string, number> = { parent: 800, stack: 440, card: 440 };
  const measure = vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    const id = this.getAttribute("data-testid") ?? "";
    return new DOMRect(0, 0, id === "toolbar" ? toolbarWidth : widths[id] ?? 0, 0);
  });
  const observed = new Set<Element>();
  let notify!: () => void;
  const disconnect = vi.fn();
  vi.stubGlobal("ResizeObserver", class {
    constructor(callback: () => void) { notify = callback; }
    observe(el: Element) { observed.add(el); }
    unobserve(el: Element) { observed.delete(el); }
    disconnect = disconnect;
  });
  try {
    const { rerender, unmount } = render(<Stack showCard />);
    const toolbar = screen.getByTestId("toolbar");
    const card = screen.getByTestId("card");
    expect(toolbar.style.marginLeft).toBe("70px");
    expect(observed.has(toolbar)).toBe(true);
    expect(observed.has(card)).toBe(true);

    toolbarWidth = 322;
    notify();
    expect(toolbar.style.marginLeft).toBe("59px");

    await act(async () => { rerender(<Stack showCard={false} />); });
    expect(observed.has(card)).toBe(false);
    unmount();
    expect(disconnect).toHaveBeenCalledOnce();
  } finally {
    vi.unstubAllGlobals();
    measure.mockRestore();
  }
});
