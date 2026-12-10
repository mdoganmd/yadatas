//! Alan değerlerini geçici (tek sayfalık) belgedeki alan açıklamalarına yazma ve görünüm üretme (Task 4).
//! Yazı, açılır liste ve liste kutusunun görünümünü 2A yazı tipi yoluyla biz üretiriz (Arial, yedek Segoe UI; MuPDF'in kendi görünümü
//! ğ ş ı İ içeren tek satırı kırpıyor, liste kutusunu boş bırakıyor). Alanlara nesne numarasıyla (`xref`) gidilir: `PdfObject::clone()`
//! derin kopya aldığı için tutamak saklanmaz, her yazıda canlı nesne yeniden alınır.
//! Değer (`/V`, `/I`) alan düğümüne (`/T` taşıyan nesne) bir kez, görünüm ve durum (`/AP`, `/AS`) her kutuya yazılır.
use crate::edit::PageRef;
use crate::fields::{FieldKind, FieldSnapshot, FieldValue, FieldView};
use crate::workspace::Workspace;
use crate::CoreError;
use crate::marks::FontName;
use crate::render::marks_draw::{appearance, array, invalid, layout, Face, FontCache, FontFaces, Glyph, LINE_HEIGHT};
use crate::render::{capped_scale, graft_item, rotated_ctm, temp_base};
use crate::Document;
use mupdf::pdf::{PdfDocument, PdfObject};
use mupdf::{DisplayList, Matrix};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

type R<T> = Result<T, mupdf::Error>;

#[cfg(test)]
thread_local! {
    /// Yalnız testler: bu kaynak kutusunun yazımını başarısız kılar (hata yalıtımını denemek için).
    pub(crate) static FAIL_WRITE: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
    /// Yalnız testler: üretilen (önbellekten gelmeyen) görünüm sayısı.
    /// Yalnız testler: `/NeedAppearances` için katalog okuma sayısı.
    pub(crate) static NEED_PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static AP_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Geçici belgedeki alan düğümü kopyaları: kaynak alan düğümü numarası → kopya numarası (alt kutular tek kopyayı paylaşır).
pub(crate) type FieldNodes = HashMap<i32, i32>;

/// Yazılacak bir kutu: geçici belgedeki alan düğümü ve kutu nesne numaraları, kutunun bilgisi ve görünen değeri.
pub(crate) struct Item<'a> {
    /// Kaynak belge numarası (görünüm önbelleği anahtarı).
    pub source: u32,
    pub field: i32,
    pub widget: i32,
    pub view: &'a FieldView,
    pub value: &'a FieldValue,
}

/// Üretilmiş görünüm: belgeden bağımsız (akış içeriği, ölçüler, yazı tipleri). Aynı (kutu, değer) için yeniden üretilmez.
pub(crate) struct Cached {
    w: f32,
    h: f32,
    matrix: Option<[f32; 6]>,
    content: String,
    /// Yalnız onay kutusu ve seçenek düğmesi: kapalı durumun içeriği (`content` açık durumdur).
    off: String,
    faces: Option<(Face, Option<Face>)>,
    uses_fallback: bool,
    /// İki yazı tipinde de bulunmayan harf var (Task 5: `WriteWarning::FontFallback`).
    missing: bool,
}

pub(crate) struct ApEntry {
    view: FieldView,
    value: FieldValue,
    cached: Arc<Cached>,
}

/// (kaynak, kaynak kutu nesnesi) → son üretilen görünüm.
pub(crate) type ApCache = HashMap<(u32, i32), ApEntry>;

/// Bir sayfada çizimde yazılacak kutular, seçenek düğmesi/onay kutusu gruplarının değeri ((ad, tür sınıfı) → seçili açık durum)
/// ve görünümlerin yeniden üretilmesi gerekip gerekmediği (`/NeedAppearances`).
#[derive(Default)]
pub(crate) struct Shown {
    pub items: Vec<(FieldView, FieldValue)>,
    pub groups: HashMap<(String, u8), Option<String>>,
    pub regenerate: bool,
}

/// Çizim için alan değerleri: yazılacak kutular, görünüm önbelleği ve (çıktı) yazılamayan kutu sayısı.
pub(crate) struct FieldDraw<'a> {
    pub source: u32,
    pub shown: &'a Shown,
    pub aps: &'a mut ApCache,
    pub failed: usize,
}

/// `/T` zincirinden tam ad (nokta ile birleşik); zincir 32 halkayla sınırlıdır (döngüde kesilir). Hiç `/T` yoksa `None`.
pub(crate) fn full_name(widget: &PdfObject) -> R<Option<String>> {
    let own = |node: &PdfObject| -> R<Option<String>> {
        node.get_dict("T")?.filter(|t| t.is_string().unwrap_or(false)).map(|t| t.as_string()).transpose()
    };
    let mut parts: Vec<String> = own(widget)?.into_iter().collect();
    let mut parent = widget.get_dict("Parent")?;
    for _ in 0..32 {
        let Some(node) = parent else { break };
        parts.extend(own(&node)?);
        parent = node.get_dict("Parent")?;
    }
    parts.reverse();
    Ok((!parts.is_empty()).then(|| parts.join(".")))
}

/// Alt kutunun alan düğümü: kutunun kendi `/T`'si yoksa `/T` taşıyan en yakın ata (derinlik 32). Kutu kendi alanıysa `None`.
pub(crate) fn terminal_parent(widget: &PdfObject) -> R<Option<PdfObject>> {
    let has_t = |n: &PdfObject| -> R<bool> { Ok(n.get_dict("T")?.is_some_and(|t| t.is_string().unwrap_or(false))) };
    if has_t(widget)? {
        return Ok(None);
    }
    let mut parent = widget.get_dict("Parent")?;
    for _ in 0..32 {
        let Some(node) = parent else { break };
        if has_t(&node)? {
            return Ok(Some(node));
        }
        parent = node.get_dict("Parent")?;
    }
    Ok(None)
}

/// Geçici belgedeki kutu kopyasının alan düğümü numarası: üstündeki kopya düğümü, yoksa kutunun kendisi.
pub(crate) fn field_of(copy: &PdfObject, own: i32) -> i32 {
    let has_t = copy.get_dict("T").ok().flatten().is_some();
    copy.get_dict("Parent").ok().flatten().and_then(|p| p.as_indirect().ok()).filter(|_| !has_t).unwrap_or(own)
}

/// Kaynakta `/AcroForm /NeedAppearances true` mu: görüntüleyici bütün görünümleri yeniden üretmeli, dosyadakilere güvenilmez.
pub(crate) fn needs_appearances(doc: &Document) -> bool {
    #[cfg(test)]
    NEED_PROBES.with(|c| c.set(c.get() + 1));
    PdfDocument::try_from(doc.inner.clone())
        .ok()
        .and_then(|p| p.catalog().ok())
        .and_then(|c| c.get_dict("AcroForm").ok().flatten())
        .and_then(|f| f.get_dict("NeedAppearances").ok().flatten())
        .and_then(|v| v.as_bool().ok())
        .unwrap_or(false)
}

/// Görünümünü kendimizin üretebildiği kutu türleri (düğme ve imza değil).
pub(crate) fn drawable(kind: &FieldKind) -> bool {
    !matches!(kind, FieldKind::Button | FieldKind::Signature)
}

/// Verilen kutulara değer ve görünüm yazar. Yazılamayan kutu yalnız atlanır (2A hata yalıtımı); her kutu için
/// `Ok(eksik harf var mı)` ya da hata döner.
pub(crate) fn apply_values(
    doc: &mut PdfDocument,
    items: &[Item],
    shown: &Shown,
    fonts: &mut FontCache,
    aps: &mut ApCache,
    own: Option<&mut HashMap<i32, i32>>,
) -> Vec<R<bool>> {
    let form_da = doc
        .catalog()
        .ok()
        .and_then(|c| c.get_dict("AcroForm").ok().flatten())
        .and_then(|f| f.get_dict("DA").ok().flatten())
        .and_then(|d| d.as_string().ok())
        .unwrap_or_default();
    // Grubun değeri alanın değerinden gelir (başka sayfadaki seçili kardeş de sayılır); bilinmiyorsa sayfadaki kutulardan.
    let mut group_on: HashMap<i32, Option<String>> = HashMap::new();
    for item in items {
        if let FieldValue::Toggle(chosen) = item.value {
            let slot = group_on.entry(item.field).or_insert(None);
            if chosen.is_some() {
                slot.clone_from(chosen);
            }
            if let Some(group) = shown.groups.get(&(item.view.name.clone(), crate::fields::class(&item.view.kind))) {
                slot.clone_from(group);
            }
        }
    }
    let mut writer = Writer { fonts, aps, own, form_da, group_on, wrote: HashSet::new(), regenerate: shown.regenerate };
    items.iter().map(|item| writer.write(doc, item)).collect()
}

/// Görünümün ortak ölçüleri: kutu boyu (döndürülmüşse yer değiştirmiş), çerçeve komutları, yazı rengi (`/DA`).
struct Look {
    w: f32,
    h: f32,
    /// `/MK /R` döndürmesi için görünüm matrisi.
    matrix: Option<[f32; 6]>,
    frame: String,
    border: f32,
    /// Yazı rengi (dolgu komutu), örn. `0 g`.
    ink: String,
    size: f32,
    align: u8,
    /// Liste kutusunun ilk görünen satırı (`/TI`).
    top: usize,
}

