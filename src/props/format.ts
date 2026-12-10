import { currentLang, t } from "../i18n";
import type { PageSizePt } from "../api/core";

const MM = 25.4 / 72;
const PAPERS: [string, number, number][] = [["A3", 297, 420], ["A4", 210, 297], ["A5", 148, 210], ["Letter", 215.9, 279.4], ["Legal", 215.9, 355.6]];

/** Sayfa boyutunu kâğıt adıyla yazar (±2 mm); tanınmayanda yalnız ölçü. */
export function paperName({ widthPt, heightPt }: PageSizePt): string {
  const w = widthPt * MM, h = heightPt * MM;
  const [short, long] = w <= h ? [w, h] : [h, w];
  const named = PAPERS.find(([, a, b]) => Math.abs(short - a) <= 2 && Math.abs(long - b) <= 2);
  const dir = t(w > h ? "props.landscape" : "props.portrait");
  const dims = `${Math.round(w)} × ${Math.round(h)} mm`;
  return named ? `${named[0]} (${dims}), ${dir}` : `${dims}, ${dir}`;
}

export function formatBytes(n: number): string {
  const f = (v: number) => new Intl.NumberFormat(currentLang(), { minimumFractionDigits: 1, maximumFractionDigits: 1 }).format(v);
  if (n < 1024) return `${n} B`;
  if (n < 1024 ** 2) return `${Math.round(n / 1024)} KB`;
  if (n < 1024 ** 3) return `${f(n / 1024 ** 2)} MB`;
  return `${f(n / 1024 ** 3)} GB`;
}

/** Saat, belgede yazıldığı gibi gösterilir (dizgideki uzaklık korunur; bilgisayarın saat dilimine çevrilmez). */
export function formatPdfDate(iso: string): string {
  const m = /^(\d{4})-(\d\d)-(\d\d)T(\d\d):(\d\d)/.exec(iso);
  if (!m) return iso;
  const d = new Date(Date.UTC(+m[1], +m[2] - 1, +m[3], +m[4], +m[5]));
  return new Intl.DateTimeFormat(currentLang(), { timeZone: "UTC", day: "numeric", month: "long", year: "numeric", hour: "2-digit", minute: "2-digit", hour12: false }).format(d);
}
