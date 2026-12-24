import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { useEffect, useId, useRef, useState } from "react";
import { deleteSignature, listSignatures, ocrLanguages, type OcrLanguages, renameSignature, updateCheckNow, type UpdateCheck, type Backdrop, type OutputMode, type SavedSignature, type LightSurface, type Settings, type ThemePref } from "../api/core";
import brandMark from "../assets/brand/yadatas-isaret.svg";
import { t, type Lang, type MessageKey } from "../i18n";
import { Icon } from "../icons/Icon";
import { SigLabel } from "../marks/SigName";
import { resolveLang } from "./theme";

export const CLEARED_MS = 2000; // "Temizlendi" bu süre görünür

interface Props {
  settings: Settings; onChange(patch: Partial<Settings>): void; onClearHistory(): Promise<void>;
  onClose(): void; version: string; showLinks: boolean; open?: boolean; onError?(message: string): void;
}

function Segmented<T extends string>({ label, value, options, onPick, list, swatches }: { label: string; value: T; options: [T, MessageKey][]; onPick(v: T): void; list?: boolean; swatches?: boolean }) {
  // ARIA radyo düzeni: yalnız seçili radyo sekme durağıdır; oklar seçimi ve odağı birlikte taşır (uçlarda sarar).
  const onKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const d = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
    if (!d) return;
    e.preventDefault();
    const n = (options.findIndex(([v]) => v === value) + d + options.length) % options.length;
    onPick(options[n][0]);
    e.currentTarget.querySelectorAll<HTMLElement>('[role="radio"]')[n].focus();
  };
  return (
    <div className={list ? "out-opts" : "seg2"} role="radiogroup" aria-label={label} onKeyDown={onKeyDown}>
      {options.map(([v, key]) => {
        const name = t(key);
        return (
          <button key={v} type="button" role="radio" className={list ? "out-opt" : undefined} aria-checked={v === value} tabIndex={v === value ? 0 : -1} onClick={() => onPick(v)}
            data-surface-swatch={swatches ? v : undefined} aria-label={swatches ? name : undefined} title={swatches ? name : undefined}>
            {swatches ? <span className="surface-swatch" aria-hidden="true" /> :
              list ? <><span className="out-dot" aria-hidden="true" /><span>{name}</span></> : name}
          </button>
        );
      })}
    </div>
  );
}

function Switch({ label, describedBy, on, onToggle }: { label: string; describedBy?: string; on: boolean; onToggle(): void }) {
  return <button type="button" className="sw" role="switch" aria-checked={on} aria-label={label} aria-describedby={describedBy} onClick={onToggle} />;
}

const SURFACES: [LightSurface, MessageKey][] = [["a", "settings.surfaceA"], ["c", "settings.surfaceC"]];
const BACKDROPS: [Backdrop, MessageKey][] = [["opaque", "settings.backdropOpaque"], ["acrylic", "settings.backdropAcrylic"]];
const THEMES: [ThemePref, MessageKey][] = [["system", "settings.themeSystem"], ["light", "settings.themeLight"], ["dark", "settings.themeDark"]];
const OUTPUTS: [OutputMode, MessageKey][] = [["ask", "settings.outputAsk"], ["source", "settings.outputSource"], ["fixed", "settings.outputFixed"]];
const GAPS: [Settings["bookGap"], MessageKey][] = [["joined", "settings.bookGapJoined"], ["gap", "settings.bookGapSpaced"]];
const LANGS: [Lang, MessageKey][] = [["tr", "settings.langTr"], ["en", "settings.langEn"]];

