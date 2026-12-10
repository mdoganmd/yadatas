import { afterEach, describe, expect, it } from "vitest";
import { setLang } from "../i18n";
import { missingLangLines, ocrFinishText, trPossessive } from "./ocrText";

// Bağımsız tablo: birler ve onlar ayrı ayrı elle yazıldı (okunuşun son sözcüğüne göre).
const ONES = ["'ı", "'i", "'si", "'ü", "'ü", "'i", "'sı", "'si", "'i", "'u"]; // sıfır bir iki üç dört beş altı yedi sekiz dokuz
const TENS = ["", "'u", "'si", "'u", "'ı", "'si", "'ı", "'i", "'i", "'ı"]; // on yirmi otuz kırk elli altmış yetmiş seksen doksan

describe("trPossessive", () => {
  it("0–99", () => {
    for (let n = 0; n < 100; n++) expect(trPossessive(n), String(n)).toBe(`${n}${n % 10 || n === 0 ? ONES[n % 10] : TENS[n / 10]}`);
  });
  it("100", () => expect(trPossessive(100)).toBe("100'ü"));
  it("101–109 and 110", () => {
    expect([101, 102, 103, 109, 110, 120].map(trPossessive)).toEqual(["101'i", "102'si", "103'ü", "109'u", "110'u", "120'si"]);
  });
  it("large numbers", () => {
    expect([200, 1000, 1001, 1100, 12000, 100000, 1000000, 2000000, 1000020, 1000000000, 1000000000000].map(trPossessive)).toEqual([
      "200'ü", "1000'i", "1001'i", "1100'ü", "12000'i", "100000'i", "1000000'u", "2000000'u", "1000020'si", "1000000000'ı", "1000000000000'u",
    ]);
  });
});

describe("ocrFinishText", () => {
  afterEach(() => setLang("tr"));
  it("tr full and partial", () => {
    expect(ocrFinishText({ recognized: 12, total: 12, failed: 0 })).toBe("12 sayfadan 12'si tanındı.");
    expect(ocrFinishText({ recognized: 10, total: 12, failed: 2 })).toBe("12 sayfadan 10'u tanındı · 2 sayfa tanınamadı");
  });
  it("en uses plain numbers", () => {
    setLang("en");
    expect(ocrFinishText({ recognized: 12, total: 12, failed: 0 })).toBe("12 of 12 pages recognized.");
    expect(ocrFinishText({ recognized: 10, total: 12, failed: 2 })).toBe("10 of 12 pages recognized · 2 could not be recognized");
  });
  it("missing language lines", () => {
    expect(missingLangLines(["en"])).toEqual(["İngilizce OCR paketi Windows'ta kurulu değil; Ayarlar → Saat ve dil → Dil bölümünden ekleyebilirsiniz."]);
    expect(missingLangLines(["tr"])[0]).toMatch(/^Türkçe OCR paketi/);
  });
});
