import { en } from "./en";
import { tr } from "./tr";

export type Lang = "tr" | "en";
export type MessageKey = keyof typeof tr;

const messages: Record<Lang, Record<MessageKey, string>> = { tr, en };
let lang: Lang = "tr";

export function setLang(l: Lang): void {
  lang = l;
}

export const currentLang = (): Lang => lang;

export function t(key: MessageKey, vars?: Record<string, string | number>): string {
  return messages[lang][key].replace(/\{(\w+)\}/g, (m, k: string) => (vars && k in vars ? String(vars[k]) : m));
}
