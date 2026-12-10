import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_SETTINGS } from "../api/core";
import { applyLightSurface, applyTheme, resolveLang, syncWindowBackdrop } from "./theme";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

const mm = {
  matches: false,
  fns: new Set<() => void>(),
  addEventListener(_: string, f: () => void) { this.fns.add(f); },
  removeEventListener(_: string, f: () => void) { this.fns.delete(f); },
  fire() { this.fns.forEach((f) => f()); },
};
const real = window.matchMedia;
beforeEach(() => { mm.matches = false; mm.fns.clear(); window.matchMedia = (() => mm) as unknown as typeof window.matchMedia; });
afterEach(async () => {
  invoke.mockReset().mockResolvedValue("opaque");
  await syncWindowBackdrop("opaque");
  invoke.mockReset();
  window.matchMedia = real;
  delete document.documentElement.dataset.backdrop;
});

describe("theme", () => {
  it("fixed themes ignore the OS", () => { applyTheme("dark")(); expect(document.documentElement.dataset.theme).toBe("dark"); applyTheme("light")(); expect(document.documentElement.dataset.theme).toBe("light"); });
  it("system follows the OS and its changes until unsubscribed", () => {
    mm.matches = true; const off = applyTheme("system"); expect(document.documentElement.dataset.theme).toBe("dark");
    mm.matches = false; mm.fire(); expect(document.documentElement.dataset.theme).toBe("light");
    off(); mm.matches = true; mm.fire(); expect(document.documentElement.dataset.theme).toBe("light");
  });
  it("resolves the language", () => {
    expect(resolveLang(null, "tr-TR")).toBe("tr"); expect(resolveLang(null, "en-US")).toBe("en");
    expect(resolveLang(null, "de-DE")).toBe("en"); expect(resolveLang("en", "tr-TR")).toBe("en");
  });
  it("defaults to system theme, surface C and opaque backdrop", () => {
    expect(DEFAULT_SETTINGS).toMatchObject({ theme: "system", lightSurface: "c", backdrop: "opaque" });
    applyTheme("light")();
    applyLightSurface("a");
    expect(document.documentElement.dataset.lightSurface).toBe("a");
    applyLightSurface("c");
    expect(document.documentElement.dataset.lightSurface).toBeUndefined();
  });
  it("restores the surface A attribute when returning to light theme", () => {
    const root = document.documentElement;
    applyLightSurface("a");
    applyTheme("light")();
    expect(root.dataset.lightSurface).toBe("a");
    applyTheme("dark")();
    expect(root.dataset.lightSurface).toBeUndefined();
    applyTheme("light")();
    expect(root.dataset.lightSurface).toBe("a");
    const off = applyTheme("system");
    mm.matches = true;
    mm.fire();
    expect(root.dataset.lightSurface).toBeUndefined();
    mm.matches = false;
    mm.fire();
    expect(root.dataset.lightSurface).toBe("a");
    off();
    applyLightSurface("c");
  });
  it("uses the C palette in the light theme without a surface attribute", () => {
    const css = readFileSync("src/styles/tokens.css", "utf8");
    expect(css).toContain(":root[data-light-surface=a]:not([data-theme=dark])");
    expect(css).toMatch(/^:root\{[^}]*--bg-outer:var\(--surface-c-outer\)/);
    expect(css).toMatch(/^:root\{[^}]*--canvas:#EFF3F5/);
  });
  it("paints the effective backdrop and silently falls back to opaque", async () => {
    const root = document.documentElement;
    applyTheme("light")();
    try {
      invoke.mockResolvedValueOnce("acrylic").mockResolvedValueOnce("opaque").mockRejectedValueOnce(new Error());
      await syncWindowBackdrop("acrylic");
      expect(invoke).toHaveBeenLastCalledWith("set_window_backdrop", { backdrop: "acrylic", theme: "light" });
      expect(root.dataset.backdrop).toBe("acrylic");
      await syncWindowBackdrop("opaque");
      expect(root.dataset.backdrop).toBe("opaque");
      await syncWindowBackdrop("acrylic");
      expect(root.dataset.backdrop).toBe("opaque");
    } finally {
      delete root.dataset.backdrop;
    }
  });
  it("reapplies Acrylic on fixed and system theme changes", async () => {
    const backdrop = "acrylic";
    invoke.mockResolvedValue(backdrop);
    const offFixed = applyTheme("light", true);
    await syncWindowBackdrop(backdrop);
    mm.matches = true;
    mm.fire();
    offFixed();
    applyTheme("dark")();
    mm.matches = false;
    const off = applyTheme("system");
    mm.matches = true;
    mm.fire();
    off();
    await syncWindowBackdrop(backdrop);
    expect(invoke.mock.calls).toEqual(
      ["light", "light", "dark", "light", "dark"].map((theme) => ["set_window_backdrop", { backdrop, theme }]),
    );
  });
  it("does not invoke the backdrop command for theme changes in opaque mode", async () => {
    await syncWindowBackdrop("opaque");
    applyTheme("dark")();
    const off = applyTheme("system");
    mm.matches = true;
    mm.fire();
    off();
    await syncWindowBackdrop("opaque");
    expect(invoke).not.toHaveBeenCalled();
  });
});
