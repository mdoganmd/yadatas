import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { findText, FIND_MAX_HITS, type DraftOp, type DraftView, type Fill, type FindHit, type FindQuery, type FindResult, type PageRef, type PageSizePt, type RectPt } from "../api/core";
import { t } from "../i18n";
import { Icon } from "../icons/Icon";
import { refsFromKeys } from "../organize/organize";

type Pattern = Extract<FindQuery, { pattern: string }>["pattern"];
type Add = Extract<DraftOp, { add: unknown }>["add"];
export type FindMarks = Map<string, Set<number>>;
export type FindDraftResult = (drafts: DraftView[], previous: DraftView[], index: number) => void;
const PATTERNS = {
  tckn: "redact.patTckn",
  iban: "redact.patIban",
  phone: "redact.patPhone",
  email: "redact.patEmail",
} as const;
const DRAFT_LIMIT = 10_000;

interface Props {
  docId: number;
  keys: string[];
  pages: PageSizePt[];
  revision: number;
  fill: Fill;
  locked: boolean;
  drafts: DraftView[];
  marks: FindMarks;
  onJump(hit: FindHit): void;
  onError(): void;
  onEdit(ops: DraftOp[], onResult?: FindDraftResult): void;
}

function rectKey({ source, page, rotation }: PageRef, size: PageSizePt, { x, y, w, h }: RectPt) {
  // Aynı kaynak sayfanın farklı döndürülmüş kopyalarını aynı çerçevede karşılaştır.
  const { widthPt: width, heightPt: height } = size;
  const coords = rotation === 90 ? [y, width - (x + w), h, w]
    : rotation === 180 ? [width - (x + w), height - (y + h), w, h]
    : rotation === 270 ? [height - (y + h), x, h, w]
    : [x, y, w, h];
  return `${source}:${page}:${coords.map((v) => Math.round(v * 100)).join(":")}`;
}

