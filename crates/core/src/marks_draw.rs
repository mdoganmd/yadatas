use crate::marks::{FontName, ImageMap, Mark, MarkupKind, PlacedMark, PointPt, Rgb, NOTE_SIZE};
use crate::render::rotated_ctm;
use crate::{FontRefusal, RectPt};
use mupdf::color::AnnotationColor;
use mupdf::pdf::{
    AnnotationFlags, InsertImageOptions, PageImageSource, PdfAnnotationType, PdfDocument, PdfObject, PdfPage,
};
use mupdf::{Buffer, Document, Error, Font, Matrix, Point, Quad, Rect};
use std::collections::HashMap;
use std::fmt::Write as _;

pub(crate) type DrawResult<T> = Result<T, Error>;

pub(crate) const LINE_HEIGHT: f32 = 1.2;
const HIGHLIGHT_OPACITY: f32 = 0.45;

/// Çizim sırasında biriken durum: atlanan eklemeler, eksik harfler, sayfa sarmalama.
#[derive(Default)]
pub(crate) struct DrawState {
    pub failed: usize,
    /// İki yazı tipinde de bulunmayan bir harf çizildi (Task 5: `WriteWarning::FontFallback`).
    pub missing_glyphs: bool,
    pub saving: bool,
    pub marked_boxes: Vec<i32>,
    /// Çizilen görsel/imza eklemelerinin XObject adları.
    pub images: Vec<String>,
    #[cfg(test)]
    pub force_original_embed_fail: bool,
    wrapped: bool,
}

impl DrawState {
    pub(crate) fn for_save() -> Self {
        Self { saving: true, ..Self::default() }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Face(pub FontName, pub bool, pub bool);

impl Face {
    fn names(self) -> (&'static str, &'static str) {
        let (family, filenames) = match self.0 {
            FontName::Arial => ("Arial", ["arial", "arialbd", "ariali", "arialbi"]),
            FontName::Calibri => ("Calibri", ["calibri", "calibrib", "calibrii", "calibriz"]),
            FontName::TimesNewRoman => ("TimesNewRoman", ["times", "timesbd", "timesi", "timesbi"]),
            FontName::SegoeUi => ("SegoeUI", ["segoeui", "segoeuib", "segoeuii", "segoeuiz"]),
            FontName::CourierNew => ("CourierNew", ["cour", "courbd", "couri", "courbi"]),
        };
        let style = usize::from(self.1) + 2 * usize::from(self.2);
        (family, filenames[style])
    }

    fn segoe(self) -> Face {
        Face(FontName::SegoeUi, self.1, self.2)
    }
}

/// Belgeden bağımsız yazı tipi yüzleri; belge iş parçacığındaki çalışma alanında yaşar ve ölçüm ile çizim paylaşır.
#[derive(Default)]
pub(crate) struct FontFaces {
    faces: HashMap<Face, Option<Font>>,
    originals: HashMap<OriginalKey, Result<Font, FontRefusal>>,
}

type OriginalKey = (String, bool, bool);

impl FontFaces {
    fn ensure(&mut self, face: Face) -> DrawResult<bool> {
        if let std::collections::hash_map::Entry::Vacant(slot) = self.faces.entry(face) {
            let (family, file) = face.names();
            let windows = std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into());
            let path = std::path::PathBuf::from(windows)
                .join("Fonts")
                .join(format!("{file}.ttf"));
            let font = match std::fs::read(path) {
                Ok(bytes) if embedding_allowed(&bytes, 0) => Some(Font::from_bytes(family, &bytes)?),
                _ => None,
            };
            slot.insert(font);
        }
        Ok(self.faces[&face].is_some())
    }

    pub(crate) fn font(&self, face: Face) -> DrawResult<&Font> {
        self.faces.get(&face).and_then(Option::as_ref).ok_or_else(|| invalid("font not loaded"))
    }

    /// (birincil, yedek): istenen yüz yoksa Segoe UI birincil olur.
    pub(crate) fn resolve(&mut self, face: Face) -> DrawResult<(Face, Option<Face>)> {
        let backup = face.segoe();
        let primary = if self.ensure(face)? {
            face
        } else if self.ensure(backup)? {
            backup
        } else {
            return Err(invalid("Windows font unavailable"));
        };
        let fallback = (primary != backup && self.ensure(backup)?).then_some(backup);
        Ok((primary, fallback))
    }

    fn load_original(&mut self, key: &OriginalKey) -> &Result<Font, FontRefusal> {
        self.originals.entry(key.clone()).or_insert_with(|| {
            crate::fonts::load_original(&key.0, key.1, key.2).map(|(_, font)| font)
        })
    }

    pub(crate) fn original_warning(&mut self, mark: &Mark) -> Option<FontRefusal> {
        let Mark::TextBox { original: Some(name), bold, italic, .. } = mark else { return None };
        self.load_original(&(name.clone(), *bold, *italic)).as_ref().err().copied()
    }

    fn text_box(&mut self, face: Face, original: Option<&str>) -> DrawResult<(Face, Option<Face>, Option<OriginalKey>)> {
        if let Some(name) = original {
            let key = (name.to_owned(), face.1, face.2);
            if self.load_original(&key).is_ok() {
                let backup = face.segoe();
                let fallback = self.ensure(backup)?.then_some(backup);
                return Ok((face, fallback, Some(key)));
            }
        }
        let (primary, fallback) = self.resolve(face)?;
        Ok((primary, fallback, None))
    }

    pub(crate) fn text_box_ascent(&mut self, face: Face, original: Option<&str>, size: f32) -> DrawResult<f32> {
        let (primary, _, original) = self.text_box(face, original)?;
        Ok(size * self.text_box_font(primary, original.as_ref())?.ascender())
    }

    fn text_box_font(&self, face: Face, original: Option<&OriginalKey>) -> DrawResult<&Font> {
        match original {
            Some(key) => self.original_font(key),
            None => self.font(face),
        }
    }

    fn original_font(&self, key: &OriginalKey) -> DrawResult<&Font> {
        self.originals.get(key).and_then(|font| font.as_ref().ok()).ok_or_else(|| invalid("font not loaded"))
    }
}

/// Bir belgeye ait yazı tipi nesneleri. Nesne başvuruları yalnız onları oluşturan belgede geçerlidir.
pub(crate) struct FontCache<'a> {
    pub(crate) faces: &'a mut FontFaces,
    objects: HashMap<Face, PdfObject>,
    original_objects: HashMap<OriginalKey, PdfObject>,
    /// Aynı belgeye ikinci bir tutamak; kimlik denetimi `ptr_eq` ile.
    owner: Option<PdfDocument>,
}

impl<'a> FontCache<'a> {
    pub(crate) fn new(faces: &'a mut FontFaces, doc: &PdfDocument) -> Self {
        Self { faces, objects: HashMap::new(), original_objects: HashMap::new(), owner: PdfDocument::try_from(Document::clone(doc)).ok() }
    }

    /// Daha önce aynı belgeye gömülmüş yazı tipi nesneleriyle kurar (kalıcı geçici sayfa: yazı tipi bir kez gömülür).
    pub(crate) fn with_objects(faces: &'a mut FontFaces, doc: &PdfDocument, objects: HashMap<Face, PdfObject>) -> Self {
        Self { objects, ..Self::new(faces, doc) }
    }

