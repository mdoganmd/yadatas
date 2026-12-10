import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { setLang } from "../i18n";
import { ConfirmCard } from "./ConfirmCard";

beforeEach(() => setLang("tr"));

const setup = (objects = 0) => {
  const onCancel = vi.fn(), onSave = vi.fn();
  render(<ConfirmCard count={3} objects={objects} onCancel={onCancel} onSave={onSave} />);
  return { onCancel, onSave, card: within(screen.getByRole("alertdialog")) };
};

it("objects line hidden when zero", () => {
  const { card } = setup();
  expect(card.queryByText(/not veya form alanı/)).toBeNull();
  expect(card.getByText(/^Uygulama yalnız kaydettiği/).nextElementSibling).toHaveTextContent(
    "Bilinen sınırlar: alana kısmen giren bir çizimin o parçası dosyada kalır (üstü kapalı); sayfada hiç görünmeyen içerik ve ek dosyaların içi denetlenmez.",
  );
});

it("shows the scope band after the button row and the objects line only when > 0", () => {
  const { card } = setup(4);
  expect(card.getByText(/not veya form alanı/)).toBeInTheDocument();
  const band = card.getByText(/^Uygulama yalnız kaydettiği/).parentElement!;
  expect(card.getByRole("button", { name: "Kaydet" }).parentElement!.nextElementSibling).toBe(band);
});

it("focuses Cancel first so Enter cannot save", async () => {
  const { card, onCancel, onSave } = setup();
  expect(card.getByRole("button", { name: "Vazgeç" })).toHaveFocus();
  expect(card.getByRole("button", { name: "Kaydet" })).toHaveClass("primary");
  await userEvent.keyboard("{Enter}");
  expect(onCancel).toHaveBeenCalledOnce();
  expect(onSave).not.toHaveBeenCalled();
});

it.each([true, false])("clean metadata checked by default and passed to save (%s)", async (clean) => {
  const { card, onSave } = setup();
  const checkbox = card.getByRole("checkbox", { name: "Belge bilgilerini de temizle" });
  expect(checkbox).toBeChecked();
  if (!clean) await userEvent.click(checkbox);
  await userEvent.click(card.getByRole("button", { name: "Kaydet" }));
  expect(onSave).toHaveBeenCalledExactlyOnceWith(clean);
});

it.each(["button", "Esc"])("cancel and Esc change nothing (%s)", async (how) => {
  const { card, onCancel, onSave } = setup();
  if (how === "Esc") await userEvent.keyboard("{Escape}");
  else await userEvent.click(card.getByRole("button", { name: "Vazgeç" }));
  expect(onCancel).toHaveBeenCalledOnce();
  expect(onSave).not.toHaveBeenCalled();
});