export function SettingsPanel({ settings, onChange, onClearHistory, onClose, version, showLinks, open = true, onError }: Props) {
  const recoveryHint = useId();
  const [clr, setClr] = useState<"idle" | "ask" | "done">("idle");
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  // Panel kapanınca onay/"Temizlendi" durumu sıfırlanır; yeniden açılışta eski onay görünmez.
  useEffect(() => { if (!open) { clearTimeout(timer.current); setClr("idle"); } }, [open]);
  // Saklanan imzalar: panel her açılışında yeniden okunur; silme satır içinde sorulur.
  const [sigs, setSigs] = useState<SavedSignature[] | null>(null);
  const [askSig, setAskSig] = useState<string | null>(null);
  const [sigErr, setSigErr] = useState(false); // liste okunamadı: "boş" değil hata gösterilir
  useEffect(() => {
    if (!open) { setAskSig(null); return; }
    setSigErr(false);
    listSignatures().then(setSigs, () => { setSigs([]); setSigErr(true); });
  }, [open]);
  const dropSig = (id: string) => {
    setAskSig(null);
    deleteSignature(id).then(() => setSigs((l) => l && l.filter((x) => x.id !== id)), () => onError?.(t("error.internal"))); // silinemezse satır kalır
  };
  const renameSig = (id: string, name: string) => {
    renameSignature(id, name).then(() => setSigs((l) => l && l.map((x) => (x.id === id ? { ...x, name } : x))), () => onError?.(t("error.internal")));
  };
  // OCR dilleri: panel her açılışında yeniden okunur; okunamazsa satır gösterilmez.
  const [ocrLangs, setOcrLangs] = useState<OcrLanguages | null>(null);
  useEffect(() => {
    if (!open) return;
    let gone = false;
    ocrLanguages().then((l) => { if (!gone) setOcrLangs(l); }, () => { if (!gone) setOcrLangs(null); });
    return () => { gone = true; };
  }, [open]);
  // "Şimdi denetle" sonucu; panel kapanınca silinir.
  const updateHint = useId();
  const [checked, setChecked] = useState<UpdateCheck | "busy" | null>(null);
  useEffect(() => { if (!open) setChecked(null); }, [open]);
  const checkNow = () => {
    setChecked("busy");
    updateCheckNow().then(setChecked, () => setChecked({ result: "unreachable" }));
  };
  const set = onChange;
  const lang = settings.lang ?? resolveLang(null, navigator.language);
  const license = t("settings.licenseValue");

  const pickDir = async () => {
    try {
      const r = await openDialog({ directory: true, defaultPath: settings.outputDir ?? undefined });
      if (typeof r === "string") set({ outputDir: r });
    } catch { /* seçici açılamadı: ayar değişmez */ }
  };

  const confirmClear = async () => {
    try {
      await onClearHistory();
      setClr("done");
      timer.current = setTimeout(() => setClr("idle"), CLEARED_MS);
    } catch {
      setClr("idle");
    }
  };

  return (
    <aside className={`sset glass${open ? " open" : ""}`} aria-label={t("settings.title")} aria-hidden={!open}>
      <div className="sh-h">
        <h2>{t("settings.title")}</h2>
        <button type="button" className="ib" aria-label={t("settings.close")} title={t("settings.close")} onClick={onClose}><Icon name="x" /></button>
      </div>
      <div className="sscroll">
        <section className="grp">
          <h3 className="gh">{t("settings.groupView")}</h3>
          <div className="srow srow-inline"><div className="st"><b>{t("settings.theme")}</b></div>
            <Segmented label={t("settings.theme")} value={settings.theme} options={THEMES} onPick={(theme) => set({ theme })} /></div>
          <div className="srow srow-inline"><div className="st"><b>{t("settings.lightSurface")}</b></div>
            <Segmented swatches label={t("settings.lightSurface")} value={settings.lightSurface} options={SURFACES} onPick={(lightSurface) => set({ lightSurface })} /></div>
          <div className="srow srow-inline"><div className="st"><b>{t("settings.backdrop")}</b></div>
            <Segmented label={t("settings.backdrop")} value={settings.backdrop} options={BACKDROPS} onPick={(backdrop) => set({ backdrop })} /></div>
          <div className="srow"><div className="st"><b>{t("settings.lang")}</b></div>
            <Segmented label={t("settings.lang")} value={lang} options={LANGS} onPick={(l) => set({ lang: l })} /></div>
        </section>
        <section className="grp">
          <h3 className="gh">{t("settings.groupBook")}</h3>
          <div className="srow"><div className="st"><b>{t("settings.bookCover")}</b></div>
            <Switch label={t("settings.bookCover")} on={settings.bookCoverAlone} onToggle={() => set({ bookCoverAlone: !settings.bookCoverAlone })} /></div>
          <div className="srow"><div className="st"><b>{t("settings.bookGap")}</b></div>
            <Segmented label={t("settings.bookGap")} value={settings.bookGap} options={GAPS} onPick={(bookGap) => set({ bookGap })} /></div>
        </section>
        <section className="grp">
          <h3 className="gh">{t("settings.groupPrivacy")}</h3>
          <div className="srow"><div className="st"><b>{t("settings.rememberHistory")}</b></div>
            <Switch label={t("settings.rememberHistory")} on={settings.rememberHistory} onToggle={() => set({ rememberHistory: !settings.rememberHistory })} /></div>
          <div className="srow"><div className="st"><b>{t("settings.clearHistory")}</b></div>
            <div className="clr">
              {clr === "idle" && <button type="button" className="sbtn" onClick={() => setClr("ask")}>{t("settings.clearButton")}</button>}
              {clr === "ask" && (
                <span className="c-ask">{t("settings.clearAsk")}
                  <button type="button" className="sbtn" onClick={() => setClr("idle")}>{t("common.cancel")}</button>
                  <button type="button" className="sbtn danger" onClick={() => void confirmClear()}>{t("common.delete")}</button>
                </span>
              )}
              {clr === "done" && <span className="c-done" role="status"><Icon name="check" />{t("settings.cleared")}</span>}
            </div></div>
          <div className="srow srow-inline srow-even">
            <div className="st"><b>{t("update.setting")}</b><small id={updateHint}>{t("update.settingHint")}</small></div>
            <Switch label={t("update.setting")} describedBy={updateHint} on={settings.updateConsent === true} onToggle={() => set({ updateConsent: settings.updateConsent !== true })} />
          </div>
          <div className="up-check">
            <button type="button" className="sbtn" aria-disabled={checked === "busy" || undefined} onClick={() => { if (checked !== "busy") checkNow(); }}>{t("update.checkNow")}</button>
            <span role="status">{checked === null || checked === "busy" ? null
              : checked.result === "current" ? t("update.checkCurrent")
              : checked.result === "available" ? t("update.checkAvailable", { version: checked.version })
              : t("update.checkUnreachable")}</span>
          </div>
        </section>
        <section className="grp">
          <div className="set-sig-grp-h"><h3 className="gh">{t("sigset.title")}</h3><span className="set-sig-cnt">{sigs?.length ?? 0}</span></div>
          {sigs?.length === 0 && <p className="set-sig-empty-plain">{t(sigErr ? "error.internal" : "sigset.empty")}</p>}
          {!!sigs?.length && (
            <div className="set-sig-flat" role="list" aria-label={t("sigset.title")}>
              {sigs.map((s) => (
                <div key={s.id} role="listitem">
                  <div className="set-sig-frow">
                    <div className="set-sig-thumb">{s.pngBase64 ? <img src={`data:image/png;base64,${s.pngBase64}`} alt="" /> : <Icon name="alert" />}</div>
                    <div className="set-sig-meta"><SigLabel sig={s} onRename={renameSig} /></div>
                    <button type="button" className="set-sig-del" aria-label={t("common.delete")} title={t("common.delete")} onClick={() => setAskSig(s.id)}><Icon name="trash" /></button>
                  </div>
                  {askSig === s.id && (
                    <div className="set-sig-ask-row">
                      <span className="c-ask">{t("sigset.ask")}</span>
                      <div className="set-sig-ask-btns">
                        <button type="button" className="sbtn" onClick={() => setAskSig(null)}>{t("common.cancel")}</button>
                        <button type="button" className="sbtn danger" onClick={() => dropSig(s.id)}>{t("common.delete")}</button>
                      </div>
                    </div>
                  )}
                </div>
              ))}
            </div>
          )}
          <p className="snote">{t("sigset.privacy")}</p>
        </section>
        <section className="grp">
          <h3 className="gh">{t("settings.groupOutput")}</h3>
          <div className="srow-col">
            <div className="st"><b>{t("settings.outputFolder")}</b><small>{t("settings.outputHint")}</small></div>
            <Segmented list label={t("settings.outputFolder")} value={settings.outputMode} options={OUTPUTS} onPick={(outputMode) => set({ outputMode })} />
            {settings.outputMode === "fixed" && (
              <div className="out-fixed">
                <div className="out-path" title={settings.outputDir ?? undefined}><span>{settings.outputDir ?? t("settings.outputNone")}</span></div>
                <button type="button" className="sbtn" onClick={() => void pickDir()}>{t("settings.outputPick")}</button>
              </div>
            )}
          </div>
        </section>
        <section className="grp">
          <h3 className="gh">{t("settings.groupDocument")}</h3>
          <div className="srow srow-inline srow-even">
            <div className="st"><b>{t("settings.autoRecovery")}</b><small id={recoveryHint}>{t("settings.autoRecoveryHint")}</small></div>
            <Switch label={t("settings.autoRecovery")} describedBy={recoveryHint} on={settings.autoRecovery} onToggle={() => set({ autoRecovery: !settings.autoRecovery })} />
          </div>
          {showLinks && (
            <div className="srow"><div className="st"><b>{t("settings.openLinks")}</b><small>{t("settings.openLinksHint")}</small></div>
              <Switch label={t("settings.openLinks")} on={settings.openLinks} onToggle={() => set({ openLinks: !settings.openLinks })} /></div>
          )}
          {ocrLangs && (
            <div className="srow">
              <div className="st">
                <b>{t("ocr.settingsTitle")}</b>
                <div className="ocr-lang-row">
                  {([["tr", "ocr.langTr"], ["en", "ocr.langEn"]] as const).map(([l, key]) => (
                    <span key={l} className={`of-tag${ocrLangs[l] ? "" : " no"}`}>{t(key)} {ocrLangs[l] ? "✓" : "✗"}</span>
                  ))}
                </div>
                <small>{t("ocr.settingsHint")}</small>
              </div>
            </div>
          )}
        </section>
        <section className="grp about">
          <h3 className="gh">{t("settings.groupAbout")}</h3>
          <div className="about-brand">
            <img src={brandMark} alt="" draggable={false} />
            <div className="about-meta">
              <span className="brand-name">{t("brand.name")}</span>
              <span className="sv">{version ? t("settings.version", { version, license }) : license}</span>
            </div>
          </div>
          <p className="about-privacy">{t("settings.aboutPrivacy")}</p>
        </section>
      </div>
    </aside>
  );
}
