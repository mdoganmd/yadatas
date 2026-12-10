import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import type { DocInfo } from "../api/core";
import { Dialog } from "../shell/Dialog";

type UdfInfo = NonNullable<DocInfo["udf"]>;

/** UDF e-imza kartı (mockups/5a/ekran/imza.html, K1): imzacı satırları, doğrulama kodu ve "doğrulanmadı" uyarısı. */
export function SignatureCard({ udf, onClose }: { udf: UdfInfo; onClose(): void }) {
  return (
    <Dialog className="udf-sign" snapCenter onCancel={onClose} actions={[{ label: t("result.ok"), kind: "primary", onClick: onClose }]}
      title={<>{t("udf.signTitle")}{udf.signRead && <span className="udf-cnt">{t(udf.signers.length === 1 ? "udf.signCountOne" : "udf.signCount", { n: udf.signers.length })}</span>}</>}>
      <button type="button" className="udf-x" aria-label={t("win.close")} onClick={onClose}><Icon name="x" /></button>
      {udf.signRead ? (
        <ul className="udf-list">
          {udf.signers.map((s, i) => (
            <li key={i} className="udf-row">
              <span className="udf-ico"><Icon name="certificate" /></span>
              <span className="udf-txt">
                <b>{s.name}</b>
                <span className="udf-sub">{s.signedAt ? `${s.signedAt} · ${s.issuer}` : s.issuer}</span>
              </span>
            </li>
          ))}
        </ul>
      ) : <p className="dlg-p">{t("udf.signUnreadable")}</p>}
      {udf.verifyCode && <div className="udf-code"><span>{t("udf.verifyCode")}</span><b>{udf.verifyCode}</b></div>}
      <div className="rk-warn"><Icon name="alert" /><span>{t("udf.notVerified")}</span></div>
    </Dialog>
  );
}
