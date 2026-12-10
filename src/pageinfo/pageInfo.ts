import type { DocInfo, PageInfo, PageInfoKeep, PageInfoScope, PageInfoSlot, PageInfoTextStyle } from "../api/core";
import { t } from "../i18n";
import { en } from "../i18n/en";
import { tr } from "../i18n/tr";
import { parseRanges, partsToText } from "../tools/ranges";

export const sections = ["watermark", "numbers", "headerFooter"] as const;
export type Section = typeof sections[number];
export const slots: PageInfoSlot[] = ["topLeft", "topCenter", "topRight", "bottomLeft", "bottomCenter", "bottomRight"];
export const colors: PageInfoTextStyle["color"][] = [[103, 112, 132], [207, 34, 54], [30, 95, 191], [18, 97, 60], [13, 27, 42]];
type Scoped<T> = Omit<NonNullable<T>, "scope"> & { scope: PageInfoScope["kind"]; range: string };
type DraftTextStyle = Omit<PageInfoTextStyle, "sizePt"> & { sizePt: string };
type Watermark = Scoped<PageInfo["watermark"]>;
type Cells = NonNullable<PageInfo["headerFooter"]>["cells"];
export type Forms = {
  watermark: Omit<Watermark, "content" | "anchor"> & {
    kind: Watermark["content"]["kind"]; text: string; style: DraftTextStyle; textOpacity: number; angleDeg: number;
    image: number | null; imageOpacity: number; scale: number;
    textAnchor: Watermark["anchor"]; imageAnchor: Watermark["anchor"];
  };
  numbers: Omit<Scoped<PageInfo["numbers"]>, "style" | "start"> & { style: DraftTextStyle; start: string };
  headerFooter: Omit<Scoped<PageInfo["headerFooter"]>, "style"> & { style: DraftTextStyle };
};
export type ScopeForm = { scope: PageInfoScope["kind"]; range: string; keep: PageInfoKeep };
export const emptyInfo: PageInfo = { watermark: null, numbers: null, headerFooter: null, foreignRemoval: false };

const tokens = ["page", "total", "date"] as const;
export type Token = typeof tokens[number];
export const tokenLabel = (token: Token) => t(`pageInfo.token.${token}`);
const tokenText = (token: Token) => `[${tokenLabel(token)}]`;
const toFormText = (text: string) => text.replace(/\{(page|total|date)\}/g, (_, token: Token) => tokenText(token));
const replaceTokenLabels = (text: string, replace: (token: Token) => string) => text.replace(/\[[^\[\]]*\]/g, (part) => {
  const token = tokens.find((id) => [tr, en].some((messages) => part === `[${messages[`pageInfo.token.${id}`]}]`));
  return token ? replace(token) : part;
});
const toCoreText = (text: string) => replaceTokenLabels(text, (token) => `{${token}}`);
export const localizeCell = (text: string) => replaceTokenLabels(text, tokenText);

export function rangeText(scope: PageInfoScope, pageUids: DocInfo["pageUids"]): string {
  if (scope.kind === "all" || !pageUids) return "";
  const included = new Set(scope.pages);
  return partsToText([pageUids.flatMap((uid, index) => included.has(uid) ? [index] : [])]);
}

function scopeForm(item: { scope: PageInfoScope; keep: PageInfoKeep } | null, pageUids: DocInfo["pageUids"]): ScopeForm {
  return item ? { scope: item.scope.kind, range: rangeText(item.scope, pageUids), keep: item.keep }
    : { scope: "all", range: "", keep: "removable" };
}

function styleForm(style: PageInfoTextStyle | undefined, size: number, color: number): DraftTextStyle {
  return style ? { ...style, sizePt: String(style.sizePt) } : { font: "segoeUi", sizePt: String(size), color: colors[color] };
}

export function availableNumberSlot(slot: PageInfoSlot, header: PageInfo["headerFooter"]): PageInfoSlot {
  if (!header?.cells[slots.indexOf(slot)].trim()) return slot;
  return slots.find((_, index) => !header.cells[index].trim()) ?? slot;
}

export function makeForms(info: PageInfo, pageUids: DocInfo["pageUids"]): Forms {
  const { watermark: w, numbers: n, headerFooter: h } = info;
  const text = w?.content.kind === "text" ? w.content : null;
  const image = w?.content.kind === "image" ? w.content : null;
  return {
    watermark: {
      ...scopeForm(w, pageUids), kind: w?.content.kind ?? "text", text: text?.text ?? "", style: styleForm(text?.style, 64, 0),
      textOpacity: text?.opacity ?? .25, angleDeg: text?.angleDeg ?? -45,
      image: image?.image ?? null, scale: image?.scale ?? .4, imageOpacity: image?.opacity ?? .3,
      textAnchor: text && w ? w.anchor : { kind: "diagonal" },
      imageAnchor: image && w ? w.anchor : { kind: "grid", index: 4 }, placement: w?.placement ?? "front",
    },
    numbers: {
      ...scopeForm(n, pageUids), format: n?.format ?? { kind: "plain" }, slot: n?.slot ?? availableNumberSlot("bottomCenter", h),
      start: String(n?.start ?? 1), style: styleForm(n?.style, 10, 4),
    },
    headerFooter: {
      ...scopeForm(h, pageUids), cells: h ? h.cells.map(toFormText) as Cells : ["", "", "", "", "", ""],
      style: styleForm(h?.style, 10, 4), date: h?.date ?? "",
    },
  };
}

