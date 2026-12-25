//! Sil: taslakları silinmiş bir bellek kopyasına uygular ve çalışma alanını o kopyaya geçirir (hepsi-ya-hiç).
//! Silinen metin içeriktir: günlüğe ve hata metnine yazılmaz.
use crate::document::{Document, SizePt};
use crate::drafts::{Applied, Draft, DraftView, Fill};
use crate::edit::PageRef;
use crate::error::{CoreError, RedactRefusal};
use crate::fields::FieldSnapshot;
use crate::marks::{Mark, MarkPage, MarkSnapshot, Origin, NOTE_SIZE};
use crate::produce::{open_fresh, Hooks};
use crate::text::{rotate_rect, TextLine};
use crate::workspace::{backup_source, Secret, Source, Workspace};
use crate::{marks_read, DocInfo, QuadPt, RectPt};
use mupdf::pdf::document::{Encryption, PdfWriteOptions};
use mupdf::pdf::{PdfDocument, PdfObject, PdfRedactImageMethod, PdfRedactLineArtMethod, PdfRedactOptions, PdfRedactTextMethod};
use mupdf::text_page::TextCharFlags;
use mupdf::{Rect as MRect, TextPageFlags};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::redact_graph::{annot_refs, check_invariant, depth_error, has_unfilterable_content, indirect_of, name_is, node, original_objects, parent_of, prepare_resources, purge_dead, unreachable_text_in, MAX_DEPTH, R};

/// Silinmeyen harfin yeri bu kadar (pt) oynayabilir.
const GLYPH_TOLERANCE: f32 = 0.01;
/// Alanla bu kadar (pt) örtüşmeyen komşu harf "silinmeyen" sayılır; daha çoğu belirsizdir (MuPDF harf kutusunu kendi ölçüsüyle keser).
const EDGE_TOLERANCE: f32 = 0.25;
/// MuPDF'e verilen en küçük alan kenarı (çok ince taslakta boş dikdörtgen hatası çıkmasın).
const MIN_SIDE: f32 = 0.5;

#[derive(Clone, Debug)]
pub struct EraseResult {
    pub info: DocInfo,
    pub drafts: Vec<DraftView>,
    pub dropped_history: bool,
}

struct PagePlan {
    page: u32,
    /// Sayfanın listedeki ilk sırası (hata bildirimi için).
    index: u32,
    drafts: Arc<Vec<Draft>>,
}

/// Bir kaynağın silinmiş kopyası ve sayfa kayıtları.
struct SourceDone {
    bytes: Vec<u8>,
    pages: Vec<PageDone>,
    /// Alanı etkilenen form alanlarının tam adları.
    fields: HashSet<String>,
}

struct PageDone {
    page: u32,
    /// Döndürülmemiş sayfa boyutu ve kaynağın `/Rotate` değeri.
    frame: SizePt,
    rotation: u16,
    /// Taslak çerçevesinde (döndürülmemiş sayfa) kaplanan alanlar.
    rects: Vec<RectPt>,
    record: Applied,
}

fn mu(_: mupdf::Error) -> CoreError {
    CoreError::Internal("redaction failed".into())
}

fn redaction_apply_error(error: mupdf::Error, page: u32) -> CoreError {
    // MuPDF yamasındaki yapı zinciri sınırı, güvenli silmenin mümkün olmadığını bildirir.
    match error {
        mupdf::Error::MuPdf(e) if e.message == "Structure nesting limit reached" => CoreError::RedactUnsupportedContent(page),
        other => mu(other),
    }
}

fn grow(r: RectPt) -> RectPt {
    let (w, h) = (r.w.max(MIN_SIDE), r.h.max(MIN_SIDE));
    RectPt { x: r.x - (w - r.w) / 2., y: r.y - (h - r.h) / 2., w, h }
}

fn hit(a: MRect, b: MRect) -> bool {
    a.x0 < b.x1 && a.x1 > b.x0 && a.y0 < b.y1 && a.y1 > b.y0
}

fn bounds(q: &QuadPt) -> (f32, f32, f32, f32) {
    let xs = [q.ul.x, q.ur.x, q.ll.x, q.lr.x];
    let ys = [q.ul.y, q.ur.y, q.ll.y, q.lr.y];
    (
        xs.into_iter().fold(f32::MAX, f32::min),
        ys.into_iter().fold(f32::MAX, f32::min),
        xs.into_iter().fold(f32::MIN, f32::max),
        ys.into_iter().fold(f32::MIN, f32::max),
    )
}

fn center_in(q: &QuadPt, r: &RectPt) -> bool {
    let (cx, cy) = ((q.ul.x + q.ur.x + q.ll.x + q.lr.x) / 4., (q.ul.y + q.ur.y + q.ll.y + q.lr.y) / 4.);
    cx >= r.x && cx <= r.x + r.w && cy >= r.y && cy <= r.y + r.h
}

/// `tol`'dan fazla örtüşüyor mu (iki eksende de).
fn overlaps(b: (f32, f32, f32, f32), r: &RectPt, tol: f32) -> bool {
    b.2.min(r.x + r.w) - b.0.max(r.x) > tol && b.3.min(r.y + r.h) - b.1.max(r.y) > tol
}

fn deviation(a: &QuadPt, b: &QuadPt) -> f32 {
    let p = |q: &QuadPt| [q.ul.x, q.ul.y, q.ur.x, q.ur.y, q.ll.x, q.ll.y, q.lr.x, q.lr.y];
    p(a).iter().zip(p(b)).map(|(x, y)| (x - y).abs()).fold(0., f32::max)
}

/// Taslak çerçevesinden (döndürülmemiş sayfa) görüntü uzayı ve PDF kullanıcı uzayı dikdörtgenleri. Çerçeve ile görüntü arasında
/// yalnız kaynağın `/Rotate` dönüşü var (CropBox'a bakılmaz); PDF uzayına `ctm` tersiyle geçilir.
fn rects_of(page: &mupdf::pdf::PdfPage, f: RectPt, frame: SizePt, rotation: u16) -> R<(MRect, MRect)> {
    let d = rotate_rect(f, frame, rotation);
    let display = MRect::new(d.x, d.y, d.x + d.w, d.y + d.h);
    let inverse = page.ctm()?.invert().ok_or_else(|| mupdf::Error::InvalidArgument("singular page matrix".into()))?;
    Ok((display, display.transform(&inverse)))
}

/// `annots` kapalıyken yalnız sayfa içeriği (açıklama ve alan görünümleri hariç).
pub(crate) fn frame_lines_with(doc: &Document, size: SizePt, page: u32, annots: bool) -> Result<(Vec<TextLine>, u16), CoreError> {
    let rotation = marks_read::source_rotation(doc, page)?;
    Ok((doc.page_text_with_flags(page, size, (360 - rotation) % 360, annots, TextPageFlags::IGNORE_ACTUALTEXT)?, rotation))
}

/// Silinmeyen harflerden (`kept`) `lines`ta aynı yerde (±`GLYPH_TOLERANCE`) bulunmayanlar.
pub(crate) fn unmatched_kept<'a>(lines: &[TextLine], kept: &'a [(char, QuadPt)]) -> Vec<&'a (char, QuadPt)> {
    let mut by_char: HashMap<char, Vec<(QuadPt, bool)>> = HashMap::new();
    for c in lines.iter().flat_map(|l| &l.chars) {
        by_char.entry(c.c).or_default().push((c.quad, false));
    }
    kept.iter()
        .filter(|(c, quad)| {
            let loose = loose_mark(*c, quad);
            let best = by_char.get_mut(c).and_then(|v| {
                v.iter_mut().filter(|(q, used)| !used && (loose || deviation(quad, q) <= GLYPH_TOLERANCE)).min_by(|a, b| deviation(quad, &a.0).total_cmp(&deviation(quad, &b.0)))
            });
            match best {
                Some(slot) => {
                    slot.1 = true;
                    false
                }
                None => true,
            }
        })
        .collect()
}

/// Ters denetim: `after`taki her harf `before`da aynı yerde olmalı; olmayanı varsa `true`.
fn gained_glyph(before: &[TextLine], after: &[TextLine]) -> bool {
    let after: Vec<_> = after.iter().flat_map(|l| &l.chars).filter(|c| !c.is_gap()).map(|c| (c.c, c.quad)).collect();
    !unmatched_kept(before, &after).is_empty()
}

fn glyph_quads(quads: impl Iterator<Item = QuadPt>) -> impl Iterator<Item = QuadPt> {
    let mut owner: Option<QuadPt> = None;
    quads.map(move |q| {
        // MuPDF bağlacı açarken sıfır genişlikli devam harfini sahibinin sağ kenarına koyar.
        let continued = (q.ur.x - q.ul.x).hypot(q.ur.y - q.ul.y) < 1e-3
            && owner.is_some_and(|o| (q.ul.x - o.ur.x).hypot(q.ul.y - o.ur.y) < 0.5);
        if !continued {
            owner = Some(q);
        }
        owner.unwrap_or(q)
    })
}

fn glyphs(line: &TextLine) -> impl Iterator<Item = (char, QuadPt)> + '_ {
    line.chars.iter().map(|c| c.c).zip(glyph_quads(line.chars.iter().map(|c| c.quad)))
}

