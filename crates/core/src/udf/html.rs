//! UDF belge ağacı → MuPDF Story'nin HTML'i. Sekmeler ölçülmüş boşluklarla yapılır (tasarım §4).

use super::{Align, Block, ImageBlock, Paragraph, Run, RunKind, Table};
use crate::md_pdf::{LoadedFont, StoryImages};
use mupdf::Font;
use std::collections::HashMap;
use std::fmt::Write as _;

/// Sekme boşluğu için varsayılan durak aralığı (pt).
const TAB_STEP: f32 = 36.;
/// Yazı boyutu belirtilmemiş metnin boyutu (pt).
const DEFAULT_SIZE: f32 = 12.;
/// Satır yüksekliği tabanı; `LineSpacing` buna eklenir.
const LINE_HEIGHT: f32 = 1.15;

/// Yazı tipi ilerlemelerini ölçer: yüklü Times/Arial dosyası yoksa MuPDF'in yerleşik yazı tipine düşer.
pub(super) struct Measure<'a> {
    files: &'a [LoadedFont],
    cache: HashMap<(bool, bool, bool), Option<Font>>,
}

impl<'a> Measure<'a> {
    pub(super) fn new(files: &'a [LoadedFont]) -> Self {
        Self { files, cache: HashMap::new() }
    }

    fn font(&mut self, arial: bool, bold: bool, italic: bool) -> Option<&Font> {
        let files = self.files;
        self.cache
            .entry((arial, bold, italic))
            .or_insert_with(|| {
                let family = if arial { "UdfArial" } else { "UdfTnr" };
                match files.iter().find(|f| f.family == family && f.bold == bold && f.italic == italic) {
                    Some(f) => Font::from_bytes(f.file, &f.bytes),
                    None => Font::new(match (arial, bold, italic) {
                        (false, false, false) => "Times-Roman",
                        (false, true, false) => "Times-Bold",
                        (false, false, true) => "Times-Italic",
                        (false, true, true) => "Times-BoldItalic",
                        (true, false, false) => "Helvetica",
                        (true, true, false) => "Helvetica-Bold",
                        (true, false, true) => "Helvetica-Oblique",
                        (true, true, true) => "Helvetica-BoldOblique",
                    }),
                }
                .ok()
            })
            .as_ref()
    }

    pub(super) fn width(&mut self, text: &str, size: f32, arial: bool, bold: bool, italic: bool) -> f32 {
        let Some(font) = self.font(arial, bold, italic) else { return text.chars().count() as f32 * size * 0.5 };
        text.chars().map(|c| font.encode_character(c as i32).and_then(|g| font.advance_glyph(g)).unwrap_or(0.5) * size).sum()
    }

    /// Alt bilgi sayfa numarası için yazı tipi (Arial).
    pub(super) fn arial(&mut self, bold: bool, italic: bool) -> Option<&Font> {
        if self.font(true, bold, italic).is_none() {
            return self.font(false, bold, italic); // Arial yüklenemedi: gövde yazı tipi
        }
        self.font(true, bold, italic)
    }
}

pub(super) fn is_arial(family: Option<&str>) -> bool {
    family.is_some_and(|f| f.to_ascii_lowercase().contains("arial"))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn css_align(a: Align) -> &'static str {
    match a {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right => "right",
        Align::Justify => "justify",
    }
}

/// Bloklardan HTML üretir; resimler `images`'e eklenir (adlar `img/N`, gövde ve üst bilgi için ortak).
pub(super) struct HtmlBuilder<'a, 'b> {
    pub measure: &'b mut Measure<'a>,
    pub images: &'b mut StoryImages,
    image_count: usize,
}

impl<'a, 'b> HtmlBuilder<'a, 'b> {
    pub(super) fn new(measure: &'b mut Measure<'a>, images: &'b mut StoryImages) -> Self {
        Self { measure, images, image_count: 0 }
    }

    pub(super) fn blocks(&mut self, blocks: &[Block]) -> String {
        let mut out = String::new();
        for b in blocks {
            match b {
                Block::Paragraph(p) => out.push_str(&self.paragraph(p)),
                Block::Table(t) => out.push_str(&self.table(t)),
                Block::Image(i) => out.push_str(&self.image(i)),
            }
        }
        out
    }

