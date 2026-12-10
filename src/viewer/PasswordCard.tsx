import { useId, useRef } from "react";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";

export function PasswordCard(props: { fileName: string; wrong: boolean; escapeCancels?: boolean; onSubmit(password: string): void; onCancel(): void }) {
  const { fileName, wrong, escapeCancels = true, onSubmit, onCancel } = props;
  const input = useRef<HTMLInputElement>(null);
  const id = useId();
  // Şifre yalnızca alanda yazılırken bulunur (kontrolsüz alan); gönderilince hemen silinir.
  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    const el = input.current;
    if (!el || !el.value) return;
    const pw = el.value;
    el.value = "";
    onSubmit(pw);
  };
  return (
    <section className="pwpage" aria-label={t("password.region")}>
      <div
        className="lsheet"
        role="group"
        aria-labelledby={`${id}t`}
        onKeyDown={(e) => { if (e.key === "Escape" && escapeCancels) { e.stopPropagation(); onCancel(); } }}
      >
        <span className="lk"><Icon name="lock" /></span>
        <div className="pw-head">
          <h2 className="pw-t" id={`${id}t`}>{t("password.title")}</h2>
          <p className="pw-n">{fileName}</p>
        </div>
        <form onSubmit={submit} noValidate autoComplete="off">
          <label className="pw-l" htmlFor={`${id}i`}>{t("password.label")}</label>
          <div className={`field pwf${wrong ? " bad" : ""}`}>
            <input id={`${id}i`} ref={input} type="password" autoComplete="off" spellCheck={false} autoFocus aria-invalid={wrong} aria-describedby={wrong ? `${id}e` : undefined} />
          </div>
          {wrong && <p className="pw-err" id={`${id}e`} role="alert">{t("error.wrong_password")}</p>}
          <div className="pw-btns">
            <button type="button" className="btn sec" onClick={onCancel}>{t("common.cancel")}</button>
            <button type="submit" className="btn primary">{t("password.open")}</button>
          </div>
        </form>
      </div>
    </section>
  );
}
