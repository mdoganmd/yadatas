import type { ReactNode } from "react";
import type { DraftView, Fill } from "../api/core";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import { useSnapCenter } from "../shell/useSnapCenter";
import { FILLS, type RedactState } from "./redact";

const TOOL_ICONS = { area: "redactArea", text: "redactText", find: "search" } as const;
const TOOLS = ["area", "text", "find"] as const;

interface Props {
  s: RedactState;
  drafts: number;
  redacted: number;
  saving: boolean;
  selectedDraft?: DraftView;
  findCard?: ReactNode;
  onRecolor?(op: { update: DraftView }): void;
  onRecolorAll(fill: Fill): void;
  onChange(p: Partial<RedactState>): void;
  onErase(): void;
  onApply(): void;
  onClose(): void;
}

export function RedactToolbar({ s, drafts, redacted, saving, selectedDraft, findCard, onRecolor, onRecolorAll, onChange, onErase, onApply, onClose }: Props) {
  const snap = useSnapCenter<HTMLDivElement>();
  const count = redacted + drafts;
  const applyDisabled = saving || count === 0;
  const fill = selectedDraft?.fill ?? s.fill;
  const setFill = (next: Fill) => {
    if (saving || (next === fill && (selectedDraft || drafts === 0))) return;
    if (selectedDraft) onRecolor?.({ update: { ...selectedDraft, fill: next } });
    else if (drafts > 0) onRecolorAll(next);
    else onChange({ fill: next });
  };

  return (
    <div className="mark-stage">
      <div className="ann-stack" ref={snap}>
        <div className="ann-bar glass redacttoolbar" role="toolbar" aria-label={t("redact.toolbar")}>
          {TOOLS.map((tool) => (
            <button key={tool} type="button" className="ann-tbtn" aria-label={t(`redact.${tool}`)} title={t(`redact.${tool}Tip`)}
              aria-pressed={s.tool === tool} aria-expanded={tool === "find" ? s.findOpen : undefined}
              onClick={() => onChange(tool === "find" && s.findOpen ? { tool: "area", findOpen: false } : { tool, findOpen: tool === "find" })}>
              <Icon name={TOOL_ICONS[tool]} />
            </button>
          ))}
          <div className="ann-vsep" />
          <div className="swatches" role="radiogroup" aria-label={t("redact.fill")}>
            {FILLS.map((choice) => (
              <button key={choice} type="button" role="radio"
                className={choice === "textOnly" ? "redact-text-only ann-tbtn" : `swatch redact-${choice}${choice === fill ? " on" : ""}`}
                aria-label={t(`redact.${choice}`)} title={t(choice === "textOnly" ? "redact.textOnlyTip" : `redact.${choice}`)}
                aria-checked={choice === fill} disabled={saving} onClick={() => setFill(choice)}>
                {choice === "textOnly" && <><Icon name="textOnlySlash" /><span>{t("redact.textOnly")}</span></>}
              </button>
            ))}
          </div>
          <div className="ann-vsep" />
          <button type="button" className="ann-tbtn redact-erase" aria-label={t("redact.erase")} title={t("redact.eraseTip")} disabled={saving || drafts === 0} onClick={onErase}>
            <Icon name="redactErase" />
          </button>
          <button type="button" className="redact-apply" title={t(applyDisabled ? "redact.applyNone" : "redact.applyTip")} disabled={applyDisabled} onClick={onApply}>
            {count ? t("redact.applyCount", { n: count }) : t("redact.apply")}
          </button>
          <div className="ann-vsep" />
          <button type="button" className="ann-tbtn" aria-label={t("redact.close")} title={t("redact.close")} onClick={onClose}>
            <Icon name="x" />
          </button>
        </div>
        {s.findOpen && findCard}
      </div>
    </div>
  );
}
