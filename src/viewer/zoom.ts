export const ZOOM_MIN = 0.25, ZOOM_MAX = 4, ZOOM_STEP = 0.1;

export function clampZoom(z: number): number {
  return Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, z));
}

export function stepZoom(z: number, dir: 1 | -1): number {
  return clampZoom(Math.round((z + dir * ZOOM_STEP) * 100) / 100);
}

export function parseZoomInput(text: string): number | null {
  const t = text.trim();
  // Türkçe "%150" yazımı; baştaki ve sondaki % birlikte geçersiz.
  if (/^%/.test(t) && /%$/.test(t)) return null;
  const s = t.replace(/^%\s*/, "").replace(/\s*%$/, "").replace(",", ".");
  if (!/^[+-]?(\d+\.?\d*|\.\d+)$/.test(s)) return null;
  const n = Number(s);
  return Number.isFinite(n) && n > 0 ? clampZoom(n / 100) : null;
}

export function formatZoom(z: number): string {
  return `${Math.round(z * 100)}%`;
}

// Ctrl+tekerlek: fare kademesi (deltaY ±100) yaklaşık %10; dokunmatik yüzey kıstırması küçük deltalarla gelir (%150 ölçekte fare kademesi kesirli olabilir, bu yüzden kesirlilik ölçüt değil) ve daha hızlı izlenir.
export const WHEEL_K = 0.001, PINCH_K = 0.01, PINCH_MAX_DELTA = 50, LINE_PX = 33;

/** Bir tekerlek olayının yakınlaştırma çarpanı; satır/sayfa kipleri önce piksele çevrilir. */
export function wheelZoomFactor(deltaY: number, deltaMode: number, pageH: number): number {
  const px = deltaMode === 1 ? deltaY * LINE_PX : deltaMode === 2 ? deltaY * pageH : deltaY;
  const pinch = deltaMode === 0 && Math.abs(deltaY) < PINCH_MAX_DELTA;
  return Math.exp(-px * (pinch ? PINCH_K : WHEEL_K));
}
