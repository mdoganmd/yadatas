import { Icon, type IconName } from "../icons/Icon";
import { t, type MessageKey } from "../i18n";
import { insertLink, insertTable, toggleBold, toggleCode, toggleHeading, toggleItalic, toggleList, toggleTask, type FormatCmd } from "./formatBar";

const GROUPS: { icon: IconName; key: MessageKey; keys?: string; cmd: FormatCmd }[][] = [
  [{ icon: "heading", key: "md.fmtHeading", cmd: toggleHeading }],
  [{ icon: "bold", key: "md.fmtBold", keys: "Ctrl+B", cmd: toggleBold }, { icon: "italic", key: "md.fmtItalic", keys: "Ctrl+I", cmd: toggleItalic }],
  [{ icon: "list", key: "md.fmtList", cmd: toggleList }, { icon: "checkbox", key: "md.fmtTask", cmd: toggleTask }],
  [{ icon: "link", key: "md.fmtLink", keys: "Ctrl+K", cmd: insertLink }, { icon: "table", key: "md.fmtTable", cmd: insertTable }, { icon: "code", key: "md.fmtCode", cmd: toggleCode }],
];

/** Biçim çubuğu (taslak `secilen.html` Bölüm 2-B). Düğmeler odağı yazım alanından almaz. */
export function FormatToolbar({ onRun }: { onRun(cmd: FormatCmd): void }) {
  return (
    <div className="fmt-bar" role="toolbar" aria-label={t("md.fmtBar")}>
      {GROUPS.map((g, i) => (
        <div className="fmt-group" key={i}>
          {i > 0 && <div className="fmt-sep" />}
          {g.map((b) => {
            const label = t(b.key), tip = b.keys ? `${label} (${b.keys})` : label;
            return (
              <button key={b.icon} type="button" className="fmt-btn" aria-label={label} data-tip={tip} onMouseDown={(e) => e.preventDefault()} onClick={() => onRun(b.cmd)}>
                <Icon name={b.icon} />
              </button>
            );
          })}
        </div>
      ))}
    </div>
  );
}
