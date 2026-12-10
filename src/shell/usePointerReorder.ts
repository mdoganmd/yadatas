import { type PointerEvent as RPointerEvent, useEffect, useRef, useState } from "react";

const THRESHOLD = 5; // px: bundan azı tıklamadır
const SKIP = "button, input, textarea, select, form, a"; // kart içindeki bu öğelerden başlayan basış sürüklemez

interface Opts {
  enabled: boolean;
  /** Sıralanan liste: sürükleme sırasında değişirse (silme, geri alma, yükleme hatası…) dizinler geçersiz kalır ve sürükleme iptal edilir. */
  list: unknown;
  /** Kartın CSS seçicisi; kartlar ızgaranın doğrudan çocuklarıdır ve sırası dizinle aynıdır. */
  cardSel: string;
  /** Sürükleme gerçekten başlarken (eşik aşılınca) çağrılır. */
  onStart?(index: number): void;
  /** Bırakınca: `at` taşımadan önceki listedeki ekleme konumudur. */
  onDrop(index: number, at: number): void;
  /** Basışın sürüklemeyi başlatmayacağı öğelerin seçicisi (varsayılan: düğme, girdi, bağlantı…). */
  skip?: string;
  handle?: string;
  axis?: "x" | "y";
  /** Yüzen kart klonundan etkileşimli öğeleri/nitelikleri ayıklar. */
  clean(clone: HTMLElement): void;
}

/**
 * Kart sürükleyerek yeniden sıralama (fare olayları). HTML5 sürükle-bırak kullanılmaz: Tauri'nin dosya
 * bırakma işleyicisi Windows'ta `drop` olayını engeller.
 */