/// Uydurma boşluklar dışındaki glifler (Unicode'u boşluk olan gerçek glifler dahil).
fn real_glyphs(line: &TextLine) -> impl Iterator<Item = (&crate::text::TextChar, QuadPt)> {
    line.chars.iter().zip(glyphs(line)).filter(|(c, _)| !c.is_gap()).map(|(c, (_, q))| (c, q))
}

fn text_only_hit(q: &QuadPt, r: &RectPt) -> bool {
    let (x0, y0, x1, y1) = bounds(q);
    text_only_intersects(MRect::new(x0, y0, x1, y1), MRect::new(r.x, r.y, r.x + r.w, r.y + r.h))
}

fn text_only_intersects(glyph: MRect, area: MRect) -> bool {
    let (dx, dy) = ((glyph.x1 - glyph.x0) / 10., (glyph.y1 - glyph.y0) / 10.);
    // MuPDF sıfır genişlikli glifler için de geçerli kesişimi kabul eder.
    glyph.x0 + dx <= area.x1 && glyph.x1 - dx >= area.x0 && glyph.y0 + dy <= area.y1 && glyph.y1 - dy >= area.y0
}

/// Sıfır genişlikli birleşen işaret (aksan, hareke, ünlü işareti). Metin çıkarma onu kendi yerine değil, önündeki harfin
/// ucuna koyar: yeriyle karşılaştırılmaz; alanda kalıp kalmadığına çizilen yere bakan son kapı karar verir.
fn loose_mark(c: char, q: &QuadPt) -> bool {
    (q.ur.x - q.ul.x).hypot(q.ur.y - q.ul.y) < 1e-3
        && matches!(c, '\u{300}'..='\u{36F}' | '\u{483}'..='\u{489}' | '\u{591}'..='\u{5C7}' | '\u{610}'..='\u{61A}'
            | '\u{64B}'..='\u{65F}' | '\u{670}' | '\u{6D6}'..='\u{6ED}' | '\u{900}'..='\u{903}' | '\u{93A}'..='\u{957}'
            | '\u{E31}' | '\u{E34}'..='\u{E3A}' | '\u{E47}'..='\u{E4E}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}' | '\u{FE20}'..='\u{FE2F}')
}

pub(crate) fn letter_in_rects(lines: &[TextLine], rects: &[RectPt]) -> bool {
    lines.iter().flat_map(real_glyphs).filter(|(c, _)| !loose_mark(c.c, &c.quad)).any(|(_, q)| rects.iter().any(|r| center_in(&q, r)))
}

pub(crate) fn text_only_letter_in_rects(lines: &[TextLine], rects: &[RectPt]) -> bool {
    lines.iter().flat_map(real_glyphs).filter(|(c, _)| !loose_mark(c.c, &c.quad)).any(|(_, q)| rects.iter().any(|r| text_only_hit(&q, r)))
}

fn removed_text(lines: &[TextLine], rect: &RectPt, text_only: bool) -> Option<String> {
    let parts: Vec<String> = lines.iter().map(|line| {
        if text_only {
            glyphs(line).filter(|(_, q)| text_only_hit(q, rect)).map(|(c, _)| c).collect()
        } else {
            line.chars.iter().filter(|c| center_in(&c.quad, rect)).map(|c| c.c).collect()
        }
    }).collect();
    let text = parts.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

fn kept_glyphs(lines: &[TextLine], record: &Applied, frame: SizePt) -> Vec<(char, QuadPt)> {
    let page = RectPt { x: 0., y: 0., w: frame.width, h: frame.height };
    lines.iter().flat_map(real_glyphs).filter_map(|(c, q)| {
        // Boşluk tutulmaz: yazı tipindeki genişliği `/W`den farklıysa süzgeç komşu boşluğu kaldırabilir.
        (!c.c.is_whitespace()
            && center_in(&c.quad, &page)
            // Sıfır genişlikli birleşen işaret, sahibi olan harfin yerindedir (`q`), `letter_in_rects`teki gibi.
            && !record.rects.iter().any(|r| center_in(&q, r) || overlaps(bounds(&q), r, EDGE_TOLERANCE))
            && !record.text_only_rects.iter().any(|r| text_only_hit(&q, r)))
        .then_some((c.c, c.quad))
    }).collect()
}

/// Silinmiş sayfada silinmeyen her harf aynı yerde mi ve silinen dizgilerin hiçbiri alanda bulunmuyor mu.
/// Dönen: her silinen (ve daha önce silinmiş) dizginin sayfada hâlâ kaç kez geçtiği.
fn check_page(copy: &Document, size: SizePt, page: u32, record: &Applied, earlier: &[String]) -> Result<Vec<(String, u32)>, CoreError> {
    let (lines, rotation) = frame_lines_with(copy, size, page, !record.rects.is_empty())?;
    if !unmatched_kept(&lines, &record.kept).is_empty() {
        return Err(CoreError::Internal("kept glyph moved".into()));
    }
    if letter_in_rects(&lines, &record.rects) {
        return Err(CoreError::Internal("letter left in erased area".into()));
    }
    if !record.text_only_rects.is_empty() {
        let content = if record.rects.is_empty() { lines } else { frame_lines_with(copy, size, page, false)?.0 };
        if text_only_letter_in_rects(&content, &record.text_only_rects) {
            return Err(CoreError::Internal("letter left in erased area".into()));
        }
    }
    let back = (360 - rotation) % 360;
    let mut left = Vec::new();
    let mut seen = HashSet::new();
    // Doğrulamayla aynı sayım: MuPDF aramasının ve katlamalı metin sayımının büyüğü (Türkçe I/ı farkında ikisi ayrışabilir).
    let texts: Vec<&String> = record.removed.iter().chain(earlier).filter(|t| seen.insert(t.as_str())).collect();
    let strs: Vec<&str> = texts.iter().map(|t| t.as_str()).collect();
    let folded = crate::redact_verify::folded_count(&copy.inner, page as i32, &strs).map_err(|_| CoreError::Internal("page text failed".into()))?;
    // `earlier`: önceki Sil'lerde silinen dizgiler; yalnız sayılır (sınırsız arama: kesik sayı olmaz).
    for (text, folded) in texts.into_iter().zip(folded) {
        let fresh = record.removed.contains(text);
        let hits = copy.search_page(page, text, usize::MAX)?;
        for rect in hits.iter().flatten().filter(|_| fresh) {
            let b = rotate_rect(*rect, size, back);
            if record.rects.iter().any(|r| overlaps((b.x, b.y, b.x + b.w, b.y + b.h), r, EDGE_TOLERANCE)) {
                return Err(CoreError::Internal("erased text still found".into()));
            }
        }
        left.push((text.clone(), hits.len().max(folded) as u32));
    }
    Ok(left)
}

/// Kalması beklenen bir harf yok olmuş, yeni ya da kaymış harf yoksa: taslaklardan biri o harfi kısmen kaplıyor.
/// Ret, harfe en yakın taslağı gösterir.
fn partial_letter(before: &Document, after: &Document, size: SizePt, plan: &PagePlan, record: &Applied) -> Option<CoreError> {
    let lines = |doc: &Document, annots| frame_lines_with(doc, size, plan.page, annots).ok().map(|x| x.0);
    let missing = *unmatched_kept(&lines(after, !record.rects.is_empty())?, &record.kept).first()?;
    if gained_glyph(&lines(before, false)?, &lines(after, false)?) {
        return None;
    }
    let (x0, y0, x1, y1) = bounds(&missing.1);
    let (x, y) = ((x0 + x1) / 2., (y0 + y1) / 2.);
    let far = |r: &RectPt| (r.x - x).max(x - r.x - r.w).max(0.).hypot((r.y - y).max(y - r.y - r.h).max(0.));
    let draft = plan.drafts.iter().min_by(|a, b| far(&a.rect).total_cmp(&far(&b.rect)))?;
    Some(CoreError::RedactRefused { draft: draft.id, reason: RedactRefusal::PartialLetter })
}

/// Sayfa içeriğinin (açıklamalar hariç) hâlâ çizdiği ve alanda kalan bir harf varsa alanın sırası (önce `rects`, sonra
/// `text_only_rects`). Süzgecin ve metin çıkarmanın kutularına bakmaz. `rotation`: alanların çerçevesinden sayfaya dönüş.
pub(crate) fn painted_left(doc: &mupdf::Document, page: i32, rotation: u16, record: &Applied) -> Result<Option<(usize, bool)>, mupdf::Error> {
    if record.rects.is_empty() && record.text_only_rects.is_empty() {
        return Ok(None);
    }
    let bounds = doc.load_page(page)?.bounds()?;
    let (w, h) = (bounds.width(), bounds.height());
    let frame = if rotation.is_multiple_of(180) { SizePt { width: w, height: h } } else { SizePt { width: h, height: w } };
    let areas: Vec<MRect> = record.rects.iter().chain(&record.text_only_rects)
        .map(|r| rotate_rect(*r, frame, rotation)).map(|d| MRect::new(d.x, d.y, d.x + d.w, d.y + d.h)).collect();
    PdfDocument::try_from(doc.clone())?.painted_glyph_in(page, &areas)
}

fn terminal_field(doc: &PdfDocument, widget: i32) -> R<i32> {
    let mut x = widget;
    for _ in 0..=MAX_DEPTH {
        if node(doc, x)?.get_dict("T")?.is_some() {
            return Ok(x);
        }
        match parent_of(doc, x)? {
            Some(p) => x = p,
            None => return Ok(x),
        }
    }
    Err(depth_error())
}

fn widgets_under(doc: &PdfDocument, x: i32, depth: u8, acc: &mut Vec<i32>) -> R<()> {
    if depth > MAX_DEPTH {
        return Err(depth_error());
    }
    let o = node(doc, x)?;
    if let Some(s) = o.get_dict("Subtype")? {
        if name_is(&s, b"Widget")? {
            acc.push(x);
        }
    }
    if let Some(kids) = o.get_dict("Kids")? {
        for i in 0..kids.len()? as i32 {
            if let Some(kid) = kids.get_array(i)?.map(|k| indirect_of(&k)).transpose()?.flatten() {
                widgets_under(doc, kid, depth + 1, acc)?;
            }
        }
    }
    Ok(())
}

fn new_empty_stream(doc: &mut PdfDocument) -> R<PdfObject> {
    let dict = doc.new_object_from_str("<< /Type /XObject /Subtype /Form /BBox [0 0 1 1] >>")?;
    doc.add_stream(&mupdf::Buffer::from_bytes(b"")?, Some(&dict), false)
}

/// Kalan kutunun değer gösterimleri, seçili durumu ve görünümü sıfırlanır. Görünüm yeni boş akışlara taşınır; düğme alanlarında
/// durum adları (`/Yes`, `/Off` …; özgün anahtar nesneleriyle) korunur, yoksa alan türü sınıflandırılamaz. Eski akışa yazılmaz: başka
/// bir kutu paylaşıyor olabilir.
fn reset_survivor(doc: &mut PdfDocument, widget: i32) -> R<()> {
    let mut w = node(doc, widget)?;
    for key in VALUE_KEYS {
        w.dict_delete(key)?;
    }
    let (mut states, mut has_off): (Vec<PdfObject>, bool) = (Vec::new(), false);
    if let Some(ap) = w.get_dict("AP")? {
        if let Some(n) = ap.get_dict("N")? {
            let stream = match indirect_of(&n)? {
                Some(x) => doc.new_indirect(x, 0)?.is_stream()?,
                None => false,
            };
            if !stream && n.is_dict()? {
                for i in 0..n.dict_len()? as i32 {
                    if let Some(key) = n.get_dict_key(i)? {
                        has_off |= key.as_name()? == b"Off";
                        states.push(key);
                    }
                }
            }
        }
    }
    let mut ap = doc.new_dict()?;
    if states.is_empty() {
        ap.dict_put("N", new_empty_stream(doc)?)?;
    } else {
        let mut normal = doc.new_dict()?;
        for key in states {
            normal.dict_put(key, new_empty_stream(doc)?)?;
        }
        if !has_off {
            normal.dict_put("Off", new_empty_stream(doc)?)?;
        }
        ap.dict_put("N", normal)?;
    }
    w.dict_put("AP", ap)?;
    if w.get_dict("AS")?.is_some() {
        w.dict_put("AS", doc.new_name("Off")?)?;
    }
    Ok(())
}

fn remove_from_tree(doc: &PdfDocument, x: i32, depth: u8) -> R<()> {
    if depth > MAX_DEPTH {
        return Err(depth_error());
    }
    let is_x = |c: PdfObject| c.as_indirect().ok() == Some(x);
    if let Some(parent) = parent_of(doc, x)? {
        if let Some(mut kids) = node(doc, parent)?.get_dict("Kids")? {
            for i in 0..kids.len()? as i32 {
                if kids.get_array(i)?.is_some_and(is_x) {
                    kids.array_delete(i)?;
                    break;
                }
            }
            if kids.len()? == 0 {
                remove_from_tree(doc, parent, depth + 1)?;
            }
            return Ok(());
        }
    }
    if let Some(mut fields) = doc.catalog()?.get_dict("AcroForm")?.map(|f| f.get_dict("Fields")).transpose()?.flatten() {
        for i in 0..fields.len()? as i32 {
            if fields.get_array(i)?.is_some_and(is_x) {
                fields.array_delete(i)?;
                break;
            }
        }
    }
    Ok(())
}

/// `x` düğümünün altındaki uç alanlar (kendi `/T`si olan ve alt alanı olmayan düğümler).
fn terminals(doc: &PdfDocument, x: i32, depth: u8, acc: &mut Vec<i32>) -> R<()> {
    if depth > MAX_DEPTH {
        return Err(depth_error());
    }
    let o = node(doc, x)?;
    let mut field_kids = false;
    if let Some(kids) = o.get_dict("Kids")? {
        for i in 0..kids.len()? as i32 {
            if let Some(k) = kids.get_array(i)?.map(|k| indirect_of(&k)).transpose()?.flatten() {
                let ko = node(doc, k)?;
                let has_t = ko.get_dict("T")?.is_some();
                if has_t || ko.get_dict("Kids")?.is_some() {
                    field_kids |= has_t;
                    terminals(doc, k, depth + 1, acc)?;
                }
            }
        }
    }
    if !field_kids && o.get_dict("T")?.is_some() {
        acc.push(x);
    }
    Ok(())
}

const VALUE_KEYS: [&str; 4] = ["V", "DV", "RV", "I"];

/// Bir değer anahtarının (`/V`, `/DV`, `/RV`, `/I`) alanın etkin değeri olarak geldiği yer, silmeden önce.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Origin4 {
    Own,
    Ancestor(i32),
    Nowhere,
}

