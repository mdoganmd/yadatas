import { openOutputFolder, revealInFolder, type WriteWarning } from "../api/core";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import { joinPath, warningNotices } from "../tools/output";
import { Dialog, type DialogAction } from "./Dialog";

interface ResultFiles { dir: string; files: string[]; warnings: WriteWarning[] }
export type ResultInfo = ResultFiles & (
  { kind: "split" | "merge" | "extract" | "scan" } |
  { kind: "convert"; output: "singlePdf" | "pdfs" | "images"; cancelled: boolean; errors: string[]; skipped: string[]; locked: string[] }
);
export const RESULT_NAMES_MAX = 3;
/** Klasör yolunun son iki adı, ör. `Belgeler\Çıktı`. */
export const shortDir = (dir: string) => dir.split(/[\\/]/).filter(Boolean).slice(-2).join("\\");
const relativeName = (dir: string, path: string) => {
  const prefix = dir.replace(/\//g, "\\").replace(/\\+$/, "") + "\\";
  const normalized = path.replace(/\//g, "\\");
  return normalized.startsWith(prefix) ? normalized.slice(prefix.length) : normalized.split("\\").pop() ?? path;
};
const listNames = (names: string[]) => names.length < 2 ? names[0] : t("convert.listNames", {
  first: names.slice(0, -1).join(", "),
  last: names[names.length - 1],
});

/** Böl / Birleştir / Ayır sonrası sonuç kartı; Tamam ya da Escape'e kadar durur (mockups/1c2/revize/sonuc-karti.html). */
export function ResultCard({ result, onOpenFile, onClose, onError }: { result: ResultInfo; onOpenFile(path: string): void; onClose(): void; onError(text: string): void }) {
  const { kind, dir, files, warnings } = result;
  if (kind === "convert") {
    const first = files[0];
    const failed = !first && !result.cancelled;
    const images = result.output === "images";
    const folder = shortDir(dir);
    const names = files.map((path) => relativeName(dir, path));
    const rows = images ? [...new Set(names.map((name) => name.includes("\\") ? name.split("\\")[0] : folder))] : names;
    const count = rows.length;
    const subtitle = images
      ? [t(count === 1 ? "convert.folderCountOne" : "convert.folderCount", { count }),
        t(files.length === 1 ? "convert.imageCountOne" : "convert.imageCount", { count: files.length }), folder].join(" · ")
      : `${t(count === 1 ? "convert.fileCountOne" : "convert.fileCount", { count })} · ${folder}`;
    const title = t(result.cancelled ? "convert.cancelled" : failed ? "convert.failed" : "result.convert");
    const actions: DialogAction[] = [];
    if (first) {
      if (result.output === "singlePdf") actions.push({ label: t("result.openFile"), kind: "secondary", onClick: () => onOpenFile(first) });
      else actions.push({ label: t("convert.showFolder"), kind: "secondary",
        onClick: () => void openOutputFolder(dir).catch(() => onError(t("error.internal"))) });
    }
    actions.push({ label: t("result.ok"), kind: "primary", onClick: onClose });
    const issues = [...result.errors];
    if (result.skipped.length) issues.push(t("convert.skippedResult", { name: listNames(result.skipped) }));
    if (result.locked.length) issues.push(t("convert.lockedResult", { name: listNames(result.locked) }));
    return <Dialog snapCenter className="cv-result" title={title} icon={failed ? "alert" : result.cancelled ? "info" : "checkCircle"}
      subtitle={first ? subtitle : undefined} actions={actions} onCancel={onClose}>
      {(first || issues.length > 0) && <div className="cv-result-body">
        {first && <ul className="dlg-files">
          {rows.slice(0, RESULT_NAMES_MAX).map((name, index) => (
            <li key={index}><Icon name="doc" /><span title={name}>{name}</span></li>
          ))}
          {count > RESULT_NAMES_MAX && <li className="more"><span>{t(images ? "convert.moreFolders" : "result.more", { count: count - RESULT_NAMES_MAX })}</span></li>}
        </ul>}
        {issues.map((issue, index) => <div key={index} className="rk-warn"><Icon name="info" /><span>{issue}</span></div>)}
      </div>}
    </Dialog>;
  }
  const first = joinPath(dir, files[0]);
  const actions: DialogAction[] = [{ label: t("organize.revealFolder"), kind: "secondary", onClick: () => void revealInFolder(first).catch(() => onError(t("error.internal"))) }];
  if (kind !== "split") actions.push({ label: t("result.openFile"), kind: "secondary", onClick: () => onOpenFile(first) });
  actions.push({ label: t("result.ok"), kind: "primary", onClick: onClose });
  return (
    <Dialog snapCenter title={t(`result.${kind}`)} icon="checkCircle" subtitle={t("result.info", { count: files.length, dir: shortDir(dir) })} actions={actions} onCancel={onClose}>
      <ul className="dlg-files">
        {files.slice(0, RESULT_NAMES_MAX).map((f) => <li key={f}><Icon name="doc" /><span>{f}</span></li>)}
        {files.length > RESULT_NAMES_MAX && <li className="more"><span>{t("result.more", { count: files.length - RESULT_NAMES_MAX })}</span></li>}
      </ul>
      {warningNotices(warnings).map((w) => <div key={w} className="rk-warn"><Icon name="info" /><span>{w}</span></div>)}
    </Dialog>
  );
}