    pub(crate) fn into_objects(self) -> HashMap<Face, PdfObject> {
        self.objects
    }

    /// Bu önbelleğin belgeye gömdüğü yazı tiplerinin dosya nesne numaraları (alt kümeleme yalnız bunlara dokunur).
    pub(crate) fn font_file_objects(&self) -> DrawResult<Vec<i32>> {
        let mut files = Vec::new();
        for font in self.objects.values().chain(self.original_objects.values()) {
            let descendant = font.get_dict("DescendantFonts")?.and_then(|d| d.get_array(0).ok().flatten());
            let Some(descriptor) = descendant.as_ref().unwrap_or(font).get_dict("FontDescriptor")? else { continue };
            for key in ["FontFile", "FontFile2", "FontFile3"] {
                if let Some(file) = descriptor.get_dict(key)? {
                    files.push(file.as_indirect()?);
                }
            }
        }
        Ok(files)
    }

    pub(crate) fn object(&mut self, doc: &mut PdfDocument, face: Face) -> DrawResult<PdfObject> {
        if !self.owner.as_ref().is_some_and(|owner| owner.ptr_eq(doc)) {
            return Err(invalid("font cache belongs to another document"));
        }
        if let Some(object) = self.objects.get(&face) {
            return Ok(object.clone());
        }
        self.faces.ensure(face)?;
        let object = Self::embed(doc, self.faces.font(face)?)?;
        self.objects.insert(face, object.clone());
        Ok(object)
    }

    fn original_object(&mut self, doc: &mut PdfDocument, key: &OriginalKey) -> DrawResult<PdfObject> {
        if !self.owner.as_ref().is_some_and(|owner| owner.ptr_eq(doc)) {
            return Err(invalid("font cache belongs to another document"));
        }
        if let Some(object) = self.original_objects.get(key) {
            return Ok(object.clone());
        }
        let font = self.faces.original_font(key)?;
        // MuPDF'in yazı tipi önbelleği aynı koleksiyondaki yüzleri dosya özetiyle birleştirir.
        let mut isolated = PdfDocument::new();
        let object = doc.graft_object(&Self::embed(&mut isolated, font)?)?;
        self.original_objects.insert(key.clone(), object.clone());
        Ok(object)
    }

    fn embed(doc: &mut PdfDocument, font: &Font) -> DrawResult<PdfObject> {
        let object = doc.add_font(font)?;
        // MuPDF'nin ters cmap'i aynı glifi paylaşan U+0020/U+00A0'dan sonuncuyu (NBSP) yazar; boşluk normal boşluk olarak çıksın.
        let space = font.encode_character(0x20)?;
        if space != 0 && font.encode_character(0xA0)? == space {
            if let Some(mut map) = object.get_dict("ToUnicode")? {
                let text = String::from_utf8_lossy(&map.read_stream()?).into_owned();
                let fixed = text.replace(&format!("<{space:04x}> <00a0>"), &format!("<{space:04x}> <0020>"));
                if fixed != text {
                    map.write_stream_string(&fixed)?;
                }
            }
        }
        Ok(object)
    }
}

pub(crate) fn embedding_allowed(bytes: &[u8], index: u32) -> bool {
    fn number<const N: usize>(bytes: &[u8], start: usize) -> Option<[u8; N]> {
        bytes.get(start..)?.get(..N)?.try_into().ok()
    }
    let offset = if bytes.starts_with(b"ttcf") {
        let Some(count) = number(bytes, 8).map(u32::from_be_bytes) else { return false };
        if index >= count {
            return false;
        }
        let Some(offset) = (index as usize).checked_mul(4).and_then(|i| i.checked_add(12))
            .and_then(|i| number(bytes, i)).map(u32::from_be_bytes) else { return false };
        offset as usize
    } else if index == 0 {
        0
    } else {
        return false;
    };
    let Some(directory) = bytes.get(offset..).filter(|d| d.len() >= 12) else { return false };
    let Some(count) = number(directory, 4).map(u16::from_be_bytes) else {
        return false;
    };
    let (entries, _) = directory[12..].as_chunks::<16>();
    for entry in entries.iter().take(count.into()) {
        if &entry[..4] == b"OS/2" {
            let offset =
                u32::from_be_bytes(entry[8..12].try_into().expect("table offset")) as usize;
            let length = u32::from_be_bytes(entry[12..16].try_into().expect("table length"));
            if length < 10 {
                return false;
            }
            return offset
                .checked_add(8)
                .and_then(|at| number(bytes, at))
                .map(u16::from_be_bytes)
                .is_some_and(|flags| flags & (0x0002 | 0x0004 | 0x0100 | 0x0200) == 0);
        }
    }
    false
}

#[cfg(test)]
fn test_sfnt() -> Vec<u8> {
    let mut bytes = vec![0; 100];
    bytes[0..4].copy_from_slice(b"ttcf");
    bytes[7] = 1;
    bytes[11] = 2;
    bytes[15] = 20;
    bytes[19] = 48;
    for (face, table) in [(20, 76), (48, 88)] {
        bytes[face..face + 4].copy_from_slice(&[0, 1, 0, 0]);
        bytes[face + 5] = 1;
        bytes[face + 12..face + 16].copy_from_slice(b"OS/2");
        bytes[face + 23] = table;
        bytes[face + 27] = 10;
    }
    bytes
}

#[test]
fn ttc_face_fstype_read_per_face() {
    let mut bytes = test_sfnt();
    bytes[85] = 2;
    assert!(!embedding_allowed(&bytes, 0));
    assert!(embedding_allowed(&bytes, 1));
    assert!(!embedding_allowed(&bytes, 2));
}

#[test]
fn preview_print_only_refused() {
    let mut bytes = test_sfnt();
    bytes[97] = 4;
    assert!(!embedding_allowed(&bytes, 1));
}

#[test]
fn no_subsetting_refused() {
    let mut bytes = test_sfnt();
    bytes[96] = 1;
    assert!(!embedding_allowed(&bytes, 1));
}

/// Windows'un kendi normalleştiricisi: yeni paket gerekmez.
#[cfg(windows)]
pub(crate) fn nfc(text: &str) -> String {
    normalize(1, text)
}

/// Uyumluluk biçimi (ﬁ gibi bağlaçlar ayrılır); yalnız karşılaştırma için.
#[cfg(windows)]
pub(crate) fn nfkc(text: &str) -> String {
    normalize(5, text)
}

#[cfg(windows)]
fn normalize(form: i32, text: &str) -> String {
    #[link(name = "kernel32")]
    extern "system" {
        fn NormalizeString(form: i32, src: *const u16, src_len: i32, dst: *mut u16, dst_len: i32) -> i32;
    }
    if text.is_ascii() {
        return text.to_owned();
    }
    let src: Vec<u16> = text.encode_utf16().collect();
    let Ok(len) = i32::try_from(src.len()) else {
        return text.to_owned();
    };
    // 1 = NormalizationC, 5 = NormalizationKC
    let size = unsafe { NormalizeString(form, src.as_ptr(), len, std::ptr::null_mut(), 0) };
    if size <= 0 {
        return text.to_owned();
    }
    // Kestirim yetmeyebilir (ERROR_INSUFFICIENT_BUFFER): tampon büyütülerek birkaç kez yeniden denenir.
    let mut capacity = size;
    for _ in 0..4 {
        let mut out = vec![0u16; capacity as usize];
        let written = unsafe { NormalizeString(form, src.as_ptr(), len, out.as_mut_ptr(), capacity) };
        if written > 0 {
            return String::from_utf16(&out[..written as usize]).unwrap_or_else(|_| text.to_owned());
        }
        capacity = capacity.saturating_mul(2).max(written.saturating_neg());
    }
    text.to_owned()
}

