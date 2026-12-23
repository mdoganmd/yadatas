import { open } from "@tauri-apps/plugin-dialog";
import { CoreError, type EditRefusal, type Settings } from "../api/core";
import { t, type MessageKey } from "../i18n";

const lastSep = (p: string) => Math.max(p.lastIndexOf("\\"), p.lastIndexOf("/"));
export const folderOf = (p: string | null) => {
  if (!p) return null;
  const sep = lastSep(p);
  if (sep < 0) return null;
  return p.slice(0, sep === 0 || (sep === 2 && /^[a-z]:/i.test(p)) ? sep + 1 : sep);
};

/** Ayara göre çıktı klasörü; kullanıcı klasör seçiciyi kapatırsa null (hiçbir şey yazılmaz, uyarı gösterilmez). */
export async function resolveOutputDir(settings: Settings, sourcePath: string | null): Promise<string | null> {
  const src = folderOf(sourcePath);
  if (settings.outputMode === "source" && src) return src;
  if (settings.outputMode === "fixed" && settings.outputDir) return settings.outputDir;
  const r = await open({ directory: true, defaultPath: src ?? undefined });
  return typeof r === "string" ? r : null;
}

export const joinPath = (dir: string, name: string) => {
  if (/[\\/]$/.test(dir)) return dir + name;
  return `${dir}${dir.includes("\\") || !dir.includes("/") ? "\\" : "/"}${name}`;
};

const ERROR_TEXT: readonly string[] = ["not_found", "needs_password", "wrong_password", "corrupt", "disk_full", "locked", "read_only", "target_exists", "source_changed", "verify_failed", "target_open", "target_is_source", "invalid_name", "encryption_keep_failed", "saved_reopen_failed", "convert_busy", "ocr_unavailable", "udf_open_failed"];
/** Hata kodu → kullanıcı metni; bilinmeyenler "beklenmeyen hata". */
export const redactionErrorMessage = (e: unknown): string | undefined => {
  if (!(e instanceof CoreError)) return;
  if (e.code === "redact_refused" && (e.reason === "noText" || e.reason === "imageText" || e.reason === "clipText" || e.reason === "unreachableText" || e.reason === "partialLetter")) return t(`redact.refused.${e.reason}`);
  if (e.code === "redact_failed" && e.page !== undefined) return t("redact.eraseFailed", { page: e.page });
  if (e.code === "redact_unsupported_content" && e.page !== undefined) return t("redact.unsupportedContent", { page: e.page });
  if (e.code === "redact_unsupported_image") return t("redact.unsupportedImage");
  if (e.code === "redact_verify_failed") return t("save.redactVerifyFailed");
  if (e.code === "redact_pending") return t("redact.mergePending");
};

export const errorMessage = (e: unknown): string => {
  const redaction = redactionErrorMessage(e);
  if (redaction) return redaction;
  if (e instanceof CoreError && e.code === "edit_refused" && e.reason) {
    return t(`editText.${e.reason as EditRefusal}`);
  }
  const code = e instanceof CoreError ? e.code : "internal";
  if (code === "ocr_busy" || code === "busy") return t("error.convert_busy");
  if (code === "edit_pending") return t("merge.saveFirst");
  if (code === "form_verify_failed") return t("save.formVerifyFailed");
  if (code === "flatten_same_file") return t("form.flattenSameFile");
  if (code === "marks_verify_failed") return t("save.marksVerifyFailed");
  if (code === "mark_write_failed" && e instanceof CoreError && e.page) return t("save.markWriteFailed", { page: e.page });
  if (code === "placed_not_reopened") return t("error.saved_reopen_failed");
  return t(`error.${ERROR_TEXT.includes(code) ? code : "internal"}` as MessageKey);
};

/** Dosya açarken/eklerken: kilitli dosya için açmaya özel metin ("Kaydedilemedi" değil). */
export const openErrorMessage = (e: unknown): string => (e instanceof CoreError && e.code === "locked" ? t("error.open_locked") : errorMessage(e));

const WARNINGS: readonly string[] = ["tags_removed", "form_fields_dropped", "encryption_removed", "font_fallback", "compression_no_gain", "compression_failed"]; // bilinmeyen çekirdek uyarı kodları gösterilmez
/** Yazma uyarı kodları → kullanıcı metinleri (Çıkar ve Kaydet ortak). */
export const warningNotices = (warnings: readonly string[]): string[] => warnings.filter((w) => WARNINGS.includes(w)).map((w) => t(w === "font_fallback" ? "mark.fontFallback" : (`notice.${w}` as MessageKey)));
