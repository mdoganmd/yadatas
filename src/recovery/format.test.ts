import { describe, expect, it } from "vitest";
import { recoveryEditedAt, recoveryFolder } from "./format";

describe("recovery formatting", () => {
  it.each([
    ["D:\\Bir\\Belgeler\\Projeler", "Belgeler\\Projeler"],
    ["D:\\Belgeler\\Projeler", "Belgeler\\Projeler"],
    ["D:\\Proje", "D:\\Proje"],
    ["D:\\", "D:\\"],
    ["\\\\sunucu\\paylasim\\Dosyalar", "paylasim\\Dosyalar"],
    ["C:/Users/kullanici/Documents", "kullanici\\Documents"],
    ["", ""],
  ])("shortens folder %s to %s", (folder, expected) => {
    expect(recoveryFolder(folder)).toBe(expected);
  });

  it.each([
    [new Date(2026, 11, 1, 14, 32), "bugün 14:32", "today 14:32"],
    [new Date(2026, 10, 30, 7, 2), "dün 07:02", "yesterday 07:02"],
    [new Date(2026, 10, 27, 14, 32), "27.11.2026 14:32", "11/27/2026 14:32"],
    [new Date(2026, 11, 2, 14, 32), "02.12.2026 14:32", "12/02/2026 14:32"],
    [new Date(2026, 11, 1, 19, 32), "01.12.2026 19:32", "12/01/2026 19:32"],
  ])("formats local edit time %s in TR and EN", (date, tr, en) => {
    const now = new Date(2026, 11, 1, 18);
    expect(recoveryEditedAt(date.getTime(), "tr", now)).toBe(tr);
    expect(recoveryEditedAt(date.getTime(), "en", now)).toBe(en);
  });
});
