import { t } from "../i18n";
import { Dialog } from "../shell/Dialog";

/** İzin sorusu. Ne zaman çıkacağına çağıran karar verir; Escape yanıt değildir (`onLater`). */
export function ConsentCard({ onAnswer, onLater }: { onAnswer(consent: boolean): void; onLater(): void }) {
  return (
    <Dialog className="up-consent" snapCenter focusSelf title={t("update.consentTitle")} body={t("update.consentBody")} onCancel={onLater}
      actions={[
        { label: t("update.consentNo"), kind: "secondary", onClick: () => onAnswer(false) },
        { label: t("update.consentYes"), kind: "primary", onClick: () => onAnswer(true) },
      ]} />
  );
}
