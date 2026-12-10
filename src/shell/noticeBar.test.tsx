import { readFileSync } from "node:fs";
import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setLang } from "../i18n";
import { NOTICE_MS, NoticeBar, type Notice } from "./NoticeBar";

beforeEach(() => { setLang("tr"); vi.useFakeTimers({ shouldAdvanceTime: true }); });
afterEach(() => vi.useRealTimers());

const n = (over: Partial<Notice> = {}): Notice => ({ id: 1, text: "deneme", kind: "info", sticky: false, ...over });
const advance = (ms: number) => act(async () => { vi.advanceTimersByTime(ms); });

describe("NoticeBar", () => {
  it("the OCR progress fill is right on the first paint of a rebuilt pill", () => {
    vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(64);
    render(<NoticeBar notice={null} onDismiss={vi.fn()} progress={{ done: 6, total: 12, onCancel: vi.fn() }} />);
    expect(screen.getByRole("progressbar").querySelector("i")).toHaveStyle({ width: "32px" });
    vi.restoreAllMocks();
  });

  it("an ok notice has the success class and check icon", () => {
    render(<NoticeBar notice={n({ kind: "ok" })} onDismiss={vi.fn()} />);
    const pill = screen.getByRole("status");
    expect(pill).toHaveClass("ok");
    expect(pill.querySelector(".nb-ring .ic path")).toHaveAttribute("d", "M5 12.5l4.5 4.5L19 7");
  });

  it("info notice hides after 5 s", async () => {
    const onDismiss = vi.fn();
    render(<NoticeBar notice={n()} onDismiss={onDismiss} />);
    expect(screen.getByRole("status")).toHaveTextContent("deneme");
    await advance(NOTICE_MS - 10); expect(onDismiss).not.toHaveBeenCalled();
    await advance(20); expect(onDismiss).toHaveBeenCalledWith(1);
    expect(NOTICE_MS).toBe(5000);
  });

  it("hover pauses and leaving resumes from the remaining time", async () => {
    const onDismiss = vi.fn();
    render(<NoticeBar notice={n()} onDismiss={onDismiss} />);
    const pill = screen.getByRole("status");
    await advance(3000);
    fireEvent.mouseEnter(pill);
    await advance(10000); expect(onDismiss).not.toHaveBeenCalled();
    expect(pill.querySelector(".nb-ring")).toHaveClass("paused");
    fireEvent.mouseLeave(pill);
    await advance(1900); expect(onDismiss).not.toHaveBeenCalled();
    await advance(200); expect(onDismiss).toHaveBeenCalledWith(1);
  });

  it("error notice stays, has close button and role alert", async () => {
    const onDismiss = vi.fn();
    render(<NoticeBar notice={n({ kind: "error", sticky: true })} onDismiss={onDismiss} />);
    const a = screen.getByRole("alert");
    expect(a.querySelector(".nb-ring")).toBeNull();
    await advance(NOTICE_MS * 3); expect(onDismiss).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Kapat" }));
    expect(onDismiss).toHaveBeenCalledWith(1);
  });

  it("only one action button is rendered", async () => {
    const run = vi.fn();
    render(<NoticeBar notice={n({ action: { label: "Klasörü aç", run } })} onDismiss={vi.fn()} />);
    expect(screen.getAllByRole("button")).toHaveLength(1);
    await userEvent.click(screen.getByRole("button", { name: "Klasörü aç" }));
    expect(run).toHaveBeenCalledTimes(1);
  });

  it("link hover pauses the stored notice and lets the remaining time elapse after it clears", async () => {
    const onDismiss = vi.fn();
    const { rerender } = render(<NoticeBar notice={n()} onDismiss={onDismiss} />);
    await advance(2000);
    rerender(<NoticeBar notice={n()} hoverText="https://example.com/" onDismiss={onDismiss} />);
    const s = screen.getByRole("status");
    expect(s).toHaveTextContent("https://example.com/");
    expect(s.querySelector(".nb-ring")).toBeNull();
    await advance(NOTICE_MS * 2);
    expect(onDismiss).not.toHaveBeenCalled();
    expect(screen.getByRole("status")).toHaveTextContent("https://example.com/");
    rerender(<NoticeBar notice={n()} hoverText={null} onDismiss={onDismiss} />);
    expect(screen.getByRole("status")).toHaveTextContent("deneme");
    await advance(NOTICE_MS - 2100);
    expect(onDismiss).not.toHaveBeenCalled();
    await advance(200);
    expect(onDismiss).toHaveBeenCalledExactlyOnceWith(1);
  });

  it("the same ring pauses while the notice is hidden by hover text", async () => {
    const { rerender } = render(<NoticeBar notice={n()} onDismiss={vi.fn()} />);
    const ring = screen.getByRole("status").querySelector(".nb-ring")!;
    await advance(2000);
    rerender(<NoticeBar notice={n()} hoverText="x" onDismiss={vi.fn()} />);
    expect(ring).toHaveClass("paused");
    await advance(1000);
    rerender(<NoticeBar notice={n()} onDismiss={vi.fn()} />);
    expect(ring).not.toHaveClass("paused");
    expect(screen.getByRole("status").querySelector(".nb-ring")).toBe(ring); // aynı düğüm: animasyon baştan başlamaz
    const css = readFileSync("src/styles/base.css", "utf8");
    expect(css).toMatch(/\.nb\[hidden\]\{[^}]*visibility:hidden/); // display:none animasyonu iptal eder
    expect(css).not.toMatch(/\.nb\[hidden\]\{display:none/);
  });
});
