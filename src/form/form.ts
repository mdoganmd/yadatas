import type { FieldView, FieldValue, Mark, PageSizePt, PointPt, RectPt } from "../api/core";
import type { Lang } from "../i18n";
import type { MarkState } from "../marks/marks";

export type FormTool = "fields" | "check" | "cross" | "date" | "text" | "signature";
export interface FormState { open: boolean; tool: FormTool }
export const initialFormState: FormState = { open: false, tool: "fields" };
/** Çubuktaki araç sırası (cubuk.html A): ✓, ✗, Tarih | Metin kutusu, İmza. */
export const FORM_TOOLS: readonly FormTool[] = ["check", "cross", "date", "text", "signature"];

/** Bugünün tarihi: tr gg.aa.yyyy, en aa/gg/yyyy. */
export function formatToday(lang: Lang, now = new Date()): string {
  const d = String(now.getDate()).padStart(2, "0"), m = String(now.getMonth() + 1).padStart(2, "0"), y = now.getFullYear();
  return lang === "tr" ? `${d}.${m}.${y}` : `${m}/${d}/${y}`;
}

export type StampTool = "check" | "cross" | "date";
export const isStampTool = (t: FormTool): t is StampTool => t === "check" || t === "cross" || t === "date";
export const STAMP_PT = 20; // ✓/✗ kutusu (pt)
export const DATE_BOX = { w: 70, h: 15.4, size: 11 }; // tarih metin kutusu: Arial 11 ("20.11.2026" ≈ 55 pt)

// isaret.html STIL_SVG.a yolları (24 × 24 görünüm kutusu): kübik Bézier parçaları [p0, c1, c2, p1]
type Seg = [number, number][];
const CHECK_SEGS: Seg[] = [[[4.2, 13.2], [6, 14.6], [7.6, 16.6], [8.7, 18.3]], [[8.7, 18.3], [11.4, 13.6], [15, 8.8], [19.8, 5.1]]];
const CROSS_SEGS: Seg[][] = [[[[5.5, 5.8], [9.7, 9.7], [14.1, 14.2], [18.5, 18.4]]], [[[18.2, 5.4], [14.1, 9.6], [9.7, 14.2], [5.5, 18.5]]]];
const STEPS = 8;
function sample(segs: Seg[], r: RectPt): PointPt[] {
  const out: PointPt[] = [];
  segs.forEach((s, j) => {
    for (let i = j === 0 ? 0 : 1; i <= STEPS; i++) {
      const u = i / STEPS, v = 1 - u, w = [v * v * v, 3 * v * v * u, 3 * v * u * u, u * u * u];
      out.push({ x: r.x + (w.reduce((a, c, n) => a + c * s[n][0], 0) / 24) * r.w, y: r.y + (w.reduce((a, c, n) => a + c * s[n][1], 0) / 24) * r.h });
    }
  });
  return out;
}
/** ✓ ve ✗ çizgileri, `rect` kutusuna ölçekli örneklenmiş noktalar. */
export const checkStrokes = (r: RectPt): PointPt[][] => [sample(CHECK_SEGS, r)];
export const crossStrokes = (r: RectPt): PointPt[][] => CROSS_SEGS.map((s) => sample(s, r));

/** Tıklanan noktada ortalanan, sayfa içinde kalan kutu: hayalet ve eklenen işaret aynı kutuyu kullanır. */
export function stampRect(tool: StampTool, p: PointPt, page: PageSizePt): RectPt {
  const [w, h] = tool === "date" ? [DATE_BOX.w, DATE_BOX.h] : [STAMP_PT, STAMP_PT];
  return { x: Math.max(0, Math.min(p.x - w / 2, page.widthPt - w)), y: Math.max(0, Math.min(p.y - h / 2, page.heightPt - h)), w, h };
}
/** ✓/✗ Ink'i (stamp: oran korunur) ya da tarih metin kutusu. */
export function stampMark(tool: StampTool, p: PointPt, page: PageSizePt, lang: Lang, now = new Date()): Mark {
  const rect = stampRect(tool, p, page);
  if (tool === "date") return { kind: "textBox", rect, text: formatToday(lang, now), font: "arial", size: DATE_BOX.size, bold: false, italic: false, color: [0, 0, 0], bake: false };
  return { kind: "ink", strokes: tool === "check" ? checkStrokes(rect) : crossStrokes(rect), color: [0, 0, 0], width: 1.8, highlighter: false, stamp: true };
}

/** Metin kutusu ve İmza, 2A'nın MarkLayer araçlarını kullanır; ✓/✗/Tarih "Seç" kipinde beslenir (konanlar seçilip taşınır), yerleştirmeyi Viewer'ın `stampTool`'u yapar. */
export function viewerMarkFor(mk: MarkState, f: FormState, markShown: boolean, formShown: boolean): MarkState {
  if (markShown) return mk;
  if (formShown && isStampTool(f.tool)) return { ...mk, open: true, tool: "select" };
  if (formShown && (f.tool === "text" || f.tool === "signature")) return { ...mk, open: true, tool: f.tool };
  return { ...mk, open: false };
}

/** Esc sırasında yerleştirme ve düzenlemeden sonraki iki adım: araç `fields`'e döner, sonra mod kapanır. */
export const escapeForm = (f: FormState): FormState => (f.tool !== "fields" ? { ...f, tool: "fields" } : { ...f, open: false });