fn number(array: &PdfObject, i: i32) -> R<f32> {
    array.get_array(i)?.ok_or_else(|| invalid("short array"))?.as_float()
}

/// `/MK` renk dizisi (1, 3 ya da 4 sayı) → boyama komutu; boş dizi şeffaf.
fn color_op(array: Option<PdfObject>, stroke: bool) -> R<Option<String>> {
    let Some(array) = array.filter(|a| a.is_array().unwrap_or(false)) else { return Ok(None) };
    let n = array.len()?;
    let (letters, count) = match (n, stroke) {
        (1, false) => ("g", 1),
        (3, false) => ("rg", 3),
        (4, false) => ("k", 4),
        (1, true) => ("G", 1),
        (3, true) => ("RG", 3),
        (4, true) => ("K", 4),
        _ => return Ok(None),
    };
    let mut out = String::new();
    for i in 0..count {
        write!(out, "{:.4} ", number(&array, i)?).expect("write to string");
    }
    Ok(Some(format!("{out}{letters}")))
}

/// `/DA` içindeki son yazı rengi komutu (`g`, `rg`, `k`); yoksa siyah.
fn ink_of(da: &str) -> String {
    let tokens: Vec<&str> = da.split_whitespace().collect();
    let mut ink = "0 g".to_string();
    for (i, token) in tokens.iter().enumerate() {
        let count = match *token {
            "g" => 1,
            "rg" => 3,
            "k" => 4,
            _ => continue,
        };
        if let Some(args) = i.checked_sub(count).map(|from| &tokens[from..i]) {
            let nums: Vec<f32> = args.iter().filter_map(|t| t.parse::<f32>().ok()).filter(|v| v.is_finite()).collect();
            if nums.len() == count {
                ink = format!("{} {token}", nums.iter().map(|v| format!("{v:.4}")).collect::<Vec<_>>().join(" "));
            }
        }
    }
    ink
}

/// Dolgu komutunun çizgi karşılığı (`0 g` → `0 G`).
fn stroke_of(ink: &str) -> String {
    match ink.rsplit_once(' ') {
        Some((args, "g")) => format!("{args} G"),
        Some((args, "rg")) => format!("{args} RG"),
        Some((args, "k")) => format!("{args} K"),
        _ => "0 G".into(),
    }
}

/// `/MK /R` (90, 180, 270) için görünüm matrisi; `w`, `h` kutunun sayfadaki boyudur. Görünümün kendi alanı 90/270'te yer değiştirir.
fn rotation_matrix(rotation: i32, w: f32, h: f32) -> Option<[f32; 6]> {
    match rotation {
        90 => Some([0., 1., -1., 0., w, 0.]),
        180 => Some([-1., 0., 0., -1., w, h]),
        270 => Some([0., -1., 1., 0., 0., h]),
        _ => None,
    }
}

fn look_of(widget: &PdfObject, view: &FieldView, form_da: &str) -> R<Look> {
    let rect = widget.get_dict("Rect")?.ok_or_else(|| invalid("no rect"))?;
    let (x0, y0, x1, y1) = (number(&rect, 0)?, number(&rect, 1)?, number(&rect, 2)?, number(&rect, 3)?);
    let (page_w, page_h) = ((x1 - x0).abs(), (y1 - y0).abs());
    if !(page_w.is_finite() && page_h.is_finite() && page_w > 0. && page_h > 0.) {
        return Err(invalid("empty rect"));
    }
    let mk = widget.get_dict("MK")?.filter(|m| m.is_dict().unwrap_or(false));
    let rotation = mk.as_ref().map(|m| m.get_dict("R")).transpose()?.flatten().and_then(|r| r.as_int().ok()).unwrap_or(0).rem_euclid(360);
    let rotation = if rotation % 90 == 0 { rotation } else { 0 };
    let (w, h) = if matches!(rotation, 90 | 270) { (page_h, page_w) } else { (page_w, page_h) };
    let background = color_op(mk.as_ref().map(|m| m.get_dict("BG")).transpose()?.flatten(), false)?;
    let stroke = color_op(mk.as_ref().map(|m| m.get_dict("BC")).transpose()?.flatten(), true)?;
    let bs = widget.get_dict("BS")?.filter(|b| b.is_dict().unwrap_or(false));
    let width = match bs.as_ref().map(|b| b.get_dict("W")).transpose()?.flatten() {
        Some(v) => v.as_float().unwrap_or(1.),
        None => 1.,
    };
    let underline = bs.as_ref().map(|b| b.get_dict("S")).transpose()?.flatten().and_then(|s| s.as_name().ok()).as_deref() == Some(b"U");
    let border = if stroke.is_some() { width.clamp(0., (w.min(h) / 4.).max(0.)) } else { 0. };
    let mut frame = String::new();
    if let Some(op) = background {
        writeln!(frame, "{op}\n0 0 {w:.4} {h:.4} re f").expect("write to string");
    }
    if let (Some(op), true) = (stroke, border > 0.) {
        if underline {
            writeln!(frame, "{op}\n{border:.4} w\n0 {:.4} m {w:.4} {:.4} l S", border / 2., border / 2.).expect("write to string");
        } else {
            writeln!(frame, "{op}\n{border:.4} w\n{:.4} {:.4} {:.4} {:.4} re S", border / 2., border / 2., w - border, h - border).expect("write to string");
        }
    }
    let own_da = widget.get_dict_inheritable("DA")?.and_then(|d| d.as_string().ok());
    let top = widget.get_dict_inheritable("TI")?.and_then(|t| t.as_int().ok()).unwrap_or(0).max(0) as usize;
    Ok(Look {
        w,
        h,
        matrix: rotation_matrix(rotation, page_w, page_h),
        frame,
        border,
        ink: ink_of(own_da.as_deref().unwrap_or(form_da)),
        size: view.font_size,
        align: view.align,
        top,
    })
}

type Faces = (Face, Option<Face>);

fn faces_of(fonts: &mut FontCache) -> R<Faces> {
    fonts.faces.resolve(Face(FontName::Arial, false, false))
}

/// (yükselen, alçalan) birincil yazı tipinin ölçüleri; `descender` negatif.
fn metrics(fonts: &FontCache, faces: Faces) -> R<(f32, f32)> {
    let font = fonts.faces.font(faces.0)?;
    Ok((font.ascender(), font.descender()))
}

fn lay(fonts: &FontCache, faces: Faces, miss: &mut bool, text: &str, size: f32, width: f32) -> R<Vec<Vec<Glyph>>> {
    let fallback = faces.1.map(|f| fonts.faces.font(f)).transpose()?;
    let laid = layout(text, fonts.faces.font(faces.0)?, fallback, size, width)?;
    *miss |= laid.missing;
    Ok(laid.lines)
}

fn line_width(line: &[Glyph]) -> f32 {
    line.iter().map(|g| g.advance).sum()
}

/// Kutu yüksekliğine göre otomatik yazı boyu (tek satır, kutucuk, liste satırı).
fn auto_size(look: &Look, asc: f32, desc: f32) -> f32 {
    ((look.h - 2. * look.border - 2.) / (asc - desc)).clamp(4., 12.)
}

/// Bir satırın kutudaki sol kenarı (`/Q` hizası).
fn aligned(look: &Look, pad: f32, width: f32) -> f32 {
    match look.align {
        1 => ((look.w - width) / 2.).max(pad),
        2 => (look.w - pad - width).max(pad),
        _ => pad,
    }
}

struct Placed {
    x: f32,
    y: f32,
    glyphs: Vec<Glyph>,
}

/// Çerçeve, altlık (`under`: liste vurgusu) ve yerleşmiş glifleri tek görünüm akışına yazar.
fn finish(look: &Look, faces: Faces, size: f32, under: &str, placed: &[Placed]) -> Cached {
    let b = look.border;
    let mut content = format!("/Tx BMC\nq\n{}{b:.4} {b:.4} {:.4} {:.4} re W n\n{under}", look.frame, look.w - 2. * b, look.h - 2. * b);
    let any = placed.iter().any(|p| !p.glyphs.is_empty());
    let mut uses_fallback = false;
    if any {
        writeln!(content, "BT\n{}", look.ink).expect("write to string");
        let mut current = None;
        for p in placed {
            let mut x = p.x;
            for glyph in &p.glyphs {
                uses_fallback |= glyph.fallback;
                if current != Some(glyph.fallback) {
                    current = Some(glyph.fallback);
                    writeln!(content, "/F{} {size:.4} Tf", u8::from(glyph.fallback)).expect("write to string");
                }
                writeln!(content, "1 0 0 1 {x:.4} {:.4} Tm <{:04X}> Tj", p.y, glyph.code).expect("write to string");
                x += glyph.advance;
            }
        }
        content.push_str("ET\n");
    }
    content.push_str("Q\nEMC\n");
    Cached { w: look.w, h: look.h, matrix: look.matrix, content, off: String::new(), faces: any.then_some(faces), uses_fallback, missing: false }
}

