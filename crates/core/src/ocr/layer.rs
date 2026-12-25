use super::{OcrLine, OcrPage};
use crate::render::marks_draw::{invalid, DrawResult, Face, FontCache, FontFaces};
use crate::{CoreError, FontName, RectPt};
use mupdf::pdf::{PdfDocument, PdfObject, PdfPage};
use mupdf::{Font, Matrix, Point, Rect};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

const OCR_LAYER: &str = "YadatasOcr";

fn is_ocr_resource(key: &PdfObject) -> Result<bool, mupdf::Error> {
    Ok(key.as_name()?.strip_prefix(OCR_LAYER.as_bytes()).is_some_and(|suffix| {
        !suffix.is_empty() && suffix.iter().all(u8::is_ascii_digit)
    }))
}

pub(crate) fn has_ocr_font(page: &mupdf::Page) -> Result<bool, mupdf::Error> {
    let page = PdfPage::try_from(page.clone())?;
    let Some(resources) = page.object().get_dict_inheritable("Resources")? else { return Ok(false) };
    let Some(fonts) = resources.get_dict("Font")? else { return Ok(false) };
    for index in 0..fonts.dict_len()? {
        if let Some(key) = fonts.get_dict_key(index as i32)? {
            if is_ocr_resource(&key)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Sayfanın dosyadaki /Rotate değeri ile görünüm döndürmesinin toplamı (0..360).
fn effective_rotation(page: &PdfPage, view: u16) -> Result<i32, mupdf::Error> {
    let rotate = match page.object().get_dict_inheritable("Rotate")? {
        Some(obj) if obj.is_int()? => obj.as_int()?,
        _ => 0,
    };
    Ok(crate::produce::add_rotation(rotate, i32::from(view)))
}

/// İşaret, OCR anındaki etkin döndürmeyle yazılır; döndürme değişmişse geçersizdir (sayfa yeniden taranır).
pub(super) fn has_empty_ocr_layer(page: &PdfPage, view: u16) -> Result<bool, mupdf::Error> {
    let Some(resources) = page.object().get_dict_inheritable("Resources")? else { return Ok(false) };
    let Some(properties) = resources.get_dict("Properties")? else { return Ok(false) };
    for index in 0..properties.dict_len()? as i32 {
        let Some(key) = properties.get_dict_key(index)? else { continue };
        if !is_ocr_resource(&key)? {
            continue;
        }
        let Some(property) = properties.get_dict_val(index)? else { continue };
        if let Some(title) = property.get_dict("Title")? {
            if title.is_string()? && title.as_string()? == OCR_LAYER {
                let rot = match property.get_dict("Rot")? {
                    Some(obj) if obj.is_int()? => obj.as_int()?,
                    _ => 0,
                };
                // Birden çok işaret olabilir (farklı döndürmelerde yazılmış); biri eşleşirse yeter.
                if rot == effective_rotation(page, view)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

pub struct OcrPageImage {
    /// Varsa küçültme sonrası, OCR'a gerçekten verilen görüntünün boyutları.
    pub width: u32,
    pub height: u32,
    /// Bu görüntünün pikselinden PDF kullanıcı uzayına, /Rotate geri alınmış olarak.
    pub to_page: Matrix,
}

pub struct OcrFontHandle {
    owner: PdfDocument,
    faces: FontFaces,
    primary: Face,
    fallback: Option<Face>,
    object: Option<PdfObject>,
    files: Vec<i32>,
    glyphs: Glyphs,
    pages: Vec<i32>,
}

impl OcrFontHandle {
    /// Aynı belgedeki bütün OCR sayfaları için bir kez kurulur.
    pub fn new(doc: &PdfDocument) -> Result<Self, CoreError> {
        let mut faces = FontFaces::default();
        let (primary, fallback) = faces
            .resolve(Face(FontName::Arial, false, false))
            .map_err(layer_error)?;
        Ok(Self {
            owner: PdfDocument::try_from(mupdf::Document::clone(doc)).map_err(layer_error)?,
            faces,
            primary,
            fallback,
            object: None,
            files: Vec::new(),
            glyphs: BTreeMap::new(),
            pages: Vec::new(),
        })
    }

    fn check_owner(&self, doc: &PdfDocument) -> DrawResult<()> {
        if !self.owner.ptr_eq(doc) {
            return Err(invalid("OCR font belongs to another document"));
        }
        Ok(())
    }

    fn object(&mut self, doc: &mut PdfDocument) -> DrawResult<PdfObject> {
        if let Some(object) = &self.object {
            return Ok(object.clone());
        }
        // Alt kümeleme, belgede önceden bulunan aynı yazı tipini değiştirmesin.
        let mut isolated = PdfDocument::new();
        let source =
            FontCache::new(&mut self.faces, &isolated).object(&mut isolated, self.primary)?;
        let object = doc.graft_object(&source)?;
        self.files = FontCache::with_objects(
            &mut self.faces,
            doc,
            [(self.primary, object.clone())].into(),
        )
        .font_file_objects()?;
        self.object = Some(object.clone());
        Ok(object)
    }
}

fn layer_error(_: mupdf::Error) -> CoreError {
    CoreError::Internal("OCR layer write failed".into())
}

/// Son sayfadan sonra (iptalde de), katman okunmaya açılmadan önce yazı tipini alt kümeler.
pub fn finish_ocr_font(doc: &mut PdfDocument, handle: OcrFontHandle) -> Result<(), CoreError> {
    handle.check_owner(doc).map_err(layer_error)?;
    if let Some(font) = handle.object.filter(|_| !handle.pages.is_empty()) {
        compact_font_maps(doc, &font, &handle.glyphs).map_err(layer_error)?;
        doc.subset_fonts(&handle.pages, &handle.files)
            .map_err(layer_error)?;
        let name = font
            .get_dict("BaseFont")
            .and_then(|name| name.ok_or_else(|| invalid("missing OCR font name")))
            .and_then(|name| name.as_name())
            .map_err(layer_error)?;
        if !name
            .get(..7)
            .is_some_and(|s| s[6] == b'+' && s[..6].iter().all(u8::is_ascii_uppercase))
        {
            return Err(layer_error(invalid("OCR font was not subset")));
        }
    }
    Ok(())
}

/// `keep_out` dikdörtgenleri `search_page` koordinat çerçevesindedir.
pub fn write_ocr_layer(
    doc: &mut PdfDocument,
    handle: &mut OcrFontHandle,
    page_index: u32,
    img: &OcrPageImage,
    page: &OcrPage,
    keep_out: &[RectPt],
) -> Result<u32, CoreError> {
    write_ocr_layer_in_regions(doc, handle, page_index, img, page, keep_out, None)
}

pub(super) fn write_ocr_layer_in_regions(
    doc: &mut PdfDocument,
    handle: &mut OcrFontHandle,
    page_index: u32,
    img: &OcrPageImage,
    page: &OcrPage,
    keep_out: &[RectPt],
    regions: Option<&[Rect]>,
) -> Result<u32, CoreError> {
    handle.check_owner(doc).map_err(layer_error)?;
    let index = i32::try_from(page_index).map_err(|_| CoreError::PageOutOfRange)?;
    if index >= doc.page_count().map_err(layer_error)? {
        return Err(CoreError::PageOutOfRange);
    }
    let pdf_page = doc.load_pdf_page(index).map_err(layer_error)?;
    let count = write_layer(doc, handle, pdf_page, img, page, keep_out, regions).map_err(layer_error)?;
    if count != 0 {
        handle.pages.push(index);
    }
    Ok(count)
}

fn write_layer(
    doc: &mut PdfDocument,
    handle: &mut OcrFontHandle,
    mut pdf_page: PdfPage,
    img: &OcrPageImage,
    page: &OcrPage,
    keep_out: &[RectPt],
    regions: Option<&[Rect]>,
) -> DrawResult<u32> {
    let WordFrame { to_pdf, to_display, keep_out, sx, sy } = word_frame(&pdf_page, img, page.text_angle, keep_out)?;
    let (a, b, c, d) = (to_pdf.a / sx, to_pdf.b / sx, -to_pdf.c / sy, -to_pdf.d / sy);

    let mut resources = copy_dict(doc, pdf_page.object().get_dict_inheritable("Resources")?)?;
    let mut page_fonts = copy_dict(doc, resources.get_dict("Font")?)?;
    let name = ocr_resource_name(&page_fonts)?;
    let font = handle.faces.font(handle.primary)?;
    let fallback = handle
        .fallback
        .map(|face| handle.faces.font(face))
        .transpose()?;
    let space = encode(font, None, " ")?.ok_or_else(|| invalid("missing OCR space"))?;
    let mut used = Glyphs::new();
    let mut commands = format!("q\n/Layer <</Title ({OCR_LAYER})>> BDC\n");
    let mut count = 0;
    for line in &page.lines {
        let Some((line_box, kept)) = line_words(line, &to_display, &keep_out, regions) else {
            continue;
        };
        let mut words = Vec::new();
        for (index, rect, text) in kept {
            if let Some(encoded) = encode(font, fallback, text)? {
                words.push((index, rect, encoded));
            }
        }
        let em_pixels = line_box.height() / (font.ascender() - font.descender());
        let size = em_pixels * sy;
        let baseline = line_box.y0 + font.ascender() * em_pixels;
        if !size.is_finite() || size <= 0. || !baseline.is_finite() {
            continue;
        }
        let mut placed = words
            .into_iter()
            .filter_map(|(index, rect, encoded)| {
                let (x, y) = to_pdf.transform_xy(rect.x0, baseline);
                let scale = 100. * sx * rect.width() / (size * encoded.width);
                [x, y, scale]
                    .into_iter()
                    .all(f32::is_finite)
                    .then_some((index, rect, encoded, x, y, scale))
            })
            .peekable();
        while let Some((index, rect, encoded, x, y, scale)) = placed.next() {
            writeln!(commands, "BT 3 Tr /{name} {size:.8} Tf {a:.8} {b:.8} {c:.8} {d:.8} {x:.8} {y:.8} Tm {scale:.8} Tz {}", encoded.show).unwrap();
            for (glyph, mapping) in encoded.glyphs {
                used.entry(glyph).or_insert(mapping);
            }
            if let Some((_, next, ..)) = placed.peek().filter(|next| next.0 == index + 1) {
                // Dar aralıklarda MuPDF'in boşluğu tahmin etmesi gerekmesin.
                let gap = (next.x0 - rect.x1).max(0.01);
                let scale = 100. * sx * gap / (size * space.width);
                if scale.is_finite() {
                    writeln!(commands, "{scale:.8} Tz {}", space.show).unwrap();
                    for (&glyph, &mapping) in &space.glyphs {
                        used.entry(glyph).or_insert(mapping);
                    }
                }
            }
            commands.push_str("ET\n");
            count += 1;
        }
    }
    if count == 0 {
        return Ok(0);
    }
    commands.push_str("EMC\nQ\n");
    page_fonts.dict_put(name.as_str(), handle.object(doc)?)?;
    resources.dict_put("Font", page_fonts)?;

    append_layer(doc, &mut pdf_page, resources, commands.as_bytes())?;
    for (glyph, mapping) in used {
        handle.glyphs.entry(glyph).or_insert(mapping);
    }
    Ok(count)
}

/// Görüntü pikselinden PDF'e ve sayfanın kendi görünüm çerçevesine; kalıcı katman ile okunan metin aynı kutuları kullanır.
struct WordFrame {
    to_pdf: Matrix,
    to_display: Matrix,
    keep_out: Vec<Rect>,
    sx: f32,
    sy: f32,
}

fn word_frame(pdf_page: &PdfPage, img: &OcrPageImage, angle: Option<f32>, keep_out: &[RectPt]) -> DrawResult<WordFrame> {
    let (cx, cy) = (img.width as f32 / 2., img.height as f32 / 2.);
    let angle = angle.filter(|angle| angle.is_finite()).unwrap_or(0.);
    let (sin, cos) = angle.to_radians().sin_cos();
    let mut to_pdf = Matrix::new(
        cos,
        sin,
        -sin,
        cos,
        cx - cos * cx + sin * cy,
        cy - sin * cx - cos * cy,
    );
    to_pdf.concat(img.to_page.clone());
    let (sx, sy) = (to_pdf.a.hypot(to_pdf.b), to_pdf.c.hypot(to_pdf.d));
    if to_pdf.invert().is_none() || ![sx, sy, to_pdf.e, to_pdf.f].into_iter().all(f32::is_finite) {
        return Err(invalid("invalid OCR image transform"));
    }
    let bounds = pdf_page.bounds()?;
    let mut to_display = to_pdf.clone();
    to_display
        .concat(pdf_page.ctm()?)
        .concat(Matrix::new_translate(-bounds.x0, -bounds.y0));
    let keep_out = keep_out
        .iter()
        .map(|r| Rect::new(r.x, r.y, r.x + r.w, r.y + r.h))
        .filter(|&r| valid_rect(r))
        .collect();
    Ok(WordFrame { to_pdf, to_display, keep_out, sx, sy })
}

/// Satır kutusu ve süzgeçten geçen sözcükler: (sıra, piksel kutusu, metin).
type KeptWords<'a> = (Rect, Vec<(usize, Rect, &'a str)>);

/// Satır kutusu (bütün geçerli sözcükler) ve resim bölgesi ile `keep_out` süzgecinden geçenler: (sıra, piksel kutusu, metin).
fn line_words<'a>(
    line: &'a OcrLine,
    to_display: &Matrix,
    keep_out: &[Rect],
    regions: Option<&[Rect]>,
) -> Option<KeptWords<'a>> {
    let mut words = Vec::new();
    let mut line_box = None;
    for (index, word) in line.words.iter().enumerate() {
        let [x0, y0, x1, y1] = word.rect;
        let rect = Rect::new(x0, y0, x1, y1);
        if !valid_rect(rect) || word.text.is_empty() {
            continue;
        }
        line_box = Some(line_box.map_or(rect, |bounds: Rect| bounds.r#union(&rect)));
        let center = Point::new((x0 + x1) / 2., (y0 + y1) / 2.).transform(to_display);
        if regions.is_some_and(|regions| !regions.iter().any(|r| {
            center.x >= r.x0 && center.x <= r.x1 && center.y >= r.y0 && center.y <= r.y1
        })) || covered(rect, to_display, keep_out) {
            continue;
        }
        words.push((index, rect, word.text.as_str()));
    }
    Some((line_box?, words))
}

/// Sözcük, önünde boşluk var mı, köşeler (ul, ur, ll, lr).
pub(super) type WordQuad = (String, bool, [Point; 4]);

/// Katman yazılmadan sözcük kutuları (ul, ur, ll, lr; sayfanın kendi görünüm çerçevesinde). `true`: önünde boşluk var.
pub(super) fn word_quads(
    pdf_page: &PdfPage,
    img: &OcrPageImage,
    page: &OcrPage,
    keep_out: &[RectPt],
    regions: &[Rect],
) -> Result<Vec<Vec<WordQuad>>, CoreError> {
    let frame = word_frame(pdf_page, img, page.text_angle, keep_out).map_err(layer_error)?;
    Ok(page.lines.iter().filter_map(|line| {
        let (line_box, words) = line_words(line, &frame.to_display, &frame.keep_out, Some(regions))?;
        // Aradaki sözcük elense de komşuları bitişmez.
        let words: Vec<_> = words.into_iter().enumerate().map(|(n, (_, r, text))| {
            let space = n > 0;
            let quad = [(r.x0, line_box.y0), (r.x1, line_box.y0), (r.x0, line_box.y1), (r.x1, line_box.y1)]
                .map(|(x, y)| Point::new(x, y).transform(&frame.to_display));
            (text.to_owned(), space, quad)
        }).collect();
        (!words.is_empty()).then_some(words)
    }).collect())
}

pub(super) fn write_empty_ocr_layer(doc: &mut PdfDocument, page_index: u32, view: u16) -> Result<(), CoreError> {
    (|| {
        let mut page = doc.load_pdf_page(page_index as i32)?;
        let mut resources = copy_dict(doc, page.object().get_dict_inheritable("Resources")?)?;
        let mut properties = copy_dict(doc, resources.get_dict("Properties")?)?;
        let name = ocr_resource_name(&properties)?;
        let mut layer = doc.new_dict()?;
        layer.dict_put("Title", PdfObject::new_string(OCR_LAYER)?)?;
        layer.dict_put("Rot", PdfObject::new_int(effective_rotation(&page, view)?)?)?;
        properties.dict_put(name.as_str(), layer)?;
        resources.dict_put("Properties", properties)?;
        append_layer(doc, &mut page, resources, format!("/Layer /{name} BDC\nEMC\n").as_bytes())
    })().map_err(layer_error)
}

fn append_layer(doc: &mut PdfDocument, pdf_page: &mut PdfPage, resources: PdfObject, commands: &[u8]) -> DrawResult<()> {
    let mut page_obj = pdf_page.object();
    let original = pdf_page.contents()?;
    let result = (|| {
        pdf_page.wrap_contents(doc)?;
        pdf_page.insert_contents(doc, commands, true)?;
        page_obj.dict_put("Resources", resources)
    })();
    if result.is_err() {
        match original {
            Some(contents) => page_obj.dict_put("Contents", contents)?,
            None => page_obj.dict_delete("Contents")?,
        }
    }
    result
}

fn valid_rect(rect: Rect) -> bool {
    !rect.is_empty()
        && [
            rect.x0,
            rect.y0,
            rect.x1,
            rect.y1,
            rect.width(),
            rect.height(),
        ]
        .into_iter()
        .all(f32::is_finite)
}

pub(crate) fn own_ocr_text_bounds(page: &PdfPage) -> Result<Vec<Rect>, mupdf::Error> {
    use std::{cell::RefCell, rc::Rc};

    #[derive(Default)]
    struct LayerProbe {
        depth: usize,
        active: Option<usize>,
        bounds: Vec<Rect>,
        fonts: HashSet<Vec<u8>>,
    }

    impl mupdf::NativeDevice for LayerProbe {
        fn begin_layer(&mut self, name: &str) {
            self.depth += 1;
            if self.active.is_none() && name == OCR_LAYER {
                self.active = Some(self.depth);
            }
        }

        fn end_layer(&mut self) {
            if self.active == Some(self.depth) {
                self.active = None;
            }
            self.depth = self.depth.saturating_sub(1);
        }

        fn ignore_text(&mut self, text: &mupdf::Text, ctm: Matrix) {
            // Her sözcük kendi BT/ET nesnesinde olduğundan sınır sözcük başınadır.
            if self.active.is_some()
                && text.spans().all(|span| self.fonts.contains(span.font().name().as_bytes()))
            {
                if let Ok(bounds) = text.bounds(&mupdf::StrokeState::default(), &ctm) {
                    self.bounds.push(bounds);
                }
            }
        }
    }

    let mut probe = LayerProbe::default();
    let Some(resources) = page.object().get_dict_inheritable("Resources")? else { return Ok(Vec::new()) };
    let Some(fonts) = resources.get_dict("Font")? else { return Ok(Vec::new()) };
    for index in 0..fonts.dict_len()? as i32 {
        let Some(key) = fonts.get_dict_key(index)? else { continue };
        if !is_ocr_resource(&key)? {
            continue;
        }
        let Some(font) = fonts.get_dict_val(index)? else { continue };
        if let Some(name) = font.get_dict("BaseFont")? {
            probe.fonts.insert(name.as_name()?);
        }
    }
    if probe.fonts.is_empty() {
        return Ok(Vec::new());
    }
    let result = Rc::new(RefCell::new(probe));
    let device = mupdf::Device::from_native(Rc::clone(&result))?;
    page.run_contents(&device, &Matrix::IDENTITY)?;
    let bounds = std::mem::take(&mut result.borrow_mut().bounds);
    Ok(bounds)
}

fn copy_dict(doc: &PdfDocument, object: Option<PdfObject>) -> DrawResult<PdfObject> {
    match object {
        Some(object) if object.is_dict()? => object.copy_dict(),
        _ => doc.new_dict(),
    }
}

fn ocr_resource_name(resources: &PdfObject) -> DrawResult<String> {
    let mut index = 1;
    loop {
        let name = format!("{OCR_LAYER}{index}");
        if resources.get_dict(name.as_str())?.is_none() {
            return Ok(name);
        }
        index += 1;
    }
}

type Glyphs = BTreeMap<i32, (char, i32)>;

struct EncodedWord {
    show: String,
    width: f32,
    glyphs: Glyphs,
}

fn encode(font: &Font, fallback: Option<&Font>, text: &str) -> DrawResult<Option<EncodedWord>> {
    let mut show = String::new();
    let mut hex = String::new();
    let mut glyphs = Glyphs::new();
    let mut width = 0.;
    let mut has_advance = false;
    for ch in text.chars() {
        let glyph = font.encode_character(ch as i32)?;
        let (glyph, mapped) = if glyph != 0 {
            has_advance |= font.advance_glyph(glyph)? > 0.;
            (glyph, ch)
        } else {
            let Some(fallback) = fallback else { continue };
            let other = fallback.encode_character(ch as i32)?;
            if other == 0 {
                continue;
            }
            has_advance |= fallback.advance_glyph(other)? > 0.;
            (font.encode_character('?' as i32)?, '?')
        };
        let advance = (font.advance_glyph(glyph)? * 1000.) as i32;
        glyphs.entry(glyph).or_insert((mapped, advance));
        width += advance as f32 / 1000.;
        if ch == mapped {
            write!(hex, "{glyph:04X}").unwrap();
        } else {
            if !hex.is_empty() {
                write!(show, "<{hex}> Tj ").unwrap();
                hex.clear();
            }
            // Yedek yüzün karakteri görünmez katmanda ikinci bir font gerektirmesin.
            show.push_str("/Span << /ActualText <FEFF");
            for unit in ch.encode_utf16(&mut [0; 2]) {
                write!(show, "{unit:04X}").unwrap();
            }
            write!(show, "> >> BDC <{glyph:04X}> Tj EMC ").unwrap();
        }
    }
    if !hex.is_empty() {
        write!(show, "<{hex}> Tj").unwrap();
    }
    Ok((has_advance && width > 0.).then_some(EncodedWord {
        show,
        width,
        glyphs,
    }))
}

fn compact_font_maps(doc: &PdfDocument, font: &PdfObject, glyphs: &Glyphs) -> DrawResult<()> {
    let mut metrics = doc.new_array()?;
    for (&glyph, &(_, advance)) in glyphs {
        for value in [glyph, glyph, advance] {
            metrics.array_push(doc.new_int(value)?)?;
        }
    }
    let descendants = font
        .get_dict("DescendantFonts")?
        .ok_or_else(|| invalid("missing OCR descendant fonts"))?;
    let mut descendant = descendants
        .get_array(0)?
        .ok_or_else(|| invalid("missing OCR descendant font"))?;
    descendant.dict_put("W", metrics)?;

    // MuPDF'in glif alt kümesi CID dizinlerini korur, ancak ToUnicode'u küçültmez.
    let mut cmap = String::from(concat!(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n",
        "/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n",
        "/CMapName /YadatasOCR-UCS def\n/CMapType 2 def\n",
        "1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    ));
    let mut entries = glyphs.iter();
    while entries.len() != 0 {
        let count = entries.len().min(100);
        writeln!(cmap, "{count} beginbfchar").unwrap();
        for (&glyph, &(ch, _)) in entries.by_ref().take(count) {
            write!(cmap, "<{glyph:04X}> <").unwrap();
            for unit in ch.encode_utf16(&mut [0; 2]) {
                write!(cmap, "{unit:04X}").unwrap();
            }
            cmap.push_str(">\n");
        }
        cmap.push_str("endbfchar\n");
    }
    cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    let mut map = font
        .get_dict("ToUnicode")?
        .ok_or_else(|| invalid("missing OCR Unicode map"))?;
    map.write_stream_string(&cmap)
}

fn covered(word: Rect, to_display: &Matrix, keep_out: &[Rect]) -> bool {
    let bounds = word.transform(to_display);
    let clips: Vec<_> = keep_out
        .iter()
        .map(|r| r.intersect(&bounds))
        .filter(|r| !r.is_empty())
        .collect();
    if clips.is_empty() {
        return false;
    }
    let polygon = [word.tl(), word.tr(), word.br(), word.bl()].map(|p| p.transform(to_display));
    let threshold = area(&polygon) / 2.;
    // Şeritler, kesişen koruma kutularının aynı alanı iki kez saymasını önler.
    let mut edges: Vec<_> = clips.iter().flat_map(|r| [r.x0, r.x1]).collect();
    edges.sort_by(f32::total_cmp);
    edges.dedup();
    let mut total = 0.;
    for strip in edges.windows(2) {
        let [left, right] = [strip[0], strip[1]];
        let mut ranges: Vec<_> = clips
            .iter()
            .filter(|r| r.x0 < right && r.x1 > left)
            .map(|r| (r.y0, r.y1))
            .collect();
        ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut end = bounds.y0;
        for (top, bottom) in ranges {
            if bottom > end {
                total += clipped_area(&polygon, Rect::new(left, top.max(end), right, bottom));
                end = bottom;
            }
        }
        if total > threshold {
            return true;
        }
    }
    false
}

fn clipped_area(polygon: &[Point], rect: Rect) -> f32 {
    let mut points = polygon.to_vec();
    let mut clipped = Vec::with_capacity(8);
    for (axis, direction, edge) in [
        (0, 1., rect.x0),
        (0, -1., rect.x1),
        (1, 1., rect.y0),
        (1, -1., rect.y1),
    ] {
        let distance = |p: Point| direction * ([p.x, p.y][axis] - edge);
        let Some(&last) = points.last() else {
            return 0.;
        };
        let mut prev = last;
        for &point in &points {
            let (from, to) = (distance(prev), distance(point));
            if (from < 0.) != (to < 0.) {
                let t = from / (from - to);
                clipped.push(Point::new(
                    prev.x + t * (point.x - prev.x),
                    prev.y + t * (point.y - prev.y),
                ));
            }
            if to >= 0. {
                clipped.push(point);
            }
            prev = point;
        }
        std::mem::swap(&mut points, &mut clipped);
        clipped.clear();
    }
    area(&points)
}

fn area(points: &[Point]) -> f32 {
    let Some(origin) = points.first() else {
        return 0.;
    };
    points[1..]
        .windows(2)
        .map(|pair| {
            (pair[0].x - origin.x) * (pair[1].y - origin.y)
                - (pair[1].x - origin.x) * (pair[0].y - origin.y)
        })
        .sum::<f32>()
        .abs()
        / 2.
}