export function FindCard({ docId, keys, pages, revision, fill, locked, drafts, marks, onJump, onError, onEdit }: Props) {
  const field = useRef<HTMLInputElement>(null);
  const [text, setText] = useState("");
  const [pattern, setPattern] = useState<Pattern>();
  const queryText = text.trim();
  const pageKeys = useMemo(() => keys.join(","), [keys]);
  const refs = useMemo(() => refsFromKeys(keys), [keys]);
  const request = useMemo(() => ({ docId, pageKeys, revision, pattern, queryText }), [docId, pageKeys, revision, pattern, queryText]);
  const [answer, setAnswer] = useState<{ request: typeof request; result: FindResult; refs: PageRef[]; pages: PageSizePt[] }>();
  const shown = answer?.request.docId === docId && answer.request.pattern === pattern && answer.request.queryText === queryText
    ? answer : undefined;
  const staleResult = shown !== undefined && shown.request !== request;
  const actionsLocked = locked || staleResult;
  const result = shown?.result;
  const shownText = pattern ? t(PATTERNS[pattern]) : text;

  useEffect(() => { field.current?.focus({ preventScroll: true }); }, []);
  useLayoutEffect(() => {
    if (pattern) {
      field.current?.focus({ preventScroll: true });
      field.current?.select();
    }
  }, [pattern]);
  useEffect(() => {
    if (!pattern && !queryText) return;
    let stale = false;
    const search = () => {
      void findText(docId, pattern ? { pattern } : { text: queryText }, FIND_MAX_HITS).then(
        (result) => { if (!stale) setAnswer({ request, result, refs, pages }); },
        () => { if (!stale) onError(); },
      );
    };
    const timer = pattern ? undefined : setTimeout(search, 250);
    if (pattern) search();
    return () => { stale = true; clearTimeout(timer); };
    // Sayfa çerçeveleri istekle birlikte saklanır; aynı anahtar ve sürümdeki dizi değişimleri aramayı yenilemez.
  }, [request, onError]);

  const matches = useMemo(() => shown?.result.hits.flatMap((hit) => {
    const ref = shown.refs[hit.page], size = shown.pages[hit.page];
    if (!ref || !size) return [];
    return [{ hit, rects: hit.rects.map((rect) => ({ key: rectKey(ref, size, rect), rect })) }];
  }) ?? [], [shown]);
  const liveIds = new Set(drafts.map((d) => d.id));
  const idsFor = (key: string) => [...(marks.get(key) ?? [])].filter((id) => liveIds.has(id));
  const rows = matches.map(({ hit, rects }) => {
    const idsByRect = rects.map(({ key }) => idsFor(key));
    return { hit, rects, checked: idsByRect.length > 0 && idsByRect.every((ids) => ids.length > 0), idsByRect };
  });
  const unchecked = rows.filter((row) => !row.checked);
  const markAllDisabled = actionsLocked || unchecked.length === 0;

  function addRows(rows: typeof unchecked, split: boolean) {
    const entries = new Map<string, Add[number]>();
    for (const { hit, rects, idsByRect } of rows) {
      rects.forEach(({ key, rect }, i) => {
        if (!idsByRect[i].length && !entries.has(key)) entries.set(key, { page: hit.page, rect, fill });
      });
    }
    const rectKeys = [...entries.keys()];
    const add = [...entries.values()];
    if (!add.length) return;
    if (!split && add.length > DRAFT_LIMIT) { onError(); return; }
    const ops: DraftOp[] = [];
    for (let i = 0; i < add.length; i += DRAFT_LIMIT) ops.push({ add: add.slice(i, i + DRAFT_LIMIT) });
    onEdit(ops, (next, previous, index) => {
      const before = new Set(previous.map((d) => d.id));
      const after = new Set(next.map((d) => d.id));
      // Çekirdek ekleme sırasıyla artan kimlikler verir; sonuç sayfa sırasındadır.
      const added = [...after].filter((id) => !before.has(id)).sort((a, b) => a - b);
      added.forEach((id, i) => {
        const key = rectKeys[index * DRAFT_LIMIT + i];
        const known = marks.get(key) ?? new Set<number>();
        known.add(id);
        marks.set(key, known);
      });
    });
  }

  const hiddenHitsKey = result?.truncated
    ? (result.hiddenHits === 1 ? "redact.hiddenHitsAtLeastOne" : "redact.hiddenHitsAtLeast")
    : (result?.hiddenHits === 1 ? "redact.hiddenHitsOne" : "redact.hiddenHits");
  const notes = result ? [
    result.truncated && t("redact.truncated", { n: rows.length }),
    result.failedPages.length > 0 && t("redact.failedPages"),
    result.hiddenHits > 0 && t(hiddenHitsKey, { n: result.hiddenHits }),
    result.noTextPages.length > 0 && t("redact.noText"),
  ].filter(Boolean) : [];

  return (
    <section className="redact-find glass" role="dialog" aria-label={t("redact.findTip")} data-stale={staleResult || undefined}>
      <div className={`redact-find-field${pattern ? " on" : ""}`}>
        <Icon name="search" />
        <input ref={field} type="text" aria-label={t("redact.findField")} autoComplete="off" spellCheck={false} value={shownText}
          onChange={(e) => { setPattern(undefined); setText(e.target.value); }} />
        {shownText !== "" && <button type="button" className="redact-find-clear" aria-label={t("settings.clearButton")}
          onClick={() => { setPattern(undefined); setText(""); field.current?.focus({ preventScroll: true }); }}><Icon name="x" /></button>}
      </div>
      <div className="redact-find-patterns">
        {(Object.keys(PATTERNS) as Pattern[]).map((id) =>
          <button key={id} type="button" aria-pressed={pattern === id} onClick={() => {
            setText("");
            setPattern(id);
          }}>{t(PATTERNS[id])}</button>)}
      </div>
      {result && <>
        <div className="redact-find-summary">
          <span role="status">{t(rows.length === 1 ? "redact.countOne" : "redact.count", { n: rows.length })}</span>
          <button type="button" aria-disabled={markAllDisabled || undefined} onClick={() => {
            if (!markAllDisabled) addRows(unchecked, true);
          }}>{t("redact.markAll")}</button>
        </div>
        <div className="redact-find-scroll">
          {rows.length === 0 ? <div className="redact-find-empty">{t("redact.noResults")}</div>
            : <ul className="redact-find-results" aria-label={t("redact.results")}>
              {rows.map((row, i) => {
                const { hit, checked, idsByRect } = row;
                const page = t("redact.page", { page: hit.page + 1 });
                return <li key={i} className={`redact-find-row${checked ? " checked" : ""}`} onClick={() => {
                  if (!actionsLocked) onJump(hit);
                }}>
                  <button type="button" role="checkbox" className="redact-find-check" aria-checked={checked}
                    aria-label={`${hit.text} ${page}`} aria-disabled={actionsLocked || undefined} onClick={(e) => {
                      e.stopPropagation();
                      if (actionsLocked) return;
                      if (!checked) { addRows([row], false); return; }
                      const ids = [...new Set(idsByRect.flat())];
                      if (ids.length > DRAFT_LIMIT) onError();
                      else onEdit([{ delete: ids }]);
                    }}>{checked && <Icon name="checkMark" />}</button>
                  <button type="button" className="redact-find-hit" aria-label={`${hit.text} ${page}`} aria-disabled={actionsLocked || undefined}>
                    <span className="redact-find-value">{hit.text}</span><span className="redact-find-page">{page}</span>
                  </button>
                </li>;
              })}
            </ul>}
          {notes.map((note, i) => <div key={i} className="redact-find-note"><Icon name="info" /><span>{note}</span></div>)}
        </div>
      </>}
    </section>
  );
}