/// Tek satırlık yazı (açılır liste dahil): dikey ortalı; boyut 0 ise kutuya, sonra genişliğe sığdırılır (4 pt altına da inilir).
fn single_line(fonts: &mut FontCache, miss: &mut bool, look: &Look, text: &str) -> R<Cached> {
    let faces = faces_of(fonts)?;
    let (asc, desc) = metrics(fonts, faces)?;
    let pad = look.border + 2.;
    let avail = (look.w - 2. * pad).max(1.);
    let fixed = look.size > 0.;
    let mut size = if fixed { look.size } else { auto_size(look, asc, desc) };
    let first = |lines: Vec<Vec<Glyph>>| lines.into_iter().next().unwrap_or_default();
    let mut line = first(lay(fonts, faces, miss, text, size, 1.0e6)?);
    if !fixed && line_width(&line) > avail {
        size = (size * avail / line_width(&line)).max(1.);
        line = first(lay(fonts, faces, miss, text, size, 1.0e6)?);
    }
    let y = (look.h - (asc - desc) * size) / 2. - desc * size;
    let x = aligned(look, pad, line_width(&line));
    Ok(finish(look, faces, size, "", &[Placed { x, y, glyphs: line }]))
}

/// Çok satırlık yazı: 2A sözcük kaydırması; boyut 0 ise sığana kadar 12'den küçülür. Üste yaslıdır.
fn multi_line(fonts: &mut FontCache, miss: &mut bool, look: &Look, text: &str) -> R<Cached> {
    let faces = faces_of(fonts)?;
    let (asc, desc) = metrics(fonts, faces)?;
    let pad = look.border + 2.;
    let width = (look.w - 2. * pad).max(1.);
    let fits = |lines: usize, size: f32| size * (asc - desc) + lines.saturating_sub(1) as f32 * size * LINE_HEIGHT <= look.h - 2. * pad;
    let mut size = if look.size > 0. { look.size } else { 12. };
    let mut lines = lay(fonts, faces, miss, text, size, width)?;
    while look.size <= 0. && size > 4. && !fits(lines.len(), size) {
        size = (size - 0.5).max(4.);
        lines = lay(fonts, faces, miss, text, size, width)?;
    }
    let placed: Vec<Placed> = lines
        .into_iter()
        .enumerate()
        .map(|(n, glyphs)| Placed {
            x: aligned(look, pad, line_width(&glyphs)),
            y: look.h - pad - asc * size - n as f32 * size * LINE_HEIGHT,
            glyphs,
        })
        .collect();
    Ok(finish(look, faces, size, "", &placed))
}

/// Kutucuklu alan: kutucuklar kenarlık içindeki genişliği paylaşır (kırpma alanıyla aynı); her harf kendi hücresinin ortasında.
/// Otomatik boyda en geniş harf hücreye sığacak kadar küçülür.
fn comb(fonts: &mut FontCache, miss: &mut bool, look: &Look, text: &str, cells: u32) -> R<Cached> {
    let faces = faces_of(fonts)?;
    let (asc, desc) = metrics(fonts, faces)?;
    let cell = (look.w - 2. * look.border) / cells.max(1) as f32;
    let fixed = look.size > 0.;
    let mut size = if fixed { look.size } else { auto_size(look, asc, desc) };
    let first = |lines: Vec<Vec<Glyph>>| lines.into_iter().next().unwrap_or_default();
    let mut line = first(lay(fonts, faces, miss, text, size, 1.0e6)?);
    let widest = line.iter().map(|g| g.advance).fold(0., f32::max);
    if !fixed && widest > cell - 1. {
        size = (size * (cell - 1.).max(1.) / widest).max(1.);
        line = first(lay(fonts, faces, miss, text, size, 1.0e6)?);
    }
    let y = (look.h - (asc - desc) * size) / 2. - desc * size;
    let placed: Vec<Placed> = line
        .into_iter()
        .take(cells as usize)
        .enumerate()
        .map(|(i, g)| Placed { x: look.border + i as f32 * cell + (cell - g.advance) / 2., y, glyphs: vec![g] })
        .collect();
    Ok(finish(look, faces, size, "", &placed))
}

/// Liste kutusu: her seçenek bir satır, `/TI` satırından başlar (ilk seçili satır görünmüyorsa ona kaydırılır);
/// seçililer açık mavi dolguyla vurgulanır.
fn list_box(fonts: &mut FontCache, miss: &mut bool, look: &Look, options: &[crate::ChoiceOption], selected: &[String]) -> R<Cached> {
    let faces = faces_of(fonts)?;
    let (asc, desc) = metrics(fonts, faces)?;
    let size = if look.size > 0. { look.size } else { auto_size(look, asc, desc) };
    let line_height = size * LINE_HEIGHT;
    // Çok küçük yazı boyunda taşmasın: görünen satır sayısı seçenek sayısıyla sınırlı.
    let visible = (((look.h - 2. * look.border) / line_height).floor() as usize).clamp(1, options.len().max(1));
    let mut start = look.top.min(options.len().saturating_sub(1));
    if let Some(first) = options.iter().position(|o| selected.contains(&o.export)) {
        if first < start || first >= start + visible {
            start = first;
        }
    }
    let pad = look.border + 2.;
    let (mut under, mut placed) = (String::new(), Vec::new());
    for (i, option) in options.iter().skip(start).take(visible + 1).enumerate() {
        let top = look.h - look.border - line_height * i as f32;
        if selected.contains(&option.export) {
            writeln!(under, "0.6 0.75 0.85 rg\n{:.4} {:.4} {:.4} {line_height:.4} re f", look.border, top - line_height, look.w - 2. * look.border).expect("write to string");
        }
        let glyphs = lay(fonts, faces, miss, &option.label, size, 1.0e6)?.into_iter().next().unwrap_or_default();
        placed.push(Placed { x: pad, y: top - (line_height - (asc - desc) * size) / 2. - asc * size, glyphs });
    }
    Ok(finish(look, faces, size, &under, &placed))
}

/// Yazı, açılır liste ve liste kutusunun görünümü.
fn render_ap(fonts: &mut FontCache, look: &Look, item: &Item, miss: &mut bool) -> R<Cached> {
    match (&item.view.kind, item.value) {
        (FieldKind::Text { multiline, comb: is_comb, max_len, password }, FieldValue::Text(text)) => {
            // shortcut: parola alanı noktalı gösterilir; asıl metin yalnız `/V`'de.
            let shown = if *password { "\u{2022}".repeat(text.chars().count()) } else { text.replace("\r\n", "\n").replace('\r', "\n") };
            match (*multiline, *is_comb, *max_len) {
                (false, true, Some(cells)) => comb(fonts, miss, look, &shown, cells),
                (true, ..) => multi_line(fonts, miss, look, &shown),
                _ => single_line(fonts, miss, look, &shown),
            }
        }
        (FieldKind::Combo { options, .. }, FieldValue::Choice(values)) => {
            let shown = values.first().map(|v| options.iter().find(|o| &o.export == v).map_or(v.as_str(), |o| o.label.as_str())).unwrap_or_default();
            single_line(fonts, miss, look, first_line(shown))
        }
        (FieldKind::List { options, .. }, FieldValue::Choice(values)) => list_box(fonts, miss, look, options, values),
        (FieldKind::Checkbox { .. }, FieldValue::Toggle(_)) => Ok(toggle_cached(look, false)),
        (FieldKind::Radio { .. }, FieldValue::Toggle(_)) => Ok(toggle_cached(look, true)),
        _ => Err(invalid("value does not match the field")),
    }
}

/// Onay kutusu ve seçenek düğmesinin kendi görünümü: kapalı durum yalnız çerçeve (`/MK` zemin ve kenarlık), açık durum çerçeve
/// artı tik ya da nokta; renk `/DA`'dan gelir. Değerden bağımsızdır (kutu başına bir kez üretilir).
fn toggle_cached(look: &Look, radio: bool) -> Cached {
    let (w, h) = (look.w, look.h);
    let mark = if radio {
        let (cx, cy, r) = (w / 2., h / 2., w.min(h) * 0.28);
        let k = 0.5523 * r;
        let p = |x: f32, y: f32| format!("{x:.4} {y:.4}");
        format!(
            "{}
{} m
{} {} {} c
{} {} {} c
{} {} {} c
{} {} {} c
f
",
            look.ink,
            p(cx + r, cy), p(cx + r, cy + k), p(cx + k, cy + r), p(cx, cy + r),
            p(cx - k, cy + r), p(cx - r, cy + k), p(cx - r, cy),
            p(cx - r, cy - k), p(cx - k, cy - r), p(cx, cy - r),
            p(cx + k, cy - r), p(cx + r, cy - k), p(cx + r, cy),
        )
    } else {
        format!("{}\n{:.4} w\n1 J 1 j\n{:.4} {:.4} m\n{:.4} {:.4} l\n{:.4} {:.4} l\nS\n", stroke_of(&look.ink), (w.min(h) * 0.12).max(1.), w * 0.2, h * 0.5, w * 0.42, h * 0.2, w * 0.82, h * 0.8)
    };
    let off = format!("q\n{}Q\n", look.frame);
    Cached { w, h, matrix: look.matrix, content: format!("{off}q\n{mark}Q\n"), off, faces: None, uses_fallback: false, missing: false }
}

