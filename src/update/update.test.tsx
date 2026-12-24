import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { UpdateState } from "../api/core";
import { setLang } from "../i18n";

const api = vi.hoisted(() => ({
  emit: (_: unknown) => {},
  updateState: vi.fn(), updateDownload: vi.fn(), updateCancel: vi.fn(), updateOpenRelease: vi.fn(), updateTakeNotes: vi.fn(), updateNotesShown: vi.fn(),
}));
vi.mock("@tauri-apps/api/app", () => ({ getVersion: async () => "1.0.6" }));
vi.mock("../api/core", () => ({
  ...api,
  onUpdateState: async (cb: (s: unknown) => void) => { api.emit = cb; return () => {}; },
}));
import { Dialog } from "../shell/Dialog";
import { ConsentCard } from "./ConsentCard";
import { NotesPanel } from "./NotesPanel";
import { UpdateButton } from "./UpdateButton";

beforeEach(() => {
  setLang("tr");
  for (const f of [api.updateState, api.updateDownload, api.updateCancel, api.updateOpenRelease, api.updateTakeNotes, api.updateNotesShown]) f.mockReset().mockResolvedValue(undefined);
  api.updateState.mockResolvedValue({ state: "idle" });
  api.updateDownload.mockResolvedValue({ started: true });
});
const emit = (s: UpdateState) => act(async () => api.emit(s));
const mount = async () => { render(<UpdateButton />); await act(async () => {}); };
const pill = () => screen.getByRole("button", { name: /^Güncelleme:/ });

