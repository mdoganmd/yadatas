import { useEffect, useRef, useState } from "react";
import { updateNotesShown, updateTakeNotes } from "../api/core";
import { currentLang, t } from "../i18n";
import { Icon } from "../icons/Icon";
import { NOTES } from "./notes";

interface Props {
  hold: boolean; // izin sorusu ya da kurtarma kartı sırada: notlar sonra
  closed: boolean; // Ayarlar ya da başka sağ panel açık: notlar kapanır, geri gelmez
  onOpenChange(open: boolean): void;
}

/** Güncellemeden sonraki ilk açılışta sürüm notları; Ayarlar panelinin kabuğunda. */
export function NotesPanel({ hold, closed, onOpenChange }: Props) {
  const [version, setVersion] = useState<string | null>(null);
  const asked = useRef(false);
  const waiting = hold || closed;
  useEffect(() => {
    if (waiting || asked.current) return;
    asked.current = true; // Rust notu bir kez verir
    updateTakeNotes().then((v) => {
      if (v) setVersion(v);
    }, () => {});
  }, [waiting]);
  useEffect(() => { if (closed) setVersion(null); }, [closed]);

  const notes = version && !closed ? NOTES[version]?.[currentLang()] : undefined;
  const open = !!notes;
  const change = useRef(onOpenChange);
  change.current = onOpenChange;
  useEffect(() => { change.current(open); }, [open]);
  // "Gösterildi" yalnız panel gerçekten ekrana gelince bildirilir.
  useEffect(() => { if (open) void updateNotesShown().catch(() => {}); }, [open]);
  useEffect(() => {
    if (!open) return;
    // Pencere düzeyinde: Escape'i kendine alan katmanlar (bulma çubuğu, menüler, sayfa pencereleri) olayı buraya ulaştırmaz.
    // Tam ekranda panel görünmez: Escape tam ekrandan çıkmanındır (App'in dinleyicisi sıraca sonra gelebilir).
    const key = (e: KeyboardEvent) => { if (e.key === "Escape" && !e.defaultPrevented && !document.querySelector(".app.fullscreen")) setVersion(null); };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [open]);

  if (!notes) return null;
  const list = (items: string[]) => <ul className="un-list">{items.map((item) => <li key={item}>{item}</li>)}</ul>;
  return (
    <aside className="sset glass open un-panel" aria-label={t("update.notesAdded")}>
      <div className="sh-h">
        <h2 className="dlg-t">{t("brand.name")} {version}</h2>
        <button type="button" className="ib" aria-label={t("settings.close")} title={t("settings.close")} onClick={() => setVersion(null)}><Icon name="x" /></button>
      </div>
      <div className="sscroll">
        <h3 className="un-h">{t("update.notesAdded")}</h3>
        {list(notes.added)}
        {notes.fixed.length > 0 && <div className="un-fixed"><h3 className="un-h">{t("update.notesFixed")}</h3>{list(notes.fixed)}</div>}
      </div>
      <div className="dlg-btns"><button type="button" className="btn primary" onClick={() => setVersion(null)}>{t("result.ok")}</button></div>
    </aside>
  );
}
