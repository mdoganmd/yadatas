import type { ConvertJob } from "../api/core";
import type { MessageKey } from "../i18n";
import type { IconName } from "../icons/Icon";

export interface ConverterType {
  id: string;
  group: "toPdf" | "fromPdf";
  label: MessageKey;
  accepts: string[];
  options: ConvertJob["kind"] | "pdfToOcrPdf" | "pdfToDocx" | "pdfToTxt" | "pdfToMd" | "mdToPdf" | "officeToPdf" | "udfToPdf";
  icon: IconName;
}

export const converters: ConverterType[] = [
  { id: "imagesToPdf", group: "toPdf", label: "convert.toPdf", icon: "image", accepts: ["jpg", "jpeg", "png", "tif", "tiff", "gif", "bmp"], options: "imagesToPdf" },
  { id: "mdToPdf", group: "toPdf", label: "convert.mdToPdf", icon: "mdDoc", accepts: ["md", "markdown"], options: "mdToPdf" },
  { id: "officeToPdf", group: "toPdf", label: "convert.officeToPdf", icon: "officeDoc", accepts: ["docx", "doc", "rtf", "odt", "docm", "xlsx", "xls", "xlsm", "pptx", "ppt", "pptm"], options: "officeToPdf" },
  { id: "udfToPdf", group: "toPdf", label: "convert.udfToPdf", icon: "udfDoc", accepts: ["udf"], options: "udfToPdf" },
  { id: "pdfToImages", group: "fromPdf", label: "convert.fromPdf", accepts: ["pdf"], options: "pdfToImages", icon: "image" },
  { id: "pdfToOcrPdf", group: "fromPdf", label: "convert.ocrPdf", accepts: ["pdf"], options: "pdfToOcrPdf", icon: "ocr" },
  { id: "pdfToDocx", group: "fromPdf", label: "convert.toWord", accepts: ["pdf"], options: "pdfToDocx", icon: "wordDoc" },
  { id: "pdfToTxt", group: "fromPdf", label: "convert.toText", accepts: ["pdf"], options: "pdfToTxt", icon: "textDoc" },
  { id: "pdfToMd", group: "fromPdf", label: "convert.toMarkdown", accepts: ["pdf"], options: "pdfToMd", icon: "mdDoc" },
];

const GRID = ["xlsx", "xls", "xlsm"], SLIDE = ["pptx", "ppt", "pptm"];
/** Office satırının simgesi: tablo, slayt ya da metin belgesi. */
export const officeRowIcon = (ext: string): IconName => GRID.includes(ext) ? "officeGrid" : SLIDE.includes(ext) ? "officeSlide" : "officeText";

export const fileExtension = (path: string) => /\.([^./\\]+)$/.exec(path)?.[1].toLowerCase() ?? "";

// Birleştir'in çekirdekteki output_stem denetimiyle aynı ad kuralları.
export function pdfOutputStem(name: string): string | null {
  const stem = name.trim().replace(/\.pdf$/i, "").trimEnd();
  const first = stem.split(".")[0].trimEnd();
  return !stem || [...stem].length > 200 || stem.endsWith(".") || /[<>:"/\\|?*\p{Cc}]/u.test(stem)
    || /^(CON|PRN|AUX|NUL|(?:COM|LPT)[1-9¹²³])$/i.test(first) ? null : stem;
}