describe("UpdateButton", () => {
  it("is absent when idle; shows versions, links and buttons when available; Sonra only closes", async () => {
    await mount();
    expect(screen.queryByRole("button")).toBeNull();
    await emit({ state: "available", version: "1.1.0" });
    expect(pill()).toHaveAccessibleName("Güncelleme: Yadataş 1.1.0 hazır");
    await userEvent.click(pill());
    expect(screen.getByRole("dialog", { name: "Yadataş 1.1.0 hazır" })).toHaveTextContent("Sizdeki sürüm: 1.0.6");
    await userEvent.click(screen.getByRole("button", { name: "Neler değişti?" }));
    expect(api.updateOpenRelease).toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Güncelle" }));
    expect(api.updateDownload).toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Sonra" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(pill()).toHaveFocus();
    expect(api.updateCancel).not.toHaveBeenCalled();
  });
  it("shows progress with Vazgeç while downloading; Escape closes without cancelling", async () => {
    await mount();
    await emit({ state: "downloading", version: "1.1.0", got: 5 * 1024 * 1024, total: 10 * 1024 * 1024 });
    await userEvent.click(pill());
    expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", String(5 * 1024 * 1024));
    expect(screen.getByRole("dialog")).toHaveTextContent("5,0 / 10,0 MB");
    await userEvent.keyboard("{Escape}");
    expect(api.updateCancel).not.toHaveBeenCalled();
    await userEvent.click(pill());
    await userEvent.click(screen.getByRole("button", { name: "Vazgeç" }));
    expect(api.updateCancel).toHaveBeenCalled();
  });
  it("says why installing did not start while a job runs", async () => {
    await mount();
    await emit({ state: "ready", version: "1.1.0" });
    await userEvent.click(pill());
    api.updateDownload.mockResolvedValueOnce({ started: false, reason: "busy" });
    await userEvent.click(screen.getByRole("button", { name: "Kapat ve kur" }));
    expect(screen.getByRole("alert")).toHaveTextContent('Bitince yeniden "Kapat ve kur"a basın.');
  });
  it("says a window is opening, and closes once the install sequence really starts", async () => {
    await mount();
    await emit({ state: "ready", version: "1.1.0" });
    await userEvent.click(pill());
    api.updateDownload.mockResolvedValueOnce({ started: false, reason: "opening" });
    await userEvent.click(screen.getByRole("button", { name: "Kapat ve kur" }));
    expect(screen.getByRole("alert")).toHaveTextContent("Bir pencere açılıyor; biraz sonra yeniden deneyin.");
    await userEvent.click(screen.getByRole("button", { name: "Kapat ve kur" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });
  it("leaves Escape to a modal dialog above it, and does not open under a question", async () => {
    const onCancel = vi.fn();
    const view = render(<UpdateButton />);
    await act(async () => {});
    await emit({ state: "ready", version: "1.1.0" });
    await userEvent.click(pill());
    await waitFor(() => expect(screen.getByRole("dialog")).toHaveFocus()); // açılışın odağı bir kare sonra gelir
    view.rerender(<><UpdateButton /><Dialog title="Kaydet?" onCancel={onCancel} actions={[{ label: "Tamam", kind: "primary", onClick() {} }]} /></>);
    await userEvent.keyboard("{Escape}");
    expect(onCancel).toHaveBeenCalledOnce();
    expect(screen.getByRole("button", { name: "Tamam" })).toHaveFocus();
    await userEvent.click(document.body); // dışarı tıklama pencereciği kapatır
    await userEvent.click(pill());
    expect(screen.queryByRole("dialog")).toBeNull();
  });
  it("after the download it opens by itself only where Güncelle was pressed, without taking focus", async () => {
    render(<><input aria-label="alan" /><UpdateButton /></>);
    await act(async () => {});
    await emit({ state: "downloading", version: "1.1.0", got: 1, total: 2 });
    await emit({ state: "ready", version: "1.1.0" });
    expect(screen.queryByRole("dialog")).toBeNull(); // başka pencerede yalnız düğme
    await emit({ state: "available", version: "1.1.0" });
    await userEvent.click(pill());
    await userEvent.click(screen.getByRole("button", { name: "Güncelle" }));
    await emit({ state: "downloading", version: "1.1.0", got: 1, total: 2 });
    await userEvent.click(screen.getByRole("textbox", { name: "alan" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    await emit({ state: "ready", version: "1.1.0" });
    expect(screen.getByRole("dialog", { name: "Yadataş 1.1.0 indirildi" })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "alan" })).toHaveFocus();
  });
  it.each([["verify", false], ["install", true], ["network", false]] as const)("failure %s opens by itself where Güncelle was pressed; release link: %s", async (kind, link) => {
    await mount();
    await emit({ state: "available", version: "1.1.0" });
    await userEvent.click(pill());
    await userEvent.click(screen.getByRole("button", { name: "Güncelle" }));
    await userEvent.click(screen.getByRole("button", { name: "Sonra" }));
    await emit({ state: "failed", kind });
    expect(screen.getByRole("alert")).toBeInTheDocument();
    expect(!!screen.queryByRole("button", { name: "İndirme sayfasını aç" })).toBe(link);
    await userEvent.keyboard("{Escape}");
    expect(api.updateCancel).toHaveBeenCalled();
  });
  it.each([["verify", false], ["network", false], ["install", true]] as const)("in a window that did not press, %s opens by itself: %s; focus is never taken", async (kind, opens) => {
    await mount();
    await emit({ state: "failed", kind });
    expect(!!screen.queryByRole("dialog")).toBe(opens);
    expect(document.body).toHaveFocus();
  });
});

describe("ConsentCard", () => {
  it("a stray Enter or Space answers nothing; Tab reaches Hayır first", async () => {
    const onAnswer = vi.fn();
    render(<ConsentCard onAnswer={onAnswer} onLater={vi.fn()} />);
    expect(screen.getByRole("alertdialog")).toHaveFocus();
    await userEvent.keyboard("{Enter}");
    await userEvent.keyboard(" ");
    expect(onAnswer).not.toHaveBeenCalled();
    await userEvent.tab();
    expect(screen.getByRole("button", { name: "Hayır" })).toHaveFocus();
  });
  it("answers with the buttons; Escape is not an answer", async () => {
    const onAnswer = vi.fn(), onLater = vi.fn();
    render(<ConsentCard onAnswer={onAnswer} onLater={onLater} />);
    await userEvent.keyboard("{Escape}");
    expect(onLater).toHaveBeenCalled();
    expect(onAnswer).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Hayır" }));
    await userEvent.click(screen.getByRole("button", { name: "Denetle" }));
    expect(onAnswer.mock.calls).toEqual([[false], [true]]);
  });
});

describe("NotesPanel", () => {
  const props = { hold: false, closed: false, onOpenChange: vi.fn() };
  it("waits while held, then shows once and reports it; Tamam closes", async () => {
    api.updateTakeNotes.mockResolvedValue("1.0.6");
    const view = render(<NotesPanel {...props} hold />);
    expect(api.updateTakeNotes).not.toHaveBeenCalled();
    view.rerender(<NotesPanel {...props} />);
    expect(await screen.findByRole("complementary")).toHaveTextContent("Kalıcı sil: güvenlik düzeltmesi");
    await waitFor(() => expect(api.updateNotesShown).toHaveBeenCalled());
    expect(props.onOpenChange).toHaveBeenLastCalledWith(true);
    await userEvent.click(screen.getByRole("button", { name: "Tamam" }));
    expect(screen.queryByRole("complementary")).toBeNull();
    expect(props.onOpenChange).toHaveBeenLastCalledWith(false);
    expect(api.updateTakeNotes).toHaveBeenCalledTimes(1);
  });
  it("Escape already used by another layer or in full screen leaves the notes", async () => {
    api.updateTakeNotes.mockResolvedValue("1.0.6");
    render(<><input aria-label="ara" onKeyDown={(e) => e.stopPropagation()} /><NotesPanel {...props} /></>);
    await screen.findByRole("complementary");
    await userEvent.type(screen.getByRole("textbox", { name: "ara" }), "{Escape}");
    const full = document.body.appendChild(Object.assign(document.createElement("div"), { className: "app fullscreen" }));
    await userEvent.keyboard("{Escape}");
    full.remove();
    const used = new KeyboardEvent("keydown", { key: "Escape", cancelable: true });
    used.preventDefault();
    act(() => { window.dispatchEvent(used); });
    expect(screen.getByRole("complementary")).toBeInTheDocument();
  });
  it("another right panel closes it for good; Escape closes too", async () => {
    api.updateTakeNotes.mockResolvedValue("1.0.6");
    const view = render(<NotesPanel {...props} />);
    await screen.findByRole("complementary");
    view.rerender(<NotesPanel {...props} closed />);
    view.rerender(<NotesPanel {...props} />);
    expect(screen.queryByRole("complementary")).toBeNull();
    view.unmount();
    render(<NotesPanel {...props} />);
    await screen.findByRole("complementary");
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("complementary")).toBeNull();
  });
});

describe("NotesPanel: gösterildi bildirimi", () => {
  it("is not sent when the panel never opens", async () => {
    api.updateTakeNotes.mockResolvedValue("0.0.0"); // bu sürümün notu yok: panel açılmaz
    render(<NotesPanel hold={false} closed={false} onOpenChange={vi.fn()} />);
    await act(async () => {});
    expect(api.updateTakeNotes).toHaveBeenCalled();
    expect(screen.queryByRole("complementary")).toBeNull();
    expect(api.updateNotesShown).not.toHaveBeenCalled();
  });
});
