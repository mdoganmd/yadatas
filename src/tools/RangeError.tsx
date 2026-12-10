import { t, type MessageKey } from "../i18n";
import type { RangeResult } from "./ranges";

export function RangeError({ problem, pageCount }: { problem: Extract<RangeResult, { ok: false }>; pageCount: number }) {
  if (problem.error === "empty") return <span className="bs-hint">{t("split.rangesExample")}</span>;
  return <>
    <span className="bs-err" role="alert">{t(`split.err.${problem.error}` as MessageKey, { at: problem.at, pages: pageCount })}</span>
    <span className="bs-hint">{t("split.rangesExample")}</span>
  </>;
}
