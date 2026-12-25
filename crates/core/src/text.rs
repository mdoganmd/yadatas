use crate::document::{Document, SizePt};
use crate::error::CoreError;
use crate::{PointPt, QuadPt};
use mupdf::text_page::SearchHitResponse;
use mupdf::TextPageFlags;

/// Punto, sayfanın sol üst köşesine göre (sayfa sınırının x0/y0'ı çıkarılmış, döndürme uygulanmış: SizePt ile aynı uzay).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectPt {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Dört köşe karaktere göre adlandırılır, ekrana göre değil: `ul` karakterin kendi yönündeki sol üst köşesidir.
/// Sayfa döndürüldüğünde noktalar döner ama adlar yerinde kalır; yani döndürülmüş sayfada `ul` ekranın sol üstü olmayabilir.
#[derive(Clone, Debug, PartialEq)]
pub struct TextChar {
    pub c: char,
    pub quad: QuadPt,
    /// MuPDF'in harf aralığından uydurduğu karakter (dosyada glif yok).
    pub synthetic: bool,
}

impl TextChar {
    /// Uydurma boşluk. Unicode'u boşluk olan gerçek bir glif görünebilir; denetimlerde harf sayılır.
    pub(crate) fn is_gap(&self) -> bool {
        self.synthetic && self.c.is_whitespace()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    pub chars: Vec<TextChar>,
}
/// Bir eşleşme birden çok satıra yayılabilir.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchHit {
    pub page: u32,
    pub rects: Vec<RectPt>,
}
/// `Page` 0 tabanlıdır.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkTarget {
    Page(u32),
    Uri(String),
}
#[derive(Clone, Debug, PartialEq)]
pub struct PageLink {
    pub rect: RectPt,
    pub target: LinkTarget,
}

/// http, https, mailto (büyük/küçük harf duyarsız); boşluk, ASCII denetim ya da çift yönlü (bidi) denetim karakteri yok
/// (üzerine gelme metninde görüntü sahteciliğini önler); 1..=2048 bayt.
pub fn is_allowed_external(uri: &str) -> bool {
    let bidi = |c: char| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}');
    if uri.is_empty() || uri.len() > 2048 || uri.chars().any(|c| c.is_ascii_control() || c.is_whitespace() || bidi(c)) {
        return false;
    }
    let lower = uri.to_ascii_lowercase();
    ["http://", "https://", "mailto:"].iter().any(|s| lower.starts_with(s))
}

/// `size` döndürülmemiş sayfanın boyutudur; `rotation` saat yönünde 0/90/180/270.
pub(crate) fn rotate_rect(r: RectPt, size: SizePt, rotation: u16) -> RectPt {
    let RectPt { x, y, w, h } = r;
    match rotation {
        90 => RectPt { x: size.height - (y + h), y: x, w: h, h: w },
        180 => RectPt { x: size.width - (x + w), y: size.height - (y + h), w, h },
        270 => RectPt { x: y, y: size.width - (x + w), w: h, h: w },
        _ => r,
    }
}

fn internal(_: mupdf::Error) -> CoreError {
    CoreError::Internal("text operation failed".into())
}

fn text_lines(text: &mupdf::TextPage, point: impl Fn(mupdf::Point) -> PointPt) -> Vec<TextLine> {
    let mut lines = Vec::new();
    for block in text.blocks() {
        for line in block.lines() {
            let chars: Vec<_> = line.chars().filter_map(|ch| {
                let c = ch.char()?;
                let q = ch.quad();
                let synthetic = ch.flags().contains(mupdf::text_page::TextCharFlags::SYNTHETIC);
                Some(TextChar { c, synthetic, quad: QuadPt { ul: point(q.ul), ur: point(q.ur), ll: point(q.ll), lr: point(q.lr) } })
            }).collect();
            if !chars.is_empty() {
                lines.push(TextLine { chars });
            }
        }
    }
    lines
}

fn same_search_rects(left: &[RectPt], right: &[RectPt]) -> bool {
    left.len() == right.len() && left.iter().zip(right).all(|(a, b)| {
        let w = ((a.x + a.w).min(b.x + b.w) - a.x.max(b.x)).max(0.);
        let h = ((a.y + a.h).min(b.y + b.h) - a.y.max(b.y)).max(0.);
        w * h >= 0.8 * (a.w * a.h).max(b.w * b.h)
    })
}

/// OCR metni: i, ı, I, İ birbirine eşit; aynı yerdeki eşleşme ikinci kez eklenmez.
pub(crate) fn add_dotless_hits(hits: &mut Vec<Vec<RectPt>>, needle: &str, mut lines: Vec<TextLine>, view: SizePt, max_hits: usize) {
    let dotless = |c: char| if matches!(c, 'ı' | 'İ' | 'I') { 'i' } else { c };
    lines.iter_mut().flat_map(|line| &mut line.chars).for_each(|ch| ch.c = dotless(ch.c));
    let needle: String = needle.chars().map(dotless).collect();
    for rects in crate::redact_find::search_turkish(&needle, &lines, view, max_hits) {
        if hits.len() >= max_hits {
            break;
        }
        if !hits.iter().any(|hit| same_search_rects(hit, &rects)) {
            hits.push(rects);
        }
    }
}

