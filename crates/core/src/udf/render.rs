//! UDF → PDF: belge ağacı HTML'e çevrilir, MuPDF Story hattıyla (`md_pdf`) sayfalara dizilir.
//! Üst bilgi `startPage` sayfasından başlar; alt bilgideki "n / N" için dizgi iki geçişlidir.

use super::html::{expected_letters, letters, HtmlBuilder, Measure};
use super::stamp::{Stamp, STAMP_ROOM};
use super::UdfContent;
use crate::md_pdf::{build_archive, render_story, windows_fonts_dir, Geometry, LoadedFont, RenderStats, StoryImages, StorySpec};
use crate::CoreError;
use mupdf::pdf::PdfDocument;
use mupdf::{ColorParams, Colorspace, Matrix, Rect, Story, Text, TextPageFlags};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Alt bilgi payı: gövde alt kenarı `footer_offset` + bu kadar (pt) yukarıda biter.
const FOOTER_ROOM: f32 = 24.;
const BODY_PT: f32 = 12.;
/// Üst ve alt bilgide rengi yazmayan metin.
const HEADER_COLOR: u32 = 0x595959;
const FOOTER_COLOR: u32 = 0x313131;
/// Damga varken sayfa numarasının taban çizgisi alttan en az bu kadar (pt) yukarıdadır.
const STAMPED_NUMBER: f32 = 60.;
/// Damga gövdeye bundan az yer bırakacaksa çizilmez.
const MIN_BODY: f32 = 72.;

/// Sayfa sınırının içinde kalan harfler. Bitişik harf (ﬁ) ayrılmadan okunur, `letters` onu harf sayısıyla sayar.
/// İptalde kalan sayfalar okunmaz: sonuç zaten atılır.
pub(super) fn drawn_letters(doc: &PdfDocument, pages: u32, cancel: &AtomicBool) -> Result<usize, mupdf::Error> {
    let mut n = 0;
    for p in 0..pages as i32 {
        if cancel.load(Relaxed) {
            break;
        }
        let page = doc.load_page(p)?;
        let b = page.bounds()?;
        for block in page.to_text_page(TextPageFlags::PRESERVE_LIGATURES)?.blocks() {
            for line in block.lines() {
                let inside = line.chars().filter(|c| {
                    let o = c.origin();
                    o.x >= b.x0 && o.x < b.x1 && o.y >= b.y0 && o.y <= b.y1
                });
                n += letters(&inside.filter_map(|c| c.char()).collect::<String>());
            }
        }
    }
    Ok(n)
}

// Yalnız testlerde: gövde HTML'inden bir sözcüğü silme (çizilmeyen metin) ve denetim sırasına kanca.
#[cfg(test)]
thread_local! {
    pub(super) static DROP_WORD: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    pub(super) static CHECK_HOOK: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
}

/// PDF Info'ya yazılan ek alanlar (başlık ayrı verilir).
#[derive(Clone, Debug, Default)]
pub struct UdfMeta {
    pub subject: Option<String>,
    pub keywords: Option<String>,
    /// QR'daki doğrulama kodu; imza okunamasa da dolar.
    pub verify_code: Option<String>,
}