export function pageInfoRange(form: ScopeForm, pageCount: number) {
  return form.scope === "pages" ? parseRanges(form.range, pageCount) : null;
}

function coreStyle(style: DraftTextStyle): PageInfoTextStyle | null {
  const sizePt = Number(style.sizePt);
  return sizePt >= 4 && sizePt <= 200 ? { ...style, sizePt } : null;
}

const textLength = (text: string) => Array.from(text).length;
const validText = (text: string) => textLength(text) <= 500;

// Sıra çekirdekte belgenin sırasıdır; eşdeğer yazımlar aynı kapsamı üretir.
function scopePages(range: ReturnType<typeof pageInfoRange>, doc: DocInfo): PageInfoScope | null {
  if (!range) return { kind: "all" };
  const { pageUids } = doc;
  if (!range.ok || pageUids?.length !== doc.pageCount) return null;
  return { kind: "pages", pages: range.parts.flat().sort((a, b) => a - b).map((index) => pageUids[index]) };
}

export function candidate(applied: PageInfo, forms: Forms, section: Section, doc: DocInfo): PageInfo | null {
  const form = forms[section];
  const scope = scopePages(pageInfoRange(form, doc.pageCount), doc);
  if (!scope) return null;
  const options = { scope, keep: form.keep };
  if (section === "watermark") {
    const w = forms.watermark;
    const style = coreStyle(w.style);
    const content: NonNullable<PageInfo["watermark"]>["content"] | null = w.kind === "text"
      ? (style && w.text.trim() && validText(w.text) ? { kind: "text", text: w.text, style, opacity: w.textOpacity, angleDeg: w.angleDeg } : null)
      : (w.image !== null ? { kind: "image", image: w.image, scale: w.scale, opacity: w.imageOpacity } : null);
    return content ? { ...applied, watermark: { content, anchor: w.kind === "text" ? w.textAnchor : w.imageAnchor, placement: w.placement, ...options } } : null;
  }
  const style = coreStyle(form.style);
  if (!style) return null;
  if (section === "numbers") {
    const { format, slot, start } = forms.numbers;
    const first = Number(start);
    if (!start || !Number.isInteger(first) || first < 0 || first > 999_999 || applied.headerFooter?.cells[slots.indexOf(slot)].trim()) return null;
    return { ...applied, numbers: { format, slot, start: first, style, ...options } };
  }
  const { date } = forms.headerFooter;
  const cells = forms.headerFooter.cells.map((cell) => cell.trim() ? toCoreText(cell) : "") as Cells;
  if (!cells.some(Boolean) || (applied.numbers && cells[slots.indexOf(applied.numbers.slot)])) return null;
  const total = String(scope.kind === "all" ? doc.pageCount : scope.pages.length);
  if (cells.some((cell) => !validText(cell) || textLength(cell.replace(/\{(?:page|total)\}/g, total).replace(/\{date\}/g, () => date)) > 2_000)) return null;
  return { ...applied, headerFooter: { cells, style, date, ...options } };
}

export function sameCandidate(applied: PageInfo, next: PageInfo, section: Section, pageUids: DocInfo["pageUids"]): boolean {
  const old = applied[section];
  const item = next[section];
  if (old?.scope.kind === "pages" && item?.scope.kind === "pages" && pageUids &&
      rangeText(old.scope, pageUids) === rangeText(item.scope, pageUids)) {
    return equalValue(applied, { ...next, [section]: { ...item, scope: old.scope } });
  }
  return equalValue(applied, next);
}

// IPC alan sırası DTO ile form arasında değişebilir.
export function equalValue(a: unknown, b: unknown): boolean {
  if (a === b) return true;
  if (!a || !b || typeof a !== "object" || typeof b !== "object") return false;
  const left = Object.entries(a);
  const right = b as Record<string, unknown>;
  return left.length === Object.keys(right).length && left.every(([key, value]) => equalValue(value, right[key]));
}

export function editCell(form: Forms["headerFooter"], index: number, value: string): Forms["headerFooter"] {
  const cells = [...form.cells] as Cells;
  cells[index] = value;
  const hasDate = cells.some((cell) => toCoreText(cell).includes("{date}"));
  const today = new Date();
  const date = hasDate ? form.date || [today.getDate(), today.getMonth() + 1, today.getFullYear()].map((n) => String(n).padStart(2, "0")).join(".") : "";
  return { ...form, cells, date };
}

export { tokenText };
