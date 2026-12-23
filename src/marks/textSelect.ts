import type { PointPt, QuadPt, TextLine } from "../api/core";

// Tüm koordinatlar görüntülenen (döndürülmüş) sayfanın pt cinsindendir; page_text ve applyMark aynı çerçevededir.
export type Point = PointPt;
export type Quad = QuadPt;
export interface CharPos { line: number; ch: number }
export interface Selection { quads: Quad[]; text: string; start: CharPos; end: CharPos }

const corners = (q: Quad) => [q.ul, q.ur, q.ll, q.lr];
const box = (qs: Quad[]) => {
  const p = qs.flatMap(corners), xs = p.map((c) => c.x), ys = p.map((c) => c.y);
  return { x0: Math.min(...xs), y0: Math.min(...ys), x1: Math.max(...xs), y1: Math.max(...ys) };
};
const dist = (b: ReturnType<typeof box>, p: Point) => Math.hypot(Math.max(b.x0 - p.x, 0, p.x - b.x1), Math.max(b.y0 - p.y, 0, p.y - b.y1));

// shortcut: en yakın karakter kutusuna bakar (önce satır, sonra karakter); satır içi imleç aralığı yok, iki uç karakter dahildir; gerçek imleç aralığı gerekirse yarım karakter eşiğine geçilir.
function nearest(lines: TextLine[], p: Point): CharPos | null {
  let best: CharPos | null = null, bd = Infinity;
  lines.forEach((l, i) => {
    if (!l.chars.length) return;
    const b = box(l.chars.map((c) => c.quad));
    // Önce dikey uzaklık (sayfa dışına sürüklemede son/ilk satıra kenetlenir), eşitse yatay (sütunlar).
    const d = Math.max(b.y0 - p.y, 0, p.y - b.y1) * 1e6 + Math.max(b.x0 - p.x, 0, p.x - b.x1);
    if (d < bd) { bd = d; best = { line: i, ch: -1 }; }
  });
  if (!best) return null;
  const line = lines[(best as CharPos).line];
  let ci = 0, cd = Infinity;
  line.chars.forEach((c, i) => { const d = dist(box([c.quad]), p); if (d < cd) { cd = d; ci = i; } });
  return { line: (best as CharPos).line, ch: ci };
}

const before = (a: CharPos, b: CharPos) => a.line < b.line || (a.line === b.line && a.ch <= b.ch);

function range(lines: TextLine[], a: CharPos, b: CharPos): Selection {
  const [start, end] = before(a, b) ? [a, b] : [b, a];
  const quads: Quad[] = [], parts: string[] = [];
  for (let i = start.line; i <= end.line; i++) {
    const cs = lines[i].chars.slice(i === start.line ? start.ch : 0, i === end.line ? end.ch + 1 : undefined);
    if (!cs.length) continue;
    const f = cs[0].quad, l = cs[cs.length - 1].quad;
    quads.push({ ul: f.ul, ll: f.ll, ur: l.ur, lr: l.lr }); // yazı yönünü izler: döndürülmüş sayfada da doğru
    parts.push(cs.map((c) => c.c).join(""));
  }
  return { quads, text: parts.join("\n"), start, end };
}

// Seçim ucu: sayfada bir nokta ya da sayfanın başı/sonu (seçim birkaç sayfaya yayılınca).
export type End = Point | "start" | "end";
const posOf = (lines: TextLine[], e: End): CharPos | null => {
  if (typeof e !== "string") return nearest(lines, e);
  const i = e === "start" ? lines.findIndex((l) => l.chars.length) : lines.reduce((m, l, k) => (l.chars.length ? k : m), -1);
  return i < 0 ? null : { line: i, ch: e === "start" ? 0 : lines[i].chars.length - 1 };
};

// Tek sayfanın seçimi: nokta sayfa dışındaysa en yakın karaktere kenetlenir.
export function selectRange(lines: TextLine[], from: End, to: End): Selection {
  const a = posOf(lines, from), b = posOf(lines, to);
  if (!a || !b) return { quads: [], text: "", start: { line: 0, ch: 0 }, end: { line: 0, ch: 0 } };
  return range(lines, a, b);
}

const WORD = /[\p{L}\p{N}\p{M}_]/u; // \p{M}: birleştirici işaretler sözcüğü bölmez
// Çift tık: imlecin altındaki harf/rakam dizisi; boşluk ya da noktalamada null.
export function wordAt(lines: TextLine[], p: Point): Selection | null {
  const pos = nearest(lines, p);
  if (!pos) return null;
  const cs = lines[pos.line].chars;
  if (dist(box([cs[pos.ch].quad]), p) > 0 || !WORD.test(cs[pos.ch].c)) return null;
  let s = pos.ch, e = pos.ch;
  while (s > 0 && WORD.test(cs[s - 1].c)) s--;
  while (e < cs.length - 1 && WORD.test(cs[e + 1].c)) e++;
  return range(lines, { line: pos.line, ch: s }, { line: pos.line, ch: e });
}

export const quadBox = (q: Quad) => box([q]);
export const selectionBox = (qs: Quad[]) => box(qs);
