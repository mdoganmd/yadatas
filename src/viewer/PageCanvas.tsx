import { useEffect, useRef } from "react";
import { t } from "../i18n";
import type { PageBitmap, PageLink, PageSizePt, SearchHit } from "../api/core";
import { rectToBox } from "../search/search";
import type { Quad } from "../marks/textSelect";
import { quadBox } from "../marks/textSelect";
import type { PageBox } from "./layout";

// Tuval, bitmap'in piksel boyutundadır; CSS boyutu sayfa kutusudur. Yeni görüntü gelene kadar eskisi CSS ile ölçeklenmiş kalır.
export interface HitMark { rects: SearchHit["rects"]; cur: boolean }

interface Props {
  box: PageBox; left: number; bitmap: PageBitmap | null; size: PageSizePt; marks: HitMark[];
  current?: boolean;
  links: PageLink[]; onLink(link: PageLink): void; onHoverLink(text: string | null): void;
  selQuads?: Quad[]; children?: React.ReactNode; // metin seçimi ve seçim kartı
}

export function PageCanvas({ box, left, bitmap, size, marks, links, onLink, onHoverLink, current = true, selQuads, children }: Props) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const c = ref.current;
    if (!bitmap || !c) return;
    const ctx = c.getContext("2d");
    if (!ctx) return; // jsdom: tuval yok
    c.width = bitmap.width;
    c.height = bitmap.height;
    ctx.putImageData(bitmap.data, 0, 0);
  }, [bitmap]);
  return (
    <div className="page" data-page={box.index} style={{ top: box.top, left, width: box.width, height: box.height }}>
      <canvas ref={ref} />
      {marks.map((m, i) => m.rects.map((r, j) => <div key={`${i}.${j}`} className={m.cur ? "hit cur" : "hit"} style={rectToBox(r, size, box)} />))}
      {links.map((l, i) => <LinkButton key={`l${i}`} tabIndex={current ? 0 : -1} link={l} style={rectToBox(l.rect, size, box)} onLink={onLink} onHoverLink={onHoverLink} />)}
      {selQuads?.map((q, i) => {
        const b = quadBox(q), k = box.width / size.widthPt;
        return <div key={`s${i}`} className="sel-rect" style={{ left: b.x0 * k, top: b.y0 * k, width: (b.x1 - b.x0) * k, height: (b.y1 - b.y0) * k }} />;
      })}
      {children}
    </div>
  );
}

// Üzerinde gezinilen düğme kalkarsa (sayfa ekrandan çıktı) mouseleave/blur gelmez; metin askıda kalmasın.
function LinkButton({ link, style, onLink, onHoverLink, tabIndex }: { link: PageLink; style: React.CSSProperties; tabIndex: number; onLink(l: PageLink): void; onHoverLink(text: string | null): void }) {
  const over = useRef(false);
  const text = link.uri ?? t("link.page", { n: (link.page ?? 0) + 1 });
  const on = () => { over.current = true; onHoverLink(text); };
  const off = () => { over.current = false; onHoverLink(null); };
  useEffect(() => () => { if (over.current) onHoverLink(null); }, []);
  return <button type="button" className="link" tabIndex={tabIndex} data-ext={link.uri ? "" : undefined} aria-label={text} style={style} onClick={() => onLink(link)} onMouseEnter={on} onMouseLeave={off} onFocus={on} onBlur={off} />;
}
