import { beforeEach, describe, expect, it } from "vitest";
import { setLang } from "../i18n";
import { formatBytes, formatPdfDate, paperName } from "./format";

beforeEach(() => setLang("tr"));

describe("paperName", () => {
  it("A4 portrait, Letter landscape, unknown size", () => {
    expect(paperName({ widthPt: 595, heightPt: 842 })).toBe("A4 (210 × 297 mm), dikey");
    expect(paperName({ widthPt: 792, heightPt: 612 })).toBe("Letter (279 × 216 mm), yatay");
    expect(paperName({ widthPt: 567, heightPt: 850 })).toBe("200 × 300 mm, dikey");
  });
  it("English words", () => {
    setLang("en");
    expect(paperName({ widthPt: 842, heightPt: 595 })).toBe("A4 (297 × 210 mm), landscape");
  });
});

describe("formatBytes", () => {
  it("tr and en", () => {
    expect(formatBytes(2_516_582)).toBe("2,4 MB");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(150 * 1024)).toBe("150 KB");
    expect(formatBytes(3 * 1024 ** 3)).toBe("3,0 GB");
    setLang("en");
    expect(formatBytes(2_516_582)).toBe("2.4 MB");
  });
});

describe("formatPdfDate", () => {
  it("long month, day, year, time", () => {
    expect(formatPdfDate("2026-10-14T09:42:00+03:00")).toMatch(/^14 Ekim 2026,? 09:42$/);
    setLang("en");
    expect(formatPdfDate("2026-10-14T09:42:00+03:00")).toMatch(/October/);
  });
});