fn stream_of(doc: &mut PdfDocument, c: &Cached, content: &str) -> R<PdfObject> {
    let resources = doc.new_dict()?;
    appearance(doc, c.w, c.h, c.matrix, resources, content)?.get_dict("N")?.ok_or_else(|| invalid("no stream"))
}

struct Writer<'a, 'f> {
    fonts: &'a mut FontCache<'f>,
    aps: &'a mut ApCache,
    /// Kalıcı geçici sayfada: kutu → bizim yazdığımız görünüm akışı; yeniden üretimde aynı akış üzerine yazılır (belge büyümez).
    own: Option<&'a mut HashMap<i32, i32>>,
    form_da: String,
    group_on: HashMap<i32, Option<String>>,
    /// `/NeedAppearances`: dosyadaki görünümlere güvenilmez, onay kutusu ve seçenek düğmesi durumları da bizimkilerle değişir.
    regenerate: bool,
    /// Değeri bu çağrıda yazılmış alan düğümleri (aynı alanın kutuları değeri bir kez yazar).
    wrote: HashSet<i32>,
}

fn name(value: &str) -> R<PdfObject> {
    PdfObject::new_name(value)
}

impl Writer<'_, '_> {
    /// (kutu, değer) için görünüm; değişmediyse önbellekten.
    fn cached(&mut self, item: &Item, look: &Look) -> R<Arc<Cached>> {
        let key = (item.source, item.view.obj);
        let toggle = matches!(item.view.kind, FieldKind::Checkbox { .. } | FieldKind::Radio { .. });
        if let Some(entry) = self.aps.get(&key).filter(|e| e.view == *item.view && (toggle || e.value == *item.value)) {
            return Ok(Arc::clone(&entry.cached));
        }
        #[cfg(test)]
        AP_BUILDS.with(|c| c.set(c.get() + 1));
        let mut miss = false;
        let mut cached = render_ap(self.fonts, look, item, &mut miss)?;
        cached.missing = miss;
        let cached = Arc::new(cached);
        self.aps.insert(key, ApEntry { view: item.view.clone(), value: item.value.clone(), cached: Arc::clone(&cached) });
        Ok(cached)
    }

    fn install(&mut self, doc: &mut PdfDocument, widget: &mut PdfObject, xref: i32, c: &Cached) -> R<()> {
        let mut resources = doc.new_dict()?;
        if let Some((primary, fallback)) = c.faces {
            let mut used = doc.new_dict()?;
            used.dict_put("F0", self.fonts.object(doc, primary)?)?;
            if let (true, Some(fallback)) = (c.uses_fallback, fallback) {
                used.dict_put("F1", self.fonts.object(doc, fallback)?)?;
            }
            resources.dict_put("Font", used)?;
        }
        let reuse = match self.own.as_ref().and_then(|own| own.get(&xref).copied()) {
            Some(stream) => Some(doc.new_indirect(stream, 0)?).filter(|s| s.is_stream().unwrap_or(false)),
            None => None,
        };
        if let Some(mut stream) = reuse {
            stream.dict_put("BBox", array(doc, &[0., 0., c.w, c.h])?)?;
            match c.matrix {
                Some(m) => stream.dict_put("Matrix", array(doc, &m)?)?,
                None => stream.dict_delete("Matrix")?,
            }
            stream.dict_put("Resources", resources)?;
            return stream.write_stream_string(&c.content);
        }
        let ap = appearance(doc, c.w, c.h, c.matrix, resources, &c.content)?;
        if let (Some(own), Some(stream)) = (self.own.as_mut(), ap.get_dict("N")?.and_then(|n| n.as_indirect().ok())) {
            own.insert(xref, stream);
        }
        widget.dict_put("AP", ap)
    }

    /// Onay kutusu ve seçenek düğmesinin durum görünümleri: dosyadakiler yerinde kalır; eksikse (ya da `/NeedAppearances` ise)
    /// bizimkiler yazılır. Kalıcı sayfada bir kez yazılır, sonra aynı akışlar kalır.
    fn toggle_states(&mut self, doc: &mut PdfDocument, widget: &mut PdfObject, item: &Item, on: &str, look: &Look) -> R<()> {
        if self.own.as_ref().is_some_and(|own| own.contains_key(&item.widget)) {
            return Ok(());
        }
        let has_on = widget.get_dict("AP")?.and_then(|ap| ap.get_dict("N").ok().flatten()).is_some_and(|n| n.is_dict().unwrap_or(false) && !n.is_stream().unwrap_or(false) && n.get_dict(on).ok().flatten().is_some());
        if has_on && !self.regenerate {
            return Ok(());
        }
        let c = self.cached(item, look)?;
        let on_stream = stream_of(doc, &c, &c.content)?;
        let mut table = doc.new_dict()?;
        table.dict_put("Off", stream_of(doc, &c, &c.off)?)?;
        let number = on_stream.as_indirect().unwrap_or(0);
        table.dict_put(on, on_stream)?;
        let mut ap = doc.new_dict()?;
        ap.dict_put("N", table)?;
        widget.dict_put("AP", ap)?;
        if let (Some(own), true) = (self.own.as_mut(), number > 0) {
            own.insert(item.widget, number);
        }
        Ok(())
    }

    /// Alan düğümüne `/V` (ve listede `/I`); her alan için bir kez.
    fn put_value(&mut self, doc: &mut PdfDocument, item: &Item) -> R<()> {
        if self.wrote.contains(&item.field) {
            return Ok(());
        }
        let mut field = doc.xref_object(item.field)?.ok_or_else(|| invalid("no field"))?;
        match (&item.view.kind, item.value) {
            (FieldKind::Text { .. }, FieldValue::Text(text)) => field.dict_put("V", PdfObject::new_string(text)?)?,
            (FieldKind::Checkbox { .. } | FieldKind::Radio { .. }, FieldValue::Toggle(_)) => {
                let group = self.group_on.get(&item.field).and_then(Option::as_deref).unwrap_or("Off");
                field.dict_put("V", name(group)?)?;
            }
            (FieldKind::Combo { .. }, FieldValue::Choice(values)) => {
                match values.first() {
                    Some(v) => field.dict_put("V", PdfObject::new_string(v)?)?,
                    None => field.dict_delete("V")?,
                }
                field.dict_delete("I")?;
            }
            (FieldKind::List { options, .. }, FieldValue::Choice(values)) => {
                // `/V`: tek seçimde metin, çoklu seçimde dizi; `/I`: seçenek sırasında artan dizinler (MuPDF eskisini silmiyor).
                let mut indices: Vec<i32> = values.iter().filter_map(|v| options.iter().position(|o| &o.export == v)).filter_map(|i| i32::try_from(i).ok()).collect();
                indices.sort_unstable();
                indices.dedup();
                match values.len() {
                    0 => {
                        field.dict_delete("V")?;
                        field.dict_delete("I")?;
                    }
                    n => {
                        if n == 1 {
                            field.dict_put("V", PdfObject::new_string(&values[0])?)?;
                        } else {
                            let mut array = doc.new_array()?;
                            for v in values {
                                array.array_push(PdfObject::new_string(v)?)?;
                            }
                            field.dict_put("V", array)?;
                        }
                        let mut array = doc.new_array()?;
                        for i in indices {
                            array.array_push(PdfObject::new_int(i)?)?;
                        }
                        field.dict_put("I", array)?;
                    }
                }
            }
            _ => return Err(invalid("value does not match the field")),
        }
        self.wrote.insert(item.field);
        Ok(())
    }

    fn write(&mut self, doc: &mut PdfDocument, item: &Item) -> R<bool> {
        #[cfg(test)]
        if FAIL_WRITE.with(std::cell::Cell::get) == item.view.obj {
            return Err(invalid("forced failure"));
        }
        let mut widget = doc.xref_object(item.widget)?.ok_or_else(|| invalid("no widget"))?;
        let look = look_of(&widget, item.view, &self.form_da)?;
        match (&item.view.kind, item.value) {
            (FieldKind::Checkbox { on } | FieldKind::Radio { on, .. }, FieldValue::Toggle(chosen)) => {
                self.toggle_states(doc, &mut widget, item, on, &look)?;
                self.put_value(doc, item)?;
                widget.dict_put("AS", name(chosen.as_deref().unwrap_or("Off"))?)?;
                Ok(false)
            }
            _ => {
                let ap = self.cached(item, &look)?;
                self.put_value(doc, item)?;
                self.install(doc, &mut widget, item.widget, &ap)?;
                Ok(ap.missing)
            }
        }
    }
}

/// Değişen bir anahtarın yazılan değeri.
pub(crate) struct Expect {
    pub name: String,
    pub class: u8,
    pub value: FieldValue,
}

/// Onay kutusu ya da seçenek grubunun yazılan durumu: her kutunun beklenen `/AS` durumu, kutunun dikdörtgeniyle (`rect_key`) tanınır
/// (nesne numaraları kayıtta değişir; çıktıda bulunmayan kutu denetime girmez).
pub(crate) struct Group {
    pub name: String,
    pub class: u8,
    pub expected: Vec<(usize, String, Option<String>)>,
}

