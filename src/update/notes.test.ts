import { expect, it } from "vitest";
import pkg from "../../package.json";
import { NOTES } from "./notes";

it("the package.json version has notes in both languages", () => {
  for (const lang of ["tr", "en"] as const) {
    const n = NOTES[pkg.version]?.[lang];
    expect(n && n.added.length + n.fixed.length, `${pkg.version} ${lang}`).toBeGreaterThan(0);
  }
});
