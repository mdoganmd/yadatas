import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { EditorView } from "@codemirror/view";
import { tags } from "@lezer/highlight";

/** Yazım alanı teması: renkler ve ölçüler `tokens.css` değişkenlerinden (açık/koyu tema kendiliğinden), yazı boyutu `--cm-fs`/`--cm-lh` ile gelir. */
const theme = EditorView.theme({
  "&": { height: "100%", color: "var(--text)", backgroundColor: "transparent", fontSize: "var(--cm-fs, 13px)" },
  "&.cm-focused": { outline: "none" },
  ".cm-scroller": { fontFamily: "var(--md-mono)", lineHeight: "var(--cm-lh, 22px)", overflow: "auto", scrollbarWidth: "thin", scrollbarColor: "var(--active) transparent" },
  ".cm-content": { padding: "var(--md-ed-pad-y) var(--md-ed-pad-x)", caretColor: "var(--md-caret)" },
  ".cm-line": { padding: "0" },
  ".cm-activeLine": { backgroundColor: "var(--md-line-hi)" },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--md-caret)", borderLeftWidth: "var(--md-caret-w)" },
  ".cm-selectionBackground, &.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground": { backgroundColor: "var(--accent-soft)" },
});

const highlight = HighlightStyle.define([
  { tag: [tags.processingInstruction, tags.meta, tags.contentSeparator], color: "var(--md-syntax)" }, // #, **, `, - [ ], | gibi işaretler soluk
  { tag: tags.heading, fontWeight: "700" },
  { tag: tags.strong, fontWeight: "700" },
  { tag: tags.emphasis, fontStyle: "italic" },
  { tag: [tags.link, tags.url], color: "var(--accent-ink)", textDecoration: "underline" },
  { tag: tags.monospace, color: "var(--text)" },
]);

export const cmTheme = [theme, syntaxHighlighting(highlight)];
