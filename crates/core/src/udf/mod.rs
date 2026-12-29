//! UYAP UDF belgeleri: ZIP arşivi içindeki `content.xml` okunur ve ayrıştırılır.
//! Belgeye hiç yazılmaz. İmza (`sign.sgn`) burada yalnız bayt olarak okunur; imzacı bilgisi `sign` modülünde çözülür.

pub mod batch;
mod html;
mod parse;
mod render;
pub mod sign;
mod stamp;
#[cfg(test)]
mod render_tests;
#[cfg(test)]
mod parse_tests;

use crate::error::CoreError;
use std::collections::HashMap;
use std::path::Path;

pub use batch::{convert_udf, UdfFileOutcome, UdfProgress, UdfResult};
pub use render::{render_udf, UdfMeta};

#[derive(Clone, Debug)]
pub struct UdfPackage {
    pub content: UdfContent,
    pub sign: Option<Vec<u8>>,
    pub verify_code: Option<String>,
}

#[derive(Clone, Debug)]
pub struct UdfContent {
    /// UDF'nin `startOffset`/`length` değerleri Java `String` indeksidir: UTF-16 birimi sayar.
    pub text: Vec<u16>,
    pub page: PageFormat,
    pub styles: HashMap<String, Style>,
    pub body: Vec<Block>,
    pub header: Option<HeaderFooter>,
    pub footer: Option<HeaderFooter>,
    /// UYAP satırındaki kod; tek satır, 1–128 karakter.
    pub web_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageFormat {
    pub width_pt: f32,
    pub height_pt: f32,
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
    pub header_offset: f32,
    pub footer_offset: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub family: Option<String>,
    pub size: Option<f32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Debug)]
pub enum Block {
    Paragraph(Paragraph),
    Table(Table),
    Image(ImageBlock),
}

#[derive(Clone, Debug, Default)]
pub struct Paragraph {
    pub align: Align,
    pub left_indent: f32,
    pub right_indent: f32,
    pub first_line: f32,
    pub hanging: f32,
    pub line_spacing: f32,
    pub space_above: f32,
    pub space_below: f32,
    /// (konum, hizalama); konuma göre sıralı.
    pub tab_stops: Vec<(f32, Align)>,
    /// Liste numarası ya da madde imi; metnin içinde yoktur.
    pub marker: Option<String>,
    pub runs: Vec<Run>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunKind {
    Text,
    Tab,
    Space,
    Field,
}

#[derive(Clone, Debug)]
pub struct Run {
    pub kind: RunKind,
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub size: Option<f32>,
    pub family: Option<String>,
    pub color: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct Table {
    pub rows: Vec<Row>,
    pub border: bool,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub cells: Vec<Vec<Block>>,
    /// Sütun oranları; boşsa sütunlar eşit, doluysa hücre sayısı kadar ve hepsi pozitif.
    pub spans: Vec<f32>,
    pub min_height: f32,
}

#[derive(Clone, Debug)]
pub struct ImageBlock {
    pub png: Vec<u8>,
    pub align: Align,
}

#[derive(Clone, Debug)]
pub struct HeaderFooter {
    pub start_page: u32,
    pub blocks: Vec<Block>,
    pub page_number: Option<PageNumberStyle>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageNumberStyle {
    pub bold: bool,
    pub italic: bool,
    pub size: f32,
    pub separator: String,
}

const MAX_CONTENT_BYTES: usize = 64 * 1024 * 1024;

pub fn read_package(path: &Path) -> Result<UdfPackage, CoreError> {
    let archive = path
        .to_str()
        .and_then(|p| mupdf::archive::Archive::open(p).ok())
        .ok_or(CoreError::UdfOpenFailed)?;
    let names = archive.names().map_err(|_| CoreError::UdfOpenFailed)?;
    let read = |name: &str| names.iter().any(|n| n == name).then(|| archive.read(name).ok()).flatten();
    let xml = read("content.xml").ok_or(CoreError::UdfOpenFailed)?;
    // shortcut: arşiv API'si açılmış boyutu okumadan söylemiyor (mupdf-patched'a dokunulmaz); `read` bütün girdiyi
    // belleğe açtıktan sonra reddediyoruz, yani ZIP bombası geçici olarak bellek harcayabilir. Sınırlı okuma gerekirse
    // `fz_open_archive_entry` ile mupdf-patched'a eklenir.
    if xml.len() > MAX_CONTENT_BYTES {
        return Err(CoreError::UdfOpenFailed);
    }
    let content = parse::parse_content_bytes(&xml)?;
    let verify_code = read("documentproperties.xml").and_then(|b| parse::verify_code(&String::from_utf8_lossy(&b)));
    // okunamayan imza dosyası yine de "imzalı" sayılır
    let sign = names.iter().any(|n| n == "sign.sgn").then(|| archive.read("sign.sgn").unwrap_or_default());
    Ok(UdfPackage { content, sign, verify_code })
}
