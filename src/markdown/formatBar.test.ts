import { EditorSelection, EditorState, type TransactionSpec } from "@codemirror/state";
import { beforeEach, describe, expect, it } from "vitest";
import { setLang } from "../i18n";
import { insertLink, insertTable, toggleBold, toggleCode, toggleHeading, toggleItalic, toggleList, toggleTask } from "./formatBar";

beforeEach(() => setLang("tr"));
const st = (doc: string, from = 0, to = from) => EditorState.create({ doc, selection: EditorSelection.single(from, to) });
const run = (s: EditorState, f: (s: EditorState) => TransactionSpec) => s.update(f(s)).state;
const out = (s: EditorState) => ({ doc: s.doc.toString(), from: s.selection.main.from, to: s.selection.main.to });

describe("formatBar", () => {
  it("heading_cycles_h1_h2_h3_plain", () => {
    let s = st("Başlık\nikinci", 3);
    const seen: string[] = [];
    for (let i = 0; i < 4; i++) { s = run(s, toggleHeading); seen.push(s.doc.line(1).text); }
    expect(seen).toEqual(["# Başlık", "## Başlık", "### Başlık", "Başlık"]);
    expect(s.doc.line(2).text).toBe("ikinci");
  });

  it("heading_edge_cases", () => {
    expect(run(st("#", 1), toggleHeading).doc.toString()).toBe("##"); // tek başına # başlık sayılır, "# #" olmaz
    expect(run(st("  ## x", 4), toggleHeading).doc.toString()).toBe("  ### x"); // 3 boşluğa kadar girinti
    expect(run(st("### x", 2), toggleHeading).doc.toString()).toBe("x");
    expect(run(st("#etiket", 2), toggleHeading).doc.toString()).toBe("# #etiket"); // boşluksuz # başlık değil
  });

  it("bold_wraps_selection_and_unwraps", () => {
    let s = run(st("bir iki üç", 4, 7), toggleBold);
    expect(out(s)).toEqual({ doc: "bir **iki** üç", from: 6, to: 9 });
    s = run(s, toggleBold);
    expect(out(s)).toEqual({ doc: "bir iki üç", from: 4, to: 7 });
    s = run(st("**iki**", 0, 7), toggleBold); // seçim işaretleri de içeriyorsa
    expect(out(s)).toEqual({ doc: "iki", from: 0, to: 3 });
  });

  it("bold_without_selection_inserts_pair_cursor_inside", () => {
    expect(out(run(st("a b", 2), toggleBold))).toEqual({ doc: "a ****b", from: 4, to: 4 });
    expect(out(run(st("a b", 2), toggleItalic))).toEqual({ doc: "a **b", from: 3, to: 3 });
  });

  it("italic_does_not_unwrap_bold", () => {
    expect(out(run(st("**iki**", 2, 5), toggleItalic)).doc).toBe("***iki***");
  });

  it("task_prefixes_line", () => {
    let s = run(st("bir\niki", 0, 7), toggleTask);
    expect(s.doc.toString()).toBe("- [ ] bir\n- [ ] iki");
    s = run(s, toggleTask);
    expect(s.doc.toString()).toBe("bir\niki");
    expect(run(st("- bir", 2), toggleTask).doc.toString()).toBe("- [ ] bir");
    s = run(st("bir\niki", 0, 7), toggleList);
    expect(s.doc.toString()).toBe("- bir\n- iki");
    expect(run(s, toggleList).doc.toString()).toBe("bir\niki");
  });

  it("link_selects_url_placeholder", () => {
    const s = run(st("bak site şimdi", 4, 8), insertLink);
    const o = out(s);
    expect(o.doc).toBe("bak [site](adres) şimdi");
    expect(s.sliceDoc(o.from, o.to)).toBe("adres");
    const e = run(st("", 0), insertLink);
    expect(e.doc.toString()).toBe("[metin](adres)");
    expect(e.sliceDoc(e.selection.main.from, e.selection.main.to)).toBe("adres");
  });

  it("table_inserts_2x2", () => {
    const o = out(run(st("ab", 2), insertTable));
    expect(o.doc).toBe("ab\n\n|  |  |\n|---|---|\n|  |  |");
    expect(o.from).toBe("ab\n\n| ".length);
    expect(out(run(st("", 0), insertTable)).doc).toBe("|  |  |\n|---|---|\n|  |  |");
    expect(out(run(st("ab\nsonraki", 1), insertTable)).doc).toBe("ab\n\n|  |  |\n|---|---|\n|  |  |\n\nsonraki"); // sonraki satır doluysa arada boş satır
    expect(out(run(st("\nsonraki", 0), insertTable)).doc).toBe("|  |  |\n|---|---|\n|  |  |\n\nsonraki");
  });

  it("code_inline_vs_block", () => {
    expect(out(run(st("a bc d", 2, 4), toggleCode)).doc).toBe("a `bc` d");
    expect(out(run(st("a `bc` d", 3, 5), toggleCode)).doc).toBe("a bc d");
    let s = run(st("x\ny\nz", 0, 3), toggleCode);
    expect(s.doc.toString()).toBe("```\nx\ny\n```\nz");
    s = run(s, toggleCode);
    expect(s.doc.toString()).toBe("x\ny\nz");
  });
});
