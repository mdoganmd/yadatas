import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { APP_NAME } from "./app-name";
import { DEFAULT_SETTINGS, getSettings } from "./api/core";
import { setLang } from "./i18n";
import { applyLightSurface, applyTheme, resolveLang, syncWindowBackdrop } from "./settings/theme";
import "./styles/tokens.css";
import "./styles/base.css";

document.title = APP_NAME;

// Ayarlar ilk çizimden önce beklenir; okunamazsa varsayılanlarla açılır.
const settings = await getSettings().catch(() => DEFAULT_SETTINGS);
applyLightSurface(settings.lightSurface);
applyTheme(settings.theme)(); // yalnızca ilk çizimden önce temayı koyar; abonelik App'te kurulur
document.documentElement.dataset.backdrop = "opaque";
if (settings.backdrop !== "opaque") await syncWindowBackdrop(settings.backdrop);
const lang = resolveLang(settings.lang, navigator.language);
setLang(lang);
document.documentElement.lang = lang;

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App initialSettings={settings} />
  </React.StrictMode>,
);
