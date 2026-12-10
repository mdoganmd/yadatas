import { act, fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { usePointerReorder } from "./usePointerReorder";

const onDrop = vi.fn(), onSheetEscape = vi.fn(), onCardClick = vi.fn();
let setItems: (l: string[]) => void = () => {};

function Grid({ skip }: { skip?: string }) {
  const [items, set] = useState(["a", "b", "c"]);
  setItems = set;
  const { dragging, bind } = usePointerReorder({ enabled: true, list: items, cardSel: ".card", onDrop, clean: () => {}, skip });
  return (
    <div role="list" onKeyDown={onSheetEscape}>
      {items.map((x, i) => <div key={x} role="listitem" className={`card${dragging === i ? " is-ghost" : ""}`} onClick={() => onCardClick(x)} {...bind(i)}>{x}<button type="button">btn{x}</button></div>)}
    </div>
  );
}

const cards = () => screen.getAllByRole("listitem");
const floating = () => document.querySelector(".is-floating");
const down = (el: Element, x = 50) => fireEvent.pointerDown(el, { button: 0, pointerId: 1, clientX: x, clientY: 0 });
const move = (el: Element, x = 60) => fireEvent.pointerMove(el, { pointerId: 1, clientX: x, clientY: 0 });
const up = (el: Element, x = 60) => fireEvent.pointerUp(el, { pointerId: 1, clientX: x, clientY: 0 });
/** Escape'in pencereye (yakalama aşaması) ulaşıp ulaşmadığı: sürükleme dinleyicisi onu yutmalıdır. */
const escapeReaches = () => { const f = vi.fn(); document.addEventListener("keydown", f); fireEvent.keyDown(document.body, { key: "Escape" }); document.removeEventListener("keydown", f); return f.mock.calls.length > 0; };

beforeEach(() => { vi.useFakeTimers(); onDrop.mockClear(); onCardClick.mockClear(); document.elementFromPoint = () => cards()[2]; });
afterEach(() => vi.useRealTimers());

describe("usePointerReorder", () => {
  it("skip option lets a press on a button start a drag", () => {
    const { unmount } = render(<Grid />);
    down(screen.getByText("btna")); move(cards()[0]);
    expect(floating()).toBeNull(); // varsayılan: düğmeden başlayan basış sürüklemez
    up(cards()[0]); unmount();
    render(<Grid skip=".x" />);
    down(screen.getByText("btna")); move(cards()[0]); up(cards()[0]);
    expect(onDrop).toHaveBeenCalledWith(0, 3);
  });

  it("drops with the dragged and target indexes", () => {
    render(<Grid />);
    down(cards()[0]); move(cards()[0]); up(cards()[0]);
    expect(onDrop).toHaveBeenCalledWith(0, 3);
    expect(floating()).toBeNull();
  });

  it("a list change during a drag cancels it: release moves nothing, clone is gone, Escape reaches the page again", () => {
    render(<Grid />);
    down(cards()[0]); move(cards()[0]);
    expect(floating()).not.toBeNull();
    act(() => setItems(["b", "c"])); // dragged card unmounts
    expect(floating()).toBeNull();
    up(cards()[1]); // bırakma başka karta düşer
    expect(onDrop).not.toHaveBeenCalled();
    expect(escapeReaches()).toBe(true);
  });

  it("a release on a gap after a list change still clears the state, and the next press can drag", () => {
    render(<Grid />);
    down(cards()[0]); move(cards()[0]);
    act(() => setItems(["b", "c"]));
    fireEvent.pointerUp(document.body, { pointerId: 1, clientX: 60, clientY: 0 });
    act(() => { vi.runAllTimers(); });
    document.elementFromPoint = () => cards()[1];
    down(cards()[0]); move(cards()[0]); up(cards()[0]);
    expect(onDrop).toHaveBeenCalledWith(0, 2);
  });

  it("lost pointer capture cancels the drag", () => {
    render(<Grid />);
    down(cards()[0]); move(cards()[0]);
    fireEvent(cards()[0], new PointerEvent("lostpointercapture", { bubbles: true, pointerId: 1 }));
    expect(floating()).toBeNull();
    up(cards()[0]);
    expect(onDrop).not.toHaveBeenCalled();
    expect(escapeReaches()).toBe(true);
  });

  it("a later click is delivered after a drag and after an Escape cancel", () => {
    render(<Grid />);
    down(cards()[0]); move(cards()[0]); up(cards()[0]);
    fireEvent.click(cards()[0]); // sürüklemeyi izleyen tıklama yutulur
    expect(onCardClick).not.toHaveBeenCalled();
    act(() => { vi.runAllTimers(); });
    fireEvent.click(cards()[1]);
    expect(onCardClick).toHaveBeenCalledTimes(1);
    down(cards()[0]); move(cards()[0]);
    fireEvent.keyDown(window, { key: "Escape" });
    up(cards()[0]);
    act(() => { vi.runAllTimers(); });
    fireEvent.click(cards()[2]);
    expect(onCardClick).toHaveBeenCalledTimes(2);
  });
});
