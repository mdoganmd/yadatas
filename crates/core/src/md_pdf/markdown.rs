//! Markdown → güvenli HTML. Ham HTML her zaman kaçırılır; yalnız `img/N` resimleri ve izinli bağlantılar etkin etiket olur.
use super::md_io::MdEncoding;
use super::screen::{cache_mime, cache_put, link_allowed_screen, sniff_mime, MdHeading, MdImage};
use super::paths::{checked_dir, decide, drive_is_remote, resolve_in, Decision, ImageRef, RealFs};
use super::story::StoryImages;
#[cfg(test)]
use super::story::windows_fonts_dir;
use crate::convert::{read_image_input, probe_image};
use crate::image_tools::{jpeg_passthrough_safe, MAX_PIXELS};
use crate::produce::io_err;
use crate::CoreError;
use mupdf::{Font, Image};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

// Yalnız testlerde: bir resmin baytları okunduktan sonra çağrılır (iptal denemesi).
#[cfg(test)]
thread_local! {
    pub(super) static IMAGE_HOOK: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
}

/// Yayıcının hedefi: PDF dizgisi (Story) ya da uygulama içi okuma görünümü (Screen).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Story,
    Screen,
}

const MAX_MD_BYTES: u64 = 50 * 1024 * 1024;
/// Bir belgedeki bütün resimlerin bellekte tutulan toplam bayt sınırı.
const IMAGE_BUDGET: u64 = 200 * 1024 * 1024;

pub(crate) struct MdSource {
    pub text: String,
    pub decoded_1254: bool,
    pub encoding: MdEncoding,
}

/// Windows-1254'ün 0x80–0x9F aralığı (tanımsız kodlar U+FFFD); 0xA0–0xFF Latin-1'dir, altı Türkçe harf hariç.
const CP1254_HIGH: [char; 32] = [
    '€', '\u{FFFD}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{FFFD}', '\u{FFFD}', '\u{FFFD}', '\u{FFFD}', '‘', '’', '“',
    '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{FFFD}', '\u{FFFD}', 'Ÿ',
];

fn decode_1254(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            0..=0x7f => b as char,
            0x80..=0x9f => CP1254_HIGH[(b - 0x80) as usize],
            0xd0 => 'Ğ',
            0xdd => 'İ',
            0xde => 'Ş',
            0xf0 => 'ğ',
            0xfd => 'ı',
            0xfe => 'ş',
            _ => b as char,
        })
        .collect()
}

fn decode_utf16(bytes: &[u8], big: bool) -> String {
    let units = bytes.as_chunks::<2>().0.iter().map(|&p| if big { u16::from_be_bytes(p) } else { u16::from_le_bytes(p) });
    char::decode_utf16(units).map(|r| r.unwrap_or('\u{FFFD}')).collect()
}

fn decode_md(bytes: &[u8]) -> Result<MdSource, CoreError> {
    let done = |text: String, encoding| Ok(MdSource { text, decoded_1254: encoding == MdEncoding::Win1254, encoding });
    if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
        return done(decode_utf16(rest, false), MdEncoding::Utf16Le);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
        return done(decode_utf16(rest, true), MdEncoding::Utf16Be);
    }
    // BOM'suz UTF-16 1254 gibi okunursa çöp çıkar: sıfır baytı çoksa dosya okunamadı sayılır.
    if bytes.iter().filter(|&&b| b == 0).count() * 4 > bytes.len() {
        return Err(CoreError::Corrupt);
    }
    let (body, bom) = match bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        Some(rest) => (rest, true),
        None => (bytes, false),
    };
    match std::str::from_utf8(body) {
        Ok(s) => done(s.to_owned(), if bom { MdEncoding::Utf8Bom } else { MdEncoding::Utf8 }),
        Err(_) => done(decode_1254(body), MdEncoding::Win1254),
    }
}

