//! UDF belge ağacı → MuPDF Story'nin HTML'i. Sekmeler ölçülmüş boşluklarla yapılır (tasarım §4).

use super::{Align, Block, ImageBlock, Paragraph, Run, RunKind, Table};
use crate::md_pdf::{LoadedFont, StoryImages};
use mupdf::Font;
use std::collections::{HashMap, HashSet};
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
/// Bundan derindeki tablo satırları düz yazılır: MuPDF iç içe tabloyu katlanarak artan sürede dizebiliyor ve ~25
/// düzeyden sonra hiç çizmiyor.
const MAX_TABLE_DEPTH: usize = 8;
/// Satır yüksekliği tabanı; `LineSpacing` buna eklenir.
const LINE_HEIGHT: f32 = 1.15;

/// Yazı tipi ilerlemelerini ölçer: yüklü Times/Arial dosyası yoksa MuPDF'in yerleşik yazı tipine düşer.
pub(super) struct Measure<'a> {
    files: &'a [LoadedFont],
    cache: HashMap<(bool, bool, bool), Option<Font>>,
    /// UYAP satırındaki kodun yazı tipi dosyası (Consolas); yoksa yerleşik Courier.
    pub mono_file: Option<&'a [u8]>,
    mono: Option<Font>,
}

impl<'a> Measure<'a> {
    pub(super) fn new(files: &'a [LoadedFont]) -> Self {
        Self { files, cache: HashMap::new(), mono_file: None, mono: None }
    }

    pub(super) fn mono(&mut self) -> Option<&Font> {
        if self.mono.is_none() {
            self.mono = self.mono_file.and_then(|b| Font::from_bytes("Consolas", b).ok()).or_else(|| Font::new("Courier").ok());
        }
        self.mono.as_ref()
    }

    pub(super) fn font(&mut self, arial: bool, bold: bool, italic: bool) -> Option<&Font> {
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

/// Eksik metin denetiminde sayılan harfler: boşluk, denetim, birleşen işaret ve sıfır genişlikliler iki tarafta da yok.
pub(super) fn letters(text: &str) -> usize {
    let skipped = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '\u{ad}' | '\u{300}'..='\u{36f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{61c}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{fffc}' | '\u{fffd}');
    // Bitişik harf, PDF'ten tek karakter okunsa da ağaçta açık yazılsa da harflerinin sayısıdır: ﬁ = "fi", lam-elif.
    let weight = |c: char| match c {
        '\u{fb03}' | '\u{fb04}' => 3,
        '\u{fb00}'..='\u{fb06}' | '\u{fef5}'..='\u{fefc}' => 2,
        _ => 1,
    };
    text.chars().filter(|c| !skipped(*c)).map(weight).sum()
}

/// İm, ilk metin parçasının biçemini alır; altı çizilmez. Yazı tipinde olmayan im "•" olur.
fn marker_of<'p>(measure: &mut Measure, p: &'p Paragraph) -> Option<(&'p str, Run)> {
    let marker = p.marker.as_deref()?;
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
    let missing = marker.chars().any(|c| !c.is_ascii() && !measure.has_glyph(c, arial, run.bold, run.italic));
    Some((if missing { "•" } else { marker }, run))
}

/// Blokların çizilmesi gereken harf sayısı; üretilen HTML'den değil belge ağacından sayılır.
pub(super) fn expected_letters(measure: &mut Measure, blocks: &[Block]) -> usize {
    let mut n = 0;
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                n += marker_of(measure, p).map_or(0, |(marker, _)| letters(marker));
                n += p.runs.iter().filter(|r| r.kind != RunKind::Tab).map(|r| letters(&r.text)).sum::<usize>();
            }
            Block::Table(t) => {
                for cell in t.rows.iter().flat_map(|r| &r.cells) {
                    n += expected_letters(measure, cell);
                }
            }
            Block::Image(_) => {}
        }
    }
    n
}

/// Bloklardan HTML üretir; resimler `images`'e eklenir (adlar `img/N`, gövde ve üst bilgi için ortak).
pub(super) struct HtmlBuilder<'a, 'b> {
    pub measure: &'b mut Measure<'a>,
    pub images: &'b mut StoryImages,
    image_count: usize,
    /// Çözülemediği için atlanan resimler: belge eksik sayılır.
    pub skipped_images: usize,
    /// Gövde, üst ve alt bilginin satır genişliği (pt).
    width: f32,
    /// Tablo hücresinin içinde: hücrenin genişliği (pt).
    cell: Option<f32>,
    /// İç içe tablo düzeyi (düz yazılan satırlar da sayılır).
    depth: usize,
    /// Gezinme sırasındaki sıradaki tablo satırının numarası.
    rows: usize,
    /// HTML'deki her `<table>`'ın (sırasıyla) satır numarası.
    pub table_rows: Vec<usize>,
    /// Sayfadan uzun olduğu için tablosuz, alt alta yazılacak satırlar.
    pub flat: HashSet<usize>,
    /// Rengi yazmayan metnin rengi (üst ve alt bilgi); gövdede `None`.
    pub default_color: Option<u32>,
}

