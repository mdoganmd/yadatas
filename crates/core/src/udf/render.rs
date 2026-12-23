//! UDF → PDF: belge ağacı HTML'e çevrilir, MuPDF Story hattıyla (`md_pdf`) sayfalara dizilir.
//! Üst bilgi `startPage` sayfasından başlar; alt bilgideki "n / N" için dizgi iki geçişlidir.

use super::html::{HtmlBuilder, Measure};
use super::UdfContent;
use crate::md_pdf::{build_archive, render_story, windows_fonts_dir, Geometry, LoadedFont, RenderStats, StoryImages, StorySpec};
use crate::CoreError;
use mupdf::{ColorParams, Colorspace, Matrix, Rect, Story, Text};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Alt bilgi payı: gövde alt kenarı `footer_offset` + bu kadar (pt) yukarıda biter.
const FOOTER_ROOM: f32 = 24.;
const BODY_PT: f32 = 12.;

/// PDF Info'ya yazılan ek alanlar (başlık ayrı verilir).
#[derive(Clone, Debug, Default)]
pub struct UdfMeta {
    pub subject: Option<String>,
    pub keywords: Option<String>,
}

/// Times New Roman ve Arial (dört yüz); bir toplu işte bir kez yüklenir. Eksik dosya MuPDF'in yerleşik yüzüne düşer.
pub(crate) struct UdfFonts(Vec<LoadedFont>);

impl UdfFonts {
    pub(crate) fn load(dir: &Path) -> Self {
        const LIST: [(&str, &str, bool, bool); 8] = [
            ("UdfTnr", "times.ttf", false, false),
            ("UdfTnr", "timesbd.ttf", true, false),
            ("UdfTnr", "timesi.ttf", false, true),
            ("UdfTnr", "timesbi.ttf", true, true),
            ("UdfArial", "arial.ttf", false, false),
            ("UdfArial", "arialbd.ttf", true, false),
            ("UdfArial", "ariali.ttf", false, true),
            ("UdfArial", "arialbi.ttf", true, true),
        ];
        let files = LIST
            .iter()
            .filter_map(|&(family, file, bold, italic)| Some(LoadedFont { family, file, bold, italic, bytes: std::fs::read(dir.join(file)).ok()? }))
            .collect();
        Self(files)
    }
}

fn css(fonts: &[LoadedFont]) -> String {
    let mut css = String::new();
    for f in fonts {
        let _ = writeln!(
            css,
            "@font-face {{ font-family: {}; src: url(fonts/{}); font-weight: {}; font-style: {}; }}",
            f.family,
            f.file,
            if f.bold { "bold" } else { "normal" },
            if f.italic { "italic" } else { "normal" },
        );
    }
    css.push_str("body { font-family: UdfTnr, serif; margin: 0; }\np { margin: 0; white-space: pre-wrap; }\ntable { border-collapse: collapse; }\ntable.yd-wrap { overflow-wrap: break-word; }\n");
    css
}


pub fn render_udf(content: &UdfContent, meta: &UdfMeta, out: &Path, title: &str, cancel: &AtomicBool, stem: Option<&str>) -> Result<RenderStats, CoreError> {
    render_udf_with(content, meta, out, title, cancel, stem, &UdfFonts::load(&windows_fonts_dir()))
}

