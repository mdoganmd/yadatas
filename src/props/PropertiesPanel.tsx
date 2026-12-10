import { useEffect, useRef, useState, type ReactNode } from "react";
import { CoreError, documentFonts, documentProperties, revealInFolder, type DocInfo, type DocProperties, type FontInfo } from "../api/core";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import { formatBytes, formatPdfDate, paperName } from "./format";

interface Props { open: boolean; doc: DocInfo; path: string; onClose(): void; onError(text: string): void }

const Row = ({ label, children }: { label: string; children: ReactNode }) => (
  <div className="of-row"><dt>{label}</dt><dd>{children}</dd></div>
);
const text = (label: string, v: string | null | undefined) => (v ? <Row label={label}>{v}</Row> : null); // değeri olmayan satır çizilmez

/** Belge özellikleri yan paneli (mockups/1c2/a/ozellikler.html Seçenek B): yalnız görüntüleme. */
export function PropertiesPanel({ open, doc, onClose, onError }: Props) {
  const [p, setP] = useState<DocProperties | null>(null);
  const [fonts, setFonts] = useState<FontInfo[] | null>(null);
  const [fontsOpen, setFontsOpen] = useState(false);
  const err = useRef(onError);
  err.current = onError;
  const close = useRef(onClose);
  close.current = onClose;
  const fontsFor = useRef<DocInfo | null>(null);

  const propsFor = useRef(doc.docId);
  useEffect(() => { // açılınca ve belge değişince (edited/saved) yeniden okunur
    if (!open) return;
    if (propsFor.current !== doc.docId) { propsFor.current = doc.docId; setP(null); } // sekme değişince eski belgenin bilgisi görünmesin
    let gone = false;
    documentProperties(doc.docId).then((r) => !gone && setP(r)).catch(() => !gone && err.current(t("error.internal")));
    return () => { gone = true; };
  }, [open, doc]);

  useEffect(() => { // yazı tipleri her belge sürümü için bir kez okunur (başlıktaki sayı için kapalıyken de)
    if (!open || fontsFor.current === doc) return;
    fontsFor.current = doc;
    setFonts(null);
    documentFonts(doc.docId).then((r) => { if (fontsFor.current === doc) setFonts(r); }).catch(() => { if (fontsFor.current === doc) { fontsFor.current = null; err.current(t("error.internal")); } });
  }, [open, doc]);

  useEffect(() => {
    if (!open) return;
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") close.current(); };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [open]);

  const first = doc.pages[0];
  // Dosya seçili açılır; .pdf olmayan uzantıda Rust reddederse (not_found) klasörün kendisi açılır.
  const reveal = () => {
    if (!p) return;
    revealInFolder(p.path).catch((e) => (e instanceof CoreError && e.code === "not_found" ? revealInFolder(p.folder) : Promise.reject(e))).catch(() => err.current(t("error.internal")));
  };
  return (
    <aside className={`sset of-side glass${open ? " open" : ""}`} aria-label={t("props.title")} aria-hidden={!open}>
      <div className="sh-h">
        <h2>{t("props.title")}</h2>
        <button type="button" className="ib" aria-label={t("settings.close")} title={t("settings.close")} onClick={onClose}><Icon name="x" /></button>
      </div>
      <div className="of-body">
        {p && (
          <>
            <section className="grp">
              <h3 className="gh">{t("props.groupFile")}</h3>
              <dl>
                {text(t("props.name"), p.fileName)}
                {p.folder && (
                  <Row label={t("props.location")}>
                    <button type="button" className="of-link" title={`${t("organize.revealFolder")}\n${p.folder}`} onClick={reveal}><Icon name="folder" /><span>{p.folder}</span></button>
                  </Row>
                )}
                {p.fileSize !== null && <Row label={t("props.size")}>{formatBytes(p.fileSize)}</Row>}
                <Row label={t("props.pageCount")}>{doc.pageCount}</Row>
                {first && <Row label={t("props.pageSize")}>{paperName(first)}</Row>}
              </dl>
            </section>
            <section className="grp">
              <h3 className="gh">{t("props.groupDoc")}</h3>
              <dl>
                {text(t("props.docTitle"), p.title)}
                {text(t("props.author"), p.author)}
                {text(t("props.subject"), p.subject)}
                {text(t("props.keywords"), p.keywords)}
                {text(t("props.creator"), p.creator)}
                {text(t("props.producer"), p.producer)}
                {text(t("props.created"), p.created && formatPdfDate(p.created))}
                {text(t("props.modified"), p.modified && formatPdfDate(p.modified))}
                {text(t("props.version"), p.pdfVersion)}
              </dl>
            </section>
            <section className="grp">
              <h3 className="gh">{t("props.groupSecurity")}</h3>
              <dl>
                <Row label={t("props.encrypted")}>{t(p.encrypted ? "props.yes" : "props.no")}</Row>
                <Row label={t("props.signed")}>{t(doc.signed ? "props.yes" : "props.no")}</Row>
                <Row label={t("props.canPrint")}>{t(p.canPrint ? "props.allowed" : "props.denied")}</Row>
                <Row label={t("props.canCopy")}>{t(p.canCopy ? "props.allowed" : "props.denied")}</Row>
              </dl>
            </section>
          </>
        )}
        <section className="grp">
          <button type="button" className="of-fbtn" aria-expanded={fontsOpen} onClick={() => setFontsOpen((o) => !o)}>
            <h3 className="gh">{t("props.groupFonts")}</h3>
            {fonts && <span className="org-tag">{fonts.length}</span>}
            <Icon name="chevronDown" />
          </button>
          {fontsOpen && fonts && (
            <>
              <ul className="of-fonts">
                {fonts.map((f, i) => (
                  <li key={i}>
                    <span className="nm">{f.name}</span><span className="ft">{f.kind}</span>
                    <span className={`of-tag${f.embedded ? "" : " no"}`}>{t(f.embedded ? "props.embedded" : "props.notEmbedded")}</span>
                  </li>
                ))}
              </ul>
              <p className="of-fnote">{t("props.fontNote")}</p>
            </>
          )}
        </section>
      </div>
    </aside>
  );
}
