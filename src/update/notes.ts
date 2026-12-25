import type { Lang } from "../i18n";

export interface Notes { added: string[]; fixed: string[] }

/** Sürüm başına "Yenilikler" ve "Düzeltmeler"; package.json sürümünün girdisi yoksa test düşer. */
export const NOTES: Record<string, Record<Lang, Notes>> = {
  "1.0.8": {
    tr: {
      added: [
        "Taranmış belgede metin arka planda okunur: seçip kopyalayabilir ve arayabilirsiniz; dosya değişmez (Ayarlar'dan kapatılır)",
        "Metin tanıma artık programın içindeki Tesseract ile; Windows'a dil paketi kurmak gerekmez",
        "Ayarlar'da OCR dili seçilir: Türkçe ya da İngilizce",
        "Ayarlar'da \"Şimdi denetle\" düğmesi sağa alındı",
        "Markdown düzenlerken rayda yazım ipuçları düğmesi",
      ],
      fixed: [],
    },
    en: {
      added: [
        "Text in scanned documents is read in the background: you can select, copy and search it; the file does not change (can be switched off in Settings)",
        "Text recognition now uses the built-in Tesseract; no Windows language pack is needed",
        "You can choose the OCR language in Settings: Turkish or English",
        "The \"Check now\" button in Settings moved to the right",
        "A writing tips button on the side bar while editing Markdown",
      ],
      fixed: [],
    },
  },
  "1.0.7": {
    tr: {
      added: [
        "Yeni sürüm çıkınca başlık çubuğunda bildirim; izin verirseniz denetler, siz isterseniz indirip kurar",
        "Güncellemeden sonra bu notlar bir kez gösterilir",
        "Ana ekran yeniden düzenlendi: araçlar eşit kutularda, son belgeler altta; Dönüştürücü'nün adı Dönüştür oldu",
      ],
      fixed: ["Kalıcı sil: güvenlik düzeltmesi (1.0.6)"],
    },
    en: {
      added: [
        "A notice in the title bar when a new version is out; it checks if you allow it, and downloads and installs if you choose",
        "These notes are shown once after an update",
        "The home screen is rearranged: tools in equal boxes, recent documents below; Converter is now called Convert",
      ],
      fixed: ["Redact: security fix (1.0.6)"],
    },
  },
  "1.0.6": {
    tr: {
      added: [
        "Metin seçerken sayfa kayar, seçim sonraki sayfalara uzar; kopyalama ve vurgulama birden çok sayfada çalışır",
        "Markdown okuma görünümünde kod bloklarını kopyalama düğmesi",
        "Filigran paneli belgenin üstünde açılır; kapanınca yakınlaştırmanız geri gelir",
      ],
      fixed: ["Kalıcı sil: güvenlik düzeltmesi"],
    },
    en: {
      added: [
        "The page scrolls while you select text and the selection continues on the next pages; copy and highlight work across pages",
        "Copy button on code blocks in the Markdown reading view",
        "The watermark panel opens over the document and gives your zoom back when closed",
      ],
      fixed: ["Redact: security fix"],
    },
  },
};
