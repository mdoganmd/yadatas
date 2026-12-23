//! UDF belge ağacı → MuPDF Story'nin HTML'i. Sekmeler ölçülmüş boşluklarla yapılır (tasarım §4).

use super::{Align, Block, ImageBlock, Paragraph, Run, RunKind, Table};
use crate::md_pdf::{LoadedFont, StoryImages};
use mupdf::Font;
use std::collections::HashMap;
use std::fmt::Write as _;

/// `TabSet` yoksa durak aralığı (pt).
const TAB_STEP: f32 = 72.;
/// `TabSet` var ama ileride durak kalmadıysa sekmenin ilerlediği yol (pt).
const TAB_PAST_END: f32 = 5.;
/// Liste iminin ortası metnin bu kadar solundadır; im genişse metinle arasında en az `MARKER_GAP` kalır (pt).
const MARKER_CENTER: f32 = 12.5;
const MARKER_GAP: f32 = 2.;
/// MuPDF satırı tam genişlikte kırar (ölçüldü: 0,01 pt taşan sözcük alta geçer); bu yalnız f32 toplama payıdır.
const WRAP_SLACK: f32 = 0.005;
/// Sıfır genişliğe yakın boşluk: kırma yeri ve metinde sözcük ayracı. `\u{1}` paragraf sonunda boşluğa dönüşür.
const TINY_SPACE: &str = "<span style=\"font-size:0.01pt\">\u{1}</span>";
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

    fn has_glyph(&mut self, c: char, arial: bool, bold: bool, italic: bool) -> bool {
        self.font(arial, bold, italic).is_some_and(|f| f.encode_character(c as i32).is_ok_and(|g| g > 0))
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
    /// Gövde, üst ve alt bilginin satır genişliği (pt).
    width: f32,
    /// Tablo hücresinin içinde: eşit sütun varsayımıyla genişlik (pt). Gerçek genişlik bilinmez.
    cell: Option<f32>,
}

/// Paragrafın sırayla dizilen parçaları.
enum Item<'p> {
    Tab,
    Break,
    Text(&'p Run, &'p str),
}