export type FormNotice = "noPermission" | "noScripts" | "noFields" | "skipped";
/** Mod açılınca sırayla gösterilecek, bu belgede henüz gösterilmemiş uyarılar (izin önce, sonra betik ya da alan yok). */
export function pendingOpenNotices(i: { hasFields: boolean; hasScripts: boolean; canFill: boolean }, seen: (n: FormNotice) => boolean): FormNotice[] {
  const all: FormNotice[] = [];
  if (!i.canFill) all.push("noPermission");
  if (!i.hasFields) all.push("noFields");
  else if (i.hasScripts) all.push("noScripts");
  return all.filter((n) => !seen(n));
}

/** Çekirdeğin "Tab sırasına girmez" değeri (düğme, imza, salt okunur, kayıtta kaybolacak alan). */
export const NO_TAB = 4294967295;
export const isInert = (f: FieldView) => f.kind.type === "button" || f.kind.type === "signature";
/** Tab sırasındaki alanlar: sayfa içi `tab` değeriyle, eşitlikte çekirdeğin verdiği sırayla. */
export const navFields = (fs: FieldView[]): FieldView[] =>
  fs.map((f, i) => ({ f, i })).filter(({ f }) => !f.readonly && !isInert(f) && f.tab !== NO_TAB).sort((a, b) => a.f.tab - b.f.tab || a.i - b.i).map((x) => x.f);

/** Yazı boyu (pt): alan boyu varsa o, 0 ise tek satırda kutu yüksekliğine göre, çok satırda 12. */
export const fieldFontPt = (f: FieldView): number =>
  f.fontSize > 0 ? f.fontSize : f.kind.type === "text" && f.kind.multiline ? 12 : Math.max(6, Math.min(14, f.rect.h * 0.7));

/** Karakter sınırı (Unicode karakter sayısıyla; çekirdek de öyle sayar). */
export const clipText = (s: string, max: number | null): string => (max && max > 0 ? Array.from(s).slice(0, max).join("") : s);

/** Onay kutusu ve seçenek düğmesinin tıklanınca gideceği değer; `null`: değişiklik yok (NoToggleToOff seçili düğme). */
export function toggleValue(f: FieldView): FieldValue | null {
  if (f.kind.type !== "checkbox" && f.kind.type !== "radio") return null;
  const on = f.value && "toggle" in f.value && f.value.toggle === f.kind.on;
  if (on && f.kind.type === "radio" && f.kind.noToggleOff) return null;
  return { toggle: on ? null : f.kind.on };
}

/** Kutucuklu alan üst sınırları: bozuk MaxLen yüzbinlerce DOM hücresi üretmesin; daha sıkı kutu düz yazı alanı gibi çizilir. */
export const COMB_MAX_CELLS = 100, COMB_MIN_CELL_PX = 3;
export const combCells = (f: FieldView, k: number): number | null => {
  const kd = f.kind;
  return kd.type === "text" && kd.comb && kd.maxLen && kd.maxLen <= COMB_MAX_CELLS && (f.rect.w * k) / kd.maxLen >= COMB_MIN_CELL_PX ? kd.maxLen : null;
};

/**
 * Odaklanan öğeyi, yüzen Form doldur çubuğunun (yalnız yatayda örtüşüyorsa) ve alttaki bildirim çubuğunun örtmeyeceği biçimde,
 * yatay ve dikey kaydırarak görünür kılar.
 */
export const SCROLL_CLEAR_PX = 12;
export function scrollClear(el: Element | null): void {
  const sc = el?.closest<HTMLElement>(".canvas");
  if (!el || !sc) return;
  const c = sc.getBoundingClientRect(), m = SCROLL_CLEAR_PX;
  let r = el.getBoundingClientRect();
  const left = c.left + m, right = c.right - m; // önce yatay: çubuk örtüşmesi alanın son konumuna göre bakılır
  if (r.left < left) sc.scrollLeft -= left - r.left;
  else if (r.right > right) sc.scrollLeft += Math.min(r.right - right, r.left - left);
  r = el.getBoundingClientRect();
  const bar = document.querySelector(".ann-stack")?.getBoundingClientRect(), nb = document.querySelector(".nb")?.getBoundingClientRect();
  const barOver = bar && bar.height > 0 && r.right > bar.left && r.left < bar.right; // çubuk yalnız alanın üstündeyse engeller
  const top = Math.max(c.top, barOver ? bar.bottom : c.top) + m, bottom = Math.min(c.bottom, nb && nb.height > 0 ? nb.top : c.bottom) - m;
  if (r.top < top) sc.scrollTop -= top - r.top;
  else if (r.bottom > bottom) sc.scrollTop += Math.min(r.bottom - bottom, r.top - top); // alan sığıyorsa altı, sığmıyorsa üstü açık
}

/**
 * Düzenleyicide yeni değer: yalnız eklenen metin kalan yere kırpılır (dolu alana yapıştırma hiçbir şey eklemez, mevcut yazı bozulmaz).
 * `caret`: eklemeden sonraki imleç. Eklenen metin: önceki değerin ortak başı ve imleçten sonraki soneki arasında kalan yazı
 * (seçili yazının üzerine yapıştırmada seçili kısım çıkarılmış sayılır).
 */
export function clipInsert(prev: string, next: string, caret: number | null, max: number | null): string {
  if (!max || max <= 0 || Array.from(next).length <= max) return next;
  const suffix = caret === null ? "" : next.slice(caret);
  if (caret === null || !prev.endsWith(suffix) || suffix.length > prev.length) return clipText(next, max);
  let common = 0;
  while (common < prev.length && common < caret && prev[common] === next[common]) common++;
  const h = Math.min(prev.length - suffix.length, common), head = prev.slice(0, h), inserted = next.slice(h, caret);
  const room = Math.max(0, max - Array.from(head).length - Array.from(suffix).length);
  return clipText(head + Array.from(inserted).slice(0, room).join("") + suffix, max); // room 0: clipText 0'ı sınırsız sayar, bu yüzden dilim
}
