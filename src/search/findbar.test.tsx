import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, type Mock, vi } from "vitest";
import { setLang } from "../i18n";
import { FindBar } from "./FindBar";

beforeEach(() => setLang("tr"));
function bar(over: Partial<Parameters<typeof FindBar>[0]> = {}) {
  const p = { query: "a", onQuery: vi.fn(), current: 0, total: 0, done: true, onPrev: vi.fn(), onNext: vi.fn(), onClose: vi.fn() };
  Object.assign(p, over);
  render(<FindBar {...p} />);
  return p as typeof p & { onPrev: Mock; onNext: Mock; onClose: Mock };
}

describe("FindBar", () => {
  it("counter is announced once when the search finishes", async () => {
    const p = { query: "a", onQuery: vi.fn(), current: 0, total: 1, done: false, onPrev: vi.fn(), onNext: vi.fn(), onClose: vi.fn() };
    const { rerender } = render(<FindBar {...p} />);
    const status = screen.getByRole("status");
    expect(status).toBeEmptyDOMElement();
    rerender(<FindBar {...p} total={12} />);
    expect(status).toBeEmptyDOMElement();
    expect(screen.getByText("1 / 12")).toBeInTheDocument();
    rerender(<FindBar {...p} total={27} done />);
    expect(status).toHaveTextContent("1 / 27");
    rerender(<FindBar {...p} total={27} current={1} done />);
    expect(status).toHaveTextContent("2 / 27");
    rerender(<FindBar {...p} query="b" total={1} />);
    expect(status).toBeEmptyDOMElement();
    await userEvent.click(screen.getByRole("button", { name: "Sonraki sonuç" }));
    expect(p.onNext).toHaveBeenCalledOnce();
    expect(status).toHaveTextContent("1 / 1");
  });
  it("shows the count and steps with Enter / Shift+Enter, closes with Escape", async () => {
    const p = bar({ current: 2, total: 27 }); expect(screen.getByRole("status")).toHaveTextContent("3 / 27");
    const box = screen.getByRole("searchbox", { name: "Belgede ara" });
    await userEvent.type(box, "{Enter}"); await userEvent.type(box, "{Shift>}{Enter}{/Shift}"); await userEvent.type(box, "{Escape}");
    expect([p.onNext.mock.calls.length, p.onPrev.mock.calls.length, p.onClose.mock.calls.length]).toEqual([1, 1, 1]);
  });
  it("no results is said quietly and disables stepping", () => {
    bar({ query: "ödenmemiş", total: 0, done: true });
    expect(screen.getByRole("status")).toHaveTextContent("Sonuç bulunamadı"); expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByRole("button", { name: "Sonraki sonuç" })).toBeDisabled();
  });
  it("a capped result count is shown as approximate", () => {
    bar({ current: 0, total: 10_000, capped: true }); expect(screen.getByRole("status")).toHaveTextContent("1 / 10000+");
  });
  it("while searching with no hits yet the count is empty", () => {
    bar({ query: "x", total: 0, done: false }); expect(screen.queryByText("Sonuç bulunamadı")).toBeNull();
  });
});
