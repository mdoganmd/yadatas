import { expect, it, vi } from "vitest";
import { DEFAULT_SETTINGS } from "./api/core";

const invoke = vi.hoisted(() => vi.fn());
const render = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("react-dom/client", () => ({ default: { createRoot: () => ({ render }) } }));
vi.mock("./App", () => ({ default: () => null }));

it("applies stored appearance settings before the first render", async () => {
  const root = document.documentElement;
  invoke.mockResolvedValueOnce({ ...DEFAULT_SETTINGS, theme: "light", lightSurface: "a", backdrop: "acrylic" });
  invoke.mockResolvedValueOnce("acrylic");
  render.mockImplementationOnce(() => {
    expect(root).toHaveAttribute("data-light-surface", "a");
    expect(root).toHaveAttribute("data-backdrop", "acrylic");
  });

  await import("./main");

  expect(invoke.mock.calls).toEqual([
    ["get_settings", undefined],
    ["set_window_backdrop", { backdrop: "acrylic", theme: "light" }],
  ]);
  expect(render).toHaveBeenCalledTimes(1);
});