pub(crate) fn render_udf_with(
    content: &UdfContent,
    meta: &UdfMeta,
    out: &Path,
    title: &str,
    cancel: &AtomicBool,
    stem: Option<&str>,
    fonts: &UdfFonts,
) -> Result<RenderStats, CoreError> {
    if cancel.load(Relaxed) {
        return Err(CoreError::Cancelled);
    }
    let page = &content.page;
    let mut measure = Measure::new(&fonts.0);
    let mut images = StoryImages::new();
    let mut builder = HtmlBuilder::new(&mut measure, &mut images, page.width_pt - page.left - page.right);
    let body = format!("<html><body>{}</body></html>", builder.blocks(&content.body));
    let wrap = |blocks: &[super::Block], b: &mut HtmlBuilder| (!blocks.is_empty()).then(|| format!("<html><body>{}</body></html>", b.blocks(blocks)));
    let header_html = content.header.as_ref().and_then(|h| wrap(&h.blocks, &mut builder).map(|html| (h.start_page, html)));
    let footer_html = content.footer.as_ref().and_then(|f| wrap(&f.blocks, &mut builder).map(|html| (f.start_page, html)));

    let css = css(&fonts.0);
    // Story, ilk çizimden sonra "tamamlandı" sayılıp bir daha çizmez: her sayfada yenisi kurulup dizilir.
    let new_story = |html: &str, area: Rect| -> Result<(Story, Rect), mupdf::Error> {
        let mut story = Story::new(html, &css, BODY_PT, build_archive(&images, &fonts.0)?)?;
        let (_, filled) = story.place(area)?;
        Ok((story, filled))
    };
    // Alt bilgi blokları gövdeden pay ister: yüksekliği önceden ölçülür.
    let footer_height = match &footer_html {
        Some((_, html)) => {
            let area = Rect { x0: page.left, y0: 0., x1: page.width_pt - page.right, y1: page.height_pt / 2. };
            let (_, filled) = new_story(html, area).map_err(|_| CoreError::UdfOpenFailed)?;
            filled.y1 - filled.y0
        }
        None => 0.,
    };
    let bottom = if content.footer.is_some() { page.bottom.max(page.footer_offset + FOOTER_ROOM + footer_height) } else { page.bottom };
    let geometry = Geometry {
        width: page.width_pt,
        height: page.height_pt,
        content: Rect { x0: page.left, y0: page.top, x1: page.width_pt - page.right, y1: page.height_pt - bottom },
        font_pt: BODY_PT,
    };
    if geometry.content.x1 <= geometry.content.x0 || geometry.content.y1 <= geometry.content.y0 {
        return Err(CoreError::UdfOpenFailed);
    }

    // Sığmayan üst bilgi kesilmez sayılır: alan sayfanın yarısına kadar geniştir; başlangıç sınırlanır.
    let header_area = Rect { x0: page.left, y0: page.header_offset.clamp(0., page.height_pt / 3.), x1: page.width_pt - page.right, y1: page.height_pt / 2. };
    let footer_area = Rect { x0: page.left, y0: geometry.content.y1, x1: page.width_pt - page.right, y1: page.height_pt };
    let number = content.footer.as_ref().and_then(|f| f.page_number.clone());
    let baseline = (page.height_pt - page.footer_offset).round();
    let mut overlay = |device: &mupdf::Device, n: u32, total: u32| -> Result<(), mupdf::Error> {
        if let Some((start, html)) = &header_html {
            if n >= *start {
                new_story(html, header_area)?.0.draw(device, &Matrix::IDENTITY)?;
            }
        }
        if let Some((start, html)) = &footer_html {
            if n >= *start {
                new_story(html, footer_area)?.0.draw(device, &Matrix::IDENTITY)?;
            }
        }
    // Birinci tur toplamı bilmez (0): numara yalnız ikinci turda çizilir.
        let (Some(style), true) = (&number, total > 0) else { return Ok(()) };
        let Some(font) = measure.arial(style.bold, style.italic) else { return Ok(()) };
        let label = format!("{n} {} {total}", style.separator);
        let mut advance = 0.;
        for c in label.chars() {
            advance += font.advance_glyph(font.encode_character(c as i32)?)? * style.size;
        }
        let mut text = Text::new()?;
        text.show_string(font, &Matrix::new(style.size, 0., 0., -style.size, ((page.width_pt - advance) / 2.).round(), baseline), &label)?;
        device.fill_text(&text, &Matrix::IDENTITY, &Colorspace::device_gray(), &[0.], 1., ColorParams::default())
    };

    let mut info = Vec::new();
    if let Some(s) = &meta.subject {
        info.push(("Subject", s.clone()));
    }
    if let Some(k) = &meta.keywords {
        info.push(("Keywords", k.clone()));
    }
    let spec = StorySpec { html: &body, geometry, css: css.clone(), fonts: &fonts.0, images: &images, title, info, needs_total: content.footer.as_ref().is_some_and(|f| f.page_number.is_some()) };
    // Çizim (MuPDF/Story) hataları kullanıcıya "bu dosya açılamadı" olarak çıkar; iptal ve disk hataları aynen kalır.
    render_story(spec, &mut overlay, out, cancel, stem).map_err(|e| if matches!(e, CoreError::Internal(_)) { CoreError::UdfOpenFailed } else { e })
}