pub(crate) fn read_markdown(path: &Path) -> Result<MdSource, CoreError> {
    let file = fs::File::open(path).map_err(|e| io_err(&e))?;
    let meta = file.metadata().map_err(|e| io_err(&e))?;
    if meta.len() > MAX_MD_BYTES {
        return Err(CoreError::FileTooLarge);
    }
    // Dosya okurken büyürse de sınırı aşma.
    let mut bytes = Vec::new();
    file.take(MAX_MD_BYTES + 1).read_to_end(&mut bytes).map_err(|e| io_err(&e))?;
    if bytes.len() as u64 > MAX_MD_BYTES {
        return Err(CoreError::FileTooLarge);
    }
    decode_md(&bytes)
}

pub(crate) struct HtmlDoc {
    pub html: String,
    pub title: Option<String>,
    pub images: Vec<PathBuf>,
    /// `images` ile aynı sırada, doğrulanmış resim baytları.
    pub image_bytes: Vec<Vec<u8>>,
    pub failed_images: u32,
    pub web_images: u32,
    /// Görünür hiçbir içerik yok (boşluk, BOM, yorum); `html` bu durumda boştur.
    pub blank: bool,
    /// Başlıklar her iki kipte toplanır; `screen_images` yalnız ekran kipinde dolar.
    pub headings: Vec<MdHeading>,
    pub screen_images: Vec<MdImage>,
}

impl HtmlDoc {
    /// `img/N` adlarıyla bellek arşivi; baytlar taşınır.
    pub(crate) fn story_images(&mut self) -> StoryImages {
        let mut archive = StoryImages::new();
        for (i, bytes) in std::mem::take(&mut self.image_bytes).into_iter().enumerate() {
            archive.add(&format!("img/{i}"), bytes);
        }
        archive
    }
}

/// BMP başlığında sıkıştırma BI_JPEG (4) ya da BI_PNG (5) mi?
fn bmp_embeds_codec(bytes: &[u8]) -> bool {
    let bitmap = if bytes.starts_with(b"BA") { bytes.get(14..) } else { Some(bytes) };
    let Some(dib) = bitmap.filter(|b| b.starts_with(b"BM")).and_then(|b| b.get(14..)) else { return false };
    let size = dib.get(..4).map_or(0, |v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]));
    size >= 40 && dib.get(16..20).is_some_and(|v| matches!(u32::from_le_bytes([v[0], v[1], v[2], v[3]]), 4 | 5))
}

fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

/// GitHub kuralı; `İ` ve `I` ikisi de `i` olur (birleşik nokta üretilmez).
fn heading_slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            'İ' | 'I' => out.push('i'),
            c if c.is_alphanumeric() => out.extend(c.to_lowercase()),
            // Birleşik işaretler (NFD harfler) GitHub'da korunur.
            c if matches!(c as u32, 0x300..=0x36f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0x3099..=0x309a | 0xfe20..=0xfe2f) => out.push(c),
            '-' | '_' => out.push(c),
            c if c.is_whitespace() => out.push('-'),
            _ => {}
        }
    }
    out
}

pub(super) fn link_allowed(dest: &str) -> bool {
    let l = dest.trim_start().to_ascii_lowercase();
    l.starts_with("http://") || l.starts_with("https://") || l.starts_with("mailto:") || l.starts_with('#')
}

/// Onay kutusu glifleri Segoe UI Symbol'de var mı (Task 1 `.sym` sınıfı bu yazı tipini yükler)?
fn symbols_available(fonts_dir: &Path) -> bool {
    let Ok(bytes) = fs::read(fonts_dir.join("seguisym.ttf")) else { return false };
    let Ok(font) = Font::from_bytes("sym", &bytes) else { return false };
    [0x2610, 0x2611].iter().all(|&c| font.encode_character(c).is_ok_and(|g| g != 0))
}

