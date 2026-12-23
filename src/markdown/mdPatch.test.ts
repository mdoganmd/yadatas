import { describe, expect, it } from "vitest";
import { patchChildren } from "./mdPatch";

const P = (...t: string[]) => t.map((x) => `<p>${x}</p>`).join("\n") + (t.length ? "\n" : "");
const TABLE = (v: string) => `<table><thead><tr><th>A</th></tr></thead><tbody><tr><td>${v}</td></tr></tbody></table>\n`;
const LIST = (v: string) => `<ul>\n<li>bir</li>\n<li>${v}</li>\n</ul>\n`;
const CODE = (v: string) => `<pre><code>a = ${v}\n</code></pre>\n`;

// [ad, eski, yeni, yerinde kalması gereken eski öge sıraları → yeni sıraları]
const CASES: [string, string, string, [number, number][]][] = [
  ["ortada düzenleme", P("a", "b", "c"), P("a", "B", "c"), [[0, 0], [2, 2]]],
  ["ilk blok", P("a", "b", "c"), P("A", "b", "c"), [[1, 1], [2, 2]]],
  ["son blok", P("a", "b", "c"), P("a", "b", "C"), [[0, 0], [1, 1]]],
  ["ekleme", P("a", "c"), P("a", "b", "c"), [[0, 0], [1, 2]]],
  ["sona ekleme", P("a"), P("a", "b"), [[0, 0]]],
  ["silme", P("a", "b", "c"), P("a", "c"), [[0, 0], [2, 1]]],
  ["eş bloklar: biri silinir", P("x", "x", "x"), P("x", "x"), [[0, 0], [1, 1]]],
  ["eş bloklar: biri eklenir", P("x", "x"), P("x", "x", "x"), [[0, 0], [1, 1]]],
  ["tablo", P("a") + TABLE("1") + P("z"), P("a") + TABLE("2") + P("z"), [[0, 0], [2, 2]]],
  ["liste", P("a") + LIST("iki") + P("z"), P("a") + LIST("üç") + P("z"), [[0, 0], [2, 2]]],
  ["kod", P("a") + CODE("1") + P("z"), P("a") + CODE("2") + P("z"), [[0, 0], [2, 2]]],
  ["bağlantı ve resim", '<p><img src="blob:u1" alt="a"></p>\n<p><a href="x">x</a></p>\n', '<p><img src="blob:u1" alt="a"></p>\n<p><a href="y">x</a></p>\n', [[0, 0]]],
  ["boştan doluya", "", P("a"), []],
  ["doludan boşa", P("a", "b"), "", []],
  ["ikisi de boş", "", "", []],
  ["bambaşka", P("a", "b"), "<h1>x</h1>\n<hr>\n", []],
  ["değişiklik yok", P("a", "b"), P("a", "b"), [[0, 0], [1, 1]]],
];

describe("patchChildren", () => {
  it.each(CASES)("%s: tam değiştirmeyle aynı, dokunulmayan düğümler aynı nesne", (_ad, eski, yeni, kalan) => {
    const card = document.createElement("article"), full = document.createElement("article"), tpl = document.createElement("template");
    card.innerHTML = eski; full.innerHTML = yeni; tpl.innerHTML = yeni;
    const before = [...card.children];
    patchChildren(card, tpl.content);
    expect(card.innerHTML).toBe(full.innerHTML);
    expect(card.childNodes).toHaveLength(full.childNodes.length);
    for (const [o, n] of kalan) expect(card.children[n]).toBe(before[o]);
  });
});