#[cfg(not(windows))]
pub(crate) fn nfc(text: &str) -> String {
    text.to_owned()
}

#[cfg(not(windows))]
pub(crate) fn nfkc(text: &str) -> String {
    text.to_owned()
}

pub(crate) struct Glyph {
    pub fallback: bool,
    pub code: i32,
    pub advance: f32,
    pub space: bool,
}

pub(crate) struct TextLayout {
    pub lines: Vec<Vec<Glyph>>,
    pub missing: bool,
}

/// Satırlar boşluktan kırılır; yalnız tek başına sığmayan sözcük harf harf bölünür.
fn wrap_paragraph(lines: &mut Vec<Vec<Glyph>>, glyphs: Vec<Glyph>, width: f32) {
    let mut line: Vec<Glyph> = Vec::new();
    let mut x = 0.;
    let mut glyphs = glyphs.into_iter().peekable();
    while glyphs.peek().is_some() {
        let mut spaces = Vec::new();
        while glyphs.peek().is_some_and(|g| g.space) {
            spaces.extend(glyphs.next());
        }
        let mut word = Vec::new();
        while glyphs.peek().is_some_and(|g| !g.space) {
            word.extend(glyphs.next());
        }
        if word.is_empty() {
            // Satır sonundaki boşluklar taşabilir; yeni satır açmaz.
            line.append(&mut spaces);
            break;
        }
        let space_width: f32 = spaces.iter().map(|g| g.advance).sum();
        let word_width: f32 = word.iter().map(|g| g.advance).sum();
        if x + space_width + word_width > width && line.iter().any(|g| !g.space) {
            lines.push(std::mem::take(&mut line));
            x = 0.;
            spaces.clear();
        }
        let space_width: f32 = spaces.iter().map(|g| g.advance).sum();
        if x + space_width + word_width <= width {
            x += space_width + word_width;
            line.append(&mut spaces);
            line.append(&mut word);
        } else {
            // Sözcük tek başına sığmıyor: harf harf böl (satır başına en az bir harf).
            if x + space_width <= width {
                x += space_width;
                line.append(&mut spaces);
            }
            for glyph in word {
                if x + glyph.advance > width && !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                    x = 0.;
                }
                x += glyph.advance;
                line.push(glyph);
            }
        }
    }
    lines.push(line);
}

pub(crate) fn layout(text: &str, primary: &Font, fallback: Option<&Font>, size: f32, width: f32) -> DrawResult<TextLayout> {
    let mut lines = Vec::new();
    let mut missing = false;
    for paragraph in nfc(text).split('\n') {
        let mut glyphs = Vec::new();
        for ch in paragraph.chars() {
            let ch = if ch == '\t' { ' ' } else { ch };
            if ch.is_control() {
                continue;
            }
            let mut code = primary.encode_character(ch as i32)?;
            let mut used_fallback = false;
            if code == 0 {
                if let Some(other) = fallback {
                    let backup = other.encode_character(ch as i32)?;
                    if backup != 0 {
                        code = backup;
                        used_fallback = true;
                    }
                }
            }
            missing |= code == 0;
            let font = match (used_fallback, fallback) {
                (true, Some(other)) => other,
                _ => primary,
            };
            glyphs.push(Glyph {
                fallback: used_fallback,
                code,
                advance: font.advance_glyph(code)? * size,
                space: ch == ' ',
            });
        }
        wrap_paragraph(&mut lines, glyphs, width);
    }
    Ok(TextLayout { lines, missing })
}

fn text_height(primary: &Font, size: f32, lines: usize) -> f32 {
    size * (primary.ascender() - primary.descender())
        + lines.saturating_sub(1) as f32 * size * LINE_HEIGHT
}

/// Metnin sığması için gereken yükseklik (metin kutusunun dik çerçevesinde).
pub(crate) fn needed_height(
    faces: &mut FontFaces,
    text: &str,
    face: Face,
    original: Option<&str>,
    size: f32,
    width: f32,
) -> DrawResult<f32> {
    let (primary, fallback, original) = faces.text_box(face, original)?;
    let primary = faces.text_box_font(primary, original.as_ref())?;
    let fallback = fallback.map(|f| faces.font(f)).transpose()?;
    let laid = layout(text, primary, fallback, size, width)?;
    Ok(text_height(primary, size, laid.lines.len()))
}

pub(crate) fn correction_layout(
    faces: &mut FontFaces,
    text: &str,
    face: Face,
    original: Option<&str>,
    size: f32,
    width: f32,
) -> DrawResult<(TextLayout, f32, f32)> {
    let (primary, fallback, original) = faces.text_box(face, original)?;
    let primary = faces.text_box_font(primary, original.as_ref())?;
    let fallback = fallback.map(|f| faces.font(f)).transpose()?;
    let laid = layout(text, primary, fallback, size, width)?;
    let mut height = text_height(primary, size, laid.lines.len());
    if let Some(fallback) = fallback.filter(|_| laid.lines.iter().flatten().any(|g| g.fallback)) {
        height += size * (primary.descender() - fallback.descender()).max(0.);
    }
    Ok((laid, size * primary.ascender(), height))
}

pub(crate) fn array(doc: &PdfDocument, values: &[f32]) -> DrawResult<PdfObject> {
    let mut array = doc.new_array()?;
    for &value in values {
        array.array_push(PdfObject::new_real(value)?)?;
    }
    Ok(array)
}

fn pdf_rect(rect: RectPt) -> Rect {
    Rect::new(rect.x, rect.y, rect.x + rect.w, rect.y + rect.h)
}

fn color(Rgb(r, g, b): Rgb) -> [f32; 3] {
    [r, g, b].map(|v| f32::from(v) / 255.)
}

fn annot_color(rgb: Rgb) -> AnnotationColor {
    let [red, green, blue] = color(rgb);
    AnnotationColor::Rgb { red, green, blue }
}

pub(crate) fn append_annotation(
    doc: &PdfDocument,
    page: &mut PdfObject,
    item: PdfObject,
) -> DrawResult<()> {
    if let Some(mut list) = page.get_dict("Annots")? {
        return list.array_push(item);
    }
    let mut list = doc.new_array()?;
    list.array_push(item)?;
    page.dict_put("Annots", list)
}

pub(crate) fn appearance(
    doc: &mut PdfDocument,
    width: f32,
    height: f32,
    matrix: Option<[f32; 6]>,
    resources: PdfObject,
    content: &str,
) -> DrawResult<PdfObject> {
    let mut form = doc.new_dict()?;
    form.dict_put("Type", PdfObject::new_name("XObject")?)?;
    form.dict_put("Subtype", PdfObject::new_name("Form")?)?;
    form.dict_put("BBox", array(doc, &[0., 0., width, height])?)?;
    if let Some(matrix) = matrix {
        form.dict_put("Matrix", array(doc, &matrix)?)?;
    }
    form.dict_put("Resources", resources)?;
    let stream = doc.add_stream(&Buffer::from_bytes(content.as_bytes())?, Some(&form), false)?;
    let mut ap = doc.new_dict()?;
    ap.dict_put("N", stream)?;
    Ok(ap)
}

