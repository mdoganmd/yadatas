use super::PageSetup;
use crate::convert::publish;
use crate::produce::{create_temp_file, io_err, TempFile};
use crate::CoreError;
use mupdf::pdf::{LinkAction, PdfAction, PdfDestination, PdfDocument, PdfLink, PdfObject, PdfWriteOptions};
use mupdf::{Colorspace, ColorParams, DestinationKind, DocumentWriter, Font, Image, Matrix, Outline, Rect, Story, StoryPosition, Text, TreeArchive};
use mupdf::{document::Location, link::LinkDestination};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Çıktıda bir sayfaya sığmayan dev bir öğe için üst sınır; döngü hiçbir koşulda sonsuza gitmez.
const MAX_PAGES: u32 = 20_000;

/// `render_html`'in her `<table>`'a verdiği kimliğin öneki (`yd:t0`, `yd:t1`, ...): taşma `fz_story_positions`'tan okunur.
/// İki nokta üst üste başlık `id`'lerinde (yalnız harf, rakam, tire) çıkmaz; kullanıcı kimlikleriyle çakışmaz.
const TABLE_ID_PREFIX: &str = "yd:t";

/// Her `<tr>`'ye verilen kimliğin öneki: `yd:r{tablo}x{satır}`; satırın sayfadan uzun olup olmadığı buradan okunur.
const ROW_ID_PREFIX: &str = "yd:r";

/// Resmin içerik yüksekliğine oranla üst sınırı: sayfadan yüksek resim `li`/`blockquote`/`td` içinde her sayfada yeniden
/// başlayıp döngüye girmesin.
const IMAGE_MAX_HEIGHT: f32 = 0.8;

/// HTML'deki `src="img/N"` adlarını önceden doğrulanmış resim baytlarına eşleyen bellek arşivi.
/// `fz_story` dosya sistemine erişmez; arşivde olmayan ad hiçbir şey yüklemez.
#[derive(Default)]
pub struct StoryImages {
    entries: Vec<(String, Vec<u8>)>,
}

impl StoryImages {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, name: &str, bytes: Vec<u8>) {
        self.entries.push((name.to_owned(), bytes));
    }
}

#[derive(Debug)]
pub struct RenderStats {
    pub pages: u32,
    pub path: PathBuf,
    /// Sayfaya sığmayan tablo sayısı (çok sütunlu ya da sayfadan yüksek satırlı); Task 3 satır notuna çevirir.
    pub overflowed_tables: u32,
    /// Çizilmesi gereken harflerin bir kısmı PDF'te yok (`StorySpec::check`; Markdown'da hep `false`).
    pub incomplete: bool,
}

// Yalnız testlerde: sayfa döngüsüne kanca ve "dizgi ilerlemiyor" durumunu zorlama.
#[cfg(test)]
thread_local! {
    pub(super) static PAGE_HOOK: std::cell::RefCell<Option<Box<dyn FnMut(u32)>>> = const { std::cell::RefCell::new(None) };
    pub(super) static BEFORE_PUBLISH: std::cell::RefCell<Option<Box<dyn FnMut(&Path)>>> = const { std::cell::RefCell::new(None) };
    pub(super) static FORCE_STUCK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn internal(what: &str) -> CoreError {
    CoreError::Internal(what.into())
}

fn pdf_err(_: mupdf::Error) -> CoreError {
    internal("pdf operation failed")
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), CoreError> {
    if cancel.load(Relaxed) {
        Err(CoreError::Cancelled)
    } else {
        Ok(())
    }
}

/// Windows'un yazı tipi klasöründen yüklenen yüzler: (ailemiz, dosya, kalın, eğik). Yalnız var olan dosyalar eklenir (M6).
pub(crate) struct LoadedFont {
    pub(crate) family: &'static str,
    pub(crate) file: &'static str,
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) bytes: Vec<u8>,
}

/// Bir toplu işte bir kez yüklenen yazı tipleri (her dosyada ~10 MB yeniden okunmasın).
pub(crate) struct Fonts(Vec<LoadedFont>);

impl Fonts {
    pub(crate) fn load(dir: &Path) -> Self {
        Self(load_fonts(dir))
    }
}

pub(crate) fn windows_fonts_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts")
}