export function usePointerReorder(o: Opts) {
  const opts = useRef(o);
  opts.current = o;
  const [dragging, setDragging] = useState<number | null>(null);
  const [dropAt, setDropAt] = useState<number | null>(null);
  const s = useRef<{ i: number; pid: number; x: number; y: number; offX: number; offY: number; active: boolean; dead: boolean; at: number | null; g: HTMLElement | null; card: HTMLElement } | null>(null);
  const suppress = useRef(false);
  const onKey = useRef<((e: KeyboardEvent) => void) | null>(null);

  const holdClick = () => { suppress.current = true; setTimeout(() => { suppress.current = false; }, 0); }; // sürüklemeden sonra gelen tıklama seçimi değiştirmesin
  // Belge düzeyi dinleyiciler: sürükleyen kart kaybolsa ya da yakalama düşse de durum takılı kalmaz. Kimlikleri sabit (bir kez kurulur).
  const doc = useRef<{ up(e: PointerEvent): void; lost(e: PointerEvent): void; stop(keep?: boolean): void } | null>(null);
  const stop = (keep = false) => {
    s.current?.g?.remove();
    if (keep && s.current) { s.current.dead = true; s.current.active = false; s.current.g = null; }
    else { s.current = null; document.removeEventListener("pointerup", doc.current!.up); document.removeEventListener("pointercancel", doc.current!.up); document.removeEventListener("lostpointercapture", doc.current!.lost, true); }
    if (onKey.current) window.removeEventListener("keydown", onKey.current, true);
    onKey.current = null;
    setDragging(null);
    setDropAt(null);
  };
  doc.current ??= {
    stop: (k) => stop(k),
    up: (e) => { const st = s.current; if (!st || e.pointerId !== st.pid) return; if (st.active || st.dead) holdClick(); doc.current!.stop(); },
    lost: (e) => { const st = s.current; if (st && st.active && e.pointerId === st.pid) doc.current!.stop(true); },
  };
  doc.current.stop = (k) => stop(k);
  useEffect(() => { if (s.current && !s.current.dead) stop(true); }, [o.list]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => () => { s.current?.g?.remove(); s.current = null; if (onKey.current) window.removeEventListener("keydown", onKey.current, true); document.removeEventListener("pointerup", doc.current!.up); document.removeEventListener("pointercancel", doc.current!.up); document.removeEventListener("lostpointercapture", doc.current!.lost, true); }, []);

  const start = (st: NonNullable<typeof s.current>) => {
    st.active = true;
    opts.current.onStart?.(st.i);
    const src = st.card, g = src.cloneNode(true) as HTMLElement;
    g.classList.remove("is-ghost"); g.classList.add("is-floating");
    ["role", "tabindex", "draggable", "aria-label"].forEach((a) => g.removeAttribute(a));
    opts.current.clean(g);
    g.setAttribute("aria-hidden", "true");
    src.querySelectorAll("canvas").forEach((c, ci) => { const d = g.querySelectorAll("canvas")[ci]; try { d.width = c.width; d.height = c.height; d.getContext("2d")?.drawImage(c, 0, 0); } catch { /* boş kalır */ } });
    document.body.appendChild(g);
    st.g = g;
    // Esc sürüklemeyi iptal eder; pencerenin kendi Esc'ine (kapatma) gitmez.
    onKey.current = (ev) => { if (ev.key === "Escape") { ev.preventDefault(); ev.stopImmediatePropagation(); stop(true); } };
    window.addEventListener("keydown", onKey.current, true);
    setDragging(st.i);
  };

  const bind = (i: number) => ({
    onPointerDown: (e: RPointerEvent<HTMLElement>) => {
      if (!opts.current.enabled || e.button !== 0 || (s.current && !s.current.dead)) return;
      if (opts.current.handle && !(e.target as Element).closest(opts.current.handle)) return;
      const card = e.currentTarget, hit = (e.target as Element).closest(opts.current.skip ?? SKIP);
      if (hit && card.contains(hit)) return;
      const r = card.getBoundingClientRect();
      const prev = s.current;
      if (prev) stop(); // önceki iptal edilmiş sürüklemenin artığı
      s.current = { i, pid: e.pointerId, x: e.clientX, y: e.clientY, offX: e.clientX - r.left, offY: e.clientY - r.top, active: false, dead: false, at: null, g: null, card };
      document.addEventListener("pointerup", doc.current!.up); document.addEventListener("pointercancel", doc.current!.up); document.addEventListener("lostpointercapture", doc.current!.lost, true);
      try { card.setPointerCapture?.(e.pointerId); } catch { /* yakalama yoksa olaylar yine de gelir */ }
    },
    onPointerMove: (e: RPointerEvent<HTMLElement>) => {
      const st = s.current;
      if (!st || st.dead || e.pointerId !== st.pid || st.card !== e.currentTarget) return;
      if (!st.active) {
        if (Math.hypot(e.clientX - st.x, e.clientY - st.y) <= THRESHOLD) return;
        start(st);
      }
      if (st.g) { st.g.style.left = `${e.clientX - st.offX}px`; st.g.style.top = `${e.clientY - st.offY}px`; }
      const c = document.elementFromPoint(e.clientX, e.clientY)?.closest(opts.current.cardSel) ?? null;
      const grid = st.card.parentElement;
      if (c && grid && c.parentElement === grid) {
        const r = c.getBoundingClientRect(), idx = Array.prototype.filter.call(grid.children, (k: Element) => k.matches(opts.current.cardSel)).indexOf(c); // kart olmayan çocuklar (boşluk imi) dizine girmez
        const after = opts.current.axis === "y" ? e.clientY > r.top + r.height / 2 : e.clientX > r.left + r.width / 2;
        st.at = after ? idx + 1 : idx;
        setDropAt(st.at);
      }
    },
    onPointerUp: (e: RPointerEvent<HTMLElement>) => {
      const st = s.current;
      if (!st || e.pointerId !== st.pid) return;
      if (st.active || st.dead) holdClick();
      if (st.active && st.card === e.currentTarget) {
        const inside = e.clientX >= 0 && e.clientY >= 0 && e.clientX <= window.innerWidth && e.clientY <= window.innerHeight;
        if (inside && st.at !== null) opts.current.onDrop(st.i, st.at);
      }
      stop();
    },
    onPointerCancel: (e: RPointerEvent<HTMLElement>) => { if (s.current && e.pointerId === s.current.pid) stop(); },
    onClickCapture: (e: React.MouseEvent) => { if (suppress.current) { suppress.current = false; e.stopPropagation(); e.preventDefault(); } },
  });

  return { dragging, dropAt, bind };
}
