import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { mdResolveLink, openExternal } from "../api/core";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import type { Tab } from "../tabs/tabs";
import "./md.css";
import { findRanges } from "./mdFind";
import { patchChildren } from "./mdPatch";
import { MdToc } from "./MdToc";
import { previewDelay, useMdScreen } from "./useMdScreen";

const scrollMemo = new Map<number, number>(); // sekme kimliği → kaydırma konumu (mod/sekme değişiminde korunur); en çok MEMO_MAX sekme
const MEMO_MAX = 64;
const remember = (id: number, top: number) => { scrollMemo.delete(id); scrollMemo.set(id, top); if (scrollMemo.size > MEMO_MAX) scrollMemo.delete(scrollMemo.keys().next().value!); };
const GAP = 16;

/** Kartın sol kenarı: kart pencerede ortalanır, İçindekiler sığmazsa kart yalnız o kadar sağa itilir (tam sayı). */
export const mdLeft = (avail: number, cardW: number, tocW: number): number => Math.max(0, Math.floor((avail - cardW) / 2) - tocW);

/** Yazı büyüklüğü: her boyut kendi içinde yuvarlanır, ekranda hep tam piksel çıkar. */
const sizes = (k: number): Record<string, string> => {
  const px = (n: number) => `${Math.round(n * k)}px`;
  return { "--md-fs": px(14), "--md-lh": px(21), "--md-h1-fs": px(24), "--md-h1-lh": px(30), "--md-h2-fs": px(17), "--md-h2-lh": px(24), "--md-h3-fs": px(15), "--md-h3-lh": px(22), "--md-code-fs": px(13), "--md-code-lh": px(18), "--md-table-lh": px(19) };
};

/** Yüklenemeyen resmin yerine geçen not. */
function failedNote(img: HTMLImageElement): HTMLElement {
  const n = document.createElement("span");
  n.className = "md-imgnote"; n.dataset.kind = "failed"; n.dataset.label = t("md.imageFailed"); n.textContent = img.getAttribute("alt") ?? "";
  return n;
}

