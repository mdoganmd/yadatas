import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { setLang, t } from "../i18n";
import { SignatureCard } from "./SignatureCard";

beforeEach(() => setLang("tr"));
const signers = [
  { name: "Ayşe Örnek", issuer: "Örnek Sertifika A", signedAt: "07.05.2026 14:32" },
  { name: "Can Deneme", issuer: "Örnek Sertifika B", signedAt: null },
];

describe("SignatureCard", () => {
  it("lists signers in order with count, code and warning", () => {
    render(<SignatureCard udf={{ signed: true, signRead: true, signers, verifyCode: "AB12CD34", incomplete: false }} onClose={vi.fn()} />);
    const rows = screen.getAllByRole("listitem");
    expect(rows[0]).toHaveTextContent("Ayşe Örnek");
    expect(rows[0]).toHaveTextContent("Örnek Sertifika A");
    expect(rows[1]).toHaveTextContent("Can Deneme");
    expect(rows[1].querySelector(".udf-sub")!.textContent).toBe("Örnek Sertifika B"); // tarih yoksa yalnız veren
    expect(screen.getByText(t("udf.signCount", { n: 2 }))).toBeInTheDocument();
    expect(screen.getByText("AB12CD34")).toBeInTheDocument();
    expect(screen.getByText(t("udf.notVerified"))).toBeInTheDocument();
  });
  it("shows the unreadable text but keeps the warning when signRead is false", () => {
    render(<SignatureCard udf={{ signed: true, signRead: false, signers: [], verifyCode: null, incomplete: false }} onClose={vi.fn()} />);
    expect(screen.getByText(t("udf.signUnreadable"))).toBeInTheDocument();
    expect(screen.queryByRole("listitem")).toBeNull();
    expect(screen.getByText(t("udf.notVerified"))).toBeInTheDocument();
  });
  it("uses the singular count text for one signer in English", () => {
    setLang("en");
    render(<SignatureCard udf={{ signed: true, signRead: true, signers: signers.slice(0, 1), verifyCode: null, incomplete: false }} onClose={vi.fn()} />);
    expect(screen.getByText("1 signature")).toBeInTheDocument();
  });
  it("closes with Esc, the close button and Tamam", async () => {
    const onClose = vi.fn();
    render(<SignatureCard udf={{ signed: true, signRead: true, signers, verifyCode: null, incomplete: false }} onClose={onClose} />);
    await userEvent.keyboard("{Escape}");
    await userEvent.click(screen.getByRole("button", { name: t("win.close") }));
    await userEvent.click(screen.getByRole("button", { name: t("result.ok") }));
    expect(onClose).toHaveBeenCalledTimes(3);
  });
});
