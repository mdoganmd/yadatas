import type { LineInfo, RectPt } from "../api/core";

export function lineAt(lines: LineInfo[], x: number, y: number): LineInfo | null {
  if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
  let nearest: LineInfo | null = null;
  let distance = Infinity;
  for (const line of lines) {
    const r = line.rect;
    if (x < r.x || x > r.x + r.w || y < r.y || y > r.y + r.h) continue;
    const offset = Math.abs(y - (r.y + r.h / 2));
    if (offset < distance) {
      nearest = line;
      distance = offset;
    }
  }
  return nearest;
}

export function samplePageColor(canvas: HTMLCanvasElement, rect: RectPt, k: number): string {
  const ctx = canvas.getContext("2d");
  if (!ctx || !canvas.width || !canvas.height) return "var(--page)";
  const left = Math.floor(rect.x * k) - 1, top = Math.floor(rect.y * k) - 1;
  const right = Math.ceil((rect.x + rect.w) * k), bottom = Math.ceil((rect.y + rect.h) * k);
  const xs = [left, right].filter((x) => x >= 0 && x < canvas.width);
  const ys = [top, bottom].filter((y) => y >= 0 && y < canvas.height);
  // Sayfa kenarında, sınırın dışında kalan mevcut köşeler kullanılır.
  const pixels = ys.flatMap((y) => xs.map((x) => ctx.getImageData(x, y, 1, 1).data)).filter((p) => p[3] > 0);
  if (!pixels.length) return "var(--page)";
  const median = [0, 1, 2].map((channel) => {
    const values = pixels.map((p) => p[channel]).sort((a, b) => a - b);
    return Math.round((values[Math.floor((values.length - 1) / 2)] + values[Math.floor(values.length / 2)]) / 2);
  });
  return `rgb(${median.join(", ")})`;
}
