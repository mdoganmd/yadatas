import { getVersion } from "@tauri-apps/api/app";
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { onUpdateState, updateCancel, updateDownload, updateOpenRelease, updateState, type UpdateState } from "../api/core";
import { currentLang, t } from "../i18n";
import { Icon } from "../icons/Icon";

const mb = (bytes: number) => (bytes / (1024 * 1024)).toLocaleString(currentLang(), { minimumFractionDigits: 1, maximumFractionDigits: 1 });
const FAILED = { network: "update.failedNetwork", verify: "update.failedVerify", install: "update.failedInstall" } as const;

/** Başlık çubuğundaki "Güncelleme" düğmesi ve penceresi; durum Rust'tan gelir. `blocked`: bir uyarı penceresi açık. */
export function UpdateButton({ blocked = false }: { blocked?: boolean }) {
  const [state, setState] = useState<UpdateState>({ state: "idle" });
  const [current, setCurrent] = useState("");
  const [open, setOpen] = useState(false);
  const [refused, setRefused] = useState<"busy" | "opening" | null>(null); // kurulum neden başlamadı
  const pressed = useRef(false); // düğmeye bu pencerede basıldı: kendiliğinden açılış ve odak yalnız burada
  const btn = useRef<HTMLButtonElement>(null);
  const pop = useRef<HTMLDivElement>(null);
  const failed = state.state === "failed";

  useEffect(() => {
    let gone = false, heard = false, off: (() => void) | undefined;
    onUpdateState((s) => { heard = true; setState(s); }).then((un) => { if (gone) un(); else off = un; }, () => {});
    // Olay yanıttan önce geldiyse eski yanıt onu ezmesin.
    updateState().then((s) => { if (!gone && !heard && s) setState(s); }, () => {});
    getVersion().then((v) => { if (!gone) setCurrent(v); }, () => {});
    return () => { gone = true; off?.(); };
  }, []);
  useEffect(() => {
    const here = pressed.current;
    setRefused(null);
    if (state.state === "idle" || state.state === "available") pressed.current = false;
    if (state.state === "ready" && here) setOpen(true); // odak taşınmaz
    // Kurulum hatasında pencere yeni açılmıştır: orada da kendiliğinden bildirilir.
    if (state.state === "failed" && (here || state.kind === "install")) setOpen(true);
    if (state.state === "idle") setOpen(false);
    // Düğmeler değişince odak gövdeye düşmesin.
    else if (here && document.activeElement === document.body) pop.current?.focus();
  }, [state.state]);

  const shown = open && !blocked && state.state !== "idle";
  // Kapatmak hata durumunu da siler; odak düğmeye döner (dışarı tıklamada odak çalınmaz).
  const close = (refocus = true) => {
    setOpen(false);
    setRefused(null);
    if (refocus) btn.current?.focus();
    if (failed) void updateCancel().catch(() => {});
  };
  const closeRef = useRef(close);
  closeRef.current = close;
  useEffect(() => {
    if (!shown) return;
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      // Üstteki uyarı penceresinin Escape'i onundur (odak pencereciğin içindeyse tuş bizim).
      if (!pop.current?.contains(document.activeElement) && document.querySelector('[aria-modal="true"]:not([hidden] *, [inert] *)')) return;
      e.preventDefault(); e.stopImmediatePropagation(); closeRef.current();
    };
    const down = (e: MouseEvent) => {
      const at = e.target as Node;
      if (!pop.current?.contains(at) && !btn.current?.contains(at)) closeRef.current(false);
    };
    window.addEventListener("keydown", key, true);
    document.addEventListener("mousedown", down);
    return () => { window.removeEventListener("keydown", key, true); document.removeEventListener("mousedown", down); };
  }, [shown]);

  if (state.state === "idle") return null;
  const title = state.state === "failed" ? t("update.button")
    : t(state.state === "downloading" ? "update.downloading" : state.state === "ready" ? "update.downloaded" : "update.ready", { version: state.version });
  const install = () => {
    const closing = state.state === "ready";
    pressed.current = true;
    setRefused(null);
    updateDownload().then((r) => {
      if (r?.started === false) setRefused(r.reason);
      else if (closing) setOpen(false); // kapatma sırası başladı: sorular öne gelir
    }, () => {});
  };
  const toggle = () => {
    if (shown) { close(); return; }
    if (document.querySelector('[role="alertdialog"]')) return; // soru açıkken (kaydet vb.) açılmaz
    setOpen(true);
    requestAnimationFrame(() => pop.current?.focus());
  };

  return (
    <>
      <button ref={btn} type="button" className="up-pill" data-nav-keys aria-haspopup="dialog" aria-expanded={shown}
        aria-label={`${t("update.button")}: ${state.state === "failed" ? t(FAILED[state.kind]) : title}`} onClick={toggle}>
        <Icon name="download" /><span>{t("update.button")}</span>
      </button>
      {shown && createPortal(
        <div ref={pop} className="up-pop glass" role="dialog" aria-label={title} tabIndex={-1}>
          <h2 className="dlg-t">{title}</h2>
          {(state.state === "available" || state.state === "ready") && <>
            <p className="dlg-p">{t("update.current", { version: current })}</p>
            <button type="button" className="up-link" onClick={() => void updateOpenRelease().catch(() => {})}><span>{t("update.whatsNew")}</span><Icon name="external" /></button>
          </>}
          {state.state === "downloading" && <>
            <div className="pbar" role="progressbar" aria-label={title} aria-valuemin={state.total ? 0 : undefined}
              aria-valuemax={state.total ?? undefined} aria-valuenow={state.total ? state.got : undefined}>
              <i style={{ width: state.total ? `round(down, ${Math.min(100, Math.round((state.got / state.total) * 100))}%, 1px)` : 0 }} />
            </div>
            <p className="dlg-p">{state.total ? `${mb(state.got)} / ${mb(state.total)} MB` : `${mb(state.got)} MB`}</p>
          </>}
          {state.state === "failed" && <>
            <p className="dlg-p" role="alert">{t(FAILED[state.kind])}</p>
            {/* Doğrulama hatasında bağlantı yok: oradaki dosya da güvenilmez olabilir. */}
            {state.kind === "install" && <button type="button" className="up-link" onClick={() => void updateOpenRelease().catch(() => {})}><span>{t("update.openRelease")}</span><Icon name="external" /></button>}
          </>}
          {refused && <p className="dlg-p" role="alert">{t(refused === "busy" ? "update.busy" : "update.opening")}</p>}
          <div className="dlg-btns">
            {state.state === "downloading" ? <button type="button" className="btn sec" onClick={() => { void updateCancel().catch(() => {}); btn.current?.focus(); }}>{t("common.cancel")}</button>
              : state.state === "failed" && state.kind !== "network" ? <button type="button" className="btn sec" onClick={() => close()}>{t("result.ok")}</button>
              : <>
                <button type="button" className="btn sec" onClick={() => close()}>{t("update.later")}</button>
                <button type="button" className="btn primary" onClick={install}>{t(state.state === "ready" ? "update.closeInstall" : "update.install")}</button>
              </>}
          </div>
        </div>, document.body)}
    </>
  );
}
