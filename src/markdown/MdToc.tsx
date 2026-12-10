import { t } from "../i18n";
import type { MdHeading } from "../api/core";

/** "İçindekiler": başlıklar, alt başlıklar girintili; etkin başlık vurgulu. Başlık yoksa çizilmez. */
export function MdToc({ headings, active, onGo }: { headings: MdHeading[]; active: string | null; onGo(id: string): void }) {
  if (headings.length === 0) return null;
  const top = Math.min(...headings.map((h) => h.level));
  return (
    <nav className="md-toc" aria-label={t("md.toc")}>
      <div className="md-toc-lbl" aria-hidden="true">{t("md.toc")}</div>
      <ul className="md-toc-list">
        {headings.map((h, i) => (
          <li key={`${h.id}:${i}`}>
            <button type="button" className={`md-toc-item${h.level === top ? " lvl1" : ""}${h.id === active ? " is-active" : ""}`} data-lvl={Math.min(h.level - top, 3)} aria-current={h.id === active ? "true" : undefined} onClick={() => onGo(h.id)}>{h.text}</button>
          </li>
        ))}
      </ul>
    </nav>
  );
}