/// Kutunun dikdörtgeni, yuvarlanmış metin olarak (kutu kimliği: çıktı sayfası numarasıyla birlikte).
fn rect_key(widget: &PdfObject) -> R<String> {
    let rect = widget.get_dict("Rect")?.ok_or_else(|| invalid("no rect"))?;
    // Alan okuyucunun doğrulaması: tam dört sonlu sayı.
    let numbers = crate::fields_read::finite_numbers(&rect)?;
    Ok(numbers.iter().map(|n| format!("{n:.2}")).collect::<Vec<_>>().join(","))
}

/// Kayıtta yazılan değerler: denetim için beklenenler, görünümü yazılan çıktı sayfaları ve bu sayfalarda görünmesi gereken metinler,
/// bizim gömdüğümüz yazı tiplerinin dosya nesneleri ve iki yazı tipinde de bulunmayan harf var mı.
#[derive(Default)]
pub(crate) struct Written {
    pub expected: Vec<Expect>,
    pub groups: Vec<Group>,
    pub pages: Vec<bool>,
    /// Çıktı sayfası başına, görünümünü yazdığımız yazı ve açılır liste değerlerinin görünen metni.
    pub visible: Vec<Vec<String>>,
    pub missing: bool,
}

/// Tek satırlık görünümün (açılır liste) çizdiği metin: ilk satır. Çizim ve kayıt denetimi aynı yardımcıyı kullanır.
pub(crate) fn first_line(text: &str) -> &str {
    text.split(['\r', '\n']).next().unwrap_or_default()
}

/// Alanın sayfada görünmesi gereken metni (parola ve boş değer hariç; açılır listede seçenek etiketi).
fn visible_text(view: &FieldView, value: &FieldValue) -> Option<String> {
    let text = match (&view.kind, value) {
        (FieldKind::Text { password: false, .. }, FieldValue::Text(t)) => t.clone(),
        (FieldKind::Combo { options, .. }, FieldValue::Choice(v)) => {
            let v = v.first()?;
            first_line(options.iter().find(|o| &o.export == v).map_or(v.as_str(), |o| o.label.as_str())).to_string()
        }
        _ => return None,
    };
    (!text.trim().is_empty()).then_some(text)
}

/// Grup düğümünün (`/Kids`) bütün kutularının yazılan durumu: sayfa görünümünde olmayan (gizli) kardeşler grubun yeni durumunu alır;
/// sayfadakiler (`as_of`) kendi yazılan durumlarıyla kaydedilir. Dönüş: (kutu, çıktı sayfası, dikdörtgen, `/AS`); çıktı sayfası
/// (`pages_of`) ya da dikdörtgeni bilinmeyen kutu denetim kimliği almaz (yalnız durumu yazılır).
/// (kutu, çıktı sayfası, dikdörtgen, `/AS` durumu).
type Member = (i32, usize, String, Option<String>);

fn group_state(
    doc: &PdfDocument,
    node: i32,
    chosen: &Option<String>,
    specific: bool,
    as_of: &HashMap<i32, Option<String>>,
    pages_of: &HashMap<i32, usize>,
) -> R<Vec<Member>> {
    let mut out = Vec::new();
    let Some(node) = doc.xref_object(node)? else { return Ok(out) };
    let Some(kids) = node.get_dict("Kids")?.filter(|k| k.is_array().unwrap_or(false)) else { return Ok(out) };
    for mut kid in kids.array_iter()?.filter_map(Result::ok) {
        let Ok(x) = kid.as_indirect() else { continue };
        if !kid.get_dict("Subtype")?.is_some_and(|s| s.as_name().is_ok_and(|n| n == b"Widget")) {
            continue;
        }
        // Dikdörtgeni okunamayan (bozuk) kardeşe dokunulmaz.
        let key = rect_key(&kid);
        if key.is_err() && !as_of.contains_key(&x) {
            continue;
        }
        let state = match as_of.get(&x) {
            Some(state) => state.clone(),
            None => {
                let want = match chosen {
                    Some(c) if !specific && on_states(&kid).contains(c) => Some(c.clone()),
                    _ => None,
                };
                if kid.get_dict("AS")?.and_then(|a| a.as_name().ok()).as_deref() != Some(want.as_deref().unwrap_or("Off").as_bytes()) {
                    kid.dict_put("AS", name(want.as_deref().unwrap_or("Off"))?)?;
                }
                want
            }
        };
        if let (Some(&page), Ok(key)) = (pages_of.get(&x), key) {
            out.push((x, page, key, state));
        }
    }
    Ok(out)
}

/// Kutunun `/AP /N` açık durum adları (`Off` hariç).
fn on_states(widget: &PdfObject) -> Vec<String> {
    let Some(normal) = widget.get_dict("AP").ok().flatten().and_then(|ap| ap.get_dict("N").ok().flatten()) else { return Vec::new() };
    if !normal.is_dict().unwrap_or(false) || normal.is_stream().unwrap_or(false) {
        return Vec::new();
    }
    normal.dict_iter().into_iter().flatten().flatten().filter_map(|(k, _)| k.as_name().ok()).map(|n| String::from_utf8_lossy(&n).into_owned()).filter(|n| n != "Off").collect()
}

/// `snapshot`taki değerleri taban belgeye yazar (`base`: birincil kaynak ya da onun eski bir sürümü): değişen adın her kutusu, bu çıktıda
/// ilk kez kullanılan taban sayfalarında. Başka kaynaktan ya da ikinci kopya sayfalarda alanlar aktarılmaz (K1). Değeri değişmeyen
/// alana dokunulmaz ve `/NeedAppearances` olduğu gibi kalır. `flatten` ve kaynakta `/NeedAppearances` varsa alan kaldırılacağından
/// bütün çizilebilir kutuların görünümü geçerli değerlerinden yazılır (dosyadaki görünümlere güvenilmez).
/// `ids`: çıktı sayfasının tabandaki sayfa numarası (`n0` ve üstü: aktarılmış sayfa).
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_values(
    ws: &Workspace,
    pages: &[PageRef],
    ids: &[usize],
    n0: usize,
    bi: usize,
    snapshot: &FieldSnapshot,
    base: &mut PdfDocument,
    fonts: &mut FontCache,
    corrupt: bool,
    flatten: bool,
) -> Result<Written, CoreError> {
    let bad = |_: mupdf::Error| CoreError::FormVerifyFailed;
    let pb = bi as u32;
    let mut out = Written { pages: vec![false; pages.len()], visible: vec![Vec::new(); pages.len()], ..Default::default() };
    // Sabitleme, ekranda ve başka görüntüleyicilerde görünen şeyi basar: `/NeedAppearances` kapalıysa dokunulmamış alanın dosyadaki görünümü
    // (`/V` ile uyuşmasa da) olduğu gibi basılır; yalnız bayrak açıkken görünümler değerden yeniden yazılır.
    let regenerate = flatten && ws.needs_appearances(pb);
    if !regenerate && !snapshot.keys().any(|k| k.0 == pb) {
        return Ok(out);
    }
    let mut shown = Shown { regenerate, ..Default::default() };
    let mut page_of: Vec<usize> = Vec::new();
    for (pos, page) in pages.iter().enumerate() {
        if page.source != pb || ids[pos] >= n0 {
            continue;
        }
        let page_shown = ws.changed_items_in(snapshot, (pb, page.page), true, regenerate);
        if page_shown.items.is_empty() {
            continue;
        }
        out.pages[pos] = true;
        shown.groups.extend(page_shown.groups);
        page_of.extend(std::iter::repeat_n(pos, page_shown.items.len()));
        shown.items.extend(page_shown.items);
    }
    if shown.items.is_empty() {
        return Ok(out);
    }
    let mut items = Vec::with_capacity(shown.items.len());
    for (view, value) in &shown.items {
        let widget = base.xref_object(view.obj).map_err(bad)?.ok_or(CoreError::FormVerifyFailed)?;
        let field = terminal_parent(&widget).map_err(bad)?.and_then(|n| n.as_indirect().ok()).unwrap_or(view.obj);
        items.push(Item { source: pb, field, widget: view.obj, view, value });
    }
    let changed = |view: &FieldView| {
        snapshot.get(&(pb, view.name.clone(), crate::fields::class(&view.kind))).filter(|s| crate::fields::kind_matches(&view.kind, &s.value))
    };
    let outcomes = {
        let mut aps = ws.field_store.aps.borrow_mut();
        apply_values(base, &items, &shown, fonts, &mut aps, None)
    };
    // Değişmemiş (yalnız sabitleme için yenilenen) alanın hatası kaydı durdurmaz.
    for (item, outcome) in items.iter().zip(outcomes) {
        match outcome {
            Ok(missing) => out.missing |= missing,
            Err(_) if changed(item.view).is_none() => {}
            Err(_) => return Err(CoreError::FormVerifyFailed),
        }
    }
    let mut as_of: HashMap<i32, Option<String>> = HashMap::new();
    let mut nodes: Vec<(i32, String, u8, Option<String>, bool)> = Vec::new();
    for (item, &pos) in items.iter().zip(&page_of) {
        if let FieldValue::Toggle(state) = item.value {
            as_of.insert(item.widget, state.clone());
        }
        if let Some(text) = visible_text(item.view, item.value) {
            out.visible[pos].push(text);
        }
        let class = crate::fields::class(&item.view.kind);
        if let Some(stored) = changed(item.view) {
            if !out.expected.iter().any(|e| e.name == item.view.name && e.class == class) {
                out.expected.push(Expect { name: item.view.name.clone(), class, value: stored.value.clone() });
            }
            if let FieldValue::Toggle(chosen) = &stored.value {
                if !nodes.iter().any(|n| n.0 == item.field) {
                    nodes.push((item.field, item.view.name.clone(), class, chosen.clone(), stored.widget.is_some()));
                }
            }
        }
    }
    // Sayfa görünümünde olmayan (gizli) kardeş kutular da grubun yeni durumunu alır.
    if !nodes.is_empty() {
        // Çıktı sayfalarının açıklama dizilerinden kutu → sayfa (kutu kimliği sayfa numarasını da içerir).
        let mut pages_of: HashMap<i32, usize> = HashMap::new();
        for pos in 0..pages.len() {
            let annots = base.find_page(pos as i32).and_then(|p| p.get_dict("Annots")).map_err(bad)?;
            for a in annots.filter(|a| a.is_array().unwrap_or(false)).iter().flat_map(|a| a.array_iter().into_iter().flatten().flatten()) {
                if let Ok(x) = a.as_indirect() {
                    pages_of.entry(x).or_insert(pos);
                }
            }
        }
        for (node, group_name, class, chosen, specific) in &nodes {
            let mut members = group_state(base, *node, chosen, *specific, &as_of, &pages_of).map_err(bad)?;
            // Kutusu kendi alanı olan (`/Kids`siz) kutular.
            for item in items.iter().filter(|i| i.field == *node) {
                let known = members.iter().any(|m| m.0 == item.widget);
                let key = base.xref_object(item.widget).map_err(bad)?.and_then(|w| rect_key(&w).ok());
                if let (false, Some(key), Some(&page), Some(state)) = (known, key, pages_of.get(&item.widget), as_of.get(&item.widget)) {
                    members.push((item.widget, page, key, state.clone()));
                }
            }
            let expected = members.into_iter().map(|(_, page, key, state)| (page, key, state)).collect();
            out.groups.push(Group { name: group_name.clone(), class: *class, expected });
        }
    }
    if corrupt {
        if let Some(item) = items.iter().find(|i| changed(i.view).is_some()) {
            let put = |mut f: PdfObject| f.dict_put("V", PdfObject::new_string("\u{1}corrupt")?);
            base.xref_object(item.field).and_then(|f| f.map_or(Ok(()), put)).map_err(bad)?;
        }
    }
    Ok(out)
}