fn value_origins(doc: &PdfDocument, field: i32) -> R<[Origin4; 4]> {
    let mut out = [Origin4::Nowhere; 4];
    for (slot, key) in out.iter_mut().zip(VALUE_KEYS) {
        if node(doc, field)?.get_dict(key)?.is_some() {
            *slot = Origin4::Own;
            continue;
        }
        let mut x = field;
        for _ in 0..=MAX_DEPTH {
            let Some(p) = parent_of(doc, x)? else { break };
            if node(doc, p)?.get_dict(key)?.is_some() {
                *slot = Origin4::Ancestor(p);
                break;
            }
            x = p;
        }
    }
    Ok(out)
}

/// `t` uç alanı `key`i `ancestor`dan mı miras alıyor (kendisinde ve aradaki düğümlerde yok).
fn inherits_from(doc: &PdfDocument, t: i32, ancestor: i32, key: &str) -> R<bool> {
    if node(doc, t)?.get_dict(key)?.is_some() {
        return Ok(false);
    }
    let mut x = t;
    for _ in 0..=MAX_DEPTH {
        let Some(p) = parent_of(doc, x)? else { return Ok(false) };
        if p == ancestor {
            return Ok(true);
        }
        if node(doc, p)?.get_dict(key)?.is_some() {
            return Ok(false);
        }
        x = p;
    }
    Err(depth_error())
}

/// Kutusu kalan etkilenen alanların bütün değer gösterimleri silinir (`/V`, `/DV`, `/RV`, seçim dizini `/I`). Üst düğümlerdeki her anahtar
/// için: kalan hiçbir ilgisiz alan onu miras almıyorsa üst düğümden silinir; alan değeri oradan geliyor ve ilgisiz bir alan da onu
/// kullanıyorsa bayt dosyada kalacağından `Ok(false)` (reddedilir); değer alanın kendisindeydi ve üst düğüm başkası için kalıyorsa
/// etkilenen alanda doğru türde boş değerle ezilir (metin `""`, çoklu seçim `[]`, düğme `/Off`).
fn settle_values(doc: &PdfDocument, surviving: &HashSet<i32>, affected: &BTreeSet<i32>, origins: &HashMap<i32, [Origin4; 4]>) -> R<bool> {
    // Etkilenen her alan (kutusu kalmayan da) üst düğüm değerleri için sınanır; gölge yalnız kalan alanlara yazılır.
    for &field in affected {
        let alive = surviving.contains(&field);
        let mut o = node(doc, field)?;
        if alive {
            for key in VALUE_KEYS {
                o.dict_delete(key)?;
            }
        }
        let mut ancestors = Vec::new();
        let mut x = field;
        while let Some(p) = parent_of(doc, x)? {
            if ancestors.len() > usize::from(MAX_DEPTH) {
                return Err(depth_error());
            }
            ancestors.push(p);
            x = p;
        }
        for (slot, key) in VALUE_KEYS.iter().enumerate() {
            let mut shadow = false;
            for &a in &ancestors {
                let mut holder = node(doc, a)?;
                if holder.get_dict(*key)?.is_none() {
                    continue;
                }
                let mut terms = Vec::new();
                terminals(doc, a, 0, &mut terms)?;
                let mut consumer = false;
                for t in terms.into_iter().filter(|t| !affected.contains(t)) {
                    consumer |= inherits_from(doc, t, a, key)?;
                }
                if !consumer {
                    holder.dict_delete(*key)?;
                } else if origins.get(&field).is_some_and(|o| o[slot] == Origin4::Ancestor(a)) {
                    return Ok(false);
                } else {
                    shadow = true;
                }
            }
            if shadow && alive {
                let (kind, flags) = (o.get_dict_inheritable("FT")?, o.get_dict_inheritable("Ff")?);
                let (button, choice) = match &kind {
                    Some(k) => (name_is(k, b"Btn")?, name_is(k, b"Ch")?),
                    None => (false, false),
                };
                let multi = match flags {
                    Some(f) => f.as_int()? & (1 << 21) != 0,
                    None => false,
                };
                let empty = match *key {
                    "I" => doc.new_array()?,
                    "V" | "DV" if button => doc.new_name("Off")?,
                    "V" | "DV" if choice && multi => doc.new_array()?,
                    _ => doc.new_string("")?,
                };
                o.dict_put(*key, empty)?;
            }
        }
    }
    Ok(true)
}

