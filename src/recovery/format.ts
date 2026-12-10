import type { Lang } from "../i18n";
import { en } from "../i18n/en";
import { tr } from "../i18n/tr";

export function recoveryFolder(folder: string): string {
  const parts = folder.split(/[\\/]+/).filter(Boolean);
  if (parts.length === 1 && /^[a-z]:$/i.test(parts[0])) return parts[0] + "\\";
  return parts.slice(-2).join("\\");
}

export function recoveryEditedAt(editedAt: number, lang: Lang, now = new Date()): string {
  const date = new Date(editedAt);
  const pad = (n: number) => String(n).padStart(2, "0");
  const time = `${pad(date.getHours())}:${pad(date.getMinutes())}`;
  const day = date.getDate(), month = date.getMonth() + 1, year = date.getFullYear();
  const yesterday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1);
  if (date <= now) {
    const messages = lang === "tr" ? tr : en;
    if (date.toDateString() === now.toDateString()) return `${messages["recovery.today"]} ${time}`;
    if (date.toDateString() === yesterday.toDateString()) return `${messages["recovery.yesterday"]} ${time}`;
  }
  const full = lang === "tr" ? `${pad(day)}.${pad(month)}.${year}` : `${pad(month)}/${pad(day)}/${year}`;
  return `${full} ${time}`;
}
