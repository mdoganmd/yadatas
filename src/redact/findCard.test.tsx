import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { findText, FIND_MAX_HITS, type DraftOp, type DraftView, type FindHit, type FindResult } from "../api/core";
import { setLang } from "../i18n";
import { FindCard, type FindDraftResult } from "./FindCard";

vi.mock("../api/core", async (original) => ({ ...await original<typeof import("../api/core")>(), findText: vi.fn() }));
const find = vi.mocked(findText);
const rect = { x: 20, y: 40, w: 60, h: 10 };
const hit = (text: string, page = 0, rects = [rect]): FindHit => ({ text, page, rects });
const result = (hits: FindHit[], extra: Partial<FindResult> = {}): FindResult =>
  ({ hits, failedPages: [], noTextPages: [], hiddenHits: 0, truncated: false, ...extra });
const field = () => screen.getByRole("textbox", { name: "Text or pattern to find" });
const button = (name: string) => screen.getByRole("button", { name });
const check = (name: string) => screen.getByRole("checkbox", { name });
const tick = (ms = 250) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
const type = (value: string) => fireEvent.change(field(), { target: { value } });

function setup(found: FindResult, keys = ["0:0:0", "0:1:0"]) {
  find.mockResolvedValue(found);
  let drafts: DraftView[] = [];
  let id = 50;
  let props = {
    docId: 3, keys, pages: keys.map((key) => /:(90|270)$/.test(key)
      ? { widthPt: 800, heightPt: 600 } : { widthPt: 600, heightPt: 800 }),
    revision: 0, fill: "black" as const, locked: false, marks: new Map<string, Set<number>>(),
    onJump: vi.fn(), onError: vi.fn(),
    onEdit: vi.fn((ops: DraftOp[], onResult?: FindDraftResult) => {
      ops.forEach((op, index) => {
        const previous = drafts;
        if ("add" in op) {
          // Çekirdek, aynı kaynak sayfanın kopyalarında aynı kimliği gösterir.
          const added = op.add.flatMap((entry) => {
            const newId = ++id;
            const sourcePage = (key: string) => key.split(":").slice(0, 2).join(":");
            return keys.flatMap((key, page) => sourcePage(key) === sourcePage(keys[entry.page]) ? [{ ...entry, page, id: newId }] : []);
          });
          drafts = [...drafts, ...added].sort((a, b) => a.page - b.page);
        } else if ("delete" in op) drafts = drafts.filter((d) => !op.delete.includes(d.id));
        onResult?.(drafts, previous, index);
      });
      update(drafts);
    }),
  };
  const view = render(<FindCard {...props} drafts={drafts} />);
  function update(next: DraftView[]) {
    drafts = next;
    view.rerender(<FindCard {...props} drafts={next} />);
  }
  return { ...props, update, currentDrafts: () => drafts, changePages(keys: string[]) {
    props = { ...props, keys, pages: props.pages.slice(0, keys.length) };
    update(drafts);
  } };
}

beforeEach(() => { setLang("en"); vi.useFakeTimers(); find.mockReset(); });
afterEach(() => vi.useRealTimers());

it("typing searches after debounce", async () => {
  setup(result([hit("Name")]));
  type("Na");
  await tick(200);
  type("Name");
  await tick(249);
  expect(find).not.toHaveBeenCalled();
  await tick(1);
  expect(find).toHaveBeenCalledExactlyOnceWith(3, { text: "Name" }, FIND_MAX_HITS);
  expect(screen.getByText("1 result")).toBeInTheDocument();
});