impl<'a, 'b> HtmlBuilder<'a, 'b> {
    pub(super) fn new(measure: &'b mut Measure<'a>, images: &'b mut StoryImages, width: f32) -> Self {
        Self { measure, images, image_count: 0, width, cell: None }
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
                let outer = self.cell;
                self.cell = Some((outer.unwrap_or(self.width) / row.len() as f32 - 4.).max(1.));
                let _ = write!(out, "<td style=\"{border}padding:2pt;vertical-align:top\">{}</td>", self.blocks(cell));
                self.cell = outer;
            }
            out.push_str("</tr>");
        }
        out.push_str("</table>");
        out
    }

    fn text_width(&mut self, run: &Run, text: &str) -> f32 {
        let size = run.size.unwrap_or(DEFAULT_SIZE);
        self.measure.width(text, size, is_arial(run.family.as_deref()), run.bold, run.italic)
    }

    /// Sekmeden sonraki (ilk sözcük, sekmeye ya da satır sonuna kadarki metin) genişlikleri.
    fn after_tab(&mut self, items: &[Item]) -> (f32, f32) {
        let (mut word, mut all, mut in_word) = (0., 0., true);
        for item in items {
            let Item::Text(run, text) = item else { break };
            all += self.text_width(run, text);
            if in_word {
                let head = text.split(' ').next().unwrap_or_default();
                in_word = head.len() == text.len();
                word += self.text_width(run, head);
            }
        }
        (word, all)
    }

    /// Liste imini `body`'ye yazar. İlk satırın metni `x`'te kalır; dönen değer yeni (`x`, `text-indent`).
    fn marker(&mut self, p: &Paragraph, x: f32, body: &mut String) -> (f32, f32) {
        let indent = p.first_line - p.hanging;
        let Some(marker) = &p.marker else { return (x, indent) };
        // İm, ilk metin parçasının biçemini alır; altı çizilmez.
        let first = p.runs.iter().find(|r| r.kind != RunKind::Tab);
        let run = Run {
            kind: RunKind::Text,
            text: String::new(),
            bold: first.is_some_and(|r| r.bold),
            italic: first.is_some_and(|r| r.italic),
            underline: false,
            size: first.and_then(|r| r.size),
            family: first.and_then(|r| r.family.clone()),
            color: first.and_then(|r| r.color),
        };
        let arial = is_arial(run.family.as_deref());
        let missing = marker.chars().any(|c| !c.is_ascii() && !self.measure.has_glyph(c, arial, run.bold, run.italic));
        let marker = if missing { "•" } else { marker };
        let css = run_css(&run, run.size.unwrap_or(DEFAULT_SIZE));
        let w = self.text_width(&run, marker);
        let anchor = p.left_indent.min(x);
        let room = anchor - MARKER_GAP - w;
        // Ortalı ve sağa yaslı satırın başı bilinmez: im metnin önünde akar.
        if anchor < MARKER_CENTER || room < 0. || !matches!(p.align, Align::Left | Align::Justify) {
            let _ = write!(body, "<span style=\"{css}\">{marker}&#160;</span>");
            return (x + w + self.text_width(&run, " "), indent);
        }
        let start = (anchor - MARKER_CENTER - w / 2.).min(room).max(0.);
        let _ = write!(body, "<span style=\"{css}\">{marker}</span>");
        spacer(body, x - start - w);
        (x, start - p.left_indent - p.hanging)
    }

    fn paragraph(&mut self, p: &Paragraph) -> String {
        let mut items = Vec::new();
        let mut max_size = 0f32;
        for run in &p.runs {
            max_size = max_size.max(run.size.unwrap_or(DEFAULT_SIZE));
            // Sekme çalıştırması tek sekmedir; metin çalıştırması '\t'de bölünür (araya sekme girer).
            if run.kind == RunKind::Tab {
                items.push(Item::Tab);
                continue;
            }
            for (k, piece) in run.text.split('\t').enumerate() {
                if k > 0 {
                    items.push(Item::Tab);
                }
                for (j, seg) in piece.trim_end_matches('\n').split('\n').enumerate() {
                    if j > 0 {
                        items.push(Item::Break);
                    }
                    if !seg.is_empty() {
                        items.push(Item::Text(run, seg));
                    }
                }
            }
        }
        let last_tab = items.iter().rposition(|i| matches!(i, Item::Tab));

        let mut body = String::new();
        let cell = self.cell;
        // `x` yazılan satırdaki konum (pt, sol kenar boşluğundan); satır kayması sözcük sözcük taklit edilir.
        let (mut x, indent) = self.marker(p, p.left_indent + p.first_line, &mut body);
        let next_line = p.left_indent + p.hanging;
        // Hücrede satır kırma MuPDF'e bırakılır.
        let limit = if cell.is_some() { f32::INFINITY } else { self.width - p.right_indent };
        // Hücrede sekme boşluklarının toplamı sınırlı: sayfadan uzun tablo satırında MuPDF metni kaybediyor.
        let mut tab_room = 4. * self.width;
        let (mut line_start, mut first_line, mut tabs_on_first_line) = (p.left_indent + p.first_line, true, true);
        for (i, item) in items.iter().enumerate() {
            match *item {
                Item::Break => {
                    body.push_str("<br>");
                    (x, line_start, first_line) = (next_line, next_line, false);
                }
                Item::Tab => {
                    let (word, all) = self.after_tab(&items[i + 1..]);
                    let target = |from: f32| {
                        let (pos, align) = next_stop(&p.tab_stops, from);
                        let back = match align {
                            Align::Center => all / 2.,
                            Align::Right => all,
                            _ => return pos,
                        };
                        (pos - back).min(limit - all - 0.1).max(from)
                    };
                    // shortcut: iki yana yaslı paragrafta, elle satır sonundan sonraki sekme de yaslamayı kapatır.
                    let mut next = target(x);
                    // Sekme boşlukları bölünemez: sığmayan sekme satırı burada kırar, yoksa metin sayfadan taşar.
                    if next + word > limit + WRAP_SLACK && x > line_start {
                        body.push_str("<br>");
                        (x, line_start, first_line) = (next_line, next_line, false);
                        next = target(x);
                    }
                    next = next.min((limit - word).max(x));
                    let advance = match cell {
                        Some(cap) => (next - x).min(cap).min(tab_room.max(0.)),
                        None => next - x,
                    };
                    tab_room -= advance;
                    let spaced = advance >= 0.01;
                    if spaced {
                        spacer(&mut body, advance);
                    }
                    // İlerlemeyen sekme de sözcükleri ayırır; hücrede her sekme kırma yeridir.
                    if !spaced || cell.is_some() {
                        body.push_str(TINY_SPACE);
                    }
                    x = next.max(x);
                    tabs_on_first_line &= first_line;
                }
                Item::Text(run, text) => {
                    // Konum yalnız ileride bir sekme varsa gerekir.
                    if last_tab.is_some_and(|t| i < t) {
                        for word in text.split_inclusive(' ') {
                            let w = self.text_width(run, word.trim_end_matches(' '));
                            if x + w > limit + WRAP_SLACK && x > line_start {
                                (x, line_start, first_line) = (next_line, next_line, false);
                            }
                            x += self.text_width(run, word);
                        }
                    }
                    let mut html = esc(text);
                    // Son sekmeden önceki boşluklar iki yana yaslamada esneyebilir; karar paragraf sonunda verilir.
                    if last_tab.is_some_and(|t| i < t) {
                        html = html.replace(' ', "\u{1}");
                    }
                    let css = run_css(run, run.size.unwrap_or(DEFAULT_SIZE));
                    let _ = write!(body, "<span style=\"{css}\">{html}</span>");
                }
            }
        }
        if body.is_empty() {
            let size = if max_size > 0. { max_size } else { DEFAULT_SIZE };
            body = format!("<span style=\"font-size:{size}pt\">&#160;</span>");
        }
        // Sekmeyle dizilmiş metin yazarın düzenini korur: sola hizalı. İki yana yaslı paragraf, bütün sekmeleri
        // ilk satırdaysa yaslı kalır (son sekmeden önceki metin esnemez).
        let justify = p.align == Align::Justify && cell.is_none() && tabs_on_first_line;
        let align = if last_tab.is_none() || justify { p.align } else { Align::Left };
        let body = body.replace('\u{1}', if justify { "&#160;" } else { " " });
        format!(
            "<p style=\"text-align:{};margin-left:{:.2}pt;margin-right:{:.2}pt;text-indent:{:.2}pt;margin-top:{}pt;margin-bottom:{}pt;line-height:{:.3};\">{body}</p>",
            css_align(align),
            next_line,
            p.right_indent,
            indent,
            p.space_above,
            p.space_below,
            LINE_HEIGHT + p.line_spacing,
        )
    }
}

/// Boşluk (nbsp) Times'ta 0,25 em: 4 × genişlik boyutlu tek boşluk, satır yüksekliği 0.
fn spacer(body: &mut String, width: f32) {
    let _ = write!(body, "<span style=\"font-size:{:.2}pt;line-height:0\">&#160;</span>", width * 4.);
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

/// Swing `ParagraphView.nextTabStop`: `x`'ten ilerideki ilk durak.
fn next_stop(stops: &[(f32, Align)], x: f32) -> (f32, Align) {
    let past = x + 0.01;
    if stops.is_empty() {
        return (((past / TAB_STEP).floor() + 1.) * TAB_STEP, Align::Left);
    }
    stops.get(stops.partition_point(|s| s.0 <= past)).copied().unwrap_or((x + TAB_PAST_END, Align::Left))
}