fn text_annotation(
    doc: &PdfDocument,
    subtype: &str,
    rect: Rect,
    text: &str,
    flags: AnnotationFlags,
    ap: PdfObject,
) -> DrawResult<PdfObject> {
    let mut item = doc.new_dict()?;
    item.dict_put("Type", PdfObject::new_name("Annot")?)?;
    item.dict_put("Subtype", PdfObject::new_name(subtype)?)?;
    item.dict_put("Rect", array(doc, &[rect.x0, rect.y0, rect.x1, rect.y1])?)?;
    item.dict_put("F", PdfObject::new_int(flags.bits())?)?;
    item.dict_put(
        "Contents",
        PdfObject::new_string(&text.replace('\0', "\u{fffd}"))?,
    )?;
    item.dict_put("AP", ap)?;
    Ok(item)
}

/// Dik duran bir nesnenin yerleşim matrisi. `upright` (saat yönünde derece) nesnenin dik göründüğü sayfa görünümünün dönüşüdür;
/// döndürülmemiş sayfa uzayında nesne bu kadar saat yönünün TERSİNE döndürülerek yazılır (FreeText `/Rotate` aynı yönde): (uw x uh) boyutlu dik çerçeveyi
/// (x0, y0) başlangıçlı sayfa dikdörtgenine yerleştirir.
fn upright_matrix(upright: u16, uw: f32, uh: f32, x0: f32, y0: f32) -> [f32; 6] {
    match upright % 360 {
        90 => [0., 1., -1., 0., x0 + uh, y0],
        180 => [-1., 0., 0., -1., x0 + uw, y0 + uh],
        270 => [0., -1., 1., 0., x0, y0 + uw],
        _ => [1., 0., 0., 1., x0, y0],
    }
}

fn upright_size(upright: u16, w: f32, h: f32) -> (f32, f32) {
    if upright % 180 == 90 {
        (h, w)
    } else {
        (w, h)
    }
}

#[allow(clippy::too_many_arguments)]
fn text_box_appearance(
    doc: &mut PdfDocument,
    fonts: &mut FontCache,
    face: Face,
    original: Option<&str>,
    text: &str,
    (uw, uh): (f32, f32),
    upright: u16,
    size: f32,
    rgb: Rgb,
    state: &mut DrawState,
    require_original: bool,
) -> DrawResult<(PdfObject, PdfObject, Face)> {
    let (primary, fallback, original) = fonts.faces.text_box(face, original)?;
    if require_original && original.is_none() {
        return Err(invalid("original font unavailable"));
    }
    let primary_font = fonts.faces.text_box_font(primary, original.as_ref())?;
    let laid = layout(
        text,
        primary_font,
        fallback.map(|f| fonts.faces.font(f)).transpose()?,
        size,
        uw,
    )?;
    state.missing_glyphs |= laid.missing;
    let ascender = primary_font.ascender();
    let primary_object = match original.as_ref() {
        Some(key) => {
            #[cfg(test)]
            if state.force_original_embed_fail && require_original {
                return Err(invalid("injected font embed failure"));
            }
            fonts.original_object(doc, key)?
        }
        None => fonts.object(doc, primary)?,
    };
    let fallback_object = match fallback {
        Some(f) if laid.lines.iter().flatten().any(|g| g.fallback) => Some(fonts.object(doc, f)?),
        _ => None,
    };
    let [r, g, b] = color(rgb);
    let mut commands = format!("BT {r:.6} {g:.6} {b:.6} rg\n");
    let mut used_fonts = doc.new_dict()?;
    used_fonts.dict_put("F0", primary_object.clone())?;
    if let Some(object) = &fallback_object {
        used_fonts.dict_put("F1", object.clone())?;
    }
    let mut current = None;
    for (n, line) in laid.lines.iter().enumerate() {
        let y = uh - size * ascender - n as f32 * size * LINE_HEIGHT;
        let mut x = 0.;
        for glyph in line {
            if current != Some(glyph.fallback) {
                current = Some(glyph.fallback);
                writeln!(commands, "/F{} {size:.6} Tf", u8::from(glyph.fallback)).expect("write to string");
            }
            writeln!(commands, "1 0 0 1 {x:.6} {y:.6} Tm <{:04X}> Tj", glyph.code).expect("write to string");
            x += glyph.advance;
        }
    }
    commands.push_str("ET\n");
    let mut resources = doc.new_dict()?;
    resources.dict_put("Font", used_fonts)?;
    let matrix = (!upright.is_multiple_of(360)).then(|| upright_matrix(upright, uw, uh, 0., 0.));
    let ap = appearance(doc, uw, uh, matrix, resources, &commands)?;
    Ok((ap, primary_object, primary))
}

#[allow(clippy::too_many_arguments)]
fn subset_box_appearance(
    doc: &mut PdfDocument,
    faces: &mut FontFaces,
    face: Face,
    original: &str,
    text: &str,
    extent: (f32, f32),
    upright: u16,
    size: f32,
    rgb: Rgb,
    state: &mut DrawState,
) -> DrawResult<(PdfObject, PdfObject, Face)> {
    // Başarısız alt kümeleme başka kutuların yazı tipini değiştirmesin.
    let mut isolated = PdfDocument::new();
    let mut page = isolated.new_page((extent.0.max(extent.1), extent.0.max(extent.1)))?;
    let mut fonts = FontCache::new(faces, &isolated);
    let (ap, font, used) = text_box_appearance(&mut isolated, &mut fonts, face, Some(original), text, extent, upright, size, rgb, state, true)?;
    let mut xobjects = isolated.new_dict()?;
    let normal = ap.get_dict("N")?.ok_or_else(|| invalid("missing normal appearance"))?;
    xobjects.dict_put("Edit", normal)?;
    let mut resources = isolated.new_dict()?;
    resources.dict_put("XObject", xobjects)?;
    page.object().dict_put("Resources", resources)?;
    page.insert_contents(&mut isolated, b"/Edit Do\n", true)?;
    let files = fonts.font_file_objects()?;
    isolated.subset_fonts(&[], &files)?;
    // MuPDF bazı alt kümeleme hatalarında başarı döndürür, yazı tipi adını değiştirmez.
    let name = font.get_dict("BaseFont")?.ok_or_else(|| invalid("missing font name"))?.as_name()?;
    if !name.get(..7).is_some_and(|prefix| prefix[6] == b'+' && prefix[..6].iter().all(u8::is_ascii_uppercase)) {
        return Err(invalid("original font was not subset"));
    }
    let mut pair = isolated.new_array()?;
    pair.array_push(ap)?;
    pair.array_push(font)?;
    let pair = doc.graft_object(&pair)?;
    Ok((
        pair.get_array(0)?.ok_or_else(|| invalid("missing appearance"))?,
        pair.get_array(1)?.ok_or_else(|| invalid("missing font"))?,
        used,
    ))
}