    /// Çözülemeyen resim atlanır; belgeyi düşürmez.
    fn image(&mut self, i: &ImageBlock) -> String {
        let Ok(decoded) = mupdf::Image::from_bytes(&i.png) else { return String::new() };
        let name = format!("img/{}", self.image_count);
        self.image_count += 1;
        let (w, h) = (decoded.width() as f32 * 0.75, decoded.height() as f32 * 0.75);
        self.images.add(&name, i.png.clone());
        format!("<div style=\"text-align:{}\"><img src=\"{name}\" style=\"width:{w:.2}pt;height:{h:.2}pt\"></div>", css_align(i.align))
    }

    fn table(&mut self, t: &Table) -> String {
        let border = if t.border { "border:0.5pt solid #000000;" } else { "" };
        let mut out = String::from("<table style=\"width:100%\">");
        for row in &t.rows {
            out.push_str("<tr>");
            for cell in row {
                let _ = write!(out, "<td style=\"{border}padding:2pt;vertical-align:top\">{}</td>", self.blocks(cell));
            }
            out.push_str("</tr>");
        }
        out.push_str("</table>");
        out
    }

    fn paragraph(&mut self, p: &Paragraph) -> String {
        // İlk satırın başladığı x (pt); sekme genişliği buradan ölçülür. Sonraki satırlar hesaba katılmaz.
        let mut x = p.left_indent + p.first_line;
        let (mut body, mut has_tab, mut max_size) = (String::new(), false, 0f32);
        for run in &p.runs {
            let size = run.size.unwrap_or(DEFAULT_SIZE);
            max_size = max_size.max(size);
            let css = run_css(run, size);
            // Sekme çalıştırması tek sekmedir; metin çalıştırması '\t'de bölünür (araya sekme girer).
            let pieces: Vec<&str> = if run.kind == RunKind::Tab { vec!["", ""] } else { run.text.split('\t').collect() };
            for (k, piece) in pieces.into_iter().enumerate() {
                if k > 0 {
                    has_tab = true;
                    let next = next_stop(&p.tab_stops, x);
                    // Boşluk (nbsp) Times'ta 0,25 em: 4 × genişlik boyutlu tek boşluk, satır yüksekliği 0.
                    let _ = write!(body, "<span style=\"font-size:{:.2}pt;line-height:0\">&#160;</span>", (next - x) * 4.);
                    x = next;
                }
                let piece = piece.trim_end_matches('\n');
                if piece.is_empty() {
                    continue;
                }
                // Açık satır sonundan sonra yeni satır sol kenardan başlar.
                for (j, seg) in piece.split('\n').enumerate() {
                    if j > 0 {
                        x = p.left_indent + p.hanging;
                    }
                    x += self.measure.width(seg, size, is_arial(run.family.as_deref()), run.bold, run.italic);
                }
                let _ = write!(body, "<span style=\"{css}\">{}</span>", esc(piece).replace('\n', "<br>"));
            }
        }
        if body.is_empty() {
            let size = if max_size > 0. { max_size } else { DEFAULT_SIZE };
            body = format!("<span style=\"font-size:{size}pt\">&#160;</span>");
        }
        // Sekmeyle dizilmiş metin yazarın düzenini korur: sola hizalı (yaklaşık).
        let align = if has_tab { Align::Left } else { p.align };
        format!(
            "<p style=\"text-align:{};margin-left:{:.2}pt;margin-right:{:.2}pt;text-indent:{:.2}pt;margin-top:{}pt;margin-bottom:{}pt;line-height:{:.3};\">{body}</p>",
            css_align(align),
            p.left_indent + p.hanging,
            p.right_indent,
            p.first_line - p.hanging,
            p.space_above,
            p.space_below,
            LINE_HEIGHT + p.line_spacing,
        )
    }
}

fn run_css(run: &Run, size: f32) -> String {
    let mut css = format!("font-size:{size}pt;");
    if is_arial(run.family.as_deref()) {
        css.push_str("font-family:UdfArial,sans-serif;");
    }
    if run.bold {
        css.push_str("font-weight:bold;");
    }
    if run.italic {
        css.push_str("font-style:italic;");
    }
    if run.underline {
        css.push_str("text-decoration:underline;");
    }
    if let Some(c) = run.color {
        let _ = write!(css, "color:#{c:06x};");
    }
    css
}

/// Bir sonraki sekme durağı: önce paragrafın durakları, sonra her 36 pt.
fn next_stop(stops: &[f32], x: f32) -> f32 {
    stops.iter().copied().find(|s| *s > x + 0.5).unwrap_or_else(|| {
        let from = x.max(stops.last().copied().unwrap_or(0.));
        ((from / TAB_STEP).floor() + 1.) * TAB_STEP
    })
}
