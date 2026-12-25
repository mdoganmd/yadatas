import type { ReactNode } from "react";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";

/** Markdown yazım ipuçları: solda görünüm (dt), sağda kaynak (dd). Satırlar tıklanmaz. */
export function MdTips() {
  const rows: [look: ReactNode, source: string, cls?: string][] = [
    [<strong className="tip-bold">{t("md.tip.bold")}</strong>, `**${t("md.tip.bold")}**`],
    [<em className="tip-italic">{t("md.tip.italic")}</em>, `*${t("md.tip.italic")}*`],
    [<del className="tip-del">{t("md.tip.strike")}</del>, `~~${t("md.tip.strike")}~~`],
    [<code className="tip-code">{t("md.tip.code")}</code>, `\`${t("md.tip.code")}\``],
    [<span className="tip-h1">{t("md.tip.h1")}</span>, `# ${t("md.tip.h1")}`],
    [<span className="tip-h2">{t("md.tip.h2")}</span>, `## ${t("md.tip.h2")}`],
    [`• ${t("md.tip.item")}`, `- ${t("md.tip.item")}`],
    [`1. ${t("md.tip.ordered")}`, `1. ${t("md.tip.ordered")}`],
    [<><span className="tip-box" aria-hidden="true" />{t("md.tip.todo")}</>, `- [ ] ${t("md.tip.todo")}`],
    [<span className="tip-quote">{t("md.tip.quote")}</span>, `> ${t("md.tip.quote")}`],
    [<span className="tip-link">{t("md.tip.text")}</span>, `[${t("md.tip.text")}](${t("md.tip.address")})`],
    [<><Icon name="image" />{t("md.tip.image")}</>, `![${t("md.tip.alt")}](${t("md.tip.file")})`, "tip-img"],
    [<><span className="tip-hr" aria-hidden="true" /><span className="sr-only">{t("md.tip.rule")}</span></>, "---"],
  ];
  // Karta tıklamak editörün odağını almaz; kaydırma çubuğu (offsetX >= clientWidth) sürüklenebilir kalır.
  return (
    <div className="fly glass md-tips" role="region" aria-label={t("md.tips")} onMouseDown={(e) => { if (e.target !== e.currentTarget || e.nativeEvent.offsetX < e.currentTarget.clientWidth) e.preventDefault(); }}>
      <h2>{t("md.tips")}</h2>
      <dl>
        {rows.map(([look, source, cls]) => (
          <div key={source}><dt className={cls}>{look}</dt><dd>{source}</dd></div>
        ))}
      </dl>
    </div>
  );
}