/** `preview`: düzenleme görünümünün canlı önizlemesi (İçindekiler yok, boyuta göre gecikmeli yenileme, ayrı kaydırma belleği); `focusHeading`: kaydırılacak başlığın sırası. */
export function MdReader({ tab, onOpenLink, preview = false, focusHeading = null, query = "", current = 0, onTotal, onError }: {
  tab: Pick<Tab, "id" | "path" | "md">; onOpenLink(path: string): void; preview?: boolean; focusHeading?: number | null;
  /** Arama: yalnız kartın metin düğümlerinde aranır (İçindekiler hariç); `current` 0'dan başlar, `onTotal` eşleşme sayısını bildirir. */
  query?: string; current?: number; onTotal?(n: number): void; onError?(): void;
}) {
  const md = tab.md!;
  const memoId = preview ? -tab.id : tab.id;
  const { screen: s, error } = useMdScreen(md.text, tab.path, preview ? previewDelay(md.text.length) : 0);
  const host = useRef<HTMLDivElement>(null);
  const wrap = useRef<HTMLDivElement>(null);
  const card = useRef<HTMLDivElement>(null);
  const heads = useRef<HTMLElement[]>([]); // yerleştirmede bir kez toplanır
  const placed = useRef(false); // içerik yerleşip kaydırma geri yüklenmeden konum kaydedilmez
  const raf = useRef(0);
  const failed = useRef(new Set<string>()); // yüklenemeyen resim adresleri: yeni HTML'de de nota çevrilir, karttaki blokla eşit kalsın
  const [active, setActive] = useState<string | null>(null);
  const [blocks, setBlocks] = useState<HTMLElement[]>([]); // kopyala düğmesi takılan kod blokları (yalnız okuma görünümü)
  const toc = preview ? undefined : s?.headings;

  const go = useCallback((id: string) => {
    const h = host.current, el = heads.current.find((x) => x.id === id);
    if (!h || !el) return;
    h.scrollTop += el.getBoundingClientRect().top - h.getBoundingClientRect().top - GAP;
    el.tabIndex = -1;
    el.focus({ preventScroll: true });
  }, []);

  const mark = useCallback(() => {
    raf.current = 0;
    const h = host.current;
    if (!h || preview) return; // önizlemede İçindekiler yok
    const edge = h.getBoundingClientRect().top + GAP + 1;
    let cur: string | null = null;
    for (const el of heads.current) { if (el.getBoundingClientRect().top > edge) break; cur = el.id; }
    setActive(cur ?? heads.current[0]?.id ?? null);
  }, [preview]);
  const onScroll = () => {
    if (placed.current && host.current) remember(memoId, host.current.scrollTop);
    if (!raf.current) raf.current = requestAnimationFrame(mark);
  };
  useEffect(() => () => { if (raf.current) cancelAnimationFrame(raf.current); }, []);

  // HTML çekirdekten gelir (ham HTML kaçışlı); yerleştirdikten sonra bağlantı/resim düzeltmeleri ve kaydırma geri yüklenir.
  useLayoutEffect(() => {
    const c = card.current;
    if (!c || (!s && !error)) return;
    if (error) {
      c.replaceChildren();
      const n = document.createElement("p");
      n.className = "md-error"; n.textContent = t("md.renderFailed");
      c.append(n);
    } else if (s) {
      // Ayrık şablonda hazırlanır (resimler burada yüklenmez), sonra karta girer.
      const tpl = document.createElement("template");
      tpl.innerHTML = s.html;
      const next = tpl.content;
      next.querySelectorAll("a").forEach((a) => a.setAttribute("draggable", "false"));
      next.querySelectorAll<HTMLElement>(".md-imgnote").forEach((n) => n.setAttribute("data-label", t(n.dataset.kind === "web" ? "md.imageWeb" : "md.imageFailed")));
      next.querySelectorAll("img").forEach((img) => {
        const src = img.getAttribute("src") ?? "";
        if (failed.current.has(src)) img.replaceWith(failedNote(img));
        else img.addEventListener("error", () => { failed.current.add(src); img.replaceWith(failedNote(img)); }, { once: true });
      });
      if (!preview) next.querySelectorAll("pre").forEach((pre) => {
        const box = document.createElement("div");
        box.className = "md-code"; pre.replaceWith(box); box.append(pre);
      });
      heads.current.forEach((h) => h.removeAttribute("tabindex")); // go()'nun izi; kalırsa başlık "değişmiş" sayılır
      // Okuma görünümü toptan değiştirir: aramanın canlı Range'leri tek tek silmede her adımda güncellenir, saniyeler sürer.
      if (preview) patchChildren(c, next); else c.replaceChildren(next);
    }
    heads.current = [...c.querySelectorAll<HTMLElement>("h1,h2,h3,h4,h5,h6")];
    if (!preview) {
      const found = [...c.querySelectorAll<HTMLElement>(".md-code")];
      setBlocks((old) => (found.length || old.length ? found : old));
    }
    if (host.current) host.current.scrollTop = scrollMemo.get(memoId) ?? 0;
    placed.current = true;
    mark();
  }, [s, error, memoId, mark, preview]);

  // Arama: blok başına (satır içi işaretleri aşarak) taranır; yazarken ~150 ms gecikir, boşaltmak hemen etkir. Vurgu CSS Custom Highlight API ile.
  const [q, setQ] = useState(query);
  useEffect(() => {
    if (!query.trim()) { setQ(query); return; }
    const id = setTimeout(() => setQ(query), 150);
    return () => clearTimeout(id);
  }, [query]);
  const ranges = useRef<Range[]>([]);
  const onTotalRef = useRef(onTotal);
  onTotalRef.current = onTotal;
  useLayoutEffect(() => {
    const hl = typeof CSS !== "undefined" ? CSS.highlights : undefined;
    const found = card.current && !preview ? findRanges(card.current, q) : [];
    ranges.current = found;
    onTotalRef.current?.(found.length);
    if (!hl || !found.length) return;
    hl.set("md-hit", new Highlight(...found));
    return () => { hl.delete("md-hit"); };
  }, [s, error, q, preview]);
  useLayoutEffect(() => {
    const hl = typeof CSS !== "undefined" ? CSS.highlights : undefined, all = ranges.current, cur = all[Math.min(current, all.length - 1)];
    if (!hl || !cur) return;
    hl.set("md-hit-cur", new Highlight(cur));
    const h = host.current, r = cur.getBoundingClientRect?.();
    if (h && r) { // yalnız görünür bandın dışındaysa, tam sayı kaydırma
      const box = h.getBoundingClientRect();
      if (r.top < box.top + GAP || r.bottom > box.bottom - GAP) h.scrollTop += Math.round(r.top - box.top - (h.clientHeight - r.height) / 2);
    }
    return () => { hl.delete("md-hit-cur"); };
  }, [current, s, error, q, preview]);

  // Önizleme: imlecin başlığı değişince o başlığa kayar (yaklaşık eşleme); yenilemeler okunan yeri bozmaz.
  const scrolledFor = useRef<number | null>(null);
  useLayoutEffect(() => {
    const h = host.current, el = focusHeading === null ? undefined : heads.current[focusHeading];
    if (focusHeading === null) scrolledFor.current = null;
    if (h && el && scrolledFor.current !== focusHeading) {
      scrolledFor.current = focusHeading;
      h.scrollTop += el.getBoundingClientRect().top - h.getBoundingClientRect().top - GAP;
    }
  }, [focusHeading, s]);

  // Tam piksel ortalama: serbest genişliğin yarısı aşağı yuvarlanır (margin:auto yarım piksel verebilir).
  useLayoutEffect(() => {
    const h = host.current, w = wrap.current;
    if (!h || !w) return;
    const fit = () => {
      const cs = getComputedStyle(h);
      const avail = h.clientWidth - parseFloat(cs.paddingLeft || "0") - parseFloat(cs.paddingRight || "0");
      const toc = w.querySelector<HTMLElement>(".md-toc"), tocW = toc && toc.offsetWidth > 0 ? toc.offsetWidth + parseFloat(getComputedStyle(w).columnGap || "0") : 0;
      w.style.setProperty("--md-left", `${mdLeft(avail, w.offsetWidth - tocW, tocW)}px`);
    };
    fit();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(fit);
    ro.observe(h); ro.observe(w);
    return () => ro.disconnect();
  }, [toc && toc.length > 0]);

  // Tek ortak dinleyici: webview hiçbir bağlantıyla sayfadan ayrılmaz.
  const onLink = (e: React.MouseEvent) => {
    const a = (e.target as Element).closest("a");
    if (!a || !card.current?.contains(a)) return;
    e.preventDefault();
    if (e.type !== "click") return;
    const href = a.getAttribute("href") ?? "";
    if (href.startsWith("#")) { try { go(decodeURIComponent(href.slice(1))); } catch { go(href.slice(1)); } }
    else if (/^(https?:|mailto:)/i.test(href)) void openExternal(href);
    else if (href) void mdResolveLink(tab.path, href).then((p) => { if (p) onOpenLink(p); }, () => {});
  };
  const copy = (box: HTMLElement) => {
    const pre = box.querySelector("pre")!, text = (pre.querySelector("code") ?? pre).textContent ?? "";
    navigator.clipboard.writeText(text.replace(/\n$/, "")).catch(() => onError?.());
  };
  const inLink = (e: React.SyntheticEvent) => e.target instanceof Element && !!e.target.closest("a");

  return (
    <div className={`md-host${preview ? " is-preview" : ""}`} ref={host} onScroll={onScroll} style={sizes(md.fontScale) as React.CSSProperties}>
      <div className={`md-wrap${toc && toc.length > 0 ? " has-toc" : ""}`} ref={wrap}>
        {toc && <MdToc headings={toc} active={active} onGo={go} />}
        <article className="md-card" ref={card} onClick={onLink} onAuxClick={onLink} onContextMenu={(e) => { if (inLink(e)) e.preventDefault(); }} onDragStart={(e) => { if (inLink(e)) e.preventDefault(); }} />
        {blocks.map((b, i) => createPortal(<button type="button" className="md-copy" aria-label={t("md.copyCode")} title={t("md.copyCode")} onClick={() => copy(b)}><Icon name="copy" /></button>, b, String(i)))}
      </div>
    </div>
  );
}
