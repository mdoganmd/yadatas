import { EditorSelection, type EditorState, type TransactionSpec } from "@codemirror/state";
import { t } from "../i18n";

/** Biçim çubuğu işlemleri: saf işlevler; durumu okuyup uygulanacak işlemi döndürür (tasarım §5.3). */
export type FormatCmd = (s: EditorState) => TransactionSpec;

const HEAD = /^( {0,3})(#{1,6})( +|	|$)/; // en çok 3 boşluk girinti; "#" tek başına da başlıktır
const rng = (a: number, b: number) => ({ selection: EditorSelection.single(a, b) });

/** Satırı `#` → `##` → `###` → düz döngüsünde değiştirir. */
export const toggleHeading: FormatCmd = (s) => {
  const line = s.doc.lineAt(s.selection.main.head), m = HEAD.exec(line.text);
  if (!m) return { changes: { from: line.from, insert: "# " } };
  const n = m[2].length, at = line.from + m[1].length;
  return n < 3 ? { changes: { from: at, to: at + n, insert: "#".repeat(n + 1) } } : { changes: { from: at, to: at + n + m[3].length } };
};

/** Seçimi `m` ile sarar ya da sarılıysa çözer; seçim yoksa çifti ekleyip imleci ortaya koyar. */
function wrap(s: EditorState, m: string): TransactionSpec {
  const { from, to } = s.selection.main, n = m.length;
  if (from === to) return { changes: { from, insert: m + m }, ...rng(from + n, from + n) };
  const text = s.sliceDoc(from, to);
  const lone = (p: number, q: number) => m !== "*" || (s.sliceDoc(p, q) !== "*"); // `*` italik: `**` kalının parçasıdır
  if (s.sliceDoc(Math.max(0, from - n), from) === m && s.sliceDoc(to, to + n) === m && lone(Math.max(0, from - n - 1), from - n) && lone(to + n, to + n + 1))
    return { changes: [{ from: from - n, to: from }, { from: to, to: to + n }], ...rng(from - n, to - n) };
  if (text.length >= 2 * n && text.startsWith(m) && text.endsWith(m) && lone(n, n + 1))
    return { changes: { from, to, insert: text.slice(n, -n) }, ...rng(from, from + text.length - 2 * n) };
  return { changes: [{ from, insert: m }, { from: to, insert: m }], ...rng(from + n, to + n) };
}
export const toggleBold: FormatCmd = (s) => wrap(s, "**");
export const toggleItalic: FormatCmd = (s) => wrap(s, "*");

/** Seçimin kapsadığı satırlar (seçim bir sonraki satırın başında bitiyorsa o satır dahil değil). */
function lines(s: EditorState) {
  const { from, to } = s.selection.main, a = s.doc.lineAt(from), b = s.doc.lineAt(to);
  const last = to > from && to === b.from && b.number > a.number ? b.number - 1 : b.number;
  return Array.from({ length: last - a.number + 1 }, (_, i) => s.doc.line(a.number + i));
}

const LIST = /^- (\[[ xX]\] )?/, TASK = /^- \[[ xX]\] /;
export const toggleList: FormatCmd = (s) => {
  const ls = lines(s);
  if (ls.every((l) => LIST.test(l.text))) return { changes: ls.map((l) => ({ from: l.from, to: l.from + LIST.exec(l.text)![0].length })) };
  return { changes: ls.filter((l) => !LIST.test(l.text)).map((l) => ({ from: l.from, insert: "- " })) };
};
export const toggleTask: FormatCmd = (s) => {
  const ls = lines(s);
  if (ls.every((l) => TASK.test(l.text))) return { changes: ls.map((l) => ({ from: l.from, to: l.from + TASK.exec(l.text)![0].length })) };
  return { changes: ls.filter((l) => !TASK.test(l.text)).map((l) => (l.text.startsWith("- ") ? { from: l.from, to: l.from + 2, insert: "- [ ] " } : { from: l.from, insert: "- [ ] " })) };
};

/** `[metin](adres)`: seçili metin bağlantı metni olur, `adres` yer tutucusu seçili kalır. */
export const insertLink: FormatCmd = (s) => {
  const { from, to } = s.selection.main, label = from === to ? t("md.linkText") : s.sliceDoc(from, to), url = t("md.linkUrl");
  const start = from + label.length + 3;
  return { changes: { from, to, insert: `[${label}](${url})` }, ...rng(start, start + url.length) };
};

/** 2 sütun × 2 satır boş şablon; satır doluysa satırın sonuna, öncesinde ve (sonraki satır doluysa) sonrasında boş satır bırakarak eklenir. İmleç ilk hücreye gider. */
export const insertTable: FormatCmd = (s) => {
  const line = s.doc.lineAt(s.selection.main.head), pre = line.length === 0 ? "" : "\n\n", at = line.length === 0 ? line.from : line.to;
  const next = line.number < s.doc.lines ? s.doc.line(line.number + 1) : null, body = "|  |  |\n|---|---|\n|  |  |" + (next && next.length > 0 ? "\n" : ""); // sonraki satır doluysa tablo ile arasına boş satır
  return { changes: { from: at, insert: pre + body }, ...rng(at + pre.length + 2, at + pre.length + 2) };
};

/** Tek satırlık seçim `` ` `` ile sarılır; çok satırlıysa satırlar ``` çiti içine alınır (çit varsa kaldırılır). */
export const toggleCode: FormatCmd = (s) => {
  const { from, to } = s.selection.main;
  if (!s.sliceDoc(from, to).includes("\n")) return wrap(s, "`");
  const a = s.doc.lineAt(from).from, b = s.doc.lineAt(to).to, text = s.sliceDoc(a, b);
  if (text.startsWith("```\n") && text.endsWith("\n```")) { const inner = text.slice(4, -4); return { changes: { from: a, to: b, insert: inner }, ...rng(a, a + inner.length) }; }
  const block = `\`\`\`\n${text}\n\`\`\``;
  return { changes: { from: a, to: b, insert: block }, ...rng(a, a + block.length) };
};
