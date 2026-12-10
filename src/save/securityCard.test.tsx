import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import type { DocInfo } from "../api/core";
import { setLang } from "../i18n";
import { SecurityCard } from "./SecurityCard";

const doc: DocInfo = {
  docId: 7, fileName: "a.pdf", pageCount: 1, pages: [], keys: [], renderKeys: [], resume: null, signed: false,
  canUndo: false, canRedo: false, hasMarks: false, drafts: 0, redacted: 0, redactedObjects: 0,
  encrypted: false, userPasswordRequired: false, permissions: { print: true, copy: true, modify: true },
};
const encrypted = { ...doc, encrypted: true, userPasswordRequired: true, permissions: { print: true, copy: false, modify: true } };
const password = () => screen.getByLabelText("Açma şifresi", { exact: true });
const confirm = () => screen.getByLabelText("Şifre (yeniden)", { exact: true });
const button = (name: string) => screen.getByRole("button", { name });
const apply = () => button("Uygula");
const copy = () => screen.getByRole("checkbox", { name: "Metin kopyalamaya izin ver" });

beforeEach(() => setLang("tr"));

it("security_mismatch_disables_apply", () => {
  render(<SecurityCard doc={doc} onApply={vi.fn()} onClose={vi.fn()} />);
  fireEvent.change(password(), { target: { value: "örnek" } });
  expect(screen.queryByRole("alert")).toBeNull();
  fireEvent.change(confirm(), { target: { value: "farklı" } });
  expect(confirm()).toHaveAttribute("aria-invalid", "true");
  expect(screen.getByRole("alert")).toHaveTextContent("Şifreler aynı değil.");
  expect(apply()).toBeDisabled();
  fireEvent.change(confirm(), { target: { value: "örnek" } });
  expect(apply()).toBeEnabled();
});

it("security_empty_disables_apply", () => {
  const onApply = vi.fn();
  render(<SecurityCard doc={doc} onApply={onApply} onClose={vi.fn()} />);
  expect(screen.getAllByRole("checkbox").every((box) => (box as HTMLInputElement).checked)).toBe(true);
  expect(apply()).toBeDisabled();
  expect(screen.queryByRole("alert")).toBeNull();
  fireEvent.click(copy());
  fireEvent.click(apply());
  expect(onApply).toHaveBeenCalledExactlyOnceWith({ kind: "set", userPassword: "", allowPrint: true, allowCopy: false, allowModify: true });
});

it("security_too_long_disables_apply", () => {
  render(<SecurityCard doc={doc} onApply={vi.fn()} onClose={vi.fn()} />);
  const fill = (value: string) => [password(), confirm()].forEach((field) => fireEvent.change(field, { target: { value } }));
  fill("ş".repeat(64));
  expect(screen.getByRole("alert")).toHaveTextContent("Şifre çok uzun.");
  expect(apply()).toBeDisabled();
  fill("ş".repeat(63) + "x");
  expect(apply()).toBeEnabled();
});

it("security_encrypted_shows_change_remove", () => {
  const onApply = vi.fn();
  render(<SecurityCard doc={encrypted} onApply={onApply} onClose={vi.fn()} />);
  expect(screen.getByText("Bu belge şifreli.")).toBeInTheDocument();
  expect(screen.getByText("Ayarlı")).toBeInTheDocument();
  expect(screen.getByText("İzinsiz")).toBeInTheDocument();
  const remove = button("Şifreyi kaldır");
  expect(apply()).toBeDisabled();
  fireEvent.click(remove);
  expect(remove).toHaveAttribute("aria-pressed", "true");
  fireEvent.click(remove);
  expect(apply()).toBeDisabled();
  fireEvent.click(remove);
  fireEvent.click(apply());
  expect(onApply).toHaveBeenCalledExactlyOnceWith({ kind: "remove" });
  fireEvent.click(button("Değiştir"));
  expect(copy()).not.toBeChecked();
  expect(password()).toHaveValue("");
});

it("security_no_open_password_shows_yok", () => {
  render(<SecurityCard doc={{ ...encrypted, userPasswordRequired: false }} onApply={vi.fn()} onClose={vi.fn()} />);
  expect(screen.getByText("Yok")).toBeInTheDocument();
  expect(screen.queryByText("Ayarlı")).toBeNull();
});

it("security_change_requires_password_when_doc_has_one", () => {
  const onApply = vi.fn();
  render(<SecurityCard doc={encrypted} onApply={onApply} onClose={vi.fn()} />);
  fireEvent.click(button("Değiştir"));
  expect(copy()).not.toBeChecked();
  expect(apply()).toBeDisabled();
  expect(screen.queryByRole("alert")).toBeNull();
  fireEvent.click(apply());
  expect(onApply).not.toHaveBeenCalled();
  fireEvent.change(password(), { target: { value: "örnek" } });
  fireEvent.change(confirm(), { target: { value: "örnek" } });
  expect(apply()).toBeEnabled();
  fireEvent.click(apply());
  expect(onApply).toHaveBeenCalledExactlyOnceWith({ kind: "set", userPassword: "örnek", allowPrint: true, allowCopy: false, allowModify: true });
});

it("security_drops_nul_from_both_password_fields", () => {
  const onApply = vi.fn();
  render(<SecurityCard doc={doc} onApply={onApply} onClose={vi.fn()} />);
  fireEvent.change(password(), { target: { value: "ör\u0000nek" } });
  fireEvent.change(confirm(), { target: { value: "\u0000örnek\u0000" } });
  expect(password()).toHaveValue("örnek");
  expect(confirm()).toHaveValue("örnek");
  fireEvent.click(apply());
  expect(onApply).toHaveBeenCalledExactlyOnceWith({ kind: "set", userPassword: "örnek", allowPrint: true, allowCopy: true, allowModify: true });
});

it("security_pending_prefilled_and_clearable", () => {
  const onApply = vi.fn();
  const { unmount } = render(<SecurityCard doc={encrypted} pending={{ kind: "set", userPassword: "örnek", allowPrint: true, allowCopy: false, allowModify: true }} onApply={onApply} onClose={vi.fn()} />);
  expect(password()).toHaveValue("örnek");
  expect(confirm()).toHaveValue("örnek");
  expect(copy()).not.toBeChecked();
  const [showPassword] = screen.getAllByRole("button", { name: "Şifreyi göster" });
  fireEvent.click(showPassword);
  expect(password()).toHaveAttribute("type", "text");
  expect(confirm()).toHaveAttribute("type", "text");
  const [, hidePassword] = screen.getAllByRole("button", { name: "Şifreyi gizle" });
  fireEvent.click(hidePassword);
  expect(password()).toHaveAttribute("type", "password");
  expect(confirm()).toHaveAttribute("type", "password");
  fireEvent.click(button("Şifre ayarını kaldır"));
  unmount();
  render(<SecurityCard doc={encrypted} pending={{ kind: "remove" }} onApply={onApply} onClose={vi.fn()} />);
  expect(button("Şifreyi kaldır")).toHaveAttribute("aria-pressed", "true");
  expect(apply()).toBeEnabled();
  fireEvent.click(button("Şifre ayarını kaldır"));
  expect(onApply.mock.calls).toEqual([[null], [null]]);
});
