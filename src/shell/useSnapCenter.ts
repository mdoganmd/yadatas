import { useLayoutEffect, useRef } from "react";

/**
 * Yatay ortalamayı cihaz pikseline yuvarlar (tam piksel kuralı): `margin:auto` ile ortalanan çubuk, boş genişlik ile kendi genişliği
 * farklı paritedeyse (pencere 1 px değişince) yarım piksele düşebilir. Sol ofset ölçülüp yazılır; yeniden boyutlanınca güncellenir.
 */
export function useSnapCenter<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  useLayoutEffect(() => {
    const e = ref.current, p = e?.parentElement;
    if (!e || !p) return;
    const children = () => Array.from(e.children).flatMap((k) =>
      k.classList.contains("ann-ctx-slot") ? Array.from(k.children) : [k]) as HTMLElement[];
    const snap = () => {
      const dpr = window.devicePixelRatio || 1;
      const half = (free: number) => `${Math.floor((free / 2) * dpr) / dpr}px`;
      e.style.left = half(p.getBoundingClientRect().width - e.getBoundingClientRect().width);
      e.style.right = "auto";
      e.style.marginInline = "0";
      // Yığındaki farklı genişlikteki satırlar (çubuk, seçili nesne satırı) da kendi içinde tam piksele ortalanır.
      const w = e.getBoundingClientRect().width;
      for (const c of children()) {
        c.style.alignSelf = "flex-start";
        c.style.marginLeft = half(w - c.getBoundingClientRect().width);
      }
    };
    snap();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(snap);
    ro.observe(e);
    ro.observe(p);
    let observed = new Set<HTMLElement>();
    const observeChildren = () => {
      const next = new Set(children());
      for (const c of observed) if (!next.has(c)) ro.unobserve(c);
      for (const c of next) if (!observed.has(c)) ro.observe(c, { box: "border-box" });
      observed = next;
    };
    observeChildren();
    const mo = new MutationObserver(() => { observeChildren(); snap(); });
    mo.observe(e, { childList: true, subtree: true });
    return () => { ro.disconnect(); mo.disconnect(); };
  }, []);
  return ref;
}