impl Document {
    pub(crate) fn page_text(&self, index: u32, size: SizePt, rotation: u16) -> Result<Vec<TextLine>, CoreError> {
        self.page_text_with(index, size, rotation, true)
    }

    /// `annots`: açıklama ve alan görünümlerinin metni dahil mi.
    pub(crate) fn page_text_with(&self, index: u32, size: SizePt, rotation: u16, annots: bool) -> Result<Vec<TextLine>, CoreError> {
        self.page_text_with_flags(index, size, rotation, annots, TextPageFlags::empty())
    }

    pub(crate) fn page_text_with_flags(&self, index: u32, size: SizePt, rotation: u16, annots: bool, flags: TextPageFlags) -> Result<Vec<TextLine>, CoreError> {
        let page = self.inner.load_page(index as i32).map_err(internal)?;
        let bounds = page.bounds().map_err(internal)?;
        let text = if annots {
            page.to_text_page(flags)
        } else {
            page.to_display_list(false).and_then(|l| l.to_text_page(flags))
        }
        .map_err(internal)?;
        // MuPDF kaynak sayfanın /Rotate değerini uygulamıştır; yalnız sayfa listesindeki ek dönüş kalır.
        let point = |p: mupdf::Point| {
            let r = rotate_rect(RectPt { x: p.x - bounds.x0, y: p.y - bounds.y0, w: 0., h: 0. }, size, rotation);
            PointPt { x: r.x, y: r.y }
        };
        Ok(text_lines(&text, point))
    }

    /// Büyük/küçük harf duyarsız (MuPDF'in araması). Boş ya da yalnız boşluk needle → boş sonuç. Her öğe bir eşleşmenin dikdörtgenleri.
    pub fn search_page(&self, index: u32, needle: &str, max_hits: usize) -> Result<Vec<Vec<RectPt>>, CoreError> {
        if index >= self.pages {
            return Err(CoreError::PageOutOfRange);
        }
        if needle.trim().is_empty() || max_hits == 0 {
            return Ok(Vec::new());
        }
        let page = self.inner.load_page(index as i32).map_err(internal)?;
        let b = page.bounds().map_err(internal)?;
        let tp = page.to_text_page(TextPageFlags::empty()).map_err(internal)?;
        let mut hits: Vec<Vec<RectPt>> = Vec::new();
        tp.search_cb(needle, &mut hits, |hits, quads| {
            // Dört köşenin sınırlayıcı kutusu: döndürülmüş metinde de eksene paralel.
            hits.push(
                quads
                    .iter()
                    .map(|q| {
                        let xs = [q.ul.x, q.ur.x, q.ll.x, q.lr.x];
                        let ys = [q.ul.y, q.ur.y, q.ll.y, q.lr.y];
                        let (x0, x1) = (xs.into_iter().fold(f32::MAX, f32::min), xs.into_iter().fold(f32::MIN, f32::max));
                        let (y0, y1) = (ys.into_iter().fold(f32::MAX, f32::min), ys.into_iter().fold(f32::MIN, f32::max));
                        RectPt { x: x0 - b.x0, y: y0 - b.y0, w: x1 - x0, h: y1 - y0 }
                    })
                    .collect(),
            );
            if hits.len() >= max_hits {
                SearchHitResponse::AbortSearch
            } else {
                SearchHitResponse::ContinueSearch
            }
        })
        .map_err(internal)?;
        // MuPDF'in genel katlaması Türkçe noktalı/noktasız I eşlerini tamamlamaz. OCR sayfasında (K, 5 Aralık) i, ı, I, İ
        // birbirine eşittir: Türkçe motor İngilizce metindeki i'leri ı okuyabilir.
        if hits.len() < max_hits && needle.contains(['i', 'I', 'İ', 'ı'])
            && crate::ocr::has_ocr_font(&page).unwrap_or(false)
        {
            let lines = text_lines(&tp, |p| PointPt { x: p.x - b.x0, y: p.y - b.y0 });
            add_dotless_hits(&mut hits, needle, lines, SizePt { width: b.width(), height: b.height() }, max_hits);
        }
        hits.truncate(max_hits);
        Ok(hits)
    }

    /// Yalnız iç bağlantılar ve `is_allowed_external`'dan geçen dış bağlantılar; diğerleri atılır.
    pub fn links(&self, index: u32) -> Result<Vec<PageLink>, CoreError> {
        if index >= self.pages {
            return Err(CoreError::PageOutOfRange);
        }
        let page = self.inner.load_page(index as i32).map_err(internal)?;
        let b = page.bounds().map_err(internal)?;
        let mut out = Vec::new();
        for l in page.links().map_err(internal)? {
            let target = match l.dest {
                Some(d) if d.loc.page_number < self.pages => LinkTarget::Page(d.loc.page_number),
                Some(_) => continue,
                None if is_allowed_external(&l.uri) => LinkTarget::Uri(l.uri),
                None => continue,
            };
            let r = l.bounds;
            out.push(PageLink { rect: RectPt { x: r.x0 - b.x0, y: r.y0 - b.y0, w: r.x1 - r.x0, h: r.y1 - r.y0 }, target });
        }
        Ok(out)
    }
}