pub(crate) fn invalid(message: &str) -> Error {
    Error::InvalidArgument(message.into())
}

/// Ekleme çerçevesi (sayfanın döndürülmemiş, CropBox başlangıçlı, y aşağı çerçevesi) ile sayfa uzayları arasındaki dönüşümler.
pub(crate) struct PageFrame {
    to_view: Matrix,
    to_pdf: Matrix,
    /// Çerçeveden PDF kullanıcı uzayına.
    to_user: Matrix,
}

impl PageFrame {
    pub(crate) fn of(page: &PdfPage) -> DrawResult<Self> {
        let rotation = crate::marks_read::page_rotation(page)?;
        let bounds = page.bounds()?;
        let (mut width, mut height) = (bounds.width(), bounds.height());
        if matches!(rotation, 90 | 270) {
            (width, height) = (height, width);
        }
        let to_view = rotated_ctm(Rect::new(0., 0., width, height), 1., rotation);
        let to_pdf = page
            .ctm()?
            .invert()
            .ok_or_else(|| invalid("invalid page transform"))?;
        let mut to_user = to_view.clone();
        to_user.concat(to_pdf.clone());
        Ok(Self { to_view, to_pdf, to_user })
    }

    fn view(&self, p: PointPt) -> Point {
        Point::new(p.x, p.y).transform(&self.to_view)
    }

    fn user_rect(&self, rect: RectPt) -> Rect {
        pdf_rect(rect).transform(&self.to_user)
    }
}

/// Altın rengi, not simgesinin çizgi rengidir (`--note-ink`).
const NOTE_INK: [f32; 3] = [0.588_235, 0.419_608, 0.141_176];

pub(crate) fn pdf_date_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Howard Hinnant'ın civil_from_days algoritması.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("D:{year:04}{month:02}{day:02}{:02}{:02}{:02}Z", rem / 3_600, rem % 3_600 / 60, rem % 60)
}

/// Geçerli bir PDF tarihi ise olduğu gibi, değilse şimdiki zaman.
fn creation_date(created: &str) -> String {
    let created = created.trim().replace('\0', "");
    if crate::props::parse_pdf_date(&created).is_some() {
        if created.starts_with("D:") {
            created
        } else {
            format!("D:{created}")
        }
    } else {
        pdf_date_now()
    }
}

/// Opaklık için yazılan grafik durumlarına Multiply karışımı ekler.
fn multiply_blend(annot: &PdfObject) -> DrawResult<()> {
    let Some(ap) = annot.get_dict("AP")? else { return Ok(()) };
    let Some(normal) = ap.get_dict("N")? else { return Ok(()) };
    let Some(resources) = normal.get_dict("Resources")? else { return Ok(()) };
    let Some(states) = resources.get_dict("ExtGState")? else { return Ok(()) };
    for i in 0..states.dict_len()? {
        if let Some(mut state) = states.get_dict_val(i as i32)? {
            if state.is_dict()? && state.get_dict("BM")?.is_none() {
                state.dict_put("BM", PdfObject::new_name("Multiply")?)?;
            }
        }
    }
    Ok(())
}

