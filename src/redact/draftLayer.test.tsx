import { act, fireEvent, render, screen } from "@testing-library/react";
import { createRef } from "react";
import { expect, it, vi } from "vitest";
import type { DraftOp, DraftView, TextLine } from "../api/core";
import { t } from "../i18n";
import { DraftLayer } from "./DraftLayer";
import { initialRedactState } from "./redact";

const draft: DraftView = { id: 5, page: 2, rect: { x: 10, y: 20, w: 30, h: 10 }, fill: "white" };
const line = (y: number): TextLine => ({ chars: [{
  c: "A",
  quad: { ul: { x: 10, y }, ur: { x: 20, y }, ll: { x: 10, y: y + 8 }, lr: { x: 20, y: y + 8 } },
}] });

function setup(overrides: Partial<React.ComponentProps<typeof DraftLayer>> = {}) {
  const onOp = vi.fn<(op: DraftOp) => void>();
  const onSelect = vi.fn();
  const readText = vi.fn(async () => [line(20), line(40)]);
  const view = render(<DraftLayer index={2} size={{ widthPt: 200, heightPt: 100 }} k={1}
    state={{ ...initialRedactState, fill: "black" }} cancelRef={createRef()}
    drafts={[]} locked={false} onOp={onOp} onSelect={onSelect} readText={readText} {...overrides} />);
  const layer = view.container.querySelector(".draft-layer") as HTMLElement;
  return { layer, onOp, onSelect, readText };
}

async function drag(from: Element, layer: Element, a: [number, number], b: [number, number]) {
  await act(async () => {
    fireEvent.pointerDown(from, { pointerId: 1, button: 0, clientX: a[0], clientY: a[1] });
    fireEvent.pointerMove(layer, { pointerId: 1, clientX: b[0], clientY: b[1] });
    fireEvent.pointerUp(layer, { pointerId: 1, clientX: b[0], clientY: b[1] });
  });
}

it("area drag adds one draft with current fill", async () => {
  const { layer, onOp } = setup();
  await drag(layer, layer, [40, 35], [10, 20]);
  expect(onOp).toHaveBeenCalledExactlyOnceWith({ add: [{ page: 2, rect: { x: 10, y: 20, w: 30, h: 15 }, fill: "black" }] });
});

it("tiny drag adds nothing", async () => {
  const { layer, onOp } = setup();
  await drag(layer, layer, [10, 20], [12, 22]);
  expect(onOp).not.toHaveBeenCalled();
});

it("text-only draft and preview show a strike line and persist their fill", () => {
  const { layer, onOp } = setup({
    state: { ...initialRedactState, fill: "textOnly" },
    drafts: [{ ...draft, fill: "textOnly" }],
  });
  const box = screen.getByRole("button", { name: t("redact.draftLabel") });
  expect(box).toHaveClass("draft-box", "textOnly");
  expect(box.querySelector(".draft-strike")).toHaveAttribute("aria-hidden", "true");
  fireEvent.pointerDown(layer, { pointerId: 1, button: 0, clientX: 50, clientY: 20 });
  fireEvent.pointerMove(layer, { pointerId: 1, clientX: 81, clientY: 35 });
  expect(layer.querySelector(".draft-preview.textOnly .draft-strike")).toBeInTheDocument();
  fireEvent.pointerUp(layer, { pointerId: 1, clientX: 81, clientY: 35 });
  expect(onOp).toHaveBeenCalledExactlyOnceWith({ add: [{ page: 2, rect: { x: 50, y: 20, w: 31, h: 15 }, fill: "textOnly" }] });
});

it("text select adds one draft per line in one call", async () => {
  const { layer, onOp, readText } = setup({ state: { ...initialRedactState, tool: "text" } });
  await drag(layer, layer, [10, 22], [20, 43]);
  expect(readText).toHaveBeenCalledOnce();
  expect(onOp).toHaveBeenCalledExactlyOnceWith({ add: [20, 40].map((y) => ({
    page: 2, rect: { x: 10, y, w: 10, h: 8 }, fill: "white",
  })) });
});