fn load_fonts(dir: &Path) -> Vec<LoadedFont> {
    let mut out = Vec::new();
    let add = |out: &mut Vec<LoadedFont>, family, file, bold, italic| {
        if let Ok(bytes) = std::fs::read(dir.join(file)) {
            out.push(LoadedFont { family, file, bold, italic, bytes });
        }
    };
    add(&mut out, "YdBody", "calibri.ttf", false, false);
    add(&mut out, "YdBody", "calibrib.ttf", true, false);
    add(&mut out, "YdBody", "calibrii.ttf", false, true);
    add(&mut out, "YdBody", "calibriz.ttf", true, true);
    // Calibri yoksa gövde Segoe UI olur; varsa Segoe UI yalnız eksik harflerin yedeğidir.
    let alt = if out.is_empty() { "YdBody" } else { "YdAlt" };
    add(&mut out, alt, "segoeui.ttf", false, false);
    add(&mut out, alt, "segoeuib.ttf", true, false);
    add(&mut out, alt, "segoeuii.ttf", false, true);
    add(&mut out, alt, "segoeuiz.ttf", true, true);
    add(&mut out, "YdSym", "seguisym.ttf", false, false);
    add(&mut out, "YdMono", "consola.ttf", false, false);
    add(&mut out, "YdMono", "consolab.ttf", true, false);
    out
}

fn build_css(fonts: &[LoadedFont]) -> String {
    let mut css = String::new();
    for f in fonts {
        css.push_str(&format!(
            "@font-face {{ font-family: {}; src: url(fonts/{}); font-weight: {}; font-style: {}; }}\n",
            f.family,
            f.file,
            if f.bold { "bold" } else { "normal" },
            if f.italic { "italic" } else { "normal" },
        ));
    }
    css.push_str(include_str!("style.css"));
    css
}

struct Heading {
    level: i32,
    text: String,
    page: u32,
    y: f32,
}

/// Başlık ve bağlantı konumları sayfa sayfa toplanır; yer imi ve bağlantılar düzen bitince yazılır (ileri `#id` bağlantıları için).
#[derive(Default)]
struct Collected {
    headings: Vec<Heading>,
    ids: HashMap<String, (u32, f32)>,
    /// Sayfa başına (href, satır dikdörtgeni).
    links: Vec<Vec<(String, Rect)>>,
    /// Sayfaya sığmayan tablolar: kimlik -> (yatayda taştı, dikeyde taştı).
    overflow: HashMap<String, (bool, bool)>,
}

impl Collected {
    fn page(&mut self, page: u32, content: Rect, positions: Vec<StoryPosition>) {
        self.links.push(Vec::new());
        for p in positions {
            if p.opens && p.heading > 0 {
                let text = p.text.as_deref().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
                // Sayfaya bölünen başlık iki sayfada da bildirilir; ikincisi sayfa başındaysa yeni sayılmaz.
                let continued = self
                    .headings
                    .last()
                    .is_some_and(|h| h.page + 1 == page && h.level == p.heading && h.text == text && p.rect.y0 <= content.y0 + 1.);
                if !text.is_empty() && !continued {
                    self.headings.push(Heading { level: p.heading, text, page, y: p.rect.y0 });
                }
            }
            if p.opens {
                if let Some(id) = p.id.as_deref() {
                    self.ids.entry(id.to_owned()).or_insert((page, p.rect.y0));
                    // Tablo yatayda taşar (tablo kutusunun sağ kenarı); satır dikeyde taşar (satır sayfadan uzun).
                    // Tablo kutusunun alt kenarına bakılmaz: sığmayıp sonraki sayfaya itilen satır onu şişirir.
                    if id.starts_with(TABLE_ID_PREFIX) && p.rect.x1 > content.x1 + 0.5 {
                        self.overflow.entry(id.to_owned()).or_default().0 = true;
                    } else if let Some(table) = id.strip_prefix(ROW_ID_PREFIX).and_then(|r| r.split('x').next()) {
                        if p.rect.y1 - p.rect.y0 > content.y1 - content.y0 + 0.5 {
                            self.overflow.entry(format!("{TABLE_ID_PREFIX}{table}")).or_default().1 = true;
                        }
                    }
                }
            }
            // Satır içi bağlantı her sözcük ve boşluk için ayrı bildirilir; aynı satırda bitişik olanlar tek dikdörtgen olur.
            // Araya bağlantı olmayan metin girerse (aralık açılır) aynı adres olsa da ayrı bağlantıdır.
            // Sıfır genişlikli konumlar (bağlantı içindeki çapalar) bağlantı olmaz.
            if p.opens && p.closes && p.heading == 0 && p.rect.x1 - p.rect.x0 > 0.01 {
                if let Some(href) = p.href.as_deref() {
                    let list = self.links.last_mut().expect("pushed above");
                    match list.last_mut() {
                        Some((last, rect)) if last == href && same_line(rect, &p.rect) && p.rect.x0 - rect.x1 <= 1. && p.rect.x1 >= rect.x0 => {
                            rect.x0 = rect.x0.min(p.rect.x0);
                            rect.x1 = rect.x1.max(p.rect.x1);
                            rect.y0 = rect.y0.min(p.rect.y0);
                            rect.y1 = rect.y1.max(p.rect.y1);
                        }
                        _ => list.push((href.to_owned(), p.rect)),
                    }
                }
            }
        }
    }
}