/// Paragrafın sırayla dizilen parçaları.
enum Item<'p> {
    Tab,
    Break,
    Text(&'p Run, &'p str),
}

impl<'a, 'b> HtmlBuilder<'a, 'b> {
    pub(super) fn new(measure: &'b mut Measure<'a>, images: &'b mut StoryImages, width: f32) -> Self {
        Self { measure, images, image_count: 0, skipped_images: 0, width, cell: None, depth: 0, rows: 0, table_rows: Vec::new(), flat: HashSet::new(), default_color: None }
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
        let Ok(decoded) = mupdf::Image::from_bytes(&i.png) else {
            self.skipped_images += 1;
            return String::new();
        };
        let name = format!("img/{}", self.image_count);
        self.image_count += 1;
        let (w, h) = (decoded.width() as f32 * 0.75, decoded.height() as f32 * 0.75);
        self.images.add(&name, i.png.clone());
        format!("<div style=\"text-align:{}\"><img src=\"{name}\" style=\"width:{w:.2}pt;height:{h:.2}pt\"></div>", css_align(i.align))
    }

    /// Her satır ayrı tablodur ve açık genişlik alır: sütun oranı satırdan satıra değişir, MuPDF iç içe tablonun
    /// genişliğini de hesaplamaz.
    fn table(&mut self, t: &Table) -> String {
        let outer = self.cell;
        let width = outer.unwrap_or(self.width);
        // MuPDF iç boşluk ve çizgiyi genişliğe ekler: kenarlı hücrede 2 × 2 pt boşluk ve en çok 1 pt çizgi düşülür.
        let (padding, extra) = if t.border { (2, 5.) } else { (0, 0.) };
        let mut out = String::new();
        // Üstteki satır da tabloysa onun alt çizgisi yeter.
        let mut joined = false;
        self.depth += 1;
        for row in &t.rows {
            let number = self.rows;
            self.rows += 1;
            if row.cells.is_empty() {
                continue;
            }
            let total: f32 = row.spans.iter().sum();
            let widths: Vec<f32> = (0..row.cells.len()).map(|i| row.spans.get(i).map_or(width / row.cells.len() as f32, |span| width * span / total) - extra).collect();
            // Hücreye 1 pt bile kalmayan satır da düz yazılır: tablo sayfadan taşardı.
            if self.flat.contains(&number) || self.depth > MAX_TABLE_DEPTH || widths.iter().any(|w| *w < 1.) {
                for cell in &row.cells {
                    out.push_str(&self.blocks(cell));
                }
                joined = false;
                continue;
            }
            self.table_rows.push(number);
            let border = match (t.border, joined) {
                (false, _) => "",
                (true, false) => "border:0.5pt solid #000000;",
                (true, true) => "border:0.5pt solid #000000;border-top:none;",
            };
            let _ = write!(out, "<table style=\"width:{width:.2}pt\"><tr");
            if row.min_height > 0. {
                let _ = write!(out, " style=\"height:{:.2}pt\"", row.min_height);
            }
            out.push('>');
            for (cell, inner) in row.cells.iter().zip(widths) {
                self.cell = Some(inner);
                let content = self.blocks(cell);
                let _ = write!(out, "<td style=\"width:{inner:.2}pt;{border}padding:{padding}pt;vertical-align:top\">{content}</td>");
            }
            self.cell = outer;
            out.push_str("</tr></table>");
            joined = true;
        }
        self.depth -= 1;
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
        let Some((marker, run)) = marker_of(self.measure, p) else { return (x, indent) };
        let css = run_css(&run, run.size.unwrap_or(DEFAULT_SIZE), self.default_color);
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
        // Yumuşak tire çizilmez: kırıldığı yerde çizilen "-" kaybolan bir harfi örterdi.
        let texts: Vec<String> = p.runs.iter().map(|r| r.text.replace('\u{ad}', "")).collect();
        for (run, text) in p.runs.iter().zip(&texts) {
            max_size = max_size.max(run.size.unwrap_or(DEFAULT_SIZE));
            // Sekme çalıştırması tek sekmedir; metin çalıştırması '\t'de bölünür (araya sekme girer).
            if run.kind == RunKind::Tab {
                items.push(Item::Tab);
                continue;
            }
            for (k, piece) in text.split('\t').enumerate() {
                if k > 0 {
                    items.push(Item::Tab);
                }
                // Resmi editör parça sonundaki satır sonunu yok sayar: sonraki parça aynı satırda sürer (ölçüldü).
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
        // Sekmeli ortalı ve sağa yaslı paragrafta satırları biz kırarız: MuPDF yalnız hazır satırı hizalar.
        let own_lines = self.cell.is_none() && last_tab.is_some() && matches!(p.align, Align::Center | Align::Right);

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
        // Bir satıra düşen en dar genişlik ve boşluksuz süren sözcüğün o ana kadarki genişliği.
        let room = (cell.unwrap_or(self.width) - next_line - p.right_indent - indent.max(0.)).max(1.);
        let mut word_width = 0.;
        // `after[i]`: i. parçadan başlayıp süren sözcüğün genişliği; sondan bir kez hesaplanır, yoksa süre karesel büyür.
        let mut after = vec![0.; items.len() + 1];
        if own_lines {
            for (i, item) in items.iter().enumerate().rev() {
                let Item::Text(run, text) = *item else { continue };
                let head = text.split(' ').next().unwrap_or_default();
                after[i] = self.text_width(run, head) + if head.len() == text.len() { after[i + 1] } else { 0. };
            }
        }
        // Kendi satırlarımızda kırma adayı yoktur: MuPDF 0,01 pt geniş bulduğu satırı sözcüğün ortasından böler.
        let fit = if own_lines { limit - 0.05 } else { limit + WRAP_SLACK };
        for (i, item) in items.iter().enumerate() {
            match *item {
                Item::Break => {
                    word_width = 0.;
                    body.push_str("<br>");
                    (x, line_start, first_line) = (next_line, next_line, false);
                }
                Item::Tab => {
                    word_width = 0.;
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
                    // MuPDF yalnız tek parçanın içinde harf harf kırar: satırdan geniş, parçalara bölünmüş sözcüğe
                    // parça sınırında kırma verilir.
                    let head = text.split(' ').next().unwrap_or_default();
                    if word_width > 0. && !head.is_empty() && word_width + self.text_width(run, head) > room + WRAP_SLACK {
                        body.push_str("<br>");
                        (x, line_start, first_line, word_width) = (next_line, next_line, false, 0.);
                    }
                    // Önceki parçalardan süren sözcüğün genişliği; 0 ise bu parça sözcük başında.
                    let mut joined = word_width;
                    word_width = match text.rsplit_once(' ') {
                        Some((_, tail)) => self.text_width(run, tail),
                        None => word_width + self.text_width(run, text),
                    };
                    let mut own = String::new();
                    // Konum yalnız ileride bir sekme varsa ya da satırları biz kırıyorsak gerekir.
                    if own_lines || last_tab.is_some_and(|t| i < t) {
                        for word in text.split_inclusive(' ') {
                            let bare = word.trim_end_matches(' ');
                            let mut w = self.text_width(run, bare);
                            // Sözcük sonraki parçada sürüyorsa bütünü sığmalı.
                            if own_lines && bare.len() == word.len() {
                                w += after[i + 1];
                            }
                            let may_break = !own_lines || (joined == 0. && !bare.is_empty());
                            if may_break && x + w > fit && x > line_start {
                                (x, line_start, first_line) = (next_line, next_line, false);
                                if own_lines {
                                    own.push_str("<br>");
                                }
                            }
                            x += self.text_width(run, word);
                            joined = 0.;
                            if own_lines {
                                own.push_str(&esc(bare));
                                // Satır sonundaki boşluk da hizada sayılır; satıra sığmayan atılır.
                                if bare.len() < word.len() && x <= fit {
                                    own.push('\u{1}');
                                }
                            }
                        }
                    }
                    let mut html = if own_lines { own } else { esc(text) };
                    // Son sekmeden önceki boşluklar iki yana yaslamada esneyebilir; karar paragraf sonunda verilir.
                    if !own_lines && last_tab.is_some_and(|t| i < t) {
                        html = html.replace(' ', "\u{1}");
                    }
                    let css = run_css(run, run.size.unwrap_or(DEFAULT_SIZE), self.default_color);
                    let _ = write!(body, "<span style=\"{css}\">{html}</span>");
                }
            }
        }
        if body.is_empty() {
            let size = if max_size > 0. { max_size } else { DEFAULT_SIZE };
            body = format!("<span style=\"font-size:{size}pt\">&#160;</span>");
        }
        // Sekmeyle dizilmiş metin yazarın düzenini korur: ortalı/sağa yaslı değilse sola hizalı. İki yana yaslı paragraf, bütün sekmeleri
        // ilk satırdaysa yaslı kalır (son sekmeden önceki metin esnemez).
        let justify = p.align == Align::Justify && cell.is_none() && tabs_on_first_line;
        let align = if last_tab.is_none() || justify || own_lines { p.align } else { Align::Left };
        // Satırları biz kırdıysak boşluk bölünmez: MuPDF satırı yeniden kırmaz, sondaki boşluk da genişlikte kalır.
        let body = body.replace('\u{1}', if justify || own_lines { "&#160;" } else { " " });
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

fn run_css(run: &Run, size: f32, default_color: Option<u32>) -> String {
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
    if let Some(c) = run.color.or(default_color) {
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
