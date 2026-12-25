import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";

export type NoticeKind = "info" | "error" | "ok";
export interface NoticeAction { label: string; run(): void; accent?: boolean }
/** En çok bir eylem; hata her zaman kalıcıdır. sub: ikinci satırlar; closable: kapatma düğmesi (hata zaten kapatılır); alert: uyarı simgesi; lead: " · " öncesi kalın; onClose: kullanıcı X'e bastı. */
export interface NoticeOpts { kind?: NoticeKind; action?: NoticeAction; sticky?: boolean; sub?: string[]; closable?: boolean; alert?: boolean; lead?: boolean; onClose?(): void; wrap?: boolean /* uzun metin kesilmez, sarar */; fit?: boolean /* tek satırlık hap; yalnız pencere darsa sarar */; ms?: number /* süreli uyarının süresi */ }
export interface Notice { id: number; text: string; kind: NoticeKind; action?: NoticeAction; sticky: boolean; sub?: string[]; closable?: boolean; alert?: boolean; lead?: boolean; onClose?(): void; wrap?: boolean; fit?: boolean; ms?: number }
export interface NoticeProgress { done: number; total: number; onCancel(): void }
export const NOTICE_MS = 5000; // bilgi uyarısı bu süre sonra kendiliğinden silinir

const R = 12, C = 2 * Math.PI * R; // halka: 28 birimlik çizim alanı, 22 px'e ölçeklenir

function Pill({ notice, hidden, onDismiss }: { notice: Notice; hidden: boolean; onDismiss(id: number): void }) {
  const err = notice.kind === "error";
  const ok = notice.kind === "ok";
  const icon = ok ? "checkMark" : "info";
  const timed = !notice.sticky;
  const [paused, setPaused] = useState(false);
  const ms = notice.ms ?? NOTICE_MS;
  const left = useRef(ms); // duraklatınca kalan süre; uyarı değişince Pill yeniden kurulur (key)
  useEffect(() => {
    if (!timed || paused || hidden) return;
    const start = Date.now();
    const h = setTimeout(() => onDismiss(notice.id), left.current);
    return () => { clearTimeout(h); left.current -= Date.now() - start; };
  }, [timed, paused, hidden, notice.id, onDismiss]);
  const close = err || !!notice.closable;
  const btn = !!notice.action || close;
  const multi = !!notice.sub?.length || !!notice.wrap;
  const [bold, rest] = notice.lead && notice.text.includes(" · ") ? notice.text.split(/(?= · )/, 2) : [null, notice.text];
  const text = bold ? <><strong>{bold}</strong>{rest}</> : notice.text;
  return (
    <div className={`nb glass${err ? " err" : ok ? " ok" : ""}${btn ? " has-btn" : ""}${multi ? " is-multi" : ""}${notice.fit ? " is-fit" : ""}`} role={err ? "alert" : "status"} hidden={hidden}
      onMouseEnter={timed ? () => setPaused(true) : undefined} onMouseLeave={timed ? () => setPaused(false) : undefined}>
      {timed ? (
        <span className={`nb-ring${paused || hidden ? " paused" : ""}`}>
          <svg className="rg" viewBox="0 0 28 28" aria-hidden="true"><circle className="tr" cx="14" cy="14" r={R} /><circle className="pr" cx="14" cy="14" r={R} strokeDasharray={C} style={{ animationDuration: `${ms}ms` }} /></svg>
          <Icon name={icon} />
        </span>
      ) : <Icon name={err || notice.alert ? "alert" : icon} className="nb-ic" />}
      {notice.sub?.length
        ? <div className="nb-stack"><span className="nb-tx" title={notice.text}>{text}</span>{notice.sub!.map((s) => <span key={s} className="nb-sub">{s}</span>)}</div>
        : <span className="nb-tx" title={notice.text}>{text}</span>}
      {notice.action && <button type="button" className={`nb-act${notice.action.accent ? " is-accent" : ""}`} onClick={notice.action.run}>{notice.action.label}</button>}
      {close && <button type="button" className="nb-x" aria-label={t("notice.close")} onClick={() => { notice.onClose?.(); onDismiss(notice.id); }}><Icon name="x" /></button>}
    </div>
  );
}

/** OCR ilerlemesi: total 0 iken sayfalar hâlâ sınıflandırılıyor (metinsiz, boş çubuk). */
function ProgressPill({ done, total, onCancel }: NoticeProgress) {
  const bar = useRef<HTMLSpanElement>(null);
  const known = total > 0;
  const [barW, setBarW] = useState(0);
  useLayoutEffect(() => setBarW(bar.current?.offsetWidth ?? 0), []); // genişlik --nb-bar-w'den okunur; hap yeniden kurulunca ilk boyamadan önce doğru dolgu
  const fill = known ? Math.round((Math.min(done, total) / total) * barW) : 0; // dolgu tam piksele yuvarlanır
  return (
    <div className="nb glass has-btn" role="status">
      <Icon name="ring" />
      <span className="nb-tx">{total > 0 ? t("ocr.progress", { done: Math.min(done + 1, total), total }) : t("ocr.preparing")}</span>
      <span ref={bar} className="nb-mini-bar" role="progressbar" aria-valuemin={known ? 0 : undefined} aria-valuemax={known ? total : undefined} aria-valuenow={known ? Math.min(done, total) : undefined}><i style={{ width: fill }} /></span>
      <button type="button" className="nb-act" onClick={onCancel}>{t("convert.cancel")}</button>
    </div>
  );
}

/** Belge alanının altında ortalı yüzen hap. hoverText (bağlantı üzerindeki metin) varken saklı uyarı gizlenir ve süresi durur. */
export function NoticeBar({ notice, hoverText, onDismiss, progress }: { notice: Notice | null; hoverText?: string | null; onDismiss(id: number): void; progress?: NoticeProgress | null }) {
  return (
    <div className="nb-wrap">
      {progress && <ProgressPill {...progress} />}
      {!progress && notice && <Pill key={notice.id} notice={notice} hidden={!!hoverText} onDismiss={onDismiss} />}
      {hoverText && <div className="nb glass" role="status"><Icon name="info" className="nb-ic" /><span className="nb-tx">{hoverText}</span></div>}
    </div>
  );
}