struct Emitter<'a> {
    out: String,
    doc: HtmlDoc,
    fonts_dir: &'a Path,
    remote: &'a dyn Fn(char) -> bool,
    id_counts: HashMap<String, u32>,
    ids: HashSet<String>,
    /// (`<hN` sonrası ekleme konumu, düz metin)
    heading: Option<(usize, String)>,
    /// (adres, açıklama)
    image: Option<(String, String)>,
    /// Çözülmüş tam yol -> `images` sırası (dizin büyük/küçük harfe duyarlı olabilir; anahtar birebir).
    image_index: HashMap<String, usize>,
    /// Açıklama içindeki iç içe resim sayısı (dıştaki korunur).
    image_depth: u32,
    /// `md_dir` bir kez denetlenir; `None` ise göreli resimler engelli.
    base: Option<PathBuf>,
    bytes_used: u64,
    budget: u64,
    links: Vec<bool>,
    in_comment: bool,
    html_block: Option<usize>,
    in_head: bool,
    /// Açık tablonun sütun hizaları ve sıradaki hücrenin sütunu.
    aligns: Vec<Alignment>,
    col: usize,
    symbols: Option<bool>,
    cancel: &'a AtomicBool,
    mode: Mode,
    /// Ekran kipinde yerel resim çözülebilir mi (adsız belgede `md_dir` yok)?
    has_dir: bool,
    /// Bir blok, resim, çizgi ya da boşluk dışı metin üretildi mi?
    content: bool,
}