fn draw_mark(
    doc: &mut PdfDocument,
    page: &mut PdfPage,
    frame: &PageFrame,
    placed: &PlacedMark,
    images: &ImageMap,
    fonts: &mut FontCache,
    state: &mut DrawState,
) -> DrawResult<()> {
    match &placed.mark {
        Mark::TextMarkup { kind, quads, color } => {
            let kind = match kind {
                MarkupKind::Highlight => PdfAnnotationType::Highlight,
                MarkupKind::Underline => PdfAnnotationType::Underline,
                MarkupKind::StrikeOut => PdfAnnotationType::StrikeOut,
            };
            let mut annot = page.create_annotation(kind)?;
            annot.set_quad_points(
                quads
                    .iter()
                    .map(|q| Quad {
                        ul: frame.view(q.ul),
                        ur: frame.view(q.ur),
                        ll: frame.view(q.ll),
                        lr: frame.view(q.lr),
                    })
                    .collect::<Vec<_>>(),
            )?;
            annot.set_color(annot_color(*color))?;
            if kind == PdfAnnotationType::Highlight {
                annot.set_opacity(HIGHLIGHT_OPACITY)?;
            }
            annot.update()?;
            if kind == PdfAnnotationType::Highlight {
                multiply_blend(&annot.object())?;
            }
        }
        Mark::Ink {
            strokes,
            color,
            width,
            highlighter,
            stamp,
        } => {
            let mut annot = page
                .add_ink_annotation(strokes.iter().map(|s| s.iter().map(|p| frame.view(*p))))?;
            annot.set_color(annot_color(*color))?;
            annot.set_border_width(*width)?;
            if *highlighter {
                annot.set_opacity(HIGHLIGHT_OPACITY)?;
            }
            annot.update()?;
            if *highlighter {
                multiply_blend(&annot.object())?;
            }
            if *stamp {
                // Özel anahtar: standart okuyucular bilinmeyen anahtarları yok sayar.
                annot.object().dict_put("PdfAppStamp", PdfObject::new_bool(true))?;
            }
        }
        Mark::Note { at, text, created } => {
            let icon = RectPt { x: at.x, y: at.y, w: NOTE_SIZE, h: NOTE_SIZE };
            let view = pdf_rect(icon).transform(&frame.to_view);
            let raw = frame.user_rect(icon);
            // MuPDF /NoRotate açıklamasını PDF Rect'inin sol üst köşesi etrafında döndürür.
            let anchor = Point::new(view.x0, view.y0).transform(&frame.to_pdf);
            let rect = Rect::new(
                anchor.x,
                anchor.y - raw.height(),
                anchor.x + raw.width(),
                anchor.y,
            );
            let ap = appearance(doc, NOTE_SIZE, NOTE_SIZE, None, doc.new_dict()?,
                "0.588235 0.419608 0.141176 RG 1.25 w 2 2 m 18 2 l 18 12 l 12 18 l 2 18 l h S 12 18 m 12 12 l 18 12 l S 6 10 m 10 10 l 6 6 m 14 6 l S")?;
            let flags = AnnotationFlags::IS_PRINT | AnnotationFlags::NO_ROTATE;
            let mut item = text_annotation(doc, "Text", rect, &nfc(text), flags, ap)?;
            item.dict_put("Name", PdfObject::new_name("Note")?)?;
            item.dict_put("C", array(doc, &NOTE_INK)?)?;
            let date = creation_date(created);
            item.dict_put("CreationDate", PdfObject::new_string(&date)?)?;
            // Not yeniden çizildiğinde (yeni ya da düzenlenmiş) son değişiklik zamanı şimdidir.
            item.dict_put("M", PdfObject::new_string(&pdf_date_now())?)?;
            let mut target = page.object();
            let item = doc.add_object(&item)?;
            append_annotation(doc, &mut target, item)?;
        }
        Mark::TextBox {
            rect,
            text,
            font,
            original,
            bake,
            size,
            bold,
            italic,
            color: rgb,
            upright,
            ..
        } => {
            let face = Face(*font, *bold, *italic);
            let size_upright = upright_size(*upright, rect.w, rect.h);
            let text = nfc(text);
            let (ap, font_object, used) = if let Some(original) = original.as_deref().filter(|_| *bake && state.saving) {
                match subset_box_appearance(doc, fonts.faces, face, original, &text, size_upright, *upright, *size, *rgb, state) {
                    Ok(result) => result,
                    Err(_) => {
                        state.missing_glyphs = true;
                        text_box_appearance(doc, fonts, face, None, &text, size_upright, *upright, *size, *rgb, state, false)?
                    }
                }
            } else {
                text_box_appearance(doc, fonts, face, original.as_deref(), &text, size_upright, *upright, *size, *rgb, state, false)?
            };
            let mut item = text_annotation(
                doc,
                "FreeText",
                frame.user_rect(*rect),
                &text,
                AnnotationFlags::IS_PRINT,
                ap,
            )?;
            let [r, g, b] = color(*rgb);
            let (name, _) = used.names();
            let style = match (used.1, used.2) {
                (false, false) => "",
                (true, false) => "-Bold",
                (false, true) => "-Italic",
                (true, true) => "-BoldItalic",
            };
            let da = format!("/{name}{style} {size:.6} Tf {r:.6} {g:.6} {b:.6} rg");
            item.dict_put("DA", PdfObject::new_string(&da)?)?;
            let mut dr_fonts = doc.new_dict()?;
            dr_fonts.dict_put(format!("{name}{style}").as_str(), font_object)?;
            let mut dr = doc.new_dict()?;
            dr.dict_put("Font", dr_fonts)?;
            item.dict_put("DR", dr)?;
            let mut border = doc.new_dict()?;
            border.dict_put("W", PdfObject::new_int(0)?)?;
            item.dict_put("BS", border)?;
            if !upright.is_multiple_of(360) {
                item.dict_put("Rotate", PdfObject::new_int(i32::from(*upright % 360))?)?;
            }
            let mut target = page.object();
            let item = doc.add_object(&item)?;
            let marked = (*bake && state.saving).then(|| item.as_indirect()).transpose()?;
            append_annotation(doc, &mut target, item)?;
            state.marked_boxes.extend(marked);
        }
        Mark::Image { rect, image, upright } | Mark::Signature { rect, image, upright } => {
            let image = images
                .get(image)
                .ok_or_else(|| invalid("missing mark image"))?;
            let user = frame.user_rect(*rect);
            let (uw, uh) = upright_size(*upright, user.width(), user.height());
            let m = upright_matrix(*upright, uw, uh, user.x0, user.y0);
            let [a, b, c, d, e, f] = m;
            // Duruşu matris verir, gömülen JPEG'in etiketi ikinci kez döndürmesin.
            let (embedded, exif) = if image.reencode_for_pdf {
                let png = crate::image_tools::to_png(&image.bytes).map_err(|_| invalid("invalid mark image"))?;
                (std::borrow::Cow::Owned(png), 1)
            } else {
                (crate::image_tools::neutral_jpeg_orientation(&image.bytes), crate::image_tools::exif_orientation(&image.bytes))
            };
            let (rw, rh) = if exif >= 5 { (uh, uw) } else { (uw, uh) };
            let [oa, ob, oc, od, oe, of] = crate::image_tools::orient_matrix(exif, rw, rh);
            let open = format!("q {a} {b} {c} {d} {e} {f} cm
{oa} {ob} {oc} {od} {oe} {of} cm
");
            let source = PageImageSource::Bytes { data: &embedded, format_hint: None };
            if placed.behind {
                // Özgün içeriğin önüne, kendi q/Q'su içinde: grafik durumu içeriğe sızmaz. Başa eklendiği için ters sırayla yazılır.
                page.insert_contents(doc, b"Q
", false)?;
                let inserted = page.insert_image(doc, Rect::new(0., 0., rw, rh), source, InsertImageOptions { overlay: false, ..Default::default() });
                page.insert_contents(doc, open.as_bytes(), false)?;
                state.images.push(inserted?.name);
                return Ok(());
            }
            // Sayfa içeriği bir kez q/Q ile sarılır: dengesiz bir içerik eklenen görseli bozmasın.
            if !state.wrapped {
                page.wrap_contents(doc)?;
                state.wrapped = true;
            }
            page.insert_contents(doc, open.as_bytes(), true)?;
            let inserted = page.insert_image(doc, Rect::new(0., 0., rw, rh), source, Default::default());
            // Dengeyi her durumda kapat.
            page.insert_contents(doc, b"Q
", true)?;
            state.images.push(inserted?.name);
        }
    }
    Ok(())
}

/// Ekleme geometrisi, sayfanın döndürülmemiş CropBox çerçevesindedir. Çizilemeyen ekleme yalnız kendisi atlanır
/// (`state.failed`); sayfa ve diğer eklemeler çizilmeye devam eder.
pub(crate) fn add_page_marks(
    doc: &mut PdfDocument,
    page: &mut PdfPage,
    marks: &[PlacedMark],
    images: &ImageMap,
    fonts: &mut FontCache,
    state: &mut DrawState,
) -> DrawResult<()> {
    let frame = PageFrame::of(page)?;
    for placed in draw_order(marks) {
        let before = annotation_count(page);
        if draw_mark(doc, page, &frame, placed, images, fonts, state).is_err() {
            state.failed += 1;
            // Yarım kalan açıklama sayfada kalmasın.
            if let Ok(Some(mut list)) = page.object().get_dict("Annots") {
                while list.len().is_ok_and(|n| n > before) {
                    let last = list.len().unwrap_or(0) as i32 - 1;
                    if list.array_delete(last).is_err() {
                        break;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Çizim sırası: önce sayfanın önündekiler, sonra arkadakiler ters sırayla (içeriğin başına eklendikleri için alttaki en son yazılır).
pub(crate) fn draw_order(marks: &[PlacedMark]) -> impl Iterator<Item = &PlacedMark> {
    marks.iter().filter(|p| !p.behind).chain(marks.iter().rev().filter(|p| p.behind))
}

fn annotation_count(page: &PdfPage) -> usize {
    page.object().get_dict("Annots").ok().flatten().and_then(|list| list.len().ok()).unwrap_or(0)
}

fn numbers_of(obj: &PdfObject) -> DrawResult<Vec<f32>> {
    obj.array_iter()?.map(|v| v?.as_float()).collect()
}

fn points(mark: &Mark) -> Option<Vec<PointPt>> {
    match mark {
        Mark::TextMarkup { quads, .. } => {
            Some(quads.iter().flat_map(|q| [q.ul, q.ur, q.ll, q.lr]).collect())
        }
        Mark::Ink { strokes, .. } => Some(strokes.iter().flatten().copied().collect()),
        _ => None,
    }
}

fn bounds_of(points: &[PointPt]) -> Option<[f32; 4]> {
    let first = points.first()?;
    let mut b = [first.x, first.y, first.x, first.y];
    for p in points {
        b = [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)];
    }
    Some(b)
}

/// Eski sınırlardan yenilerine ölçek + öteleme; tek boyutu sıfır olan (yatay çizgi gibi) sınırlar ölçeklenmez.
fn fit(old: [f32; 4], new: [f32; 4]) -> Option<Matrix> {
    const EPS: f32 = 1e-3;
    let axis = |o0: f32, o1: f32, n0: f32, n1: f32| {
        let (ow, nw) = (o1 - o0, n1 - n0);
        if ow > EPS {
            let s = nw / ow;
            (s > EPS).then_some((s, n0 - o0 * s))
        } else {
            (nw <= EPS).then_some((1., n0 - o0))
        }
    };
    let (sx, tx) = axis(old[0], old[2], new[0], new[2])?;
    let (sy, ty) = axis(old[1], old[3], new[1], new[3])?;
    Some(Matrix::new(sx, 0., 0., sy, tx, ty))
}

/// Yalnız konumu ya da boyutu değişmiş bir eklemenin çerçevedeki dönüşümü; başka bir şey (renk, metin, kalınlık)
/// değiştiyse `None`: o zaman ekleme bizim kurallarımızla yeniden çizilir.
fn affine_between(old: &Mark, new: &Mark) -> Option<Matrix> {
    let same_points = |a: &[PointPt], b: &[PointPt]| -> Option<Matrix> {
        let matrix = fit(bounds_of(a)?, bounds_of(b)?)?;
        let near = |x: f32, y: f32| (x - y).abs() < 0.01;
        let consistent = a.iter().zip(b).all(|(p, q)| {
            let (x, y) = matrix.transform_xy(p.x, p.y);
            near(x, q.x) && near(y, q.y)
        });
        (a.len() == b.len() && consistent).then_some(matrix)
    };
    match (old, new) {
        (
            Mark::TextMarkup { kind: k1, color: c1, .. },
            Mark::TextMarkup { kind: k2, color: c2, .. },
        ) if k1 == k2 && c1 == c2 => same_points(&points(old)?, &points(new)?),
        (
            Mark::Ink { color: c1, width: w1, highlighter: h1, strokes: s1, stamp: k1 },
            Mark::Ink { color: c2, width: w2, highlighter: h2, strokes: s2, stamp: k2 },
        ) if c1 == c2 && w1 == w2 && h1 == h2 && k1 == k2 && s1.len() == s2.len()
            && s1.iter().zip(s2).all(|(a, b)| a.len() == b.len()) =>
        {
            same_points(&points(old)?, &points(new)?)
        }
        (Mark::Note { at: a1, text: t1, created: d1 }, Mark::Note { at: a2, text: t2, created: d2 })
            if t1 == t2 && d1 == d2 =>
        {
            Some(Matrix::new_translate(a2.x - a1.x, a2.y - a1.y))
        }
        (
            Mark::TextBox { rect: r1, text: t1, font: f1, original: o1, size: s1, bold: b1, italic: i1, color: c1, upright: u1, .. },
            Mark::TextBox { rect: r2, text: t2, font: f2, original: o2, size: s2, bold: b2, italic: i2, color: c2, upright: u2, .. },
        ) if (t1, f1, o1, s1, b1, i1, c1, u1) == (t2, f2, o2, s2, b2, i2, c2, u2) => {
            fit([r1.x, r1.y, r1.x + r1.w, r1.y + r1.h], [r2.x, r2.y, r2.x + r2.w, r2.y + r2.h])
        }
        _ => None,
    }
}

fn map_points(doc: &PdfDocument, source: &PdfObject, matrix: &Matrix) -> DrawResult<PdfObject> {
    let mut out = doc.new_array()?;
    if source.len()? > 0 && source.get_array(0)?.is_some_and(|first| first.is_array().unwrap_or(false)) {
        for stroke in source.array_iter()? {
            out.array_push(map_points(doc, &stroke?, matrix)?)?;
        }
        return Ok(out);
    }
    for pair in numbers_of(source)?.as_chunks::<2>().0 {
        let (x, y) = matrix.transform_xy(pair[0], pair[1]);
        out.array_push(PdfObject::new_real(x)?)?;
        out.array_push(PdfObject::new_real(y)?)?;
    }
    Ok(out)
}

/// Dosyadan gelen bir açıklama yalnız taşındı ya da boyutlandıysa kendi görünümünü korur: Rect, QuadPoints/InkList ve
/// görünüm `/Matrix`'i aynı dönüşümle güncellenir. Dönüştürülemiyorsa (`Ok(false)`) hiçbir şeye dokunulmaz ve
/// çağıran bizim kurallarımızla yeniden çizer. `annot`, açıklamanın sözlüğüdür (Task 5 de kullanır).
pub(crate) fn transform_file_annotation(
    doc: &PdfDocument,
    frame: &PageFrame,
    annot: &mut PdfObject,
    old: &Mark,
    new: &Mark,
) -> DrawResult<bool> {
    let Some(affine) = affine_between(old, new) else { return Ok(false) };
    let Some(inverse) = frame.to_user.invert() else { return Ok(false) };
    let mut user = inverse;
    user.concat(affine);
    user.concat(frame.to_user.clone());
    let Some(mut normal) = annot.get_dict("AP")?.map(|ap| ap.get_dict("N")).transpose()?.flatten() else {
        return Ok(false);
    };
    let (Some(bbox), Some(rect)) = (normal.get_dict("BBox")?, annot.get_dict("Rect")?) else {
        return Ok(false);
    };
    let (bbox, rect) = (numbers_of(&bbox)?, numbers_of(&rect)?);
    let matrix = match normal.get_dict("Matrix")? {
        Some(m) => numbers_of(&m)?,
        None => vec![1., 0., 0., 1., 0., 0.],
    };
    if bbox.len() != 4 || rect.len() != 4 || matrix.len() != 6 {
        return Ok(false);
    }
    let old_rect = Rect::new(rect[0].min(rect[2]), rect[1].min(rect[3]), rect[0].max(rect[2]), rect[1].max(rect[3]));
    let m = Matrix::new(matrix[0], matrix[1], matrix[2], matrix[3], matrix[4], matrix[5]);
    let shown = Rect::new(bbox[0], bbox[1], bbox[2], bbox[3]).transform(&m);
    let scale = |wanted: f32, have: f32| if have > 1e-6 { wanted / have } else { 1. };
    let (sx, sy) = (scale(old_rect.width(), shown.width()), scale(old_rect.height(), shown.height()));
    // Görünümü önce eski Rect'e oturtan dönüşüm, sonra taşıma/boyutlama: yeni /Matrix, BBox'ı doğrudan yeni Rect'e koyar.
    let mut next = m.clone();
    next.concat(Matrix::new(sx, 0., 0., sy, old_rect.x0 - shown.x0 * sx, old_rect.y0 - shown.y0 * sy));
    next.concat(user.clone());
    let moved = old_rect.transform(&user);
    annot.dict_put("Rect", array(doc, &[moved.x0, moved.y0, moved.x1, moved.y1])?)?;
    for key in ["QuadPoints", "InkList"] {
        if let Some(list) = annot.get_dict(key)? {
            annot.dict_put(key, map_points(doc, &list, &user)?)?;
        }
    }
    normal.dict_put("Matrix", array(doc, &[next.a, next.b, next.c, next.d, next.e, next.f])?)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::marks::PlacedMark;

    #[test]
    fn upright_matrices_fill_the_page_rectangle() {
        for upright in [0, 90, 180, 270] {
            let (uw, uh) = (30., 10.);
            let [a, b, c, d, e, f] = upright_matrix(upright, uw, uh, 5., 7.);
            let m = Matrix::new(a, b, c, d, e, f);
            let r = Rect::new(0., 0., uw, uh).transform(&m);
            let (w, h) = if upright % 180 == 90 { (uh, uw) } else { (uw, uh) };
            assert!((r.x0 - 5.).abs() < 1e-4 && (r.y0 - 7.).abs() < 1e-4, "{upright}: {r:?}");
            assert!((r.width() - w).abs() < 1e-4 && (r.height() - h).abs() < 1e-4, "{upright}: {r:?}");
        }
    }

    fn glyphs(text: &str) -> Vec<Glyph> {
        text.chars().map(|c| Glyph { fallback: false, code: 1, advance: 1., space: c == ' ' }).collect()
    }

    fn wrapped(text: &str, width: f32) -> Vec<String> {
        let mut lines = Vec::new();
        wrap_paragraph(&mut lines, glyphs(text), width);
        lines.iter().map(|l| l.iter().map(|g| if g.space { ' ' } else { 'x' }).collect()).collect()
    }

    #[test]
    fn words_wrap_at_spaces_and_only_long_words_split() {
        assert_eq!(wrapped("aa bb cc", 5.), ["xx xx", "xx"]);
        assert_eq!(wrapped("aa bb cc", 8.), ["xx xx xx"]);
        assert_eq!(wrapped("abcdefg hi", 3.), ["xxx", "xxx", "x", "xx"]);
        assert_eq!(wrapped("", 3.), [""]);
        assert_eq!(wrapped("ab  ", 3.), ["xx  "]);
    }

    #[test]
    fn nfc_composes_combining_marks() {
        assert_eq!(nfc("g\u{306}u\u{308}"), "\u{11f}\u{fc}");
        assert_eq!(nfc("plain"), "plain");
    }

    fn page_with(mark: Mark) -> (PdfDocument, DrawState) {
        let mut doc = PdfDocument::new();
        let mut page = doc.new_page((200., 150.)).unwrap();
        let mut faces = FontFaces::default();
        let mut state = DrawState::default();
        {
            let mut fonts = FontCache::new(&mut faces, &doc);
            let placed = PlacedMark { id: crate::MarkId(1), origin: crate::Origin::New, mark, font_replaced: None, correction_font: None, view_rotation: 0, behind: false };
            add_page_marks(&mut doc, &mut page, &[placed], &ImageMap::new(), &mut fonts, &mut state).unwrap();
        }
        drop(page);
        (doc, state)
    }

    fn only_annotation(doc: &PdfDocument) -> PdfObject {
        let page = doc.load_pdf_page(0).unwrap();
        let annots = page.object().get_dict("Annots").unwrap().unwrap();
        annots.get_array(0).unwrap().unwrap()
    }

    fn text_box(text: &str) -> Mark {
        Mark::TextBox {
            rect: RectPt { x: 10., y: 10., w: 120., h: 30. },
            text: text.into(),
            font: FontName::Arial,
            original: None,
            bake: false,
            size: 14.,
            bold: false,
            italic: false,
            color: Rgb(0, 0, 0),
            upright: 0,
        }
    }

    #[test]
    fn text_box_validates_original_font_name() {
        let mut mark = text_box("Ornek satir");
        assert_eq!(mark.validate(), Ok(()));
        for (name, expected) in [
            ("ş".repeat(64), Ok(())),
            ("ş".repeat(65), Err(crate::CoreError::InvalidMark)),
            ("Arial\0".into(), Err(crate::CoreError::InvalidMark)),
            ("Arial\u{85}".into(), Err(crate::CoreError::InvalidMark)),
        ] {
            if let Mark::TextBox { original, .. } = &mut mark {
                *original = Some(name);
            }
            assert_eq!(mark.validate(), expected);
        }
    }

    #[test]
    fn font_cache_rejects_another_document() {
        let (doc_a, doc_b) = (PdfDocument::new(), PdfDocument::new());
        let mut faces = FontFaces::default();
        let mut cache = FontCache::new(&mut faces, &doc_a);
        let mut other = doc_b;
        assert!(cache.object(&mut other, Face(FontName::Arial, false, false)).is_err());
        let mut own = doc_a;
        assert!(cache.object(&mut own, Face(FontName::Arial, false, false)).is_ok());
    }

    #[test]
    fn missing_glyph_in_both_fonts_sets_the_warning() {
        assert!(page_with(text_box("\u{4e2d}\u{6587}")).1.missing_glyphs);
        assert!(!page_with(text_box("ğüşıöç İ")).1.missing_glyphs);
    }

    #[test]
    fn free_text_has_resources_and_no_border() {
        let (doc, _) = page_with(text_box("Merhaba"));
        let annot = only_annotation(&doc);
        assert_eq!(annot.get_dict("BS").unwrap().unwrap().get_dict("W").unwrap().unwrap().as_int().unwrap(), 0);
        let fonts = annot.get_dict("DR").unwrap().unwrap().get_dict("Font").unwrap().unwrap();
        assert!(fonts.get_dict("Arial").unwrap().is_some());
        assert!(annot.get_dict("Rotate").unwrap().is_none());
    }

    #[test]
    fn note_has_color_and_pdf_dates() {
        let note = |created: &str| Mark::Note { at: PointPt { x: 10., y: 20. }, text: "n".into(), created: created.into() };
        let (doc, _) = page_with(note(""));
        let annot = only_annotation(&doc);
        assert_eq!(annot.get_dict("C").unwrap().unwrap().len().unwrap(), 3);
        let created = annot.get_dict("CreationDate").unwrap().unwrap().as_string().unwrap();
        assert!(created.starts_with("D:") && created.len() == 17 && created.ends_with('Z'), "{created}");
        assert_eq!(annot.get_dict("M").unwrap().unwrap().as_string().unwrap().len(), 17);
        let (doc, _) = page_with(note("D:20261118"));
        let annot = only_annotation(&doc);
        assert_eq!(annot.get_dict("CreationDate").unwrap().unwrap().as_string().unwrap(), "D:20261118");
        let modified = annot.get_dict("M").unwrap().unwrap().as_string().unwrap();
        assert!(modified.starts_with("D:") && modified != "D:20261118", "{modified}");
    }

    #[test]
    fn segoe_covers_glyphs_arial_lacks() {
        let mut faces = FontFaces::default();
        let (primary, fallback) = faces.resolve(Face(FontName::Arial, false, false)).unwrap();
        let laid = layout("\u{10d0}", faces.font(primary).unwrap(), fallback.map(|f| faces.font(f).unwrap()), 12., 100.).unwrap();
        assert!(laid.lines[0][0].fallback && !laid.missing);
    }

    #[test]
    fn needed_height_grows_with_wrapped_lines() {
        let mut faces = FontFaces::default();
        let face = Face(FontName::Arial, false, false);
        let one = needed_height(&mut faces, "kısa", face, None, 12., 200.).unwrap();
        let many = needed_height(&mut faces, "kısa kısa kısa kısa kısa kısa kısa kısa", face, None, 12., 60.).unwrap();
        assert!(many > 3. * one);
        let split = needed_height(&mut faces, "a\nb\nc", face, None, 12., 200.).unwrap();
        assert!((split - (one + 2. * 12. * 1.2)).abs() < 0.01);
    }
}