fn same_value(want: &FieldValue, got: &FieldValue) -> bool {
    use crate::render::marks_draw::nfc;
    match (want, got) {
        (FieldValue::Text(a), FieldValue::Text(b)) => nfc(a) == nfc(b),
        (FieldValue::Choice(a), FieldValue::Choice(b)) => {
            let norm = |v: &[String]| {
                let mut v: Vec<String> = v.iter().map(|s| nfc(s)).collect();
                v.sort();
                v
            };
            norm(a) == norm(b)
        }
        (a, b) => a == b,
    }
}

/// Liste: `/V` (çoklu seçimde dizi, tek değerde metin) ve sıralı `/I` beklenenle aynı mı. Boş seçimde ikisi de yok (ya da boş).
fn list_objects_match(doc: &PdfDocument, view: &FieldView, want: &[String]) -> R<bool> {
    let FieldKind::List { options, .. } = &view.kind else { return Ok(true) };
    let widget = doc.xref_object(view.obj)?.ok_or_else(|| invalid("no widget"))?;
    let field = terminal_parent(&widget)?.unwrap_or(widget);
    let mut indices: Vec<i32> = want.iter().filter_map(|v| options.iter().position(|o| &o.export == v)).filter_map(|i| i32::try_from(i).ok()).collect();
    indices.sort_unstable();
    indices.dedup();
    let mut got_i: Vec<i32> = Vec::new();
    if let Some(a) = field.get_dict("I")? {
        if !a.is_array()? {
            return Ok(false);
        }
        for x in a.array_iter()?.filter_map(Result::ok) {
            if !x.is_int()? {
                return Ok(false);
            }
            got_i.push(x.as_int()?);
        }
    }
    let v = field.get_dict("V")?;
    let shape = match (want.len(), &v) {
        (0, None) => true,
        (0, Some(v)) => v.is_array()? && v.len()? == 0,
        (1, Some(v)) => v.is_string()?,
        (n, Some(v)) => v.is_array()? && v.len()? == n,
        (_, None) => false,
    };
    Ok(shape && got_i == indices)
}

/// Yeniden açılan dosyada her sayfanın bütün kutuları: (tam ad, `/AS` durumu, açık durum adları); gizli kutular dahil.
/// (tam ad, tür sınıfı, çıktı sayfası, kutu dikdörtgeni, `/AS` durumu).
type ToggleWidget = (String, u8, usize, String, Option<String>);

/// Yeniden açılan dosyada, `groups` içindeki (ad, sınıf) çiftlerine ait bütün kutular; gizli kutular dahil. İlgisiz ya da bozuk kutu
/// (ad, bayrak ya da dikdörtgen okunamayan) atlanır.
fn group_widgets(doc: &PdfDocument, pages: i32, groups: &[Group]) -> R<Vec<ToggleWidget>> {
    let mut out = Vec::new();
    for i in 0..pages {
        let Some(annots) = doc.find_page(i)?.get_dict("Annots")?.filter(|a| a.is_array().unwrap_or(false)) else { continue };
        for a in annots.array_iter()?.filter_map(Result::ok) {
            let one = || -> R<Option<ToggleWidget>> {
                if !a.is_dict()? || !a.get_dict("Subtype")?.is_some_and(|s| s.as_name().is_ok_and(|n| n == b"Widget")) {
                    return Ok(None);
                }
                let Some(name) = full_name(&a)? else { return Ok(None) };
                let flags = a.get_dict_inheritable("Ff")?.and_then(|f| f.as_int().ok()).unwrap_or(0);
                let class = if flags & (1 << 15) != 0 { 2 } else { 1 };
                if !groups.iter().any(|g| g.name == name && g.class == class) {
                    return Ok(None);
                }
                let state = a.get_dict("AS")?.and_then(|s| s.as_name().ok()).map(|n| String::from_utf8_lossy(&n).into_owned()).filter(|n| n != "Off");
                Ok(Some((name, class, i as usize, rect_key(&a)?, state)))
            };
            if let Ok(Some(widget)) = one() {
                out.push(widget);
            }
        }
    }
    Ok(out)
}

/// Yeniden açılan dosyada değişen her anahtarın değeri ve onay/seçenek gruplarının her kutusunun `/AS` durumu yazılanla aynı olmalı.
pub(crate) fn verify_values(out: &PdfDocument, written: &Written) -> Result<(), CoreError> {
    let bad = |_: mupdf::Error| CoreError::FormVerifyFailed;
    let count = out.page_count().map_err(bad)?;
    let doc = Document { inner: mupdf::Document::clone(out), pages: count as u32 };
    let mut seen: HashSet<(String, u8)> = HashSet::new();
    for (i, _) in written.pages.iter().enumerate().filter(|(_, on)| **on) {
        let read = crate::fields_read::read_page(&doc, i as u32).map_err(|_| CoreError::FormVerifyFailed)?;
        for view in &read.fields {
            let key = (view.name.clone(), crate::fields::class(&view.kind));
            let Some(e) = written.expected.iter().find(|e| (&e.name, e.class) == (&key.0, key.1)) else { continue };
            if !crate::fields::kind_matches(&view.kind, &e.value) || !same_value(&e.value, &view.value) {
                return Err(CoreError::FormVerifyFailed);
            }
            if let FieldValue::Choice(values) = &e.value {
                if !list_objects_match(out, view, values).map_err(bad)? {
                    return Err(CoreError::FormVerifyFailed);
                }
            }
            seen.insert(key);
        }
    }
    if !written.expected.iter().all(|e| seen.contains(&(e.name.clone(), e.class))) {
        return Err(CoreError::FormVerifyFailed);
    }
    if !written.groups.is_empty() {
        let widgets = group_widgets(out, count, &written.groups).map_err(bad)?;
        for g in &written.groups {
            // Her kutunun `/AS` durumu kendi beklenenine eşit olmalı; çıktıda olmayan kutu (silinen sayfa) denetime girmez.
            let members: Vec<_> = widgets.iter().filter(|w| w.0 == g.name && w.1 == g.class).collect();
            // Aynı sayfada aynı dikdörtgeni paylaşan (üst üste) seçenekler kimlikle ayrılamaz: kutu kutu değil, seçili sayısı denetlenir.
            let shared = |p: &usize, k: &String| g.expected.iter().filter(|e| &e.0 == p && &e.1 == k).count() > 1;
            for (_, _, page, key, state) in &members {
                if !shared(page, key) && g.expected.iter().any(|(p, k, want)| p == page && k == key && want != state) {
                    return Err(CoreError::FormVerifyFailed);
                }
            }
            let mut ids: Vec<(usize, String)> = g.expected.iter().filter(|e| shared(&e.0, &e.1)).map(|e| (e.0, e.1.clone())).collect();
            ids.sort();
            ids.dedup();
            for (page, key) in ids {
                let want = g.expected.iter().filter(|e| e.0 == page && e.1 == key && e.2.is_some()).count();
                let got = members.iter().filter(|w| w.2 == page && w.3 == key && w.4.is_some()).count();
                if want != got {
                    return Err(CoreError::FormVerifyFailed);
                }
            }
        }
    }
    Ok(())
}