fn same_line(a: &Rect, b: &Rect) -> bool {
    let height = (a.y1 - a.y0).max(b.y1 - b.y0).max(1.);
    (a.y0 - b.y0).abs() < height * 0.5
}

fn hex_value(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

/// `%C5%9F` gibi yüzde kodlamasını çözer (pulldown-cmark ASCII dışı `#id`'leri böyle yazar). Bayt düzeyinde çalışır:
/// çok baytlı harfin ortasından dilimlemez, `%+5` gibi bozuk dizileri olduğu gibi bırakır.
pub(super) fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2])) {
                out.push(hi * 16 + lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn outline_tree(headings: &[Heading]) -> Vec<Outline> {
    fn close(stack: &mut Vec<(i32, Outline)>, roots: &mut Vec<Outline>) {
        let (_, done) = stack.pop().expect("non-empty");
        match stack.last_mut() {
            Some((_, parent)) => parent.down.push(done),
            None => roots.push(done),
        }
    }
    let mut roots = Vec::new();
    let mut stack: Vec<(i32, Outline)> = Vec::new();
    for h in headings {
        while stack.last().is_some_and(|(level, _)| *level >= h.level) {
            close(&mut stack, &mut roots);
        }
        let dest = LinkDestination {
            loc: Location { chapter: 0, page_in_chapter: h.page, page_number: h.page },
            kind: DestinationKind::FitH { top: Some(h.y) },
        };
        stack.push((h.level, Outline { title: h.text.clone(), uri: None, dest: Some(dest), down: Vec::new() }));
    }
    while !stack.is_empty() {
        close(&mut stack, &mut roots);
    }
    roots
}

/// Yazı tipi dosyası nesneleri (alt kümelemeye verilecek): bütün belge bizim, hepsi alt kümeye iner.
fn font_file_objects(doc: &PdfDocument) -> Result<Vec<i32>, mupdf::Error> {
    let mut files = Vec::new();
    for xref in 1..doc.xref_len()? as i32 {
        let Some(obj) = doc.xref_object(xref)? else { continue };
        if !obj.is_dict()? {
            continue;
        }
        for key in ["FontFile", "FontFile2", "FontFile3"] {
            if let Some(file) = obj.get_dict(key)? {
                files.push(file.as_indirect()?);
            }
        }
    }
    Ok(files)
}

fn draw_page_number(device: &mupdf::Device, font: &Font, setup: PageSetup, number: u32) -> Result<(), mupdf::Error> {
    const SIZE: f32 = 9.;
    let (width, height) = setup.page_size();
    let label = number.to_string();
    let mut advance = 0.;
    for c in label.chars() {
        advance += font.advance_glyph(font.encode_character(c as i32)?)? * SIZE;
    }
    let x = ((width - advance) / 2.).round();
    let y = (height - setup.margin_pt() / 2.).round();
    let mut text = Text::new()?;
    text.show_string(font, &Matrix::new(SIZE, 0., 0., -SIZE, x, y), &label)?;
    device.fill_text(&text, &Matrix::IDENTITY, &Colorspace::device_gray(), &[0.35], 1., ColorParams::default())
}

/// Sayfa geometrisi: Markdown'da `PageSetup`'tan, UDF'de belgeden gelir.
#[derive(Clone, Copy)]
pub(crate) struct Geometry {
    pub width: f32,
    pub height: f32,
    pub content: Rect,
    pub font_pt: f32,
}

impl From<PageSetup> for Geometry {
    fn from(setup: PageSetup) -> Self {
        let (width, height) = setup.page_size();
        let margin = setup.margin_pt();
        Self { width, height, content: Rect { x0: margin, y0: margin, x1: width - margin, y1: height - margin }, font_pt: setup.font_pt() }
    }
}

/// Sayfa çizildikten sonra üstüne çizilen şey (sayfa numarası, üst/alt bilgi): (aygıt, sayfa no, toplam).
/// Toplam yalnız `StorySpec::needs_total` ise ikinci turda bilinir; ilk turda 0'dır.
pub(crate) type Overlay<'a> = &'a mut dyn FnMut(&mupdf::Device, u32, u32) -> Result<(), mupdf::Error>;

/// `render_story`'nin girdileri: HTML, geometri, CSS, yazı tipleri ve PDF Info alanları.
pub(crate) struct StorySpec<'a> {
    pub html: &'a str,
    pub geometry: Geometry,
    pub css: String,
    pub fonts: &'a [LoadedFont],
    pub images: &'a StoryImages,
    pub title: &'a str,
    /// Başlık dışındaki Info alanları (`Subject`, `Keywords`).
    pub info: Vec<(&'static str, String)>,
    /// Üstüne çizilen şey toplam sayfa sayısını istiyorsa: dizgi bir kez daha, toplam bilinerek yapılır.
    pub needs_total: bool,
    /// Sayfadan uzun satırı olan tabloların HTML'deki sıra numaralarını alır; yeni gövde döner, `None` ise dizgi kalır.
    pub relayout: Option<Relayout<'a>>,
    /// Yayımlamadan önce (belge, sayfa sayısı): metin eksik mi.
    pub check: Option<Check<'a>>,
}

pub(crate) type Relayout<'a> = &'a mut dyn FnMut(&[usize]) -> Option<String>;
pub(crate) type Check<'a> = &'a mut dyn FnMut(&PdfDocument, u32) -> Result<bool, mupdf::Error>;

/// `relayout` turu üst sınırı: kötü niyetli belge dizgiyi sonsuza yineletmesin.
const MAX_RELAYOUTS: u32 = 8;

/// `<tag ...>` başlangıcının sonu (`>` dahil) ya da yoksa `None`; tırnak içindeki `>` sayılmaz.
fn tag_end(html: &str, start: usize) -> Option<usize> {
    let mut quote = None;
    for (i, b) in html.bytes().enumerate().skip(start) {
        match (quote, b) {
            (Some(q), _) if b == q => quote = None,
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'>') => return Some(i + 1),
            _ => {}
        }
    }
    None
}

/// Etiketin `name` özniteliğinin değeri (tırnaklı ya da tırnaksız). Öznitelikleri sırayla okur; tırnak içindeki
/// metin (`alt="a src=x"`) öznitelik adı sayılmaz.
fn attr_value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let b = tag.as_bytes();
    let mut i = 0;
    let skip_ws = |i: &mut usize| {
        while *i < b.len() && b[*i].is_ascii_whitespace() {
            *i += 1;
        }
    };
    while i < b.len() {
        skip_ws(&mut i);
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'>' | b'/') {
            i += 1;
        }
        let key = &tag[start..i];
        skip_ws(&mut i);
        if i < b.len() && b[i] == b'=' {
            i += 1;
            skip_ws(&mut i);
            let (v0, v1) = match b.get(i) {
                Some(&q @ (b'"' | b'\'')) => {
                    let v0 = i + 1;
                    i = tag[v0..].find(q as char).map_or(b.len(), |e| v0 + e);
                    let v1 = i;
                    i += 1;
                    (v0, v1)
                }
                _ => {
                    let v0 = i;
                    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                        i += 1;
                    }
                    (v0, i)
                }
            };
            if !key.is_empty() && key.eq_ignore_ascii_case(name) {
                return Some(&tag[v0..v1.min(b.len())]);
            }
        } else if i < b.len() && i == start {
            i += 1; // '/' ya da '>' gibi öznitelik olmayan karakter
        }
    }
    None
}

