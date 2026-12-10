import { useState } from "react";
import { Icon } from "../icons/Icon";
import { t } from "../i18n";
import { Dialog } from "../shell/Dialog";

interface Props {
  count: number;
  objects: number;
  onCancel(): void;
  onSave(cleanMetadata: boolean): void;
}

export function ConfirmCard({ count, objects, onCancel, onSave }: Props) {
  const [cleanMetadata, setCleanMetadata] = useState(true);

  return (
    <Dialog className="redact-confirm" snapCenter titleIcon="redact" title={t("redact.confirmTitle")}
      actions={[
        { label: t("save.cancel"), kind: "secondary", initialFocus: true, onClick: onCancel },
        { label: t("file.save"), kind: "primary", onClick: () => onSave(cleanMetadata) },
      ]}
      footer={<div className="redact-confirm-band">
        <p>{t("redact.scope")}</p>
        <p>{t("redact.limits")}</p>
      </div>}
      onCancel={onCancel}>
      <p className="redact-confirm-body">{t("redact.confirmBody", { n: count })}</p>
      {objects > 0 && <p className="redact-confirm-objects">{t("redact.confirmObjects", { m: objects })}</p>}
      <label className="redact-confirm-meta">
        <input type="checkbox" checked={cleanMetadata} onChange={(e) => setCleanMetadata(e.target.checked)} />
        <span className="redact-confirm-check" aria-hidden="true">{cleanMetadata && <Icon name="checkMark" />}</span>
        {t("redact.cleanMeta")}
      </label>
    </Dialog>
  );
}
