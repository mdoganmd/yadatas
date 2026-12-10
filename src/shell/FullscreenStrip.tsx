import { t } from "../i18n";
import { Icon } from "../icons/Icon";

export function FullscreenStrip({ fileName, page, pageCount, pageLabel, onExit }: { fileName: string; page: number; pageCount?: number; pageLabel?: string; onExit(): void }) {
  return <>
    <div className="fs-edge" aria-hidden="true" />
    <div className="fs-strip glass">
      <b>{fileName}</b><span className="vs" aria-hidden="true" />
      {pageCount !== undefined && <><span className="pc">{t("rail.pageCounter", { current: pageLabel ?? page, total: pageCount })}</span><span className="vs" aria-hidden="true" /></>}
      <button type="button" className="ex" aria-label={t("fs.exitLabel")} onClick={onExit}><Icon name="fullscreenExit" />{t("fs.exit")}</button>
    </div>
  </>;
}