/// Resmin içeriğe sığan boyutu (pt): doğal boyut 96 dpi'dan, yükseklik ≤ %80 içerik, genişlik ≤ içerik.
fn fit_image(px: (f32, f32), content: (f32, f32)) -> (f32, f32) {
    let (w, h) = (px.0 * 0.75, px.1 * 0.75);
    let scale = (content.0 / w).min(content.1 * IMAGE_MAX_HEIGHT / h).min(1.);
    (w * scale, h * scale)
}

/// Resimlerin piksel boyutları (ad -> (genişlik, yükseklik)); çözülemeyen resim listede olmaz.
fn image_sizes(images: &StoryImages) -> HashMap<String, (f32, f32)> {
    images
        .entries
        .iter()
        .filter_map(|(name, bytes)| {
            let image = Image::from_bytes(bytes).ok()?;
            Some((name.clone(), (image.width() as f32, image.height() as f32)))
        })
        .collect()
}

/// HTML'e üç ekleme yapar: her `<table>`'a kimlik (`yd:tN`; `wrap` kümesindekilere `yd-wrap` sınıfı), her `<tr>`'ye kimlik ve arşivdeki her
/// `<img>`'e sığdırılmış açık boyut. Etiketin kendi `id`/`class`/`style` öznitelikleri varsa bizimkiler önce gelir ve kazanır.
fn prepare_html(html: &str, sizes: &HashMap<String, (f32, f32)>, content: (f32, f32), wrap: &HashSet<String>) -> String {
    let mut out = String::with_capacity(html.len() + 128);
    let (mut copied, mut search, mut tables, mut rows) = (0, 0, 0, 0);
    while let Some(found) = html[search..].find('<') {
        let lt = search + found;
        search = lt + 1;
        let name_len = html[search..].bytes().take_while(u8::is_ascii_alphabetic).count();
        let name = &html[search..search + name_len];
        let name_end = search + name_len;
        if !matches!(html.as_bytes().get(name_end), Some(b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>')) {
            continue;
        }
        if name.eq_ignore_ascii_case("tr") && tables > 0 {
            out.push_str(&html[copied..name_end]);
            out.push_str(&format!(" id=\"{ROW_ID_PREFIX}{}x{rows}\"", tables - 1));
            rows += 1;
            copied = name_end;
        } else if name.eq_ignore_ascii_case("table") {
            let id = format!("{TABLE_ID_PREFIX}{tables}");
            tables += 1;
            rows = 0;
            let class = if wrap.contains(&id) { " class=\"yd-wrap\"" } else { "" };
            out.push_str(&html[copied..name_end]);
            out.push_str(&format!(" id=\"{id}\"{class}"));
            copied = name_end;
        } else if name.eq_ignore_ascii_case("img") {
            let Some(end) = tag_end(html, name_end) else { continue };
            let Some(size) = attr_value(&html[name_end..end], "src").and_then(|src| sizes.get(src)) else { continue };
            let (w, h) = fit_image(*size, content);
            out.push_str(&html[copied..name_end]);
            out.push_str(&format!(" style=\"width:{w:.2}pt;height:{h:.2}pt\""));
            copied = name_end;
        }
    }
    out.push_str(&html[copied..]);
    out
}

/// Resimler (`img/N`) ve yazı tipleri (`fonts/dosya`) için bellek arşivi.
pub(crate) fn build_archive(images: &StoryImages, fonts: &[LoadedFont]) -> Result<TreeArchive, mupdf::Error> {
    let mut archive = TreeArchive::new()?;
    for (name, bytes) in &images.entries {
        archive.add(name, bytes)?;
    }
    for f in fonts {
        archive.add(&format!("fonts/{}", f.file), &f.bytes)?;
    }
    Ok(archive)
}

/// Bir yerleşim turunun sonucu: ham PDF (geçici dosya), toplanan konumlar ve sayfa sayısı.
struct Laid {
    raw: TempFile,
    collected: Collected,
    pages: u32,
}

/// HTML'i sayfalara dizip ham PDF'i `out` yanında geçici bir dosyaya yazar.
#[allow(clippy::too_many_arguments)]
fn layout_pass(
    html: &str,
    geometry: Geometry,
    css: &str,
    images: &StoryImages,
    fonts: &[LoadedFont],
    overlay: Overlay,
    total: u32,
    out: &Path,
    cancel: &AtomicBool,
) -> Result<Laid, CoreError> {
    let archive = build_archive(images, fonts).map_err(pdf_err)?;
    let mut story = Story::new(html, css, geometry.font_pt, archive).map_err(pdf_err)?;

    let media = Rect { x0: 0., y0: 0., x1: geometry.width, y1: geometry.height };
    let content = geometry.content;

    let (raw, file) = create_temp_file(out)?;
    drop(file);
    let raw_path = raw.path.to_str().ok_or_else(|| internal("non-UTF-8 path"))?;
    let mut writer = DocumentWriter::new(raw_path, "pdf", "").map_err(pdf_err)?;
    let mut collected = Collected::default();
    let mut pages = 0u32;
    let mut previous_key = story.restart_key();
    loop {
        check_cancel(cancel)?;
        let (more, _) = story.place(content).map_err(pdf_err)?;
        collected.page(pages, content, story.positions().map_err(pdf_err)?);
        let device = writer.begin_page(media).map_err(pdf_err)?;
        let drawn = story
            .draw(&device, &Matrix::IDENTITY)
            .and_then(|()| overlay(&device, pages + 1, total));
        if let Err(e) = drawn {
            writer.abandon_page(device);
            return Err(pdf_err(e));
        }
        writer.end_page(device).map_err(pdf_err)?;
        pages += 1;
        #[cfg(test)]
        PAGE_HOOK.with(|hook| hook.borrow_mut().as_mut().map(|hook| hook(pages)));
        if !more {
            break;
        }
        // Sonraki sayfa öncekiyle aynı yerden başlıyorsa dizgi ilerlemiyor: sonsuz döngü yerine hata.
        // Sayfa sonu için `page-break-before: left/right` KULLANMAYIN: boş sayfa eklerken aynı başlangıç anahtarı
        // yasal olarak tekrarlanır ve bu denetim yanlışlıkla hata verir.
        #[allow(unused_mut)]
        let mut key = story.restart_key();
        #[cfg(test)]
        if FORCE_STUCK.with(|stuck| stuck.get()) {
            key = [1, 1, 1];
        }
        if key == previous_key || pages >= MAX_PAGES {
            return Err(internal("content cannot be placed on a page"));
        }
        previous_key = key;
    }
    writer.close().map_err(pdf_err)?;
    Ok(Laid { raw, collected, pages })
}

/// HTML'i sayfalara dizip `out` yoluna PDF yazar (yer imleri, bağlantılar, `Title`, alt küme yazı tipleri dahil).
/// `out` zaten varsa `TargetExists`; iptalde hiçbir dosya kalmaz.
pub fn render_html(
    html: &str,
    setup: PageSetup,
    images: &StoryImages,
    out: &Path,
    title: &str,
    cancel: &AtomicBool,
) -> Result<RenderStats, CoreError> {
    render_html_in(html, setup, images, out, title, cancel, &windows_fonts_dir())
}

/// `render_html`'in yazı tipi klasörünü parametre alan hali (testler eksik yazı tipi durumunu böyle dener).
pub(crate) fn render_html_in(
    html: &str,
    setup: PageSetup,
    images: &StoryImages,
    out: &Path,
    title: &str,
    cancel: &AtomicBool,
    fonts_dir: &Path,
) -> Result<RenderStats, CoreError> {
    render_html_with(html, setup, images, out, title, cancel, &Fonts::load(fonts_dir), None)
}

/// Yazı tipleri dışarıdan verilir: toplu iş bir kez yükleyip her dosyada kullanır.
/// `stem` verilirse yayımlarken hedef bu arada başkasınca alınmışsa sıradaki boş ad denenir (gerçek yol `RenderStats`'ta).
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_html_with(
    html: &str,
    setup: PageSetup,
    images: &StoryImages,
    out: &Path,
    title: &str,
    cancel: &AtomicBool,
    fonts: &Fonts,
    stem: Option<&str>,
) -> Result<RenderStats, CoreError> {
    let fonts = &fonts.0;
    let number_font = match fonts.iter().find(|f| f.family == "YdBody" && !f.bold && !f.italic) {
        Some(f) => Font::from_bytes("YdBody", &f.bytes),
        None => Font::new("Helvetica"),
    }
    .map_err(pdf_err)?;
    let spec = StorySpec { html, geometry: setup.into(), css: build_css(fonts), fonts, images, title, info: Vec::new(), needs_total: false, relayout: None, check: None };
    render_story(spec, &mut |device, page, _| draw_page_number(device, &number_font, setup, page), out, cancel, stem)
}

/// Ortak boru hattı: yerleşim (geniş tablolar için yeniden), yer imleri, bağlantılar, alt kümeleme, yayımlama.
pub(crate) fn render_story(
    spec: StorySpec,
    overlay: Overlay,
    out: &Path,
    cancel: &AtomicBool,
    stem: Option<&str>,
) -> Result<RenderStats, CoreError> {
    let StorySpec { html, geometry, css, fonts, images, title, info, needs_total, mut relayout, check } = spec;
    check_cancel(cancel)?;
    if out.exists() {
        return Err(CoreError::TargetExists);
    }
    let content = geometry.content;
    let content_size = (content.x1 - content.x0, content.y1 - content.y0);
    let sizes = image_sizes(images);

    // Tablolar önce kendi doğal genişlikleriyle dizilir. Sayfadan taşan (yatayda) bir tablo varsa o tablolar için
    // sözcük kırmayı açıp bir kez daha dizilir; kısa sözcükler normal tablolarda hiç kırılmaz.
    let mut wrap: HashSet<String> = HashSet::new();
    let mut body = Cow::Borrowed(html);
    let mut rounds = 0;
    let laid = loop {
        let prepared = prepare_html(&body, &sizes, content_size, &wrap);
        let laid = layout_pass(&prepared, geometry, &css, images, fonts, &mut *overlay, 0, out, cancel)?;
        let wide: Vec<String> = laid.collected.overflow.iter().filter(|(id, (wide, _))| *wide && !wrap.contains(*id)).map(|(id, _)| id.clone()).collect();
        if !wide.is_empty() {
            wrap.extend(wide);
            continue;
        }
        if let Some(relayout) = relayout.as_mut().filter(|_| rounds < MAX_RELAYOUTS) {
            let tall: Vec<usize> = laid.collected.overflow.iter().filter(|(_, (_, tall))| *tall).filter_map(|(id, _)| id.strip_prefix(TABLE_ID_PREFIX)?.parse().ok()).collect();
            if let Some(new) = (!tall.is_empty()).then(|| relayout(&tall)).flatten() {
                // Tablo kimlikleri yeni HTML'de kayar.
                wrap.clear();
                body = Cow::Owned(new);
                rounds += 1;
                continue;
            }
        }
        break laid;
    };
    // Üst/alt bilgi toplam sayfa sayısını istiyorsa son düzen bir kez daha, toplam bilinerek çizilir.
    let laid = if needs_total {
        let prepared = prepare_html(&body, &sizes, content_size, &wrap);
        layout_pass(&prepared, geometry, &css, images, fonts, &mut *overlay, laid.pages, out, cancel)?
    } else {
        laid
    };
    let Laid { raw, collected, pages } = laid;
    let overflowed_tables = collected.overflow.len() as u32;

    check_cancel(cancel)?;
    let raw_path = raw.path.to_str().ok_or_else(|| internal("non-UTF-8 path"))?;
    let mut doc = PdfDocument::open(raw_path).map_err(pdf_err)?;
    set_title(&mut doc, title).map_err(pdf_err)?;
    for (key, value) in &info {
        set_info(&mut doc, key, value).map_err(pdf_err)?;
    }
    doc.set_outlines(&outline_tree(&collected.headings)).map_err(pdf_err)?;
    add_links(&mut doc, &collected).map_err(pdf_err)?;
    let files = font_file_objects(&doc).map_err(pdf_err)?;
    if !files.is_empty() {
        doc.subset_fonts(&[], &files).map_err(pdf_err)?;
    }
    // Denetim hata verirse belge yine yayımlanır, uyarı çıkmaz.
    let incomplete = check.and_then(|check| check(&doc, pages).ok()).unwrap_or(false);
    check_cancel(cancel)?;

    let (fin, file) = create_temp_file(out)?;
    drop(file);
    let mut options = PdfWriteOptions::default();
    options.set_garbage_level(2).set_compress(true).set_compress_fonts(true).set_incremental(false);
    doc.save_with_options(fin.path.to_str().ok_or_else(|| internal("non-UTF-8 path"))?, options).map_err(pdf_err)?;
    drop(doc);

    check_cancel(cancel)?;
    #[cfg(test)]
    BEFORE_PUBLISH.with(|hook| hook.borrow_mut().as_mut().map(|hook| hook(out)));
    let path = match (stem, out.parent()) {
        (Some(stem), Some(dir)) => publish(fin, out.to_path_buf(), dir, stem, "", ".pdf", cancel)?,
        _ => {
            let mut fin = fin;
            match crate::convert::rename_new(&fin.path, out, Some(cancel)) {
                Ok(moved) => {
                    if moved {
                        fin.disarm();
                    }
                    out.to_path_buf()
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(CoreError::TargetExists),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(CoreError::Cancelled),
                Err(e) => return Err(io_err(&e)),
            }
        }
    };
    Ok(RenderStats { pages, path, overflowed_tables, incomplete })
}

fn set_title(doc: &mut PdfDocument, title: &str) -> Result<(), mupdf::Error> {
    set_info(doc, "Title", title)
}

/// PDF Info sözlüğüne bir alan yazar (`Title`, `Subject`, `Keywords`); sözlük yoksa oluşturur.
fn set_info(doc: &mut PdfDocument, key: &str, value: &str) -> Result<(), mupdf::Error> {
    let value = PdfObject::new_string(value)?;
    match doc.trailer()?.get_dict("Info")? {
        Some(mut info) => info.dict_put(key, value),
        None => {
            let mut info = doc.new_dict()?;
            info.dict_put(key, value)?;
            let info = doc.add_object(&info)?;
            doc.trailer()?.dict_put("Info", info)
        }
    }
}

fn add_links(doc: &mut PdfDocument, collected: &Collected) -> Result<(), mupdf::Error> {
    for (index, list) in collected.links.iter().enumerate() {
        let links: Vec<PdfLink> = list
            .iter()
            .filter_map(|(href, rect)| {
                let action = if let Some(id) = href.strip_prefix('#') {
                    let (page, y) = *collected.ids.get(&percent_decode(id))?;
                    PdfAction::GoTo(PdfDestination::Page { page, kind: DestinationKind::FitH { top: Some(y) } })
                } else if ["http://", "https://", "mailto:"].iter().any(|p| href.to_ascii_lowercase().starts_with(p)) {
                    PdfAction::Uri(href.clone())
                } else {
                    return None;
                };
                Some(PdfLink { bounds: *rect, action: LinkAction::Action(action) })
            })
            .collect();
        if links.is_empty() {
            continue;
        }
        let mut page = doc.load_pdf_page(index as i32)?;
        page.add_links(doc, &links)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attr_value_ignores_quoted_text() {
        assert_eq!(attr_value(" alt=\"a src=x\" src=\"img/0\">", "src"), Some("img/0"));
        assert_eq!(attr_value(" src='img/1' alt=x>", "src"), Some("img/1"));
        assert_eq!(attr_value(" data-src=\"x\" SRC=img/2 />", "src"), Some("img/2"));
        assert_eq!(attr_value(" alt=\"src=img/3\">", "src"), None);
    }

    #[test]
    fn percent_decode_is_byte_safe() {
        assert_eq!(percent_decode("%"), "%");
        assert_eq!(percent_decode("%a"), "%a");
        assert_eq!(percent_decode("%aş"), "%aş");
        assert_eq!(percent_decode("%+5"), "%+5");
        assert_eq!(percent_decode("%C5%9F"), "ş");
        assert_eq!(percent_decode("a%2"), "a%2");
        assert_eq!(percent_decode("%41%"), "A%");
    }
}
