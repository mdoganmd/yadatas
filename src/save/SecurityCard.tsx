import { useEffect, useId, useRef, useState } from "react";
import type { DocInfo, Security } from "../api/core";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import { Dialog } from "../shell/Dialog";

interface Props {
  doc: DocInfo;
  pending?: Security;
  onApply(security: Security | null): void;
  onClose(): void;
}

const PERMISSIONS = [
  { key: "print", label: "security.print", allow: "security.allowPrint" },
  { key: "copy", label: "security.copy", allow: "security.allowCopy" },
  { key: "modify", label: "security.modify", allow: "security.allowModify" },
] as const;

const utf8 = new TextEncoder();

export function SecurityCard({ doc, pending, onApply, onClose }: Props) {
  const id = useId();
  const [form, setForm] = useState(pending?.kind === "set" || (!doc.encrypted && !pending));
  const [remove, setRemove] = useState(pending?.kind === "remove");
  const [revealed, setRevealed] = useState(false);
  const firstField = useRef<HTMLInputElement>(null);
  useEffect(() => { if (form) firstField.current?.focus(); }, [form]);
  const initialPassword = pending?.kind === "set" ? pending.userPassword : "";
  const [password, setPassword] = useState(initialPassword);
  const [confirmation, setConfirmation] = useState(initialPassword);
  const [permissions, setPermissions] = useState(() => pending?.kind === "set"
    ? { print: pending.allowPrint, copy: pending.allowCopy, modify: pending.allowModify }
    : doc.encrypted ? doc.permissions : { print: true, copy: true, modify: true });
  const tooLong = utf8.encode(password).length > 127;
  const confirmationTooLong = utf8.encode(confirmation).length > 127;
  const mismatch = password !== confirmation;
  const mismatchShown = mismatch && confirmation !== "";
  const error = tooLong || confirmationTooLong ? t("security.tooLong") : mismatchShown ? t("security.mismatch") : null;
  const valid = !mismatch && !tooLong
    && (password !== "" || (!doc.userPasswordRequired && PERMISSIONS.some(({ key }) => !permissions[key])));
  const apply = () => onApply(form ? {
    kind: "set", userPassword: password, allowPrint: permissions.print, allowCopy: permissions.copy, allowModify: permissions.modify,
  } : { kind: "remove" });

  return (
    <Dialog title={t("tools.security")} className="save-option-card" snapCenter onCancel={onClose} actions={[
      { label: t("save.optionCancel"), kind: "secondary", onClick: onClose },
      { label: t("save.optionApply"), kind: "primary", disabled: form ? !valid : !remove, onClick: apply },
    ]}>
      <div className="save-option-body security-stack">
        {form ? <>
          {[{
            key: "password", label: t("security.password"), value: password, set: setPassword, invalid: tooLong,
          }, {
            key: "confirmation", label: t("security.confirm"), value: confirmation, set: setConfirmation, invalid: confirmationTooLong || mismatchShown,
          }].map(({ key, label, value, set, invalid }) => (
            <div className="security-field" key={key}>
              <label className="security-label" htmlFor={`${id}-${key}`}>{label}</label>
              <div className="field">
                <input ref={key === "password" ? firstField : undefined} id={`${id}-${key}`} type={revealed ? "text" : "password"} autoComplete="off" spellCheck={false}
                  aria-invalid={invalid} aria-describedby={invalid && error ? `${id}-error` : undefined}
                  value={value} onChange={(e) => set(e.target.value.replace(/\u0000/g, ""))} />
                <button type="button" className="security-eye" aria-label={t(revealed ? "security.hidePassword" : "security.showPassword")}
                  onClick={() => setRevealed(!revealed)}>
                  <Icon name={revealed ? "eyeOff" : "eye"} />
                </button>
              </div>
              {((key === "password" && tooLong) || (key === "confirmation" && !tooLong && error)) &&
                <p className="security-error" id={`${id}-error`} role="alert">{error}</p>}
            </div>
          ))}
          <div className="security-permissions" role="group" aria-labelledby={`${id}-permissions`}>
            <span className="security-label" id={`${id}-permissions`}>{t("security.permissions")}</span>
            {PERMISSIONS.map(({ key, allow }) => (
              <label className="security-permission" key={key}>
                <input type="checkbox" checked={permissions[key]} onChange={(e) => setPermissions({ ...permissions, [key]: e.target.checked })} />
                <span className="security-check" aria-hidden="true"><Icon name="checkMark" /></span>
                {t(allow)}
              </label>
            ))}
          </div>
          <div className="security-permissions">
            <p className="save-option-note"><Icon name="info" />{t("security.permissionsNote")}</p>
            <p className="save-option-note security-error"><Icon name="warnTriangle" />{t("security.warning")}</p>
          </div>
        </> : <>
          <div className="security-banner"><Icon name="lock" />{t("security.encrypted")}</div>
          <dl className="security-summary">
            <div><dt>{t("security.password")}</dt><dd>{t(doc.userPasswordRequired ? "security.configured" : "security.none")}</dd></div>
            {PERMISSIONS.map(({ key, label }) => (
              <div key={key}><dt>{t(label)}</dt><dd>{t(doc.permissions[key] ? "security.allowed" : "security.denied")}</dd></div>
            ))}
          </dl>
          <div className="security-summary-actions">
            <button type="button" className="btn sec" onClick={() => setForm(true)}>{t("security.change")}</button>
            <button type="button" className="btn sec dng" aria-pressed={remove} onClick={() => setRemove(!remove)}>{t("security.remove")}</button>
          </div>
        </>}
        {pending && <button type="button" className="quiet security-clear" onClick={() => onApply(null)}>{t("security.clear")}</button>}
      </div>
      <p className="save-option-next">{t("save.optionNext")}</p>
    </Dialog>
  );
}
