import { useEffect, useRef, useState } from "react";
import { mdImage, mdRender, type MdHeading } from "../api/core";

export interface MdScreenView { html: string; headings: MdHeading[]; webImages: number; failedImages: number }

/** Önizleme gecikmesi: küçük metinde 150 ms, 250.000 karakterden sonra 300 ms (yenilemede yalnız değişen bloklar yerleştirilir). */
export const previewDelay = (len: number): number => (len < 250_000 ? 150 : 300);

/**
 * Metni `delayMs` bekledikten sonra çekirdeğe çizdirir; resim baytlarını anahtar başına bir kez alıp Blob adresine çevirir ve `img/N` adreslerini onlarla değiştirir.
 * Yeni istek eskisini geçersiz kılar (sıra numarası); kullanılmayan adresler bırakılır, bileşen kalkınca hepsi.
 */
export function useMdScreen(text: string, path: string | null, delayMs: number): { screen: MdScreenView | null; error: string | null } {
  const [state, setState] = useState<{ screen: MdScreenView | null; error: string | null }>({ screen: null, error: null });
  const urls = useRef(new Map<string, Promise<string | null>>());
  const live = useRef(new Map<string, string>()); // çözülmüş Blob adresleri: bırakma eşzamanlı olsun
  const seq = useRef(0);
  const dead = useRef(false); // bileşen kalktıktan sonra çözülen resimler hemen bırakılır

  useEffect(() => {
    const mine = ++seq.current;
    const timer = setTimeout(async () => {
      try {
        const s = await mdRender(text, path);
        if (mine !== seq.current) return;
        const got = await Promise.all(s.images.map((im) => {
          let p = urls.current.get(im.key);
          if (!p) {
            p = mdImage(im.key).then((b) => { const u = URL.createObjectURL(new Blob([b], { type: im.mime })); if (dead.current) { URL.revokeObjectURL(u); return null; } live.current.set(im.key, u); return u; }, () => null);
            urls.current.set(im.key, p);
          }
          return p;
        }));
        if (mine !== seq.current) return;
        const keep = new Set(s.images.map((im) => im.key));
        for (const k of [...urls.current.keys()]) if (!keep.has(k)) { urls.current.delete(k); const u = live.current.get(k); if (u) URL.revokeObjectURL(u); live.current.delete(k); }
        const html = s.html.replace(/<img\b[^>]*>/g, (tag) => {
          const n = /\bsrc="img\/(\d+)"/.exec(tag)?.[1];
          if (n === undefined) return tag;
          const u = got[Number(n)];
          if (u) return tag.replace(/\bsrc="img\/\d+"/, `src="${u}"`);
          const alt = /\balt="([^"]*)"/.exec(tag)?.[1] ?? "";
          return `<span class="md-imgnote" data-kind="failed">${alt}</span>`;
        });
        // Çıktı aynıysa durum nesnesi korunur: kart DOM'una dokunulmaz.
        setState((o) => o.error === null && o.screen?.html === html ? o : { screen: { html, headings: s.headings, webImages: s.webImages, failedImages: s.failedImages }, error: null });
      } catch (e) {
        if (mine === seq.current) setState((o) => ({ screen: o.screen, error: String(e) }));
      }
    }, delayMs);
    return () => clearTimeout(timer);
  }, [text, path, delayMs]);

  useEffect(() => { dead.current = false; return () => { dead.current = true; seq.current++; for (const u of live.current.values()) URL.revokeObjectURL(u); live.current.clear(); urls.current.clear(); }; }, []);
  return state;
}