it("no selection on page without text", async () => {
  const { layer, onOp } = setup({ state: { ...initialRedactState, tool: "text" }, readText: async () => [] });
  await drag(layer, layer, [10, 22], [20, 43]);
  expect(onOp).not.toHaveBeenCalled();
});

it("click selects, drag moves, corner resizes", async () => {
  const { layer, onSelect, onOp } = setup({ drafts: [draft], selected: draft.id });
  const button = screen.getByRole("button", { name: t("redact.draftLabel"), pressed: true });
  await drag(button, layer, [12, 22], [12, 22]);
  expect(onSelect).toHaveBeenCalledWith(draft);
  expect(onOp).not.toHaveBeenCalled();
  await drag(button, layer, [12, 22], [18, 27]);
  expect(onOp).toHaveBeenNthCalledWith(1, { update: { ...draft, rect: { ...draft.rect, x: 16, y: 25 } } });
  const corner = button.querySelector('[data-corner="br"]')!;
  await drag(corner, layer, [40, 30], [50, 42]);
  expect(onOp).toHaveBeenNthCalledWith(2, { update: { ...draft, rect: { ...draft.rect, w: 40, h: 22 } } });
});

it("scales display-frame draft rectangles to CSS pixels", () => {
  setup({ drafts: [draft], size: { widthPt: 100, heightPt: 200 }, k: 1.75 });
  const button = screen.getByRole("button", { name: t("redact.draftLabel") });
  expect(button).toHaveStyle({ left: "18px", top: "35px", width: "52px", height: "18px" });
});

it("pointer jitter on a draft or its handle selects without editing", async () => {
  const { layer, onOp, onSelect } = setup({ drafts: [draft], selected: draft.id, k: 0.5 });
  const button = screen.getByRole("button", { name: t("redact.draftLabel") });
  await drag(button, layer, [7, 12], [9, 13]);
  await drag(button.querySelector('[data-corner="br"]')!, layer, [20, 15], [22, 16]);
  expect(onSelect).toHaveBeenCalledWith(draft);
  expect(onOp).not.toHaveBeenCalled();
  await drag(button, layer, [7, 12], [10, 12]);
  expect(onOp).toHaveBeenCalledExactlyOnceWith({ update: { ...draft, rect: { ...draft.rect, x: 16 } } });
});

it("losing pointer capture cancels the gesture and allows another drag", async () => {
  const { layer, onOp } = setup();
  fireEvent.pointerDown(layer, { pointerId: 1, button: 0, clientX: 10, clientY: 20 });
  fireEvent.pointerMove(layer, { pointerId: 1, clientX: 40, clientY: 35 });
  fireEvent.lostPointerCapture(layer, { pointerId: 1 });
  fireEvent.pointerUp(layer, { pointerId: 1, clientX: 40, clientY: 35 });
  expect(onOp).not.toHaveBeenCalled();
  await drag(layer, layer, [15, 20], [35, 40]);
  expect(onOp).toHaveBeenCalledOnce();
});

it("releasing pointer capture after pointerup preserves pending text selection", async () => {
  let resolve!: (lines: TextLine[]) => void;
  const text = new Promise<TextLine[]>((done) => { resolve = done; });
  const { layer, onOp } = setup({ state: { ...initialRedactState, tool: "text" }, readText: () => text });
  await drag(layer, layer, [10, 22], [20, 43]);
  fireEvent.lostPointerCapture(layer, { pointerId: 1 });
  await act(async () => { resolve([line(20), line(40)]); });
  expect(onOp).toHaveBeenCalledOnce();
});

it("layer locked while saving", async () => {
  const { layer, onOp, onSelect } = setup({ drafts: [draft], selected: draft.id, locked: true });
  const button = screen.getByRole("button", { name: t("redact.draftLabel") });
  expect(button).toHaveAttribute("aria-disabled", "true");
  expect(button).toHaveAttribute("tabindex", "-1");
  expect(layer).toHaveClass("locked");
  await drag(button, layer, [12, 22], [18, 27]);
  await drag(layer, layer, [10, 20], [40, 50]);
  expect(onOp).not.toHaveBeenCalled();
  expect(onSelect).not.toHaveBeenCalled();
});
