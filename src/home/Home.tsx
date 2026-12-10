import { useState } from "react";
import type { RecentDoc } from "../api/core";
import brandMark from "../assets/brand/yadatas-isaret.svg";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";

export const RECENT_MAX = 5;

interface Props {
  /** null → geçmiş kapalı, "Son belgeler" bölümü hiç çizilmez. */
  recent: RecentDoc[] | null;
  onPick(): void; onMerge(): void; onSplit(): void; onConvert(): void; onScan(): void; onCompress(): void; onNewMarkdown(): void; onOpenRecent(path: string): void; onClearHistory(): Promise<void>;
}

export function Home({ recent, onPick, onMerge, onSplit, onConvert, onScan, onCompress, onNewMarkdown, onOpenRecent, onClearHistory }: Props) {
  const [asking, setAsking] = useState(false);
  const confirm = async () => {
    try { await onClearHistory(); } catch { /* uyarıyı App verir */ }
    setAsking(false);
  };
  return (
    <section className="home" aria-label={t("home.region")}>
      <div className="home-content">
        <div className="home-brand">
          <img src={brandMark} alt="" draggable={false} />
          <h1 className="brand-name">{t("brand.name")}</h1>
          <div className="home-brand-space" aria-hidden="true" />
        </div>
        <div className={`hgrid${recent === null ? " solo" : ""}`}>
          <div className="hl">
            <div className="drop">
              <span className="dico"><Icon name="upload" /></span>
              <div className="dt">{t("viewer.dropHint")}</div>
              <button type="button" className="btn primary" onClick={onPick}><Icon name="open" />{t("home.choose")}</button>
            </div>
            <div className="trow" role="group" aria-label={t("home.tools")}>
              <button type="button" className="tpill" onClick={onMerge}><Icon name="merge" /><span>{t("home.merge")}</span></button>
              <button type="button" className="tpill" onClick={onSplit}><Icon name="split" /><span>{t("home.split")}</span></button>
              <button type="button" className="tpill" onClick={onConvert}><Icon name="convert" /><span>{t("convert.title")}</span></button>
              <button type="button" className="tpill" onClick={onScan}><Icon name="scan" /><span>{t("scan.title")}</span></button>
              <button type="button" className="tpill" onClick={onCompress}><Icon name="compress" /><span>{t("tools.compress")}</span></button>
              <button type="button" className="tpill" onClick={onNewMarkdown}><Icon name="newMd" /><span>{t("home.newMd")}</span></button>
            </div>
          </div>
          {recent && (
            <div className="hr">
              <div className="rhead">
                <h2 className="lbl">{t("home.recent")}</h2>
                {recent.length > 0 && (asking ? (
                  <span className="c-ask">{t("settings.clearAsk")}
                    <button type="button" className="sbtn" onClick={() => setAsking(false)}>{t("common.cancel")}</button>
                    <button type="button" className="sbtn danger" onClick={() => void confirm()}>{t("common.delete")}</button>
                  </span>
                ) : (
                  <button type="button" className="quiet" onClick={() => setAsking(true)}>{t("home.clear")}</button>
                ))}
              </div>
              {recent.length === 0 ? (
                <p className="rempty">{t("home.empty")}</p>
              ) : (
                <div className="rlist">
                  {recent.slice(0, RECENT_MAX).map((r) => (
                    <button key={r.path} type="button" className="rec" onClick={() => onOpenRecent(r.path)}>
                      <Icon name="doc" />
                      <span className="rc-t"><b>{r.fileName}</b><small>{r.folder}</small></span>
                      <span className="rc-p">{t("home.lastPage", { page: r.page })}</span>
                    </button>
                  ))}
                </div>
              )}
          </div>
        )}
        </div>
      </div>
    </section>
  );
}