/// `value` sayfa metninde geçiyor mu: boşluksuz ve NFKC ile (ﬁ gibi bağlaçlar ayrılır; Arial'ın kısa çizgisi çıkarmada yumuşak tire gelir).
fn text_present(page_text: &str, value: &str) -> bool {
    let strip = |s: &str| crate::render::marks_draw::nfkc(s).chars().filter(|c| !c.is_whitespace()).map(|c| if c == '\u{ad}' { '-' } else { c }).collect::<String>();
    strip(page_text).contains(&strip(value))
}

/// Yazdığımız yazı ve açılır liste değerleri çıktı sayfasında (alan görünümleri dahil) görünmeli. Boşluksuz karşılaştırılır: satır
/// kaydırma ve kutucuklu alanın harf araları sonucu bozmaz. Eksik harf varken ve döndürülmüş sayfada atlanır.
// shortcut: denetim sayfa genelinde arar (aynı metin başka yerde de varsa eksik değer yakalanmaz) ve döndürülmüş sayfada atlanır;
// alan başına alan kutusu bölgesine daraltmak için kutu dikdörtgeni gerekir.
pub(crate) fn verify_visible(out: &PdfDocument, page: usize, written: &Written, rotation: i32) -> R<()> {
    let Some(list) = written.visible.get(page).filter(|l| !l.is_empty()) else { return Ok(()) };
    if written.missing || rotation != 0 {
        return Ok(());
    }
    let got = out.load_page(page as i32)?.to_display_list(true)?.to_text_page(mupdf::TextPageFlags::empty())?.to_text()?;
    if list.iter().all(|v| text_present(&got, v)) {
        Ok(())
    } else {
        Err(invalid("a written value is not visible"))
    }
}

/// Sabitlenmiş dosya: sayfalarda yapışkan not, açılır pencere ve bağlantı dışında açıklama ile `/AcroForm /Fields` kalmamalı.
pub(crate) fn verify_flattened(out: &PdfDocument, pages: usize) -> R<()> {
    let fail = || Err(invalid("annotations left after flattening"));
    for i in 0..pages {
        let page = out.find_page(i as i32)?;
        let Some(annots) = page.get_dict("Annots")?.filter(|a| a.is_array().unwrap_or(false)) else { continue };
        let items: Vec<PdfObject> = annots.array_iter()?.filter_map(Result::ok).collect();
        let is = |a: &PdfObject, n: &[u8]| a.get_dict("Subtype").ok().flatten().is_some_and(|s| s.as_name().is_ok_and(|x| x == n));
        // Sayfada kalan yapışkan not ve görünmez açıklamaların nesne numaraları (açılır pencerenin ebeveyni bunlardan biri olmalı).
        let owners: Vec<i32> = items.iter().filter(|a| is(a, b"Text") || crate::produce::invisible_annot(a).unwrap_or(false)).filter_map(|a| a.as_indirect().ok()).collect();
        for a in &items {
            let kept = a.get_dict("Subtype")?.is_some_and(|s| s.as_name().is_ok_and(|n| crate::produce::KEPT_ANNOTS.contains(&n.as_slice())));
            if !kept && !crate::produce::invisible_annot(a)? {
                return fail();
            }
            if is(a, b"Popup") && !a.get_dict("Parent")?.and_then(|p| p.as_indirect().ok()).is_some_and(|p| owners.contains(&p)) {
                return fail();
            }
        }
    }
    let has_fields = out.catalog()?.get_dict("AcroForm")?.and_then(|f| f.get_dict("Fields").ok().flatten()).is_some_and(|f| f.len().unwrap_or(0) > 0);
    if has_fields {
        return fail();
    }
    Ok(())
}

/// Bir sayfanın kalıcı geçici belgesi: alanların kopyaları bir kez kurulur, değeri değişen alanın görünümü yeniden yazılır.
pub(crate) struct TempPage {
    doc: PdfDocument,
    /// Kaynaktaki alan açıklaması → geçici belgedeki (alan düğümü, kutu) nesne numaraları.
    targets: HashMap<i32, (i32, i32)>,
    /// Geçici belgeye başarıyla yazılmış değerler (kaynak açıklama numarasıyla).
    applied: HashMap<i32, FieldValue>,
    /// Yazılmış grup değerleri (alan düğümü başına): başka sayfadaki seçim değişince kutuların kendi değeri değişmese de yenilenir.
    applied_groups: HashMap<i32, Option<String>>,
    /// Kutu (geçici belgede) → bizim yazdığımız görünüm akışı.
    own: HashMap<i32, i32>,
    fonts: HashMap<Face, PdfObject>,
    /// Kutu başına, son yazılan değerde iki yazı tipinde de bulunmayan harf var mı (Task 5: `WriteWarning::FontFallback`).
    missing: HashMap<i32, bool>,
    /// Son güncellemede yazılamayan kutu sayısı; yazılamayanlar bir sonraki çizimde yeniden denenir.
    failed: usize,
    /// Son kullanım sırası (en az kullanılan önce düşer).
    pub(crate) used: u64,
    /// Son çizildiği sayfa dönüşü (sayfa listesinde değişirse geçici belge bırakılır).
    pub(crate) rotation: u16,
}

impl TempPage {
    pub(crate) fn build(source: &Document, page: u32) -> R<Self> {
        let source = PdfDocument::try_from(source.inner.clone())?;
        let (mut doc, mut graft) = temp_base(&source, page)?;
        let source_page = source.find_page(page as i32)?;
        let (mut targets, mut copies, mut nodes) = (HashMap::new(), Vec::new(), FieldNodes::new());
        if let Some(annots) = source_page.get_dict("Annots")?.filter(|a| a.is_array().unwrap_or(false)) {
            for item in annots.array_iter()?.filter_map(Result::ok) {
                // Aktarılamayan açıklama yalnız atlanır; sayfanın geri kalanı çizilir.
                let Ok(Some(copy)) = graft_item(&mut doc, &mut graft, &mut nodes, &item) else { continue };
                if let (Ok(from), Ok(to)) = (item.as_indirect(), copy.as_indirect()) {
                    targets.insert(from, (field_of(&copy, to), to));
                }
                copies.push(copy);
            }
        }
        let mut list = doc.new_array()?;
        for copy in copies {
            list.array_push(copy)?;
        }
        doc.find_page(0)?.dict_put("Annots", list)?;
        Ok(Self { doc, targets, applied: HashMap::new(), applied_groups: HashMap::new(), own: HashMap::new(), fonts: HashMap::new(), missing: HashMap::new(), failed: 0, used: 0, rotation: 0 })
    }

    /// Değeri son yazılandan farklı alanları (ve aynı alanın kardeş kutularını) yazar. `false`: daha önce yazılmış bir kutu artık
    /// değişmiş sayılmıyor (geri alındı); özgün görünümü geri getirmek için çağıran sayfayı yeniden kurar.
    pub(crate) fn update(&mut self, faces: &mut FontFaces, aps: &mut ApCache, source: u32, shown: &Shown) -> bool {
        let items = &shown.items;
        let current: HashSet<i32> = items.iter().map(|(view, _)| view.obj).collect();
        if self.applied.keys().any(|obj| !current.contains(obj)) {
            return false;
        }
        let dirty: HashSet<i32> = items
            .iter()
            .filter(|(view, value)| {
                let group = shown.groups.get(&(view.name.clone(), crate::fields::class(&view.kind)));
                self.applied.get(&view.obj) != Some(value)
                    || group.is_some_and(|g| self.targets.get(&view.obj).is_some_and(|t| self.applied_groups.get(&t.0) != Some(g)))
            })
            .filter_map(|(view, _)| self.targets.get(&view.obj).map(|t| t.0))
            .collect();
        // Geçici belgede karşılığı olmayan (aktarılamamış) kutu yazılamamış sayılır.
        let unmapped = items.iter().filter(|(view, _)| !self.targets.contains_key(&view.obj)).count();
        self.failed = unmapped;
        if dirty.is_empty() {
            return true;
        }
        let todo: Vec<Item> = items
            .iter()
            .filter_map(|(view, value)| self.targets.get(&view.obj).filter(|t| dirty.contains(&t.0)).map(|&(field, widget)| Item { source, field, widget, view, value }))
            .collect();
        let mut cache = FontCache::with_objects(faces, &self.doc, std::mem::take(&mut self.fonts));
        let outcomes = apply_values(&mut self.doc, &todo, shown, &mut cache, aps, Some(&mut self.own));
        self.fonts = cache.into_objects();
        for (item, outcome) in todo.iter().zip(outcomes) {
            match outcome {
                Ok(missing) => {
                    self.applied.insert(item.view.obj, item.value.clone());
                    if let Some(group) = shown.groups.get(&(item.view.name.clone(), crate::fields::class(&item.view.kind))) {
                        self.applied_groups.insert(item.field, group.clone());
                    }
                    self.missing.insert(item.widget, missing);
                }
                Err(_) => self.failed += 1,
            }
        }
        true
    }

