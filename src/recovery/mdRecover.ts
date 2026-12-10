import { mdOpen, mdRecoveryOpen, type MdOpen, type RecoveryItemDto } from "../api/core";
import { openTargetId, type TabsAction, type TabsState } from "../tabs/tabs";

const norm = (v: string | null) => v?.toLowerCase().replace(/\//g, "\\");

/**
 * Kurtarma kartındaki Markdown satırını yeni sekmede kirli olarak açar. Özgün yol zaten açıksa "already" (kayıt bağlanmaz).
 * Çekirdek hataları (CoreError) çağırana atılır.
 */
export async function recoverMd(row: RecoveryItemDto, d: { get(): TabsState; dispatch(a: TabsAction): void }): Promise<"opened" | "already"> {
  const open = (p: string | null) => p !== null && d.get().tabs.some((x) => (x.kind === "md" || x.kind === "loading") && norm(x.path) === norm(p));
  if (open(row.original)) return "already";
  const rec = await mdRecoveryOpen(row.id);
  let disk: MdOpen | null = null;
  if (rec.original !== null && rec.external !== "missing") {
    try { disk = await mdOpen(rec.original); } catch { /* dosya okunamıyor: asıl dosya yokmuş gibi, sekme kirli açılır */ }
  }
  const tabId = openTargetId(d.get());
  d.dispatch({ type: "openStart", path: rec.original ?? "", fileName: rec.fileName, recoveryId: row.id });
  d.dispatch({ type: "mdRecovered", tabId, rec, disk });
  return "opened";
}
