import type { Lang } from "../i18n";
import { setWindowBackdrop, type Backdrop, type LightSurface, type ResolvedTheme, type ThemePref } from "../api/core";

let surface: LightSurface = "c";
/** data-light-surface yalnız açık temada ve A seçiliyken bulunur; tema her değiştiğinde yeniden uygulanır. */
function syncSurface() {
  const root = document.documentElement;
  if (surface === "c" || root.dataset.theme === "dark") delete root.dataset.lightSurface; else root.dataset.lightSurface = surface;
}

/** data-theme'i ayarlar ve Windows değişikliklerini izler. Dönen işlev aboneliği bırakır. */
export function applyTheme(pref: ThemePref, watchWindows = false): () => void {
  const root = document.documentElement;
  const mq = pref === "system" || watchWindows ? window.matchMedia("(prefers-color-scheme: dark)") : null;
  const set = (windowsChanged: boolean) => {
    const theme = pref === "system" ? (mq?.matches ? "dark" : "light") : pref;
    const changed = root.dataset.theme !== theme;
    root.dataset.theme = theme;
    syncSurface();
    // Windows tema değişiminde yerel pencere rengini yeniden yazabilir.
    if (requestedBackdrop !== "opaque" && (changed || windowsChanged)) {
      void queueWindowBackdrop(requestedBackdrop, theme);
    }
  };
  set(false);
  if (!mq) return () => {};
  const onWindowsChange = () => set(true);
  mq.addEventListener("change", onWindowsChange);
  return () => mq.removeEventListener("change", onWindowsChange);
}

export function applyLightSurface(v: LightSurface) { surface = v; syncSurface(); }

let requestedBackdrop: Backdrop = "opaque";
let backdropUpdate = Promise.resolve();
export function syncWindowBackdrop(backdrop: Backdrop): Promise<void> {
  if (requestedBackdrop === backdrop) return backdropUpdate;
  requestedBackdrop = backdrop;
  const theme = document.documentElement.dataset.theme === "dark" ? "dark" : "light";
  return queueWindowBackdrop(backdrop, theme);
}

function queueWindowBackdrop(backdrop: Backdrop, theme: ResolvedTheme): Promise<void> {
  // Hızlı seçimlerde yerel pencere ve CSS aynı sırayla güncellenir.
  backdropUpdate = backdropUpdate.then(async () => {
    const effective = await setWindowBackdrop(backdrop, theme).catch((): Backdrop => "opaque");
    document.documentElement.dataset.backdrop = effective;
  });
  return backdropUpdate;
}

/** Kayıtlı dil yoksa Windows/WebView dili: "tr" ile başlıyorsa tr, değilse en. */
export function resolveLang(saved: Lang | null, navigatorLang: string): Lang {
  return saved ?? (navigatorLang.toLowerCase().startsWith("tr") ? "tr" : "en");
}