impl Emitter<'_> {
    fn text(&mut self, s: &str) {
        if let Some((_, alt)) = self.image.as_mut() {
            alt.push_str(s);
            return;
        }
        self.content |= !s.trim().is_empty();
        if let Some((_, plain)) = self.heading.as_mut() {
            plain.push_str(s);
        }
        escape(s, &mut self.out);
    }

    /// Ham HTML metin olarak yazılır; `<!-- … -->` (çok satırlı olsa da) atlanır.
    fn raw_html(&mut self, s: &str, block: bool) {
        let mut seg = String::new();
        let mut rest = s;
        loop {
            if self.in_comment {
                let Some(i) = rest.find("-->") else { break };
                rest = &rest[i + 3..];
                self.in_comment = false;
            } else if let Some(i) = rest.find("<!--") {
                escape(&rest[..i], &mut seg);
                rest = &rest[i + 4..];
                self.in_comment = true;
            } else {
                escape(rest, &mut seg);
                break;
            }
        }
        self.content |= !seg.trim().is_empty();
        if block && seg.ends_with('\n') {
            seg.pop();
            seg.push_str("<br>\n");
        }
        self.out.push_str(&seg);
    }

    fn finish_heading(&mut self, level: HeadingLevel) {
        let Some((pos, plain)) = self.heading.take() else { return };
        let base = heading_slug(&plain);
        let mut id = String::new();
        if !base.is_empty() {
            id = base.clone();
            let mut n = self.id_counts.get(&base).copied().unwrap_or(0);
            while self.ids.contains(&id) {
                n += 1;
                id = format!("{base}-{n}");
            }
            self.id_counts.insert(base, n);
            self.ids.insert(id.clone());
            self.out.insert_str(pos, &format!(" id=\"{id}\""));
        }
        self.doc.headings.push(MdHeading { level: level as u8, text: plain.trim().to_owned(), id });
        if level == HeadingLevel::H1 && self.doc.title.is_none() {
            let t = plain.trim();
            if !t.is_empty() {
                self.doc.title = Some(t.to_owned());
            }
        }
        self.out.push_str(&format!("</h{}>\n", level as u8));
    }

    /// Yerel resmi doğrular ve baytlarını okur; olmazsa `None` (eklenemedi).
    fn load_image(&mut self, src: &str) -> Option<usize> {
        if !self.has_dir || self.cancel.load(Relaxed) {
            return None;
        }
        let ImageRef::Local(path) = resolve_in(self.base.as_deref(), src, self.remote) else { return None };
        let key = path.to_string_lossy().into_owned();
        if let Some(&i) = self.image_index.get(&key) {
            return Some(i);
        }
        // Dosya boyutu bütçeye sığmıyorsa hiç okunmaz (probe TIFF'in tamamını okurdu).
        let len = fs::metadata(&path).ok()?.len();
        if self.bytes_used.saturating_add(len) > self.budget {
            return None;
        }
        // Önce başlıktan boyut/tür (WebP burada düşer), sonra baytlar; 100 MP üstü okunmadan elenir.
        let info = probe_image(&path).ok()?;
        if u64::from(info.width) * u64::from(info.height.unwrap_or(1)) > MAX_PIXELS {
            return None;
        }
        // Belge başına toplam bayt bütçesi: aşan resim açıklama metni olur.
        if self.bytes_used.saturating_add(info.bytes) > self.budget {
            return None;
        }
        let (bytes, _, _) = read_image_input(&path).ok()?;
        #[cfg(test)]
        IMAGE_HOOK.with(|hook| hook.borrow_mut().as_mut().map(|hook| hook()));
        if self.cancel.load(Relaxed) {
            return None;
        }
        // Dosya probe ile okuma arasında büyümüş olabilir: gerçek uzunluk yeniden denetlenir.
        if self.bytes_used.saturating_add(bytes.len() as u64) > self.budget {
            return None;
        }
        // BMP içine gömülü PNG/JPEG (BI_JPEG, BI_PNG) dış başlıktaki boyutla yanıltır: çözmeden reddet.
        if bmp_embeds_codec(&bytes) {
            return None;
        }
        // JPEG: PDF'e yazılan akışla aynı sıkı doğrulama (kesik/uyarılı/aritmetik akış reddedilir).
        if bytes.starts_with(&[0xff, 0xd8]) && !jpeg_passthrough_safe(&bytes) {
            return None;
        }
        let decoded = Image::from_bytes(&bytes).ok()?;
        if self.cancel.load(Relaxed) {
            return None;
        }
        if u64::from(decoded.width()) * u64::from(decoded.height()) > MAX_PIXELS {
            return None;
        }
        // Bozuk gövde yalnız başlık okuyan `from_bytes`'ı geçer ama çizimde bütün PDF'i düşürür: şimdi tam çöz.
        decoded.to_pixmap().ok()?;
        self.bytes_used += bytes.len() as u64;
        let i = self.doc.images.len();
        self.doc.images.push(path.clone());
        self.doc.image_bytes.push(bytes);
        self.image_index.insert(key, i);
        Some(i)
    }

    /// Ekran kipi: yerel resim doğrulanır, baytlar çekirdek önbelleğine gider (yalnız `img/N` adı HTML'e girer).
    fn load_screen_image(&mut self, src: &str) -> Option<usize> {
        if !self.has_dir || self.cancel.load(Relaxed) {
            return None;
        }
        let ImageRef::Local(path) = resolve_in(self.base.as_deref(), src, self.remote) else { return None };
        let pkey = path.to_string_lossy().into_owned();
        if let Some(&i) = self.image_index.get(&pkey) {
            return Some(i);
        }
        let meta = fs::metadata(&path).ok()?;
        if self.bytes_used.saturating_add(meta.len()) > self.budget {
            return None;
        }
        let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
        let key = format!("{pkey}|{}|{mtime}", meta.len());
        let mime = match cache_mime(&key) {
            Some(m) => m,
            None => {
                let mut file = fs::File::open(&path).ok()?;
                let mut head = [0u8; 64];
                let n = file.read(&mut head).ok()?;
                let mime = sniff_mime(&head[..n])?;
                let mut bytes = head[..n].to_vec();
                // Okurken büyümüş olabilir: sınır dahil okunur.
                file.take(self.budget.saturating_sub(self.bytes_used) + 1).read_to_end(&mut bytes).ok()?;
                if self.bytes_used.saturating_add(bytes.len() as u64) > self.budget {
                    return None;
                }
                cache_put(&key, bytes, mime);
                mime
            }
        };
        self.bytes_used += meta.len();
        let i = self.doc.screen_images.len();
        self.doc.screen_images.push(MdImage { name: format!("img/{i}"), key, mime });
        self.doc.images.push(path);
        self.image_index.insert(pkey, i);
        Some(i)
    }

    fn finish_image(&mut self, dest: &str, alt: &str) {
        let mut alt_html = String::new();
        escape(alt, &mut alt_html);
        if let Some((_, plain)) = self.heading.as_mut() {
            plain.push_str(alt);
        }
        if self.mode == Mode::Screen {
            let note = |kind: &str| format!("<span class=\"md-imgnote\" data-kind=\"{kind}\">{alt_html}</span>");
            if decide(dest) == Decision::Web {
                self.doc.web_images += 1;
                self.out.push_str(&note("web"));
            } else if let Some(i) = self.load_screen_image(dest) {
                self.out.push_str(&format!("<img src=\"img/{i}\" alt=\"{alt_html}\">"));
            } else {
                self.doc.failed_images += 1;
                self.out.push_str(&note("failed"));
            }
            return;
        }
        if decide(dest) == Decision::Web {
            self.doc.web_images += 1;
            self.out.push_str(&alt_html);
            if !alt.is_empty() {
                self.out.push(' ');
            }
            let mut url = String::new();
            escape(dest.trim(), &mut url);
            self.out.push_str(&format!("<a href=\"{url}\">{url}</a>"));
        } else {
            match self.load_image(dest) {
                Some(i) => self.out.push_str(&format!("<img src=\"img/{i}\" alt=\"{alt_html}\">")),
                None => {
                    self.doc.failed_images += 1;
                    self.out.push_str(&alt_html);
                }
            }
        }
    }

    fn start(&mut self, tag: Tag) {
        // Açıklamanın içinde yalnız metin birikir; işaretleme etiketleri yazılmaz, iç resim dıştakini bozmaz.
        if self.image.is_some() {
            if matches!(tag, Tag::Image { .. }) {
                self.image_depth += 1;
            }
            return;
        }
        // Boş liste maddesi, tablo, alıntı ya da resim de çizim üretir; yalnız paragraf ve HTML bloğu metne bağlıdır.
        self.content |= !matches!(tag, Tag::Paragraph | Tag::HtmlBlock);
        match tag {
            Tag::Paragraph => self.out.push_str("<p>"),
            Tag::Heading { level, .. } => {
                self.out.push_str(&format!("<h{}", level as u8));
                self.heading = Some((self.out.len(), String::new()));
                self.out.push('>');
            }
            Tag::BlockQuote(_) => self.out.push_str("<blockquote>"),
            Tag::CodeBlock(kind) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) if self.mode == Mode::Screen => info.split_whitespace().next().map(str::to_owned),
                    _ => None,
                };
                match lang.filter(|l| l.chars().all(|c| c.is_alphanumeric() || "-_+#.".contains(c))) {
                    Some(l) => self.out.push_str(&format!("<pre><code class=\"language-{l}\">")),
                    None => self.out.push_str("<pre><code>"),
                }
            }
            Tag::HtmlBlock => {
                self.html_block = Some(self.out.len());
                self.out.push_str("<p>");
            }
            Tag::List(None) => self.out.push_str("<ul>"),
            Tag::List(Some(1)) => self.out.push_str("<ol>"),
            Tag::List(Some(n)) => self.out.push_str(&format!("<ol start=\"{n}\">")),
            Tag::Item => self.out.push_str("<li>"),
            Tag::Table(aligns) => {
                self.aligns = aligns;
                self.out.push_str("<table>");
            }
            Tag::TableHead => {
                self.in_head = true;
                self.col = 0;
                self.out.push_str("<thead><tr>");
            }
            Tag::TableRow => {
                self.col = 0;
                self.out.push_str("<tr>");
            }
            Tag::TableCell => {
                let sep = if self.mode == Mode::Screen { "" } else { " " };
                let style = match self.aligns.get(self.col) {
                    Some(Alignment::Right) => format!(" style=\"text-align:{sep}right\""),
                    Some(Alignment::Center) => format!(" style=\"text-align:{sep}center\""),
                    _ => String::new(),
                };
                self.col += 1;
                self.out.push_str(if self.in_head { "<th" } else { "<td" });
                self.out.push_str(&style);
                self.out.push('>');
            }
            Tag::Emphasis => self.out.push_str("<em>"),
            Tag::Strong => self.out.push_str("<strong>"),
            Tag::Strikethrough => self.out.push_str("<del>"),
            Tag::Link { link_type, dest_url, .. } => {
                let dest = if link_type == LinkType::Email { format!("mailto:{dest_url}") } else { dest_url.to_string() };
                let ok = if self.mode == Mode::Screen { link_allowed_screen(&dest) } else { link_allowed(&dest) };
                if ok {
                    let mut href = String::new();
                    escape(dest.trim(), &mut href);
                    self.out.push_str(&format!("<a href=\"{href}\">"));
                }
                self.links.push(ok);
            }
            Tag::Image { dest_url, .. } => self.image = Some((dest_url.to_string(), String::new())),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        if self.image.is_some() {
            if matches!(tag, TagEnd::Image) {
                if self.image_depth > 0 {
                    self.image_depth -= 1;
                } else if let Some((dest, alt)) = self.image.take() {
                    self.finish_image(&dest, &alt);
                }
            }
            return;
        }
        match tag {
            TagEnd::Paragraph => self.out.push_str("</p>\n"),
            TagEnd::Heading(level) => self.finish_heading(level),
            TagEnd::BlockQuote(_) => self.out.push_str("</blockquote>\n"),
            TagEnd::CodeBlock => self.out.push_str("</code></pre>\n"),
            TagEnd::HtmlBlock => {
                self.in_comment = false;
                if let Some(pos) = self.html_block.take() {
                    if self.out.len() == pos + 3 {
                        self.out.truncate(pos);
                    } else {
                        self.out.push_str("</p>\n");
                    }
                }
            }
            TagEnd::List(ordered) => self.out.push_str(if ordered { "</ol>\n" } else { "</ul>\n" }),
            TagEnd::Item => self.out.push_str("</li>\n"),
            TagEnd::Table => self.out.push_str("</table>\n"),
            TagEnd::TableHead => {
                self.in_head = false;
                self.out.push_str("</tr></thead>\n");
            }
            TagEnd::TableRow => self.out.push_str("</tr>\n"),
            TagEnd::TableCell => self.out.push_str(if self.in_head { "</th>" } else { "</td>" }),
            TagEnd::Emphasis => self.out.push_str("</em>"),
            TagEnd::Strong => self.out.push_str("</strong>"),
            TagEnd::Strikethrough => self.out.push_str("</del>"),
            TagEnd::Link => {
                let open = self.links.pop() == Some(true);
                if open {
                    self.out.push_str("</a>");
                }
            }
            _ => {}
        }
    }

    fn event(&mut self, ev: Event) {
        match ev {
            Event::Start(t) => self.start(t),
            Event::End(t) => self.end(t),
            Event::Text(s) => self.text(&s),
            Event::Code(s) => {
                if self.image.is_some() {
                    self.text(&s);
                } else {
                    self.out.push_str("<code>");
                    self.text(&s);
                    self.out.push_str("</code>");
                }
            }
            Event::Html(s) | Event::InlineHtml(s) if self.image.is_some() => self.text(&s),
            Event::Html(s) => self.raw_html(&s, true),
            Event::InlineHtml(s) => {
                self.raw_html(&s, false);
                // Satır içi HTML tek olaydır; açık kalmış `<!--` sonraki metni yutmasın.
                self.in_comment = false;
            }
            Event::SoftBreak => {
                if self.image.is_some() {
                    self.text(" ");
                } else {
                    self.out.push('\n');
                }
            }
            Event::HardBreak if self.image.is_some() => self.text(" "),
            Event::HardBreak => self.out.push_str("<br>\n"),
            Event::Rule => {
                self.content = true;
                self.out.push_str("<hr>\n");
            }
            Event::TaskListMarker(done) => {
                self.content = true;
                if self.mode == Mode::Screen {
                    self.out.push_str(if done { "<input type=\"checkbox\" checked disabled> " } else { "<input type=\"checkbox\" disabled> " });
                    return;
                }
                let (fonts_dir, symbols) = (self.fonts_dir, &mut self.symbols);
                if *symbols.get_or_insert_with(|| symbols_available(fonts_dir)) {
                    self.out.push_str(if done { "<span class=\"sym\">☑</span> " } else { "<span class=\"sym\">☐</span> " });
                } else {
                    self.out.push_str(if done { "[x] " } else { "[ ] " });
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
pub(crate) fn markdown_to_html(md: &str, md_dir: &Path) -> HtmlDoc {
    markdown_to_html_in(md, md_dir, &windows_fonts_dir(), &drive_is_remote)
}

/// Yazı tipi klasörü ve ağ sürücüsü sorgusu testte enjekte edilir.
#[cfg(test)]
pub(crate) fn markdown_to_html_in(md: &str, md_dir: &Path, fonts_dir: &Path, remote: &dyn Fn(char) -> bool) -> HtmlDoc {
    markdown_to_html_with(md, md_dir, fonts_dir, remote, IMAGE_BUDGET)
}

/// Bütçe testte küçültülür.
#[cfg(test)]
pub(crate) fn markdown_to_html_with(md: &str, md_dir: &Path, fonts_dir: &Path, remote: &dyn Fn(char) -> bool, budget: u64) -> HtmlDoc {
    markdown_to_html_ctl(md, Some(md_dir), fonts_dir, remote, budget, &AtomicBool::new(false), &mut None, Mode::Story).expect("iptal yok")
}

/// Toplu iş girişi: iptal bayrağı resim işleri arasında denetlenir; onay kutusu glif sınaması iş boyunca `symbols`'te önbelleklenir.
pub(crate) fn markdown_to_html_cancellable(md: &str, md_dir: &Path, fonts_dir: &Path, cancel: &AtomicBool, symbols: &mut Option<bool>) -> Result<HtmlDoc, CoreError> {
    markdown_to_html_ctl(md, Some(md_dir), fonts_dir, &drive_is_remote, IMAGE_BUDGET, cancel, symbols, Mode::Story)
}

/// PDF kipi, `md_dir` isteğe bağlı (adsız belge).
pub(crate) fn markdown_to_html_text(md: &str, md_dir: Option<&Path>, fonts_dir: &Path, cancel: &AtomicBool) -> Result<HtmlDoc, CoreError> {
    markdown_to_html_ctl(md, md_dir, fonts_dir, &drive_is_remote, IMAGE_BUDGET, cancel, &mut None, Mode::Story)
}

/// Okuma görünümü girişi (`md_dir` yoksa yerel resim/göreli bağlantı çözülmez).
pub(crate) fn markdown_to_html_screen(md: &str, md_dir: Option<&Path>) -> Result<HtmlDoc, CoreError> {
    markdown_to_html_ctl(md, md_dir, Path::new(""), &drive_is_remote, IMAGE_BUDGET, &AtomicBool::new(false), &mut None, Mode::Screen)
}

#[allow(clippy::too_many_arguments)]
fn markdown_to_html_ctl(
    md: &str,
    md_dir: Option<&Path>,
    fonts_dir: &Path,
    remote: &dyn Fn(char) -> bool,
    budget: u64,
    cancel: &AtomicBool,
    symbols: &mut Option<bool>,
    mode: Mode,
) -> Result<HtmlDoc, CoreError> {
    debug_assert!(md_dir.is_none_or(Path::is_absolute), "md_dir mutlak olmalı");
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut e = Emitter {
        out: String::new(),
        doc: HtmlDoc { html: String::new(), title: None, images: Vec::new(), image_bytes: Vec::new(), failed_images: 0, web_images: 0, blank: true, headings: Vec::new(), screen_images: Vec::new() },
        fonts_dir,
        remote,
        id_counts: HashMap::new(),
        ids: HashSet::new(),
        heading: None,
        image: None,
        image_index: HashMap::new(),
        image_depth: 0,
        base: md_dir.and_then(|d| checked_dir(&RealFs, d, remote)),
        bytes_used: 0,
        budget,
        links: Vec::new(),
        in_comment: false,
        html_block: None,
        in_head: false,
        aligns: Vec::new(),
        col: 0,
        symbols: *symbols,
        cancel,
        mode,
        has_dir: md_dir.is_some(),
        content: false,
    };
    for ev in Parser::new_ext(md, options) {
        if cancel.load(Relaxed) {
            return Err(CoreError::Cancelled);
        }
        e.event(ev);
    }
    if cancel.load(Relaxed) {
        return Err(CoreError::Cancelled);
    }
    *symbols = e.symbols;
    e.doc.blank = !e.content;
    // Boş kaynakta yorum artıkları (`<br>`) çok sayfa üretmesin: HTML tamamen boş verilir.
    e.doc.html = if e.doc.blank { String::new() } else { e.out };
    Ok(e.doc)
}
