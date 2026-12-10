import type { MessageKey } from "../i18n";
import type { IconName } from "../icons/Icon";

export type ToolId = "organize" | "redact" | "editText" | "pageInfo" | "compress" | "security" | "ocr";
export const TOOLS: { id: ToolId; icon: IconName; label: MessageKey }[] = [
  { id: "organize", icon: "pageEdit", label: "tools.organize" },
  { id: "redact", icon: "redact", label: "tools.redact" },
  { id: "editText", icon: "editText", label: "tools.editText" },
  { id: "pageInfo", icon: "pageInfo", label: "tools.pageInfo" },
  { id: "compress", icon: "compress", label: "tools.compress" },
  { id: "security", icon: "lock", label: "tools.security" },
  { id: "ocr", icon: "ocr", label: "ocr.tool" },
];
export const isToolId = (s: string): s is ToolId => TOOLS.some((x) => x.id === s);
/** Kitap modunda soluk araçlar: tıklanınca App kipten çıkıp aracı açar (İşaretle ve Form ray düğmeleridir). */
export const BOOK_OFF: ToolId[] = ["redact", "editText", "pageInfo"];
/** UDF sekmesinde (salt okunur) kapalı araçlar: belgeyi değiştiren ya da kalıcı silen her iş. */
export const UDF_OFF: ToolId[] = ["organize", "redact", "editText", "pageInfo", "security", "compress", "ocr"];