/// Times New Roman ve Arial (dört yüz); bir toplu işte bir kez yüklenir. Eksik dosya MuPDF'in yerleşik yüzüne düşer.
pub(crate) struct UdfFonts {
    files: Vec<LoadedFont>,
    /// Consolas: yalnız UYAP satırında; Story arşivine ve CSS'e girmez.
    mono: Option<Vec<u8>>,
}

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
        Self { files, mono: std::fs::read(dir.join("consola.ttf")).ok() }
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
    // `Measure` harf aralığı (kern) saymaz; dizgi de kullanmazsa sekme sonrası sütunlar tutar (yamalı MuPDF değeri).
    css.push_str("body { font-family: UdfTnr, serif; font-variant: yd-no-kern; margin: 0; overflow-wrap: break-word; }\np { margin: 0; white-space: pre-wrap; }\ntable { border-collapse: collapse; }\n");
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
    let mut measure = Measure::new(&fonts.files);
    measure.mono_file = fonts.mono.as_deref();
    let mut images = StoryImages::new();
    let width = page.width_pt - page.left - page.right;
    let mut builder = HtmlBuilder::new(&mut measure, &mut images, width);
    let body = format!("<html><body>{}</body></html>", builder.blocks(&content.body));
    #[cfg(test)]
    let body = DROP_WORD.with(|w| w.borrow().as_ref().map(|w| body.replace(w.as_str(), ""))).unwrap_or(body);
    let mut table_rows = std::mem::take(&mut builder.table_rows);
    let wrap = |blocks: &[super::Block], b: &mut HtmlBuilder| (!blocks.is_empty()).then(|| format!("<html><body>{}</body></html>", b.blocks(blocks)));
    builder.default_color = Some(HEADER_COLOR);
    let header_html = content.header.as_ref().and_then(|h| wrap(&h.blocks, &mut builder).map(|html| (h.start_page, html)));
    // Sondaki boş paragraflar gövdeyi itmesin: ölçüde sayılmaz, çizim aynı kalır.
    let blank = |b: &super::Block| matches!(b, super::Block::Paragraph(p) if p.marker.is_none() && p.runs.iter().all(|r| r.text.trim().is_empty()));
    let header_measure = content.header.as_ref().and_then(|h| wrap(&h.blocks[..h.blocks.iter().rposition(|b| !blank(b)).map_or(0, |i| i + 1)], &mut builder));
    builder.default_color = Some(FOOTER_COLOR);
    let footer_html = content.footer.as_ref().and_then(|f| wrap(&f.blocks, &mut builder).map(|html| (f.start_page, html)));

    // `relayout`'un kendi kurucusu sayılmaz: gövde, üst ve alt bilgi burada birer kez gezildi.
    let skipped_images = builder.skipped_images;

    // Eksik metin denetiminin beklediği harfler: gövde bir kez, üst ve alt bilgi göründükleri her sayfada.
    let body_letters = expected_letters(&mut measure, &content.body);
    let mut repeated = |part: &Option<super::HeaderFooter>| part.as_ref().map(|p| (p.start_page, expected_letters(&mut measure, &p.blocks)));
    let repeated = [repeated(&content.header), repeated(&content.footer)];

    let css = css(&fonts.files);
    // Story, ilk çizimden sonra "tamamlandı" sayılıp bir daha çizmez: her sayfada yenisi kurulup dizilir.
    let new_story = |html: &str, area: Rect| -> Result<(Story, Rect), mupdf::Error> {
        let mut story = Story::new(html, &css, BODY_PT, build_archive(&images, &fonts.files)?)?;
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
    // Sığmayan üst bilgi kesilmez sayılır: alan sayfanın yarısına kadar geniştir; başlangıç sınırlanır.
    let header_area = Rect { x0: page.left, y0: page.header_offset.clamp(0., page.height_pt / 3.), x1: page.width_pt - page.right, y1: page.height_pt / 2. };
    // Üst boşluktan uzun üst bilgi gövdeyi aşağı iter (bütün sayfalarda).
    let top = match &header_measure {
        Some(html) => page.top.max(new_story(html, header_area).map_err(|_| CoreError::UdfOpenFailed)?.1.y1),
        None => page.top,
    };
    let number = content.footer.as_ref().and_then(|f| f.page_number.clone());
    let bottom_for = |offset: f32| if content.footer.is_some() { page.bottom.max(offset + FOOTER_ROOM + footer_height) } else { page.bottom };
    let number_offset = if number.is_some() { page.footer_offset.max(STAMPED_NUMBER) } else { page.footer_offset };
    // Alt bilgi blokları damganın üstünde biter; 1 pt yuvarlama payıdır.
    let stamped_bottom = bottom_for(number_offset).max(STAMP_ROOM + if footer_html.is_some() { footer_height + 1. } else { 0. });
    let stamp = Stamp::new(meta.verify_code.as_deref(), content.web_id.as_deref()).filter(|_| page.height_pt - stamped_bottom - top >= MIN_BODY);
    let (bottom, footer_offset, footer_end) = match stamp {
        Some(_) => (stamped_bottom, number_offset, page.height_pt - STAMP_ROOM),
        None => (bottom_for(page.footer_offset), page.footer_offset, page.height_pt),
    };
    // Çok uzun üst bilgi gövdeye en az `MIN_BODY` bırakır.
    let top = top.min(page.height_pt - bottom - MIN_BODY).max(page.top);
    let geometry = Geometry {
        width: page.width_pt,
        height: page.height_pt,
        content: Rect { x0: page.left, y0: top, x1: page.width_pt - page.right, y1: page.height_pt - bottom },
        font_pt: BODY_PT,
    };
    if geometry.content.x1 <= geometry.content.x0 || geometry.content.y1 <= geometry.content.y0 {
        return Err(CoreError::UdfOpenFailed);
    }

    let footer_area = Rect { x0: page.left, y0: geometry.content.y1, x1: page.width_pt - page.right, y1: footer_end };
    let baseline = (page.height_pt - footer_offset).round();
    let numbered = number.as_ref().filter(|s| measure.arial(s.bold, s.italic).is_some()).map(|s| s.separator.clone());
    let label = |n: u32, total: u32, separator: &str| format!("{n} {separator} {total}");
    let mut check = |doc: &PdfDocument, pages: u32| -> Result<bool, mupdf::Error> {
        #[cfg(test)]
        CHECK_HOOK.with(|h| h.borrow_mut().as_mut().map(|h| h()));
        let mut expected = body_letters;
        for (start, count) in repeated.iter().flatten() {
            expected += count * (pages + 1).saturating_sub((*start).max(1)) as usize;
        }
        if let Some(separator) = &numbered {
            expected += (1..=pages).map(|n| letters(&label(n, pages, separator))).sum::<usize>();
        }
        if let Some(stamp) = &stamp {
            expected += letters(stamp.text()) * pages as usize;
        }
        Ok(skipped_images > 0 || drawn_letters(doc, pages, cancel)? < expected)
    };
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
        if let Some(stamp) = &stamp {
            stamp.draw(device, page.width_pt, page.height_pt, &mut measure)?;
        }
    // Birinci tur toplamı bilmez (0): numara yalnız ikinci turda çizilir.
        let (Some(style), true) = (&number, total > 0) else { return Ok(()) };
        let Some(font) = measure.arial(style.bold, style.italic) else { return Ok(()) };
        let label = label(n, total, &style.separator);
        let mut advance = 0.;
        for c in label.chars() {
            advance += font.advance_glyph(font.encode_character(c as i32)?)? * style.size;
        }
        let mut text = Text::new()?;
        text.show_string(font, &Matrix::new(style.size, 0., 0., -style.size, ((page.width_pt - advance) / 2.).round(), baseline), &label)?;
        device.fill_text(&text, &Matrix::IDENTITY, &Colorspace::device_gray(), &[0.], 1., ColorParams::default())
    };

    // Sayfadan uzun satırlar tablosuz yazılıp gövde yeniden üretilir. İlk ölçücü `overlay`'de; resimler zaten kayıtlı,
    // aynı adlarla yeniden sayılır ve atılır.
    let mut remeasure = Measure::new(&fonts.files);
    let mut flat = HashSet::new();
    let mut relayout = |tall: &[usize]| {
        let before = flat.len();
        flat.extend(tall.iter().filter_map(|&t| table_rows.get(t).copied()));
        if flat.len() == before {
            return None;
        }
        let mut scratch = StoryImages::new();
        let mut builder = HtmlBuilder::new(&mut remeasure, &mut scratch, width);
        builder.flat = flat.clone();
        let body = format!("<html><body>{}</body></html>", builder.blocks(&content.body));
        table_rows = builder.table_rows;
        Some(body)
    };

    let mut info = Vec::new();
    if let Some(s) = &meta.subject {
        info.push(("Subject", s.clone()));
    }
    if let Some(k) = &meta.keywords {
        info.push(("Keywords", k.clone()));
    }
    let spec = StorySpec { html: &body, geometry, css: css.clone(), fonts: &fonts.files, images: &images, title, info, needs_total: content.footer.as_ref().is_some_and(|f| f.page_number.is_some()), relayout: Some(&mut relayout), check: Some(&mut check) };
    // Çizim (MuPDF/Story) hataları kullanıcıya "bu dosya açılamadı" olarak çıkar; iptal ve disk hataları aynen kalır.
    render_story(spec, &mut overlay, out, cancel, stem).map_err(|e| if matches!(e, CoreError::Internal(_)) { CoreError::UdfOpenFailed } else { e })
}