/// Seçenek düğmesi alanının `/Opt` dizisi kutuların `/Kids` sırasına bağlıdır: silinen kutunun girdisi de silinmezse kalan kutular başka
/// bir kutunun dışa aktarma değerini alır. Döner: (alan, silinecek kutu sıraları); eşleşme güvenle kurulamıyorsa alan yok sayılır.
fn opt_removals(doc: &PdfDocument, field: i32, touched: &[i32]) -> R<Vec<i32>> {
    let o = node(doc, field)?;
    let (Some(kids), Some(opt)) = (o.get_dict("Kids")?, o.get_dict_inheritable("Opt")?) else { return Ok(Vec::new()) };
    let opt = match opt.resolve()? {
        Some(r) => r,
        None => opt,
    };
    let radio = match o.get_dict_inheritable("Ff")? {
        Some(f) => f.as_int()? & (1 << 15) != 0,
        None => false,
    };
    if !radio || !opt.is_array()? || opt.len()? != kids.len()? {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for i in 0..kids.len()? as i32 {
        if kids.get_array(i)?.map(|k| indirect_of(&k)).transpose()?.flatten().is_some_and(|x| touched.contains(&x)) {
            out.push(i);
        }
    }
    Ok(out)
}

fn mark_bounds(mark: &Mark) -> Option<RectPt> {
    let boxed = |points: &mut dyn Iterator<Item = (f32, f32)>, pad: f32| {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (x, y) in points {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        (x0 <= x1).then_some(RectPt { x: x0 - pad, y: y0 - pad, w: x1 - x0 + 2. * pad, h: y1 - y0 + 2. * pad })
    };
    match mark {
        Mark::TextMarkup { quads, .. } => boxed(&mut quads.iter().flat_map(|q| [q.ul, q.ur, q.ll, q.lr]).map(|p| (p.x, p.y)), 0.),
        Mark::Ink { strokes, width, .. } => boxed(&mut strokes.iter().flatten().map(|p| (p.x, p.y)), width / 2.),
        Mark::Note { at, .. } => Some(RectPt { x: at.x, y: at.y, w: NOTE_SIZE, h: NOTE_SIZE }),
        Mark::TextBox { rect, .. } | Mark::Image { rect, .. } | Mark::Signature { rect, .. } => Some(*rect),
    }
}

fn mark_text(mark: &Mark) -> Option<String> {
    match mark {
        Mark::Note { text, .. } | Mark::TextBox { text, .. } => Some(text.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty()),
        _ => None,
    }
}

fn touches(mark: &Mark, rects: &[RectPt]) -> bool {
    mark_bounds(mark).is_some_and(|m| rects.iter().any(|r| overlaps((m.x, m.y, m.x + m.w, m.y + m.h), r, 0.)))
}

/// Alana dokunan form kutuları ve onların alanları.
struct Found {
    /// (sayfa, nesne numarası, `widgets()` sırası).
    widgets: Vec<(u32, i32, usize)>,
    field_nodes: BTreeSet<i32>,
    /// Etkilenen alanların tam adları.
    names: HashSet<String>,
}

/// Alan ağacı hazırlığı: silmeden önceki değer kaynakları ve `/Opt` düzenlemeleri.
struct FieldPrep {
    origins: HashMap<i32, [Origin4; 4]>,
    opt_edits: Vec<(i32, Vec<i32>)>,
}

fn text_only_annotation_rects(page: &mupdf::pdf::PdfPage, fields: &[crate::fields::FieldView], ws: &Workspace, source: u32) -> R<Vec<MRect>> {
    let mut rects = Vec::new();
    for annot in page.annotations() {
        if annot.r#type()? == mupdf::pdf::PdfAnnotationType::FreeText && annot.contents()?.is_some_and(|s| !s.trim().is_empty()) {
            rects.push(annot.rect()?);
        }
    }
    for widget in page.widgets() {
        if !matches!(widget.r#type()?, mupdf::WidgetType::Text | mupdf::WidgetType::Combobox | mupdf::WidgetType::Listbox) {
            continue;
        }
        let xref = widget.xref()?;
        let has_pending_value = fields.iter().find(|f| f.obj == xref).is_some_and(|f| {
            match ws.field_value_in(&ws.field_snapshot, source, f) {
                crate::FieldValue::Text(value) => !value.trim().is_empty(),
                crate::FieldValue::Choice(values) => values.iter().any(|v| !v.trim().is_empty()),
                crate::FieldValue::Toggle(_) => false,
            }
        });
        if has_pending_value || widget.value()?.is_some_and(|s| !s.trim().is_empty()) {
            rects.push(widget.annotation().rect()?);
        }
    }
    Ok(rects)
}

/// Alana dokunan form kutuları, alanları ve adları. İmza kutusuna dokunan taslak desteklenmez (görünümü kaplamanın üstünde kalırdı):
/// `RedactUnsupportedContent`. Hibrit XFA formunda alan değerleri `/XFA` veri kümesinde de durur; temizleyemediğimiz için etkilenen alan
/// varsa reddedilir.
fn find_touched(doc: &PdfDocument, src: &Source, plans: &[PagePlan], pages: &mut [PageDone], at: &mut u32) -> Result<Found, CoreError> {
    let mut found = Found { widgets: Vec::new(), field_nodes: BTreeSet::new(), names: HashSet::new() };
    for (plan, done) in plans.iter().zip(pages) {
        *at = plan.index;
        let page = doc.load_pdf_page(plan.page as i32).map_err(mu)?;
        let areas: Vec<MRect> = done.rects.iter().map(|r| rects_of(&page, *r, done.frame, done.rotation).map(|x| x.0)).collect::<R<_>>().map_err(mu)?;
        let mut views = None;
        for (position, w) in page.widgets().enumerate() {
            let rect = w.annotation().rect().map_err(mu)?;
            if !areas.iter().any(|a| hit(rect, *a)) {
                continue;
            }
            let kind = w.r#type().map_err(mu)?;
            if matches!(kind, mupdf::WidgetType::Signature) {
                return Err(CoreError::RedactUnsupportedContent(plan.index));
            }
            let xref = w.xref().map_err(mu)?;
            if views.is_none() {
                views = Some(crate::fields_read::read_page(&src.doc, plan.page)?.fields);
            }
            let views = views.as_deref().unwrap_or_default();
            match views.iter().find(|v| v.obj == xref).map(|v| v.name.clone()) {
                Some(name) => {
                    found.names.insert(name);
                }
                None => found.names.extend(w.name().map_err(mu)?),
            }
            // Yalnız metin ve seçim değerleri kaydedilir; düğme değerleri ("Off", "Yes", dışa aktarım adı) içerik değildir.
            if matches!(kind, mupdf::WidgetType::Text | mupdf::WidgetType::Combobox | mupdf::WidgetType::Listbox) {
                if let Some(value) = w.value().map_err(mu)?.map(|v| v.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|v| !v.is_empty()) {
                    done.record.removed.push(value);
                }
            }
            found.widgets.push((plan.page, xref, position));
            found.field_nodes.insert(terminal_field(doc, xref).map_err(mu)?);
        }
    }
    if !found.field_nodes.is_empty() && doc.catalog().map_err(mu)?.get_dict("AcroForm").map_err(mu)?.map(|f| f.get_dict("XFA")).transpose().map_err(mu)?.flatten().is_some() {
        return Err(CoreError::RedactUnsupportedContent(plans[0].index));
    }
    Ok(found)
}

/// Etkilenen alanların silmeden önceki durumu; öteki kutuları kalan alanların görünümü, seçili durumu ve değer gösterimleri sıfırlanır.
fn prepare_fields(doc: &mut PdfDocument, found: &Found) -> Result<FieldPrep, CoreError> {
    let mut prep = FieldPrep { origins: HashMap::new(), opt_edits: Vec::new() };
    let gone: Vec<i32> = found.widgets.iter().map(|t| t.1).collect();
    for f in &found.field_nodes {
        prep.origins.insert(*f, value_origins(doc, *f).map_err(mu)?);
        let positions = opt_removals(doc, *f, &gone).map_err(mu)?;
        if !positions.is_empty() {
            prep.opt_edits.push((*f, positions));
        }
    }
    for f in &found.field_nodes {
        let mut boxes = Vec::new();
        widgets_under(doc, *f, 0, &mut boxes).map_err(mu)?;
        for w in boxes.into_iter().filter(|w| !gone.contains(w)) {
            reset_survivor(doc, w).map_err(mu)?;
        }
    }
    Ok(prep)
}

/// Silme açıklamaları (yalnız bizimkiler uygulanır; dosyadaki başka `/Redact` açıklamalarına dokunulmaz) ve ardından kaplama.
const COVER_OPTIONS: PdfRedactOptions = PdfRedactOptions {
    // Beyaz ve siyah kaplamayı silmeden sonra kendimiz çizeriz: `black_boxes` sayfa geneli geçerli ve `/IC` yok sayılıyor.
    black_boxes: false,
    image_method: PdfRedactImageMethod::Pixels,
    line_art: PdfRedactLineArtMethod::RemoveIfCovered,
    text: PdfRedactTextMethod::Remove,
};
const TEXT_ONLY_OPTIONS: PdfRedactOptions = PdfRedactOptions {
    image_method: PdfRedactImageMethod::None,
    line_art: PdfRedactLineArtMethod::None,
    ..COVER_OPTIONS
};

fn apply_redactions(doc: &mut PdfDocument, plans: &[PagePlan], pages: &mut [PageDone], _hooks: &Hooks, at: &mut u32) -> Result<(), CoreError> {
    doc.take_touched_spans().map_err(mu)?;
    for (plan, done) in plans.iter().zip(pages.iter_mut()) {
        *at = plan.index;
        #[cfg(test)]
        if _hooks.fail_redact_page == Some(plan.index) {
            return Err(CoreError::Internal("redaction hook".into()));
        }
        let mut page = doc.load_pdf_page(plan.page as i32).map_err(mu)?;
        let mut cover = String::new();
        // Sayaç iş parçacığına özgüdür; önceki bir işten kalan sayılmasın.
        doc.take_redact_anomalies().map_err(mu)?;
        for (text_only, options) in [(false, COVER_OPTIONS), (true, TEXT_ONLY_OPTIONS)] {
            let mut ours = Vec::new();
            for (draft, rect) in plan.drafts.iter().zip(&done.rects).filter(|(d, _)| (d.fill == Fill::TextOnly) == text_only) {
                let (display, pdf) = rects_of(&page, *rect, done.frame, done.rotation).map_err(mu)?;
                ours.push(page.add_redact_annotation(display).map_err(mu)?);
                let rgb = match draft.fill {
                    Fill::Black => "0 0 0",
                    Fill::White => "1 1 1",
                    Fill::TextOnly => continue,
                };
                cover.push_str(&format!("q {rgb} rg {} {} {} {} re f Q\n", pdf.x0, pdf.y0, pdf.x1 - pdf.x0, pdf.y1 - pdf.y0));
            }
            for annot in ours {
                if !annot.apply_redaction_with_options(options).map_err(|e| redaction_apply_error(e, plan.index))? {
                    return Err(CoreError::Internal("redaction not applied".into()));
                }
            }
        }
        if !cover.is_empty() {
            let mut page = doc.load_pdf_page(plan.page as i32).map_err(mu)?;
            // Sayfa içeriği dengesiz bırakıldıysa kaplama yanlış dönüşümde çizilmesin.
            page.wrap_contents(doc).map_err(mu)?;
            page.insert_contents(doc, cover.as_bytes(), true).map_err(mu)?;
        }
        done.record.touched = doc.take_touched_spans().map_err(mu)?;
        if doc.take_redact_anomalies().map_err(mu)? != 0 {
            return Err(CoreError::RedactUnsupportedContent(plan.index));
        }
    }
    Ok(())
}

/// Alan ağacı: gitmiş alan (kutusu kalmayan ya da kendisi kutu olan birleşik düğüm) ağaçtan, boş kalan üst düğümleriyle çıkar; kutusu
/// kalanın değer gösterimleri silinir; seçenek düğmesinin `/Opt`u kutularla hizalı kalır.
fn finish_fields(doc: &PdfDocument, found: &Found, prep: &FieldPrep, first: u32) -> Result<(), CoreError> {
    let mut surviving = HashSet::new();
    for f in &found.field_nodes {
        let o = node(doc, *f).map_err(mu)?;
        let no_kids = matches!(o.get_dict("Kids").map_err(mu)?.map(|k| k.len()).transpose().map_err(mu)?, Some(0));
        if no_kids || found.widgets.iter().any(|t| t.1 == *f) {
            remove_from_tree(doc, *f, 0).map_err(mu)?;
        } else {
            surviving.insert(*f);
        }
    }
    for (f, positions) in &prep.opt_edits {
        // Etkin `/Opt` (miras alınan ya da paylaşılan dizi olabilir) alana kopyalanır, silinen kutuların girdileri kopyadan çıkarılır;
        // özgün dizi yerinde değiştirilmez.
        let mut field = node(doc, *f).map_err(mu)?;
        let opt = field.get_dict_inheritable("Opt").map_err(mu)?.ok_or_else(|| CoreError::Internal("options vanished".into()))?;
        let opt = match opt.resolve().map_err(mu)? {
            Some(r) => r,
            None => opt,
        };
        let mut copy = doc.new_array().map_err(mu)?;
        for i in 0..opt.len().map_err(mu)? as i32 {
            if !positions.contains(&i) {
                copy.array_push(opt.get_array(i).map_err(mu)?.ok_or_else(|| CoreError::Internal("option vanished".into()))?).map_err(mu)?;
            }
        }
        field.dict_put("Opt", copy).map_err(mu)?;
    }
    if !settle_values(doc, &surviving, &found.field_nodes, &prep.origins).map_err(mu)? {
        return Err(CoreError::RedactUnsupportedContent(first));
    }
    Ok(())
}

impl Workspace {
    pub(crate) fn erase_edit_line(
        &self, index: u32, page_ref: PageRef, line: RectPt, _hooks: &Hooks,
    ) -> Result<(Source, Option<Applied>), CoreError> {
        use crate::edit_line::{correction_erase_area, correction_glyphs};
        use crate::produce::{annot_state, annots};
        use crate::EditRefusal;

        let src = &self.sources[page_ref.source as usize];
        if src.bytes.is_none() && crate::produce::stamp_of(&src.path) != src.stamp {
            return Err(CoreError::SourceChanged);
        }
        let page = page_ref.page;
        let number = page as i32;
        let size = src.sizes[page as usize];
        let (area, neighbours) = correction_erase_area(&src.doc, page_ref, size, line)?;
        let (mut doc, encrypted) = open_fresh(src)?;
        let rotation = marks_read::source_rotation(&src.doc, page)?;
        let native = RectPt { x: area.x0, y: area.y0, w: area.x1 - area.x0, h: area.y1 - area.y0 };
        let frame = rotate_rect(native, size, (360 - rotation) % 360);
        if unreachable_text_in(&doc, number, index, &[frame])?.is_some() {
            return Err(CoreError::RedactUnsupportedContent(index));
        }
        crate::redact_graph::prepare_correction_resources(&mut doc, number, index)?;
        let mut page_obj = doc.find_page(number).map_err(mu)?;
        let annots_before = annots(&page_obj).and_then(|items| items.iter().map(annot_state).collect::<R<Vec<_>>>())
            .map_err(|_| CoreError::EditRefused(EditRefusal::AnnotsChanged))?;
        let links = src.doc.links(page)?;
        let fields = crate::fields_read::read_page(&src.doc, page)?.fields;
        let saved = page_obj.get_dict("Annots").map_err(mu)?;
        // MuPDF silme sırasında bağlantıları ve FreeText açıklamalarını da kaldırabilir.
        page_obj.dict_delete("Annots").map_err(mu)?;
        page_obj.dict_delete("Thumb").map_err(mu)?;
        doc.take_touched_spans().map_err(mu)?;
        doc.take_redact_anomalies().map_err(mu)?;
        let applied = (|| -> R<bool> {
            let mut page = doc.load_pdf_page(number)?;
            let annot = page.add_redact_annotation(area)?;
            annot.apply_redaction_with_options(TEXT_ONLY_OPTIONS)
        })();
        doc.take_touched_spans().map_err(mu)?;
        if !applied.map_err(|e| redaction_apply_error(e, index))? {
            return Err(CoreError::EditRefused(EditRefusal::NeighbourGlyphs));
        }
        if doc.take_redact_anomalies().map_err(mu)? != 0 {
            return Err(CoreError::RedactUnsupportedContent(index));
        }
        page_obj.dict_delete("Annots").map_err(mu)?;
        if let Some(saved) = saved {
            page_obj.dict_put("Annots", saved).map_err(mu)?;
        }
        #[cfg(test)]
        if let Some(edit) = _hooks.after_line_erase {
            edit(&mut doc, number);
        }
        let copy = backup_source(Arc::new(write_source_copy(&mut doc, encrypted)?), src.path.clone(),
            src.password.as_ref().map(Secret::dup), Some(src.sizes.clone()), src.lineage, src.page_info_settings.clone())
            .ok().filter(|copy| copy.doc.page_count() == src.doc.page_count()).ok_or(CoreError::Corrupt)?;

        let actual = correction_glyphs(&copy.doc, page_ref, size)?;
        if actual.chars.len() != neighbours.len() || !unmatched_kept(&[actual], &neighbours).is_empty() {
            return Err(CoreError::EditRefused(EditRefusal::NeighbourGlyphs));
        }
        let reopened = PdfDocument::try_from(copy.doc.inner.clone()).map_err(mu)?;
        let verify_annots = || -> Result<bool, CoreError> {
            let after = annots(&reopened.find_page(number).map_err(mu)?).map_err(mu)?;
            let after: Vec<_> = after.iter().map(annot_state).collect::<R<_>>().map_err(mu)?;
            Ok(annots_before == after && links == copy.doc.links(page)?
                && fields == crate::fields_read::read_page(&copy.doc, page)?.fields)
        };
        if !verify_annots().unwrap_or(false) {
            return Err(CoreError::EditRefused(EditRefusal::AnnotsChanged));
        }
        let existing = self.applied.iter().find(|a| a.page == (page_ref.source, page));
        let adjusted = existing.map(|a| -> Result<Applied, CoreError> {
            let (before, _) = frame_lines_with(&src.doc, size, page, !a.rects.is_empty())?;
            let (after, _) = frame_lines_with(&copy.doc, size, page, !a.rects.is_empty())?;
            let already_missing: HashSet<_> = unmatched_kept(&before, &a.kept).into_iter().map(std::ptr::from_ref).collect();
            let erased: HashSet<_> = unmatched_kept(&after, &a.kept).into_iter().map(std::ptr::from_ref)
                .filter(|g| !already_missing.contains(g)).collect();
            let kept = a.kept.iter().filter(|g| !erased.contains(&std::ptr::from_ref(*g))).copied().collect();
            Ok(Applied { kept, ..a.clone() })
        }).transpose()?;
        Ok((copy, adjusted))
    }

    /// (silinmiş yer sayısı, kaldırılan nesne sayısı), listedeki sayfalar için; aynı kaynak sayfasının kopyaları bir kez sayılır.
    pub(crate) fn redacted_counts(&self) -> (u32, u32) {
        if self.applied.is_empty() {
            return (0, 0);
        }
        let listed: HashSet<MarkPage> = self.list.iter().map(|r| (r.source, r.page)).collect();
        self.applied.iter().filter(|a| listed.contains(&a.page)).fold((0, 0), |(p, o), a| (p + a.places, o + a.objects))
    }

    pub fn erase(&mut self) -> Result<EraseResult, CoreError> {
        self.erase_inner(false, &Hooks::default())
    }

    pub(crate) fn erase_confirmed(&mut self) -> Result<EraseResult, CoreError> {
        self.erase_inner(true, &Hooks::default())
    }

    fn analyse_page(&self, doc: &PdfDocument, source: u32, plan: &PagePlan, done: &mut PageDone) -> Result<(), CoreError> {
        let src = &self.sources[source as usize];
        let size = src.sizes[plan.page as usize];
        let with_cover = !done.record.rects.is_empty();
        let with_annots = if with_cover { frame_lines_with(&src.doc, size, plan.page, true)?.0 } else { Vec::new() };
        let mut removed: Vec<_> = done.record.rects.iter().filter_map(|r| removed_text(&with_annots, r, false)).collect();
        let kept_lines = if done.record.text_only_rects.is_empty() {
            with_annots
        } else {
            let content = frame_lines_with(&src.doc, size, plan.page, false)?.0;
            let page = doc.load_pdf_page(plan.page as i32).map_err(mu)?;
            let text = page.to_display_list(false).and_then(|l| l.to_text_page(TextPageFlags::IGNORE_ACTUALTEXT | TextPageFlags::COLLECT_STYLES)).map_err(mu)?;
            let mut clipped: Vec<MRect> = Vec::new();
            let mut visible = Vec::new();
            for block in text.blocks() {
                for line in block.lines() {
                    let quads = glyph_quads(line.chars().map(|c| crate::edit_line::native_quad(c.quad())));
                    for (c, glyph) in line.chars().zip(quads) {
                        if c.flags().contains(TextCharFlags::CLIPPED) {
                            clipped.push(MRect::from(c.quad()));
                        }
                        if c.char().is_some_and(|ch| !ch.is_whitespace()) && crate::edit_line::visible(c.flags(), c.argb()) {
                            let (x0, y0, x1, y1) = bounds(&glyph);
                            visible.push(MRect::new(x0, y0, x1, y1));
                        }
                    }
                }
            }
            let fields = crate::fields_read::read_page(&src.doc, plan.page)?.fields;
            let annots = text_only_annotation_rects(&page, &fields, self, source).map_err(mu)?;
            let pending = self.mark_snapshot.get(&(source, plan.page));
            let mut own_ocr = None;
            for (draft, rect) in plan.drafts.iter().zip(&done.rects).filter(|(draft, _)| draft.fill == Fill::TextOnly) {
                let (area, _) = rects_of(&page, *rect, done.frame, done.rotation).map_err(mu)?;
                if clipped.iter().any(|c| area.intersect(c).is_valid()) {
                    return Err(CoreError::RedactRefused { draft: draft.id, reason: RedactRefusal::ClipText });
                }
                if let Some(value) = removed_text(&content, rect, true) {
                    if !visible.iter().any(|&glyph| text_only_intersects(glyph, area)) {
                        // Bu programın eklediği katman, tarama piksellerine dokunmadan kaldırılabilir.
                        if own_ocr.is_none() {
                            own_ocr = Some(crate::ocr::own_ocr_text_bounds(&page).map_err(mu)?);
                        }
                        if !own_ocr.as_ref().is_some_and(|boxes| boxes.iter().any(|&glyph| text_only_intersects(glyph, area))) {
                            return Err(CoreError::RedactRefused { draft: draft.id, reason: RedactRefusal::ImageText });
                        }
                    }
                    removed.push(value);
                } else if !annots.iter().any(|a| hit(*a, area)) && !pending.is_some_and(|marks| marks.iter().any(|m| {
                    matches!(m.mark, Mark::TextBox { .. }) && touches(&m.mark, &[*rect]) && mark_text(&m.mark).is_some()
                })) {
                    return Err(CoreError::RedactRefused { draft: draft.id, reason: RedactRefusal::NoText });
                }
            }
            if with_cover { with_annots } else { content }
        };
        done.record.kept = kept_glyphs(&kept_lines, &done.record, done.frame);
        done.record.removed = removed;
        Ok(())
    }

    /// Bir kaynağın taslaklı sayfalarını taze bir kopyada siler ve belleğe yazar. Hata: `RedactFailed(liste sırası)`; MuPDF'in süzmediği
    /// içerik varsa `RedactUnsupportedContent(liste sırası)`.
    fn redact_source(&self, source: u32, plans: &[PagePlan], hooks: &Hooks, confirmed: bool) -> Result<SourceDone, CoreError> {
        let mut at = plans[0].index;
        self.redact_pages(source, plans, hooks, &mut at, confirmed).map_err(|e| match e {
            CoreError::RedactUnsupportedContent(_) | CoreError::RedactRefused { .. } | CoreError::CorrectionPending => e,
            // `at`: son işlenen taslaklı sayfa; sayfa döngülerinden sonraki hatalar (ağaç, süpürme, değişmez, yazma) son sayfayı bildirir.
            _ => CoreError::RedactFailed(at),
        })
    }

    /// Adımlar: reddedilecek içerik denetimi, kaynak hazırlığı, çözümleme, dokunulan kutular, silme, uygulama, alan ağacı, yazma.
    fn redact_pages(&self, source: u32, plans: &[PagePlan], hooks: &Hooks, at: &mut u32, confirmed: bool) -> Result<SourceDone, CoreError> {
        let src = &self.sources[source as usize];
        let (mut doc, encrypted) = open_fresh(src)?;
        let mut pages = Vec::new();
        // Desen ve yumuşak maske içeriği süzülemez: hiçbir şeye dokunmadan reddedilir.
        for plan in plans {
            *at = plan.index;
            let rects: Vec<RectPt> = plan.drafts.iter().map(|d| grow(d.rect)).collect();
            if let Some(i) = unreachable_text_in(&doc, plan.page as i32, plan.index, &rects)? {
                return Err(CoreError::RedactRefused { draft: plan.drafts[i].id, reason: RedactRefusal::UnreachableText });
            }
            let mut record = Applied { places: plan.drafts.len() as u32, ..Default::default() };
            for (draft, &rect) in plan.drafts.iter().zip(&rects) {
                match draft.fill {
                    Fill::TextOnly => record.text_only_rects.push(rect),
                    Fill::White | Fill::Black => record.rects.push(rect),
                }
            }
            if !record.rects.is_empty() && has_unfilterable_content(&doc, plan.page as i32).map_err(mu)? {
                return Err(CoreError::RedactUnsupportedContent(plan.index));
            }
            let rotation = marks_read::source_rotation(&src.doc, plan.page)?;
            let frame = crate::workspace::rotated(src.sizes[plan.page as usize], rotation);
            pages.push(PageDone { page: plan.page, frame, rotation, rects, record });
        }
        if pages.iter().any(|p| !p.record.text_only_rects.is_empty()) {
            let original = PdfDocument::try_from(src.doc.inner.clone()).map_err(mu)?;
            for (plan, done) in plans.iter().zip(&mut pages).filter(|(_, p)| !p.record.text_only_rects.is_empty()) {
                *at = plan.index;
                if let Err(err) = self.analyse_page(&original, source, plan, done) {
                    // İmza ve XFA reddi, metin bulunmasa da önce gelir.
                    find_touched(&original, src, plans, &mut pages, at)?;
                    *at = plan.index;
                    return Err(err);
                }
            }
        }
        let erased: Vec<i32> = plans.iter().map(|p| p.page as i32).collect();
        let list_index: Vec<u32> = plans.iter().map(|p| p.index).collect();
        // Silinen sayfaların özgün içeriğinden ulaşılan nesneler: silmeden sonra erişilebilirlik değişmezi bunlarla denetlenir.
        let originals = original_objects(&doc, &erased).map_err(mu)?;
        prepare_resources(&doc, &erased, &originals, &list_index)?;
        for (plan, done) in plans.iter().zip(&mut pages).filter(|(_, p)| p.record.text_only_rects.is_empty()) {
            *at = plan.index;
            self.analyse_page(&doc, source, plan, done)?;
        }
        // Silinen sayfanın küçük resmi eski piksellerle kalmasın; MuPDF `/Thumb`a dokunmaz.
        let mut before: Vec<HashSet<i32>> = Vec::new();
        for plan in plans {
            doc.find_page(plan.page as i32).map_err(mu)?.dict_delete("Thumb").map_err(mu)?;
            before.push(annot_refs(&doc, plan.page as i32).map_err(mu)?);
        }
        let found = find_touched(&doc, src, plans, &mut pages, at)?;
        let prep = prepare_fields(&mut doc, &found)?;
        let mut dead = self.delete_touching(&mut doc, source, plans, &mut pages, &found, at)?;
        if !confirmed && pages.iter().any(|page| {
            self.mark_snapshot.get(&(source, page.page)).is_some_and(|marks| marks.iter().any(|m| {
                matches!(m.mark, Mark::TextBox { bake: true, .. })
                    && (touches(&m.mark, &page.rects) || erase_pending_correction(&m.mark, &page.record.removed))
            }))
        }) {
            return Err(CoreError::CorrectionPending);
        }
        apply_redactions(&mut doc, plans, &mut pages, hooks, at)?;
        finish_fields(&doc, &found, &prep, plans[0].index)?;
        // Silinen her nesne (açıklama, açılır not, form kutusu ve MuPDF'in kaldırdığı bağlantılar: sayfa `/Annots` farkı) için belgenin
        // her yerindeki başvurular süpürülür; sonra hiçbirinin ulaşılabilir olmadığı doğrulanır.
        for (plan, earlier) in plans.iter().zip(&before) {
            dead.extend(earlier.difference(&annot_refs(&doc, plan.page as i32).map_err(mu)?).copied());
        }
        let reachable = purge_dead(&doc, &mut dead).map_err(mu)?;
        check_invariant(&doc, &originals, &list_index, &reachable)?;
        #[cfg(test)]
        if let Some(edit) = hooks.after_redact {
            edit(&mut doc, plans[0].page as i32);
        }
        // `garbage 1`: eski içerik akışları atılır, nesne numaraları korunur (`garbage 2` ve üstü numaraları değiştirir).
        let bytes = write_source_copy(&mut doc, encrypted)?;
        Ok(SourceDone { bytes, pages, fields: found.names })
    }

    /// Alana dokunan açıklamalar (FreeText ve bağlantı dışında MuPDF silmez), form kutuları ve bekleyen eklemeler. Açıklamalar tutamak
    /// sırasıyla silinir (doğrudan açıklamaların nesne numarası 0'dır, numarayla aranamaz). Döner: silinen nesne numaraları.
    fn delete_touching(&self, doc: &mut PdfDocument, source: u32, plans: &[PagePlan], pages: &mut [PageDone], found: &Found, at: &mut u32) -> Result<HashSet<i32>, CoreError> {
        let mut dead: HashSet<i32> = HashSet::new();
        for (plan, done) in plans.iter().zip(pages) {
            *at = plan.index;
            let mut page = doc.load_pdf_page(plan.page as i32).map_err(mu)?;
            let areas: Vec<MRect> = done.rects.iter().map(|r| rects_of(&page, *r, done.frame, done.rotation).map(|x| x.0)).collect::<R<_>>().map_err(mu)?;
            let pending = self.mark_snapshot.get(&(source, plan.page)).map(|m| m.as_slice()).unwrap_or_default();
            let (touching, outside): (Vec<_>, Vec<_>) = pending.iter().partition(|m| touches(&m.mark, &done.rects));
            let file_obj = |m: &&crate::marks::PlacedMark| if let Origin::File { obj } = m.origin { Some(obj) } else { None };
            let forced: HashSet<i32> = touching.iter().filter_map(file_obj).collect();
            // Alandan dışarı taşınmış dosya notu: özgün nesnesi (dikdörtgeni alana değiyorsa) silinir ama taşınan ek korunur (kopyada
            // `Origin::New` olur); nesne olarak sayılmaz, metni silinmiş sayılmaz.
            let moved_out: HashSet<i32> = outside.iter().filter_map(file_obj).collect();
            let mut found_annots: Vec<(usize, i32, Option<String>, Option<i32>)> = Vec::new();
            for (position, a) in page.annotations().enumerate() {
                if matches!(a.r#type().map_err(mu)?, mupdf::pdf::PdfAnnotationType::Widget) {
                    continue;
                }
                let xref = a.xref().map_err(mu)?;
                let hit_now = (xref > 0 && forced.contains(&xref)) || {
                    let r = a.rect().map_err(mu)?;
                    areas.iter().any(|x| hit(r, *x))
                };
                if hit_now {
                    let popup = match a.object().get_dict("Popup").map_err(mu)? {
                        Some(p) => indirect_of(&p).map_err(mu)?,
                        None => None,
                    };
                    found_annots.push((position, xref, a.contents().map_err(mu)?.map(str::to_owned), popup));
                }
            }
            // Taşınmış notun açılır notu da sayılmaz.
            let quiet: HashSet<i32> = moved_out.iter().copied().chain(found_annots.iter().filter(|f| moved_out.contains(&f.1)).filter_map(|f| f.3)).collect();
            for (position, xref, contents, popup) in found_annots.into_iter().rev() {
                let a = page.annotations().nth(position).ok_or_else(|| CoreError::Internal("annotation vanished".into()))?;
                page.delete_annotation(a).map_err(mu)?;
                dead.extend(Some(xref).filter(|x| *x > 0));
                dead.extend(popup);
                if !quiet.contains(&xref) {
                    done.record.objects += 1;
                    done.record.removed.extend(contents.map(|c| c.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|c| !c.is_empty()));
                }
            }
            for (_, xref, position) in found.widgets.iter().filter(|(p, _, _)| *p == plan.page).rev() {
                let w = page.widgets().nth(*position).ok_or_else(|| CoreError::Internal("widget vanished".into()))?;
                page.delete_widget(w).map_err(mu)?;
                dead.insert(*xref);
                done.record.objects += 1;
            }
            // Bekleyen (kaydedilmemiş) eklemeler: yeni olan alana girdiyse bir nesne sayılır; metinleri silinen metne yazılır. Dosya
            // kökenli olanın PDF nesnesi yukarıda silindi ve sayıldı; yalnız düzenlenmiş bekleyen metni eklenir.
            for m in touching {
                if matches!(m.origin, Origin::New) {
                    done.record.objects += 1;
                }
                if let Some(text) = mark_text(&m.mark) {
                    if !done.record.removed.contains(&text) {
                        done.record.removed.push(text);
                    }
                }
            }
            done.record.objects += outside.iter().filter(|m| erase_pending_correction(&m.mark, &done.record.removed)).count() as u32;
        }
        Ok(dead)
    }

    #[cfg(test)]
    pub(crate) fn erase_with(&mut self, hooks: &Hooks) -> Result<EraseResult, CoreError> {
        self.erase_inner(false, hooks)
    }

    fn erase_inner(&mut self, confirmed: bool, hooks: &Hooks) -> Result<EraseResult, CoreError> {
        // Listedeki her kaynak sayfası bir kez: kopyalar taslakları paylaşır.
        let mut plans: BTreeMap<u32, Vec<PagePlan>> = BTreeMap::new();
        let mut seen = HashSet::new();
        for (index, r) in self.list.iter().enumerate() {
            let key = (r.source, r.page);
            if let Some(drafts) = self.drafts.get(&key).filter(|d| !d.is_empty()).filter(|_| seen.insert(key)) {
                plans.entry(r.source).or_default().push(PagePlan { page: r.page, index: index as u32, drafts: Arc::clone(drafts) });
            }
        }
        if plans.is_empty() {
            return Ok(EraseResult { info: self.info(), drafts: self.drafts(), dropped_history: false });
        }
        for &s in plans.keys() {
            let src = &self.sources[s as usize];
            if src.bytes.is_none() && crate::produce::stamp_of(&src.path) != src.stamp {
                return Err(CoreError::SourceChanged);
            }
        }
        // Hepsi-ya-hiç: önce bütün kopyalar kurulur ve denetlenir, çalışma alanına hiçbir şey yazılmaz.
        let mut done: Vec<(u32, Source, SourceDone)> = Vec::new();
        let mut file_objects: HashMap<MarkPage, Vec<(mupdf::pdf::PdfAnnotationType, i32)>> = HashMap::new();
        for (&s, list) in &plans {
            let first = list[0].index;
            let out = self.redact_source(s, list, hooks, confirmed)?;
            let src = &self.sources[s as usize];
            let mut out = out;
            let copy = backup_source(Arc::new(std::mem::take(&mut out.bytes)), src.path.clone(), src.password.as_ref().map(Secret::dup), Some(src.sizes.clone()), src.lineage, src.page_info_settings.clone())
                .ok().filter(|c| c.doc.page_count() as usize == src.sizes.len())
                .ok_or(CoreError::RedactFailed(first))?;
            for (plan, page) in list.iter().zip(&mut out.pages) {
                let size = src.sizes[plan.page as usize];
                let earlier = self.applied.iter().find(|a| a.page == (s, plan.page)).map(|a| a.removed.clone()).unwrap_or_default();
                page.record.left = check_page(&copy.doc, size, plan.page, &page.record, &earlier)
                    .map_err(|_| partial_letter(&src.doc, &copy.doc, size, plan, &page.record).unwrap_or(CoreError::RedactFailed(plan.index)))?;
                // Yalnız sayfa içeriği; `src` bu turdan önceki hâldir (önceki Sil'ler dahil).
                let content = |doc: &Document| frame_lines_with(doc, size, plan.page, false).map(|x| x.0).map_err(|_| CoreError::RedactFailed(plan.index));
                if gained_glyph(&content(&src.doc)?, &content(&copy.doc)?) {
                    return Err(CoreError::RedactFailed(plan.index));
                }
                // Bağımsız son kapı: yorumlayıcının çizdiği harflerden biri hâlâ alanda mı?
                let left = painted_left(&copy.doc.inner, plan.page as i32, page.rotation, &page.record).map_err(|_| CoreError::RedactFailed(plan.index))?;
                if let Some((at, near)) = left {
                    if !near {
                        return Err(CoreError::RedactUnsupportedContent(plan.index));
                    }
                    let text_only = at >= page.record.rects.len();
                    let nth = if text_only { at - page.record.rects.len() } else { at };
                    let draft = plan.drafts.iter().filter(|d| (d.fill == Fill::TextOnly) == text_only).nth(nth);
                    return Err(draft.map_or(CoreError::RedactFailed(plan.index), |d| CoreError::RedactRefused { draft: d.id, reason: RedactRefusal::PartialLetter }));
                }
            }
            // Bekleyen eklemesi olan sayfanın silinmiş kopyadaki dosya açıklamaları: okunamazsa bayat ekleme taşımak yerine Sil başarısız olur.
            for plan in list.iter().filter(|p| self.mark_snapshot.contains_key(&(s, p.page))) {
                let objects = marks_read::source_objects_strict(&copy.doc, plan.page).map_err(|_| CoreError::RedactFailed(plan.index))?;
                file_objects.insert((s, plan.page), objects);
            }
            done.push((s, copy, out));
        }
        self.commit_erase(done, &plans, &file_objects)
    }

    fn commit_erase(&mut self, done: Vec<(u32, Source, SourceDone)>, plans: &BTreeMap<u32, Vec<PagePlan>>, file_objects: &HashMap<MarkPage, Vec<(mupdf::pdf::PdfAnnotationType, i32)>>) -> Result<EraseResult, CoreError> {
        let mut copy_of: HashMap<u32, u32> = HashMap::new();
        let mut records = Vec::new();
        let mut names: HashMap<u32, HashSet<String>> = HashMap::new();
        let mut page_rects = HashMap::new();
        let old_list = self.list.clone();
        let old_marks = Arc::clone(&self.mark_snapshot);
        let old_fields = Arc::clone(&self.field_snapshot);
        let old_drafts = Arc::clone(&self.drafts);
        let old_applied = Arc::clone(&self.applied);
        self.history.push(self.state());
        for (s, copy, out) in done {
            let index = self.sources.len() as u32;
            self.sources.push(copy);
            copy_of.insert(s, index);
            let touched: Vec<u32> = out.pages.iter().map(|page| page.page).collect();
            self.carry_to_copy(s, index, &touched);
            names.insert(s, out.fields);
            for page in out.pages {
                page_rects.insert((s, page.page), records.len());
                records.push((page.rects, Applied { page: (index, page.page), ..page.record }));
            }
        }
        self.list = old_list.iter().map(|r| PageRef { source: *copy_of.get(&r.source).unwrap_or(&r.source), ..*r }).collect();
        let listed: HashSet<MarkPage> = old_list.iter().map(|r| (r.source, r.page)).collect();
        // Uygulanan taslaklar çıkar; listede olmayan sayfaların taslakları kalır.
        let mut drafts = (*old_drafts).clone();
        for (s, list) in plans {
            for plan in list {
                drafts.remove(&(*s, plan.page));
            }
        }
        self.drafts = Arc::new(drafts);
        // Bekleyen eklemeler: listedeki sayfalar kopyaya geçer; alana dokunanlar ve silinen dosya açıklamalarının kökenlisi düşer.
        let mut marks = MarkSnapshot::new();
        for (key, pending) in old_marks.iter() {
            let Some(&copy) = copy_of.get(&key.0).filter(|_| listed.contains(key)) else {
                marks.insert(*key, Arc::clone(pending));
                continue;
            };
            let Some(&record) = page_rects.get(key) else {
                marks.insert((copy, key.1), Arc::clone(pending));
                continue;
            };
            let (rects, record) = &records[record];
            let objects = file_objects.get(key);
            // Silinmiş kopyada nesnesi kalmayan (alandan dışarı taşınmış) dosya kökenli ek korunur ve `Origin::New` olur (2A kuralı).
            let kept: Vec<_> = pending
                .iter()
                .filter(|m| !touches(&m.mark, rects) && !erase_pending_correction(&m.mark, &record.removed))
                .cloned()
                .map(|mut m| {
                    if let (Origin::File { obj }, Some(objects)) = (m.origin, objects) {
                        if !objects.iter().any(|(_, o)| *o == obj) {
                            m.origin = Origin::New;
                        }
                    }
                    m
                })
                .collect();
            // Dosyada silinecek bir şey kalmadıysa boş girdi gereksizdir.
            if !(kept.is_empty() && objects.as_ref().is_some_and(|o| o.is_empty())) {
                marks.insert((copy, key.1), Arc::new(kept));
            }
        }
        self.set_snapshot(Arc::new(marks));
        // Alan değerleri: etkilenen her alanın bekleyen değeri düşer (kutusu kalsa bile); öbürleri kopyaya geçer.
        let mut fields = FieldSnapshot::new();
        for ((s, name, class), value) in old_fields.iter() {
            match copy_of.get(s) {
                Some(_) if names.get(s).is_some_and(|n| n.contains(name)) => {}
                Some(&copy) => {
                    fields.insert((copy, name.clone(), *class), Arc::clone(value));
                }
                None => {
                    fields.insert((*s, name.clone(), *class), Arc::clone(value));
                }
            }
        }
        self.set_field_snapshot(Arc::new(fields));
        // Sil kayıtları: eski kaynağa bağlı kayıtlar kopyaya taşınır; aynı sayfanın ikinci silmesi birleşir.
        let mut applied: Vec<Applied> = old_applied
            .iter()
            .cloned()
            .map(|mut a| {
                if let Some(&c) = copy_of.get(&a.page.0) {
                    a.page.0 = c;
                }
                a
            })
            .collect();
        for (_, new) in records {
            match applied.iter_mut().find(|a| a.page == new.page) {
                Some(old) => {
                    old.places += new.places;
                    old.objects += new.objects;
                    old.removed.extend(new.removed);
                    old.rects.extend(new.rects);
                    old.text_only_rects.extend(new.text_only_rects);
                    // Kalan harfler yalnız son kopyayı yansıtır.
                    old.kept = new.kept;
                    // Yeni sayım önceki dizgileri de kapsar (son kopyada tam sayım).
                    old.left = new.left;
                }
                None => applied.push(new),
            }
        }
        self.applied = Arc::new(applied);
        if !self.corrected_sources.is_empty() {
            self.corrected_sources = Arc::new(self.corrected_sources.iter().map(|s| *copy_of.get(s).unwrap_or(s)).collect());
        }
        self.release_unreferenced();
        self.prune_temp();
        let mut dropped_history = false;
        while self.backup_bytes().saturating_add(self.image_bytes(&self.referenced_images())) > self.backup_limit && self.history.drop_oldest() {
            dropped_history = true;
            self.release_unreferenced();
        }
        Ok(EraseResult { info: self.info(), drafts: self.drafts(), dropped_history })
    }
}

fn erase_pending_correction(mark: &Mark, removed: &[String]) -> bool {
    matches!(mark, Mark::TextBox { bake: true, text, .. } if removed.iter()
        .any(|needle| crate::redact_verify::increases_occurrences("", text, needle)))
}

pub(crate) fn write_source_copy(doc: &mut PdfDocument, encrypted: bool) -> Result<Vec<u8>, CoreError> {
    let mut write = PdfWriteOptions::default();
    write.set_encryption(if encrypted { Encryption::Keep } else { Encryption::None }).set_garbage_level(1).set_incremental(false).set_compress(true);
    let mut bytes = Vec::new();
    doc.write_to_with_options(&mut bytes, write).map_err(mu)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::TextChar;
    use crate::PointPt;

    fn line(chars: &[(char, f32)]) -> Vec<TextLine> {
        let p = |x, y| PointPt { x, y };
        let glyph = |&(c, x): &(char, f32)| TextChar { c, synthetic: c == ' ', quad: QuadPt { ul: p(x, 0.), ur: p(x + 5., 0.), ll: p(x, 10.), lr: p(x + 5., 10.) } };
        vec![TextLine { chars: chars.iter().map(glyph).collect() }]
    }

    #[test]
    fn gained_glyph_sees_moved_and_duplicated_letters() {
        let before = line(&[('V', 0.), ('e', 6.), ('e', 6.)]);
        assert!(!gained_glyph(&before, &line(&[('e', 6.), ('e', 6.005), (' ', 90.)])));
        assert!(gained_glyph(&before, &line(&[('V', 40.)])));
        assert!(gained_glyph(&before, &line(&[('V', 0.), ('V', 0.)])));
    }

    /// Unicode'u boşluk olan gerçek glif (uydurma değil) denetimlerde harf sayılır.
    #[test]
    fn real_space_glyph_counts_as_a_letter() {
        let at = |x: f32| {
            let mut lines = line(&[(' ', x)]);
            lines[0].chars[0].synthetic = false;
            lines
        };
        assert!(gained_glyph(&at(0.), &at(40.)));
        assert!(letter_in_rects(&at(0.), &[RectPt { x: 0., y: 0., w: 5., h: 10. }]));
    }
}