it("drops a late answer for an older query", async () => {
  setup(result([]));
  let resolveOld!: (value: FindResult) => void;
  let resolveNew!: (value: FindResult) => void;
  find.mockReturnValueOnce(new Promise((resolve) => { resolveOld = resolve; }))
    .mockReturnValueOnce(new Promise((resolve) => { resolveNew = resolve; }));
  type("Old"); await tick();
  type("New"); await tick();
  await act(async () => { resolveNew(result([hit("New")])); });
  await act(async () => { resolveOld(result([hit("Old")])); });
  expect(button("New Page 1")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Old Page 1" })).toBeNull();
});

it("keeps previous rows and notes visible but inert while pages are searched again", async () => {
  const { changePages, onJump, onEdit } = setup(result([hit("Name", 1)], { hiddenHits: 2 }));
  type("Name"); await tick();
  let resolve!: (value: FindResult) => void;
  find.mockReturnValueOnce(new Promise((done) => { resolve = done; }));
  changePages(["0:1:0"]);
  await tick();
  expect(find).toHaveBeenCalledTimes(2);
  expect(screen.getByText("1 result")).toBeInTheDocument();
  expect(screen.getByText("2 results are outside the visible page and cannot be marked.")).toBeInTheDocument();
  for (const action of [button("Name Page 2"), check("Name Page 2"), button("Mark all")]) {
    expect(action).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(action);
  }
  expect(onJump).not.toHaveBeenCalled();
  expect(onEdit).not.toHaveBeenCalled();
  const newHit = hit("Name");
  await act(async () => { resolve(result([newHit])); });
  expect(screen.queryByRole("button", { name: "Name Page 2" })).toBeNull();
  fireEvent.click(button("Name Page 1"));
  expect(onJump).toHaveBeenCalledExactlyOnceWith(newHit);
});

it("pattern button searches pattern and shows its name", async () => {
  setup(result([]));
  await act(async () => { fireEvent.click(button("IBAN")); });
  expect(find).toHaveBeenCalledExactlyOnceWith(3, { pattern: "iban" }, FIND_MAX_HITS);
  expect(field()).toHaveValue("IBAN");
  expect(button("IBAN")).toHaveAttribute("aria-pressed", "true");
  type("N");
  expect(button("IBAN")).toHaveAttribute("aria-pressed", "false");
  await tick();
  expect(find).toHaveBeenLastCalledWith(3, { text: "N" }, FIND_MAX_HITS);
});

it("row click scrolls to hit", async () => {
  const match = hit("Name", 1);
  const { onJump, onEdit } = setup(result([match]));
  type("Name");
  await tick();
  fireEvent.click(button("Name Page 2"));
  expect(onJump).toHaveBeenCalledExactlyOnceWith(match);
  expect(onEdit).not.toHaveBeenCalled();
});

it("checking a row adds its drafts in one call; unchecking deletes them", async () => {
  const rects = [rect, { ...rect, y: 60 }];
  const { onEdit, onJump } = setup(result([hit("Name", 1, rects)]));
  type("Name");
  await tick();
  fireEvent.click(check("Name Page 2"));
  expect(onEdit.mock.calls[0][0]).toEqual([{ add: rects.map((rect) => ({ page: 1, rect, fill: "black" })) }]);
  expect(check("Name Page 2")).toBeChecked();
  fireEvent.click(check("Name Page 2"));
  expect(onEdit.mock.calls[1][0]).toEqual([{ delete: [51, 52] }]);
  expect(check("Name Page 2")).not.toBeChecked();
  expect(onEdit).toHaveBeenCalledTimes(2);
  expect(onJump).not.toHaveBeenCalled();
});

it("checkbox state follows undo", async () => {
  const { update, currentDrafts } = setup(result([hit("Name")]));
  type("Name");
  await tick();
  fireEvent.click(check("Name Page 1"));
  const added = currentDrafts();
  update([]);
  expect(check("Name Page 1")).not.toBeChecked();
  update([{ ...added[0], id: 8 }]);
  expect(check("Name Page 1")).not.toBeChecked();
  update(added);
  expect(check("Name Page 1")).toBeChecked();
});

it("mark all adds unchecked results in one call", async () => {
  const { onEdit } = setup(result([hit("First"), hit("Second", 1), hit("Third", 1, [{ ...rect, y: 80 }])]));
  type("name");
  await tick();
  fireEvent.click(check("First Page 1"));
  fireEvent.click(button("Mark all"));
  expect(onEdit.mock.calls[1][0]).toEqual([{ add: [
    { page: 1, rect, fill: "black" }, { page: 1, rect: { ...rect, y: 80 }, fill: "black" },
  ] }]);
  expect(button("Mark all")).toHaveAttribute("aria-disabled", "true");
});

it("no-text note shown when pages lack text", async () => {
  setup(result([hit("Name")], { noTextPages: [1] }));
  type("Name");
  await tick();
  expect(screen.getByText("Some pages have no searchable text; use the Area tool on those pages.")).toBeInTheDocument();
});

it("no results text", async () => {
  setup(result([]));
  expect(screen.queryByText("No results")).toBeNull();
  type("Name");
  await tick();
  expect(screen.getByText("No results")).toBeInTheDocument();
  expect(button("Mark all")).toHaveAttribute("aria-disabled", "true");
});

it.each([false, true])("shows failed pages and hidden hits separately, with truncation %s", async (truncated) => {
  setup(result([hit("Name")], { truncated, failedPages: [1], hiddenHits: 4 }));
  type("Name");
  await tick();
  expect(screen.getByText("Some pages could not be read; use the Area tool on those pages.")).toBeInTheDocument();
  expect(screen.getByText(truncated
    ? "At least 4 results are outside the visible page and cannot be marked."
    : "4 results are outside the visible page and cannot be marked.")).toBeInTheDocument();
  expect(!!screen.queryByText("Showing the first 1 results; narrow the search.")).toBe(truncated);
});

it.each([false, true])("uses singular English for one hidden hit, with truncation %s", async (truncated) => {
  setup(result([hit("Name")], { truncated, hiddenHits: 1 }));
  type("Name"); await tick();
  const message = "1 result is outside the visible page and cannot be marked.";
  expect(screen.getByText(truncated ? `At least ${message}` : message)).toBeInTheDocument();
});

it("splits mark all above 10,000 rectangles", async () => {
  const hits = Array.from({ length: 101 }, (_, i) =>
    hit(`Hit ${i}`, 0, Array.from({ length: 100 }, (_, j) => ({ ...rect, x: j * 4, y: i * 7 }))));
  const { onEdit } = setup(result(hits));
  type("Hit");
  await tick();
  fireEvent.click(button("Mark all"));
  expect(onEdit).toHaveBeenCalledOnce();
  expect(onEdit.mock.calls[0][0].map((op) => "add" in op && op.add.length)).toEqual([10_000, 100]);
  expect(button("Mark all")).toHaveAttribute("aria-disabled", "true");
});

it("keeps a single row atomic when it exceeds the core request limit", async () => {
  const rects = Array.from({ length: 10_001 }, (_, y) => ({ ...rect, y }));
  const { onEdit, onError } = setup(result([hit("Long match", 0, rects)]));
  type("Long match");
  await tick();
  fireEvent.click(check("Long match Page 1"));
  expect(onEdit).not.toHaveBeenCalled();
  expect(onError).toHaveBeenCalledOnce();
  expect(check("Long match Page 1")).not.toBeChecked();
});

it("mark all deduplicates rectangles on copies of the same source page", async () => {
  const { onEdit } = setup(result([hit("One"), hit("Copy", 1), hit("Other", 2)]), ["0:0:0:m1", "0:0:0:x:m1", "1:0:0"]);
  type("name");
  await tick();
  fireEvent.click(button("Mark all"));
  expect(onEdit.mock.calls[0][0]).toEqual([{ add: [{ page: 0, rect, fill: "black" }, { page: 2, rect, fill: "black" }] }]);
  expect(check("One Page 1")).toBeChecked();
  expect(check("Copy Page 2")).toBeChecked();
  expect(check("Other Page 3")).toBeChecked();
});

it.each([
  [90, { x: 751.99997, y: 20, w: 8, h: 60 }],
  [180, { x: 520, y: 751.99997, w: 60, h: 8 }],
  [270, { x: 40, y: 519.99997, w: 8, h: 60 }],
])("mark all deduplicates a %s° copy despite rounding differences", async (rotation, rotated) => {
  const original = { ...rect, h: 8 };
  const { onEdit } = setup(result([hit("Name", 0, [original]), hit("Name", 1, [rotated])]), ["0:0:0", `0:0:${rotation}`]);
  type("Name"); await tick();
  fireEvent.click(button("Mark all"));
  expect(onEdit.mock.calls[0][0]).toEqual([{ add: [{ page: 0, rect: original, fill: "black" }] }]);
  expect(check("Name Page 1")).toBeChecked();
  expect(check("Name Page 2")).toBeChecked();
});
