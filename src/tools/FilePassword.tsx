import { useRef } from "react";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";

export function FilePassword({ name, wrong, onSubmit }: { name: string; wrong: boolean; onSubmit(password: string): void }) {
  const input = useRef<HTMLInputElement>(null);
  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    const el = input.current;
    if (!el?.value) return;
    const password = el.value;
    el.value = "";
    onSubmit(password);
  };
  return <form className={`field bb-pw${wrong ? " is-bad" : ""}`} onSubmit={submit} noValidate autoComplete="off">
    <input ref={input} type="password" autoComplete="off" spellCheck={false} placeholder={t("password.label")}
      aria-label={t("merge.passwordOf", { name })} aria-invalid={wrong} />
    <button type="submit" className="bb-pw-ok" aria-label={t("merge.unlock")} title={t("merge.unlock")}><Icon name="check" /></button>
  </form>;
}
