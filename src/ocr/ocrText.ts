import { currentLang, t } from "../i18n";
import type { Lang } from "../i18n";

const ONES = ["sıfır", "bir", "iki", "üç", "dört", "beş", "altı", "yedi", "sekiz", "dokuz"];
const TENS = ["", "on", "yirmi", "otuz", "kırk", "elli", "altmış", "yetmiş", "seksen", "doksan"];
const VOWELS = "aıoueiöü";

/** Sayının okunuşundaki son sözcük ("on iki" → "iki", "iki bin" → "bin"). */
function lastWord(n: number): string {
  if (n === 0) return ONES[0];
  if (n % 10) return ONES[n % 10];
  if (n % 100) return TENS[Math.floor(n / 10) % 10];
  if (n % 1000) return "yüz";
  for (const [base, word] of [[1e6, "bin"], [1e9, "milyon"], [1e12, "milyar"]] as const) if (n % base) return word;
  return "trilyon";
}

/** Üçüncü kişi iyelik eki: 12'si, 10'u, 3'ü, 6'sı. Sayının okunuşundaki son sözcüğe ve ünlü uyumuna göre. */
export function trPossessive(n: number): string {
  const word = lastWord(n);
  const vowel = [...word].reverse().find((c) => VOWELS.includes(c))!;
  const suffix = "aı".includes(vowel) ? "ı" : "ei".includes(vowel) ? "i" : "ou".includes(vowel) ? "u" : "ü";
  return `${n}'${VOWELS.includes(word.at(-1)!) ? "s" : ""}${suffix}`;
}

const count = (n: number, lang: Lang) => (lang === "tr" ? trPossessive(n) : String(n));

export interface OcrCounts { recognized: number; total: number; failed: number }

/** Bitiş bildirimi: "12 sayfadan 12'si tanındı." ya da kısmi sonuç. */
export function ocrFinishText({ recognized, total, failed }: OcrCounts): string {
  const vars = { total, count: count(recognized, currentLang()), failed };
  return t(failed > 0 ? "ocr.partial" : "ocr.done", vars);
}

/** İptal bildirimi: "OCR durduruldu · 12 sayfadan 3'ü tanındı." */
export const ocrStoppedText = ({ recognized, total }: OcrCounts): string => t("ocr.stopped", { total, count: count(recognized, currentLang()) });

/** Kurulu olmayan her OCR dili için bir satır. */
export const missingLangLines = (langs: readonly Lang[]): string[] =>
  langs.map((l) => t("ocr.langMissing", { lang: t(l === "tr" ? "ocr.langTr" : "ocr.langEn") }));