    /// Son güncellemede yazılamayan kutu sayısı.
    pub(crate) fn failed(&self) -> usize {
        self.failed
    }

    /// Şu an yazılı değerlerden birinde iki yazı tipinde de bulunmayan harf var.
    #[cfg(test)]
    pub(crate) fn missing_glyphs(&self) -> bool {
        self.missing.values().any(|&m| m)
    }

    /// Yalnız testler: geçici belgedeki nesne sayısı ve kaynak kutusunun (alan düğümü, kutu) nesneleri.
    #[cfg(test)]
    pub(crate) fn object_count(&self) -> u32 {
        self.doc.count_objects().unwrap_or(0)
    }

    #[cfg(test)]
    pub(crate) fn objects_of(&self, source_widget: i32) -> Option<(PdfObject, PdfObject)> {
        let &(field, widget) = self.targets.get(&source_widget)?;
        Some((self.doc.xref_object(field).ok()??, self.doc.xref_object(widget).ok()??))
    }

    /// Doğrudan çizimle aynı matris ve ölçek kuralı (`Document::display_list`).
    pub(crate) fn display_list(&self, scale: f32, rotation: u16) -> R<(DisplayList, Matrix, bool)> {
        let page = self.doc.load_page(0)?;
        let bounds = page.bounds()?;
        let (s, downscaled) = capped_scale(bounds, scale);
        Ok((page.to_display_list(true)?, rotated_ctm(bounds, s, rotation), downscaled))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ChoiceOption;

    fn look(w: f32, h: f32, border: f32) -> Look {
        Look { w, h, matrix: None, frame: String::new(), border, ink: "0 g".into(), size: 0., align: 0, top: 0 }
    }

    fn with_fonts<T>(f: impl FnOnce(&mut FontCache) -> T) -> T {
        let doc = PdfDocument::new();
        let mut faces = FontFaces::default();
        f(&mut FontCache::new(&mut faces, &doc))
    }

    /// `<boyut> Tf` ve `1 0 0 1 <x> <y> Tm` komutlarındaki sayılar.
    fn numbers(content: &str, op: &str, at: usize) -> Vec<f32> {
        content.lines().filter(|l| l.ends_with(op) || l.contains(&format!(" {op} "))).filter_map(|l| l.split_whitespace().nth(at)?.parse().ok()).collect()
    }

    fn view(kind: FieldKind) -> FieldView {
        FieldView {
            obj: 1, name: "a".into(), kind, rect: crate::RectPt { x: 0., y: 0., w: 1., h: 1. },
            value: FieldValue::Text(String::new()), readonly: false, required: false, tab: 0, font_size: 0., align: 0,
        }
    }

    fn widget(doc: &PdfDocument, w: f32, h: f32, extra: &dyn Fn(&mut PdfObject) -> R<()>) -> PdfObject {
        let mut widget = doc.new_dict().unwrap();
        widget.dict_put("Rect", array(doc, &[0., 0., w, h]).unwrap()).unwrap();
        extra(&mut widget).unwrap();
        widget
    }

    #[test]
    fn comb_cells_share_the_full_width_and_shrink_to_fit() {
        with_fonts(|fonts| {
            // Kenarlıklı kutuda kutucuklar sıfırdan başlayıp `w / n` aralıkla dizilir (eskiden `(w - 2b) / n`, kenarlıktan).
            let mut miss = false;
            let c = comb(fonts, &mut miss, &look(100., 20., 10.), "11", 2).unwrap();
            let x = numbers(&c.content, "Tm", 4);
            assert!(((x[1] - x[0]) - 40.).abs() < 0.01, "cells span the inner width: {x:?}");
            assert!(x[0] >= 10., "first glyph starts inside the border {x:?}");
            // 100 pt, 20 kutucuk, 5 pt kenarlık: bütün harfler kenarlık içindeki (kırpma) alanda kalır.
            let c = comb(fonts, &mut miss, &look(100., 20., 5.), &"W".repeat(20), 20).unwrap();
            let x = numbers(&c.content, "Tm", 4);
            let size = numbers(&c.content, "Tf", 1)[0];
            assert_eq!(x.len(), 20);
            assert!(x[0] >= 5. && x[19] + size * 0.95 <= 95., "first {} last {} size {size}", x[0], x[19]);
            // Otomatik boyda en geniş harf hücreye sığar; 4 pt'in altına da inilir (kırpılmaz).
            let c = comb(fonts, &mut miss, &look(12., 30., 0.), "WWWW", 4).unwrap();
            let size = numbers(&c.content, "Tf", 1)[0];
            assert!(size > 1. && size < 4., "shrunk to fit a 3 pt cell: {size}");
        });
    }

    #[test]
    fn list_box_starts_at_ti_or_scrolls_to_the_first_selection() {
        let options: Vec<ChoiceOption> = (0..8).map(|i| ChoiceOption { export: format!("o{i}"), label: format!("o{i}") }).collect();
        let first_row = "0.0000 25.6000 100.0000 14.4000 re f";
        with_fonts(|fonts| {
            let mut miss = false;
            // `/TI` 5: seçili beşinci seçenek ilk satırdadır (eskiden hiç çizilmiyordu).
            let mut with_ti = look(100., 40., 0.);
            with_ti.top = 5;
            let c = list_box(fonts, &mut miss, &with_ti, &options, &["o5".into()]).unwrap();
            assert!(c.content.contains(first_row), "{}", c.content);
            // `/TI` 4 ve seçili beşinci seçenek zaten görünüyor: kaydırılmaz, ikinci satırda kalır (ilk seçiliye kaydırma farklı olurdu).
            let mut four = look(100., 40., 0.);
            four.top = 4;
            let c = list_box(fonts, &mut miss, &four, &options, &["o5".into()]).unwrap();
            assert!(c.content.contains("0.0000 11.2000 100.0000 14.4000 re f") && !c.content.contains(first_row), "{}", c.content);
            // `/TI` yok, seçili altıncı seçenek görünmüyor: ona kaydırılır.
            let c = list_box(fonts, &mut miss, &look(100., 40., 0.), &options, &["o6".into()]).unwrap();
            assert!(c.content.contains(first_row), "{}", c.content);
            // Otomatik boy kutuya göre: 14 pt yüksek kutuda 12 pt sabit boy değil.
            let c = list_box(fonts, &mut miss, &look(100., 14., 0.), &options, &[]).unwrap();
            assert!(numbers(&c.content, "Tf", 1)[0] < 12., "{}", c.content);
        });
    }

    #[test]
    fn list_box_with_a_tiny_font_size_does_not_overflow() {
        let options: Vec<ChoiceOption> = (0..3).map(|i| ChoiceOption { export: format!("o{i}"), label: format!("o{i}") }).collect();
        with_fonts(|fonts| {
            let mut tiny = look(100., 40., 0.);
            tiny.size = 1e-30;
            let mut miss = false;
            assert!(list_box(fonts, &mut miss, &tiny, &options, &["o2".into()]).is_ok());
        });
    }

    #[test]
    fn da_colour_and_underline_border_are_respected() {
        let doc = PdfDocument::new();
        let v = view(FieldKind::Text { multiline: false, comb: false, max_len: None, password: false });
        let w = widget(&doc, 100., 20., &|w| {
            let mut mk = doc.new_dict()?;
            mk.dict_put("BC", array(&doc, &[0., 0., 0.])?)?;
            w.dict_put("MK", mk)?;
            let mut bs = doc.new_dict()?;
            bs.dict_put("W", PdfObject::new_int(2)?)?;
            bs.dict_put("S", PdfObject::new_name("U")?)?;
            w.dict_put("BS", bs)?;
            w.dict_put("DA", PdfObject::new_string("/Helv 12 Tf 1 0 0 rg")?)
        });
        let l = look_of(&w, &v, "0 0 1 rg").unwrap();
        assert!(l.frame.contains(" l S") && !l.frame.contains(" re S"), "underline only: {}", l.frame);
        assert_eq!(l.ink, "1.0000 0.0000 0.0000 rg", "own /DA wins");
        // Çerçeve (kenarlık/alt çizgi) hem kapalı hem açık durumda çizilir.
        let (on, off) = (toggle_cached(&l, false), toggle_cached(&l, false).off);
        assert!(off.contains(" l S") && on.content.contains(" l S"), "{off}");
        // Alanın `/DA`'sı yoksa `/AcroForm /DA`; açık durum tiki bu renkle çizilir.
        let w = widget(&doc, 20., 20., &|_| Ok(()));
        let l = look_of(&w, &v, "0 0 1 rg").unwrap();
        assert_eq!(l.ink, "0.0000 0.0000 1.0000 rg");
        assert!(toggle_cached(&l, false).content.contains("0.0000 0.0000 1.0000 RG"));
    }
}

#[cfg(test)]
#[path = "fields_save_tests.rs"]
mod save_tests;
