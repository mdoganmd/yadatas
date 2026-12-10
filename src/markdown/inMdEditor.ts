/** Ctrl+S / Ctrl+Shift+S / Ctrl+W / Ctrl+F gibi uygulama kısayolları yazım alanında da çalışır (App'te `inTextField` istisnası). Ayrı dosya: App, CodeMirror paketini açılışta yüklemesin. */
export const inMdEditor = (target: EventTarget | null) => target instanceof Element && !!target.closest(".cm-editor");
