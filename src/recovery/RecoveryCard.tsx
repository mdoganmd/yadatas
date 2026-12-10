import { useEffect, useRef } from "react";
import type { RecoveryItemDto } from "../api/core";
import { currentLang, t } from "../i18n";
import { Icon } from "../icons/Icon";
import { Dialog } from "../shell/Dialog";
import { recoveryEditedAt, recoveryFolder } from "./format";

interface Props {
  rows: RecoveryItemDto[];
  busy: boolean;
  onRecover(row: RecoveryItemDto): void;
  onDelete(row: RecoveryItemDto): void;
  onLater(): void;
}

export function RecoveryCard({ rows, busy, onRecover, onDelete, onLater }: Props) {
  const orderedRows = [...rows].sort((a, b) => Number(a.broken) - Number(b.broken));
  const list = useRef<HTMLUListElement>(null);
  useEffect(() => {
    const dialog = list.current?.closest(".rec-dlg");
    if (!busy && dialog && !dialog.contains(document.activeElement)) {
      dialog.querySelector<HTMLElement>("[data-initial-focus]")?.focus();
    }
  }, [rows, busy]);

  return (
    <Dialog className="rec-dlg" snapCenter icon="recover" title={t("recovery.title")} subtitle={t("recovery.intro")}
      actions={[]} onCancel={onLater}
      footer={<div className="rec-foot">
        <p className="rec-note"><Icon name="info" /><span>{t("recovery.retention")}</span></p>
        <button type="button" className="btn sec" aria-disabled={busy || undefined} onClick={onLater}>{t("recovery.later")}</button>
      </div>}>
      <ul className="rec-items" ref={list}>
        {orderedRows.map((row, index) => {
          const name = row.fileName || (row.kind === "md" && !row.broken && row.original === null ? t("md.untitled") : t("recovery.unnamed"));
          const folder = recoveryFolder(row.folder);
          return (
            <li className={`rec-row${row.broken ? " is-bad" : ""}`} key={row.id}>
              <span className="rec-ico"><Icon name={row.broken ? "alert" : row.encrypted ? "lock" : row.kind === "md" ? "mdDoc" : "doc"} /></span>
              <div className="rec-meta">
                <div className="rec-name-row">
                  <span className="rec-name" title={name}>{name}</span>
                  {(row.broken || row.encrypted) && <span className="rec-tag">{t(row.broken ? "recovery.broken" : "recovery.encrypted")}</span>}
                </div>
                <div className="rec-sub">
                  {folder && <><span className="rec-dir" title={folder}>{folder}</span><span aria-hidden="true">·</span></>}
                  <span className="rec-time">{t("recovery.edited", { time: recoveryEditedAt(row.editedAt, currentLang()) })}</span>
                </div>
              </div>
              <div className="rec-acts">
                <button type="button" className={`btn sec${row.broken ? " dng" : ""}`} aria-disabled={busy || undefined}
                  aria-label={t("recovery.deleteNamed", { name })}
                  data-initial-focus={row.broken && index === 0 ? "" : undefined} onClick={() => onDelete(row)}>{t("recovery.delete")}</button>
                {!row.broken && <button type="button" className="btn primary" aria-disabled={busy || undefined}
                  aria-label={t("recovery.recoverNamed", { name })}
                  data-initial-focus={index === 0 ? "" : undefined} onClick={() => onRecover(row)}>{t("recovery.recover")}</button>}
              </div>
            </li>
          );
        })}
      </ul>
    </Dialog>
  );
}
