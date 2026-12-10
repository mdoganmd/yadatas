import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { PasswordCard } from "./PasswordCard";

const card = () => {
  const p = { onSubmit: vi.fn(), onCancel: vi.fn() };
  render(<PasswordCard fileName="e.pdf" wrong={false} {...p} />);
  return p;
};

describe("PasswordCard", () => {
  it("submits the typed password and clears the field", async () => {
    const p = card(); const box = screen.getByLabelText("Şifre");
    expect(box).toHaveAttribute("type", "password"); expect(box).toHaveFocus();
    await userEvent.type(box, "test123{Enter}");
    expect(p.onSubmit).toHaveBeenCalledWith("test123"); expect(box).toHaveValue("");
  });
  it("empty password does nothing", async () => {
    const p = card(); await userEvent.click(screen.getByRole("button", { name: "Aç" })); expect(p.onSubmit).not.toHaveBeenCalled();
  });
  it("shows the wrong-password line only after a wrong attempt", () => {
    const { rerender } = render(<PasswordCard fileName="e.pdf" wrong={false} onSubmit={vi.fn()} onCancel={vi.fn()} />);
    expect(screen.queryByText("Şifre yanlış.")).toBeNull();
    rerender(<PasswordCard fileName="e.pdf" wrong onSubmit={vi.fn()} onCancel={vi.fn()} />);
    expect(screen.getByText("Şifre yanlış.")).toBeInTheDocument();
  });
  it("cancel and Escape cancel", async () => {
    const p = card(); await userEvent.click(screen.getByRole("button", { name: "Vazgeç" })); await userEvent.keyboard("{Escape}");
    expect(p.onCancel).toHaveBeenCalledTimes(2);
  });
});
