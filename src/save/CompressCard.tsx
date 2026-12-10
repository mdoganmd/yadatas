import { useEffect, useId, useState } from "react";
import { cancelEstimate, CoreError, documentProperties, estimateCompressedSize, type CompressLevel, type DocInfo, type EstimateSizeResult } from "../api/core";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import { formatBytes } from "../props/format";
import { Dialog } from "../shell/Dialog";

interface Props {
  doc: DocInfo;
  pending?: CompressLevel;
  onApply(level: CompressLevel | null): void;
  onClose(): void;
}

const LEVELS = ["light", "balanced", "strong"] as const;
let nextRequestId = 0;

export function CompressCard({ doc: { docId }, pending, onApply, onClose }: Props) {
  const id = useId();
  const [hadOption] = useState(pending !== undefined);
  const [level, setLevel] = useState<CompressLevel | "none">(pending ?? "balanced");
  const [size, setSize] = useState<number | null>(null);
  const [baseline, setBaseline] = useState<{ docId: number; bytes: number } | null>(null);
  const [estimate, setEstimate] = useState<EstimateSizeResult | "computing" | null>("computing");

  useEffect(() => {
    let active = true;
    documentProperties(docId).then((p) => { if (active) setSize(p.fileSize); }, () => {});
    return () => { active = false; };
  }, [docId]);

  useEffect(() => {
    if (level === "none") return;
    const requestId = ++nextRequestId;
    let active = true;
    let requested = false;
    setEstimate("computing");
    const timer = setTimeout(() => {
      requested = true;
      void estimateCompressedSize(docId, level, requestId).then((result) => {
        if (active && result.requestId === requestId) {
          setBaseline({ docId, bytes: result.plainBytes });
          setEstimate(result);
        }
      }, (error: unknown) => {
        if (active && !(error instanceof CoreError && error.code === "cancelled")) setEstimate(null);
      });
    }, 200);
    return () => {
      active = false;
      clearTimeout(timer);
      if (requested) void cancelEstimate(docId, requestId).catch(() => {});
    };
  }, [docId, level]);

  const choices = hadOption ? (["none", ...LEVELS] as const) : LEVELS;
  const plainSize = baseline?.docId === docId ? baseline.bytes : size;
  return (
    <Dialog title={t("tools.compress")} className="save-option-card" snapCenter onCancel={onClose} actions={[
      { label: t("save.optionCancel"), kind: "secondary", onClick: onClose },
      { label: t("save.optionApply"), kind: "primary", onClick: () => onApply(level === "none" ? null : level) },
    ]}>
      <div className="save-option-body">
        <div className="compress-levels" role="radiogroup" aria-label={t("compress.level")}>
          {choices.map((choice) => (
            <label key={choice} className="compress-level">
              <input type="radio" name={id} checked={level === choice} aria-labelledby={`${id}-${choice}`}
                aria-describedby={`${id}-${choice}-desc`} onChange={() => { setEstimate("computing"); setLevel(choice); }} />
              <span className="compress-radio" aria-hidden="true" />
              <span>
                <b id={`${id}-${choice}`}>{t(`compress.${choice}`)}</b>
                <span id={`${id}-${choice}-desc`}>{t(`compress.${choice}Desc`)}</span>
              </span>
            </label>
          ))}
        </div>
        {level !== "none" && (
          <div className="compress-details">
            {plainSize !== null && (
              <div className="compress-estimate" role="status">
                <Icon name={estimate === "computing" ? "ring" : "info"} />
                <b>{formatBytes(plainSize)}</b>
                {estimate !== null && <>{" "}<span>→</span>{" "}
                  {estimate === "computing" ? <span className="compress-computing">{t("compress.computing")}</span> : (
                    <><span>{t("compress.approx")}</span>{" "}<b>{formatBytes(estimate.bytes)}</b></>
                  )}
                </>}
              </div>
            )}
            {level !== "light" && <p className="save-option-note"><Icon name="warnTriangle" />{t("compress.warning")}</p>}
            {estimate !== null && estimate !== "computing" && estimate.bytes >= estimate.plainBytes &&
              <p className="save-option-note">{t("notice.compression_no_gain")}</p>}
          </div>
        )}
      </div>
      <p className="save-option-next">{t("save.optionNext")}</p>
    </Dialog>
  );
}
