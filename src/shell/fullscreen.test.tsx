import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { setLang } from "../i18n";
import { Rail } from "./Rail";

beforeEach(() => setLang("tr"));
it('rail button sits right under Open with tip "Tam ekran (F11)" and is disabled on home', () => {
  const onFullscreen = vi.fn();
  const props = { zoom: 1, onZoom: vi.fn(), page: 1, pageCount: 3, onGoToPage: vi.fn(), onOpen: vi.fn(), disabled: false, canCenter: true, onCenter: vi.fn(), markOpen: false, onToggleMark: vi.fn(), formOpen: false, onToggleForm: vi.fn(), toolsOpen: false, onToggleTools: vi.fn(), onCloseTools: vi.fn(), pinned: [], onPin: vi.fn(), onTool: vi.fn(), onProperties: vi.fn(), propertiesDisabled: false, fullscreen: false, onFullscreen };
  const { rerender } = render(<Rail {...props} />);
  const btn = screen.getByRole("button", { name: "Tam ekran" });
  expect(btn.previousElementSibling).toBe(screen.getByRole("button", { name: "Dosya aç" }));
  expect(btn).toHaveAttribute("data-tip", "Tam ekran (F11)");
  expect(btn).toHaveAttribute("aria-pressed", "false");
  fireEvent.click(btn); expect(onFullscreen).toHaveBeenCalledOnce();
  rerender(<Rail {...props} fullscreen disabled />);
  expect(btn).toBeDisabled(); expect(btn).toHaveAttribute("aria-pressed", "true");
});
