use crate::{CoreError, Document, RectPt};
use mupdf::{
    pdf::{PdfDocument, PdfObject, PdfPage},
    ColorParams, Colorspace, Device, Image, Matrix, NativeDevice, Rect, StrokeState, Text, TextPageFlags, WriteMode,
};
use std::{cell::RefCell, collections::HashSet, rc::Rc};

const SCAN_MIN_COVERAGE: f32 = 0.60;
const SCAN_MAX_VISIBLE_WORDS: usize = 40;
const ALREADY_OCR_MIN_WORDS: usize = 1;
/// Bir sayfada en çok bu kadar görsel çizimi toplanır (16 B/çizim); fazlası belleği şişirir.
const MAX_IMAGE_DRAWS: usize = 65_536;
/// Hızlı yol en çok bu kadar Form XObject'e girer; fazlası tam yorumlamaya düşer.
const FAST_PATH_MAX_FORMS: usize = 64;
/// Form içinde form en çok bu derinliğe kadar izlenir.
const FAST_PATH_MAX_DEPTH: usize = 4;

#[derive(Default)]
struct ResourceWalk {
    resources: HashSet<i32>,
    forms: HashSet<i32>,
    form_count: usize,
}

#[derive(Debug, PartialEq)]
pub enum PageScan {
    Text,
    Scanned { keep_out: Vec<RectPt> },
    AlreadyOcr,
}

#[derive(Default)]
struct ScanProbe {
    images: Vec<Rect>,
    /// Görsel sınırı aşıldı: sayfa tarama sayılmaz.
    overflow: bool,
    invisible_words: usize,
    /// Görünür (kip 3 olmayan) sözcükler; `SCAN_MAX_VISIBLE_WORDS + 1`de doyar.
    visible_words: usize,
}

/// `text` içindeki sözcük sayısı; `cap`e varınca durur.
// shortcut: yalnız kerning/Td ile ayrılmış, aynı taban çizgisindeki sözcükler tek sayılır (tarama gibi tarafına yanılır); gerçek boşluk istenirse konum aralığı da ölçülmeli.
fn words_in(text: &Text, cap: usize) -> usize {
    let mut count = 0;
    for span in text.spans() {
        let m = span.trm();
        let vertical = span.wmode() == WriteMode::Vertical;
        // Dönmüş/eğik/dikey metinde y değişimi taban çizgisini bırakmak demek değildir:
        // hareketi satır eksenine dik bileşenle ölçeriz (dikey yazıda eksenler yer değiştirir).
        let (along, other) = if vertical { ((m.c, m.d), (m.a, m.b)) } else { ((m.a, m.b), (m.c, m.d)) };
        let (len, tol) = (along.0.hypot(along.1), 0.3 * other.0.hypot(other.1));
        let (mut in_word, mut prev) = (false, None::<(f32, f32)>);
        for item in span.items() {
            let Some(ch) = char::from_u32(item.ucs() as u32) else {
                continue;
            };
            // Satır başı boşluk karakteri olmadan da sözcüğü böler (T* ile gelen satırlar).
            if let Some((px, py)) = prev {
                let off = ((item.x() - px) * -along.1 + (item.y() - py) * along.0).abs();
                if len > 0. && off / len > tol {
                    in_word = false;
                }
            }
            prev = Some((item.x(), item.y()));
            let word = !ch.is_whitespace() && !ch.is_control();
            count += usize::from(word && !in_word);
            if count >= cap {
                return count;
            }
            in_word = word;
        }
    }
    count
}

impl ScanProbe {
    // shortcut: kip 2/4/5/6 aynı metni dolgu+çizgi(+kırpma) olarak birkaç kez bildirir ve mupdf kasası metin kimliği vermez; sözcükler 2-3 kez sayılır (tarama gibi tarafına yanılır), kimlik açılırsa önceki çağrıyla eşlenmeli.
    fn visible(&mut self, text: &Text) {
        let cap = SCAN_MAX_VISIBLE_WORDS + 1;
        self.visible_words += words_in(text, cap - self.visible_words.min(cap));
        self.visible_words = self.visible_words.min(cap);
    }

    fn image(&mut self, ctm: Matrix, alpha: f32) {
        if alpha > 0. {
            let rect = Rect::new(0., 0., 1., 1.).transform(&ctm);
            if !rect.is_empty()
                && [rect.x0, rect.y0, rect.x1, rect.y1]
                    .into_iter()
                    .all(f32::is_finite)
            {
                if self.images.len() < MAX_IMAGE_DRAWS {
                    self.images.push(rect);
                } else {
                    self.overflow = true;
                }
            }
        }
    }
}

impl NativeDevice for ScanProbe {
    fn fill_image(&mut self, _: &Image, ctm: Matrix, alpha: f32, _: ColorParams) {
        self.image(ctm, alpha);
    }

    fn fill_image_mask(
        &mut self,
        _: &Image,
        ctm: Matrix,
        _: &Colorspace,
        _: &[f32],
        alpha: f32,
        _: ColorParams,
    ) {
        self.image(ctm, alpha);
    }

    fn fill_text(&mut self, text: &Text, _: Matrix, _: &Colorspace, _: &[f32], _: f32, _: ColorParams) {
        self.visible(text);
    }

    fn stroke_text(&mut self, text: &Text, _: &StrokeState, _: Matrix, _: &Colorspace, _: &[f32], _: f32, _: ColorParams) {
        self.visible(text);
    }

    fn clip_text(&mut self, text: &Text, _: Matrix, _: Rect) {
        self.visible(text);
    }

    fn clip_stroke_text(&mut self, text: &Text, _: &StrokeState, _: Matrix, _: Rect) {
        self.visible(text);
    }

    fn ignore_text(&mut self, text: &Text, _: Matrix) {
        self.invisible_words += words_in(text, ALREADY_OCR_MIN_WORDS);
    }
}

/// Bu sayıdan çok görsel çizimi varsa tam birleşim yerine kaba ızgara kullanılır.
const EXACT_UNION_MAX_RECTS: usize = 256;
/// Kaba ızgara 32x32 hücredir (satır başına bir `u32` maskesi).
const GRID: usize = 32;

/// Görsellerin birleşik alanı `frame`in `SCAN_MIN_COVERAGE` oranına ulaşıyor mu.
/// Karşılaştırma bilerek burada: ucuz üst sınır, kaba ızgara ve tam hesap sırayla denenir.
fn covers_page(rects: &[Rect], frame: &Rect) -> bool {
    let need = frame.width() * frame.height() * SCAN_MIN_COVERAGE;
    // Çakışmalar sayılmadan bile eşiğe varılamıyorsa birleşim hesabına gerek yok.
    if rects.is_empty() || rects.iter().map(|r| r.width() * r.height()).sum::<f32>() < need {
        return false;
    }
    if rects.len() <= EXACT_UNION_MAX_RECTS {
        return union_area(rects) >= need;
    }
    // shortcut: 32x32 ızgara, hücre merkezi içindeki alanı sayar; sınırda %3 hata payı, kaba tarama kararı için yeterli.
    let mut rows = [0u32; GRID];
    let (cw, ch) = (frame.width() / GRID as f32, frame.height() / GRID as f32);
    for r in rects {
        let span = |lo: f32, hi: f32, origin: f32, step: f32| {
            let first = ((lo - origin) / step - 0.5).ceil().max(0.) as usize;
            let last = ((hi - origin) / step - 0.5).floor().min(GRID as f32 - 1.);
            (first, if last < 0. { None } else { Some(last as usize) })
        };
        let (c0, c1) = span(r.x0, r.x1, frame.x0, cw);
        let (r0, r1) = span(r.y0, r.y1, frame.y0, ch);
        let (Some(c1), Some(r1)) = (c1, r1) else { continue };
        if c0 > c1 || r0 > r1 {
            continue;
        }
        let mask = (u64::MAX >> (64 - (c1 - c0 + 1)) << c0) as u32;
        for row in &mut rows[r0..=r1] {
            *row |= mask;
        }
    }
    let cells: u32 = rows.iter().map(|row| row.count_ones()).sum();
    cells as f32 / (GRID * GRID) as f32 >= SCAN_MIN_COVERAGE
}

fn union_area(rects: &[Rect]) -> f32 {
    let mut edges: Vec<_> = rects.iter().flat_map(|r| [r.x0, r.x1]).collect();
    edges.sort_by(f32::total_cmp);
    edges.dedup();
    let mut intervals = Vec::new();
    let mut area = 0.;
    for edge in edges.windows(2) {
        intervals.clear();
        intervals.extend(
            rects
                .iter()
                .filter(|r| r.x0 <= edge[0] && r.x1 >= edge[1])
                .map(|r| (r.y0, r.y1)),
        );
        intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut end = f32::NEG_INFINITY;
        for &(start, stop) in &intervals {
            area += (edge[1] - edge[0]) * (stop - start.max(end)).max(0.);
            end = end.max(stop);
        }
    }
    area
}

pub fn classify_page(doc: &Document, index: u32) -> Result<PageScan, CoreError> {
    scan_regions(doc, index, 0).map(|(scan, _)| scan)
}

/// Sayfa görselleri sayfaya kırpılmış olarak, görünmez ve görünür sözcük sayıları, sayfa çerçevesi.
/// Kip 3 ve satır içi görseller kaynak sözlüğü olmadan da bulunabilir.
fn probe_images(page: &PdfPage, bounds: &Rect) -> Result<(Vec<Rect>, usize, usize, Rect), CoreError> {
    let failed = |_| CoreError::Internal("OCR page detection failed".into());
    let probe = Rc::new(RefCell::new(ScanProbe::default()));
    let normalize = Matrix::new_translate(-bounds.x0, -bounds.y0);
    page.run_contents(&Device::from_native(Rc::clone(&probe)).map_err(failed)?, &normalize)
        .map_err(failed)?;
    let mut probe = probe.borrow_mut();
    // Sınır aşıldıysa tarama kararı verilmez: görsel yok sayılır, sayfa `Text` kalır.
    let mut images = if probe.overflow { Vec::new() } else { std::mem::take(&mut probe.images) };
    let frame = bounds.transform(&normalize);
    for rect in &mut images {
        *rect = frame.intersect(rect);
    }
    images.retain(|r| !r.is_empty());
    Ok((images, probe.invisible_words, probe.visible_words, frame))
}

/// Sayfa tarama gibi mi: `classify_page` ile aynı kural, görseller yeterince kaplıyor ve görünür sözcük az (Word dışa aktarma "yalnız metin" yolu için).
pub(crate) fn scan_like(doc: &Document, index: u32) -> Result<bool, CoreError> {
    if index >= doc.page_count() {
        return Err(CoreError::PageOutOfRange);
    }
    let failed = |_| CoreError::Internal("OCR page detection failed".into());
    let pdf = PdfDocument::try_from(doc.inner.clone()).map_err(failed)?;
    let page = pdf.load_pdf_page(index as i32).map_err(failed)?;
    let (images, _, visible, frame) = probe_images(&page, &page.bounds().map_err(failed)?)?;
    Ok(covers_page(&images, &frame) && visible <= SCAN_MAX_VISIBLE_WORDS)
}

/// Metin sayfasındaki sözcükler (kip 3 dahil; `scan_regions` yalnız görünmez sözcük yokken ulaşır).
fn visible_words(page: &PdfPage) -> Result<Vec<mupdf::text_page::TextWord>, CoreError> {
    page.to_display_list(false)
        .and_then(|list| list.to_text_page(TextPageFlags::empty()))
        .map(|text| text.words())
        .map_err(|_| CoreError::Internal("OCR page detection failed".into()))
}

pub(super) fn scan_regions(doc: &Document, index: u32, view: u16) -> Result<(PageScan, Vec<Rect>), CoreError> {
    if index >= doc.page_count() {
        return Err(CoreError::PageOutOfRange);
    }
    let failed = |_| CoreError::Internal("OCR page detection failed".into());
    let pdf = PdfDocument::try_from(doc.inner.clone()).map_err(failed)?;
    let page = pdf.load_pdf_page(index as i32).map_err(failed)?;
    if super::layer::has_empty_ocr_layer(&page, view).unwrap_or(false) {
        return Ok((PageScan::AlreadyOcr, Vec::new()));
    }
    if plain_contents(&page).unwrap_or(false) {
        return Ok((PageScan::Text, Vec::new()));
    }
    let bounds = page.bounds().map_err(failed)?;
    let (images, invisible_words, _, frame) = probe_images(&page, &bounds)?;
    if invisible_words >= ALREADY_OCR_MIN_WORDS {
        return Ok((PageScan::AlreadyOcr, Vec::new()));
    }
    // Metin çıkarma yalnız yeterince büyük bir görsel alanı varsa gerekir.
    if !covers_page(&images, &frame) {
        return Ok((PageScan::Text, Vec::new()));
    }
    let words = visible_words(&page)?;
    if words.len() > SCAN_MAX_VISIBLE_WORDS {
        return Ok((PageScan::Text, Vec::new()));
    }
    let keep_out = words
        .into_iter()
        .map(|word| RectPt {
            x: word.bounds.x0 - bounds.x0,
            y: word.bounds.y0 - bounds.y0,
            w: word.bounds.width(),
            h: word.bounds.height(),
        })
        .collect();
    Ok((PageScan::Scanned { keep_out }, images))
}

/// Sayfa hiç görsel çizemiyorsa `true`: tam yorumlama atlanır, sayfa `Text` sayılır.
/// Karar yalnız kaynak sözlüğü ve gerçek bir içerik tarayıcısıyla verilir; belirsizlikte `false`.
fn plain_contents(page: &PdfPage) -> Result<bool, mupdf::Error> {
    let Some(contents) = page.contents()? else {
        return Ok(true);
    };
    if let Some(resources) = page.object().get_dict_inheritable("Resources")? {
        if !resources_plain(&resources, 0, &mut ResourceWalk::default())? {
            return Ok(false);
        }
    }
    streams_plain(&contents)
}

fn streams_plain(contents: &PdfObject) -> Result<bool, mupdf::Error> {
    if contents.is_array()? {
        for index in 0..contents.len()? {
            let Some(stream) = contents.get_array(index as i32)? else {
                return Ok(false);
            };
            if !stream.is_stream()? || !stream_plain(&stream)? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    Ok(contents.is_stream()? && stream_plain(contents)?)
}

fn stream_plain(stream: &PdfObject) -> Result<bool, mupdf::Error> {
    Ok(!needs_full_scan(&stream.read_stream()?))
}

fn resources_plain(resources: &PdfObject, depth: usize, walk: &mut ResourceWalk) -> Result<bool, mupdf::Error> {
    if resources.is_indirect()? && !walk.resources.insert(resources.as_indirect()?) {
        return Ok(true);
    }
    if resources.get_dict("Pattern")?.is_some() {
        return Ok(false);
    }
    if let Some(states) = resources.get_dict("ExtGState")? {
        for index in 0..states.dict_len()? {
            // Yumuşak maske kendi içeriğinde görsel çizebilir.
            let Some(state) = states.get_dict_val(index as i32)? else {
                return Ok(false);
            };
            if state.get_dict("SMask")?.is_some_and(|mask| mask.is_dict().unwrap_or(true)) {
                return Ok(false);
            }
        }
    }
    if let Some(fonts) = resources.get_dict("Font")? {
        for index in 0..fonts.dict_len()? {
            let Some(font) = fonts.get_dict_val(index as i32)? else {
                return Ok(false);
            };
            let Some(subtype) = font.get_dict("Subtype")? else {
                return Ok(false);
            };
            if subtype.as_name()? == b"Type3" {
                return Ok(false);
            }
        }
    }
    let Some(xobjects) = resources.get_dict("XObject")? else {
        return Ok(true);
    };
    for index in 0..xobjects.dict_len()? {
        let Some(xobject) = xobjects.get_dict_val(index as i32)? else {
            return Ok(false);
        };
        if xobject.is_indirect()? && !walk.forms.insert(xobject.as_indirect()?) {
            continue;
        }
        let is_form = xobject
            .get_dict("Subtype")?
            .map(|subtype| subtype.as_name())
            .transpose()?
            .is_some_and(|name| name == b"Form");
        walk.form_count += 1;
        if !is_form || depth >= FAST_PATH_MAX_DEPTH || walk.form_count > FAST_PATH_MAX_FORMS || !stream_plain(&xobject)? {
            return Ok(false);
        }
        if let Some(inner) = xobject.get_dict("Resources")? {
            if !resources_plain(&inner, depth + 1, walk)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Satır içi görsel (`BI`) ya da görünmez metin kipi (`Tr` ile 0 dışı) varsa `true`.
/// Dizeler, ad ve açıklamalar atlanır: "(Trabzon)" gibi metinler yanlış alarm vermez.
fn needs_full_scan(data: &[u8]) -> bool {
    let separator = |b: u8| b.is_ascii_whitespace() || b == 0 || b"()<>[]{}/%".contains(&b);
    let mut previous: &[u8] = b"";
    let mut i = 0;
    while i < data.len() {
        match data[i] {
            b'%' => {
                while i < data.len() && !matches!(data[i], b'\r' | b'\n') {
                    i += 1;
                }
            }
            b'(' => {
                let mut depth = 0;
                while i < data.len() {
                    match data[i] {
                        b'\\' => i += 1,
                        b'(' => depth += 1,
                        b')' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    i += 1;
                }
                i += 1;
            }
            b'<' if data.get(i + 1) != Some(&b'<') => {
                while i < data.len() && data[i] != b'>' {
                    i += 1;
                }
                i += 1;
            }
            b'/' => {
                i += 1;
                while i < data.len() && !separator(data[i]) {
                    i += 1;
                }
            }
            b if separator(b) => i += 1,
            _ => {
                let start = i;
                while i < data.len() && !separator(data[i]) {
                    i += 1;
                }
                let token = &data[start..i];
                if token == b"BI" || (token == b"Tr" && previous != b"0") {
                    return true;
                }
                previous = token;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_image_text_page_uses_fast_path() {
        let bytes = super::super::job_tests::fixture(super::super::job_tests::TEXT, 1);
        let pdf = PdfDocument::from_bytes(&bytes).unwrap();
        assert!(plain_contents(&pdf.load_pdf_page(0).unwrap()).unwrap());
        let doc = Document::open_bytes(&bytes, None).unwrap();
        assert_eq!(classify_page(&doc, 0).unwrap(), PageScan::Text);
    }

    #[test]
    fn extgstate_forms_and_tricky_strings_still_take_the_fast_path() {
        let bytes = super::super::job_tests::text_pdf_with_forms(2);
        let pdf = PdfDocument::from_bytes(&bytes).unwrap();
        for index in 0..2 {
            assert!(plain_contents(&pdf.load_pdf_page(index).unwrap()).unwrap());
        }
        let doc = Document::open_bytes(&bytes, None).unwrap();
        assert_eq!(classify_page(&doc, 1).unwrap(), PageScan::Text);
    }

    #[test]
    fn shared_form_resources_still_take_the_fast_path() {
        let mut doc = PdfDocument::from_bytes(&super::super::job_tests::text_pdf_with_forms(1)).unwrap();
        let mut page = doc.load_pdf_page(0).unwrap().object();
        let resources = page.get_dict("Resources").unwrap().unwrap();
        let mut form = resources.get_dict("XObject").unwrap().unwrap().get_dict("Fm").unwrap().unwrap();
        let resources = doc.add_object(&resources).unwrap();
        page.dict_put("Resources", resources.clone()).unwrap();
        form.dict_put("Resources", resources).unwrap();
        assert!(plain_contents(&doc.load_pdf_page(0).unwrap()).unwrap());
    }

    #[test]
    fn tokenizer_finds_real_inline_images_and_hidden_text_only() {
        for plain in [
            &b"BT (Trabzon BI) Tj <4249> Tj /BI Tf ET % BI\n0 Tr"[..],
            b"BT (a \\) BI) Tj ET",
            b"<< /BI 1 >> BDC EMC",
        ] {
            assert!(!needs_full_scan(plain), "{}", String::from_utf8_lossy(plain));
        }
        for full in [&b"q BI /W 1 ID x EI Q"[..], b"BT 3 Tr (a) Tj ET", b"(x) Tj\nBI"] {
            assert!(needs_full_scan(full), "{}", String::from_utf8_lossy(full));
        }
    }

    #[test]
    fn drawn_image_in_a_nested_form_defeats_the_fast_path() {
        let mut doc = PdfDocument::from_bytes(&super::super::job_tests::text_pdf_with_forms(1)).unwrap();
        let page = doc.load_pdf_page(0).unwrap();
        let form = page
            .object()
            .get_dict("Resources")
            .unwrap()
            .unwrap()
            .get_dict("XObject")
            .unwrap()
            .unwrap()
            .get_dict("Fm")
            .unwrap()
            .unwrap();
        let image = doc
            .add_image(
                &mupdf::Image::from_pixmap(
                    &mupdf::Pixmap::new_with_w_h(&Colorspace::device_gray(), 1, 1, false).unwrap(),
                )
                .unwrap(),
            )
            .unwrap();
        let mut images = doc.new_dict().unwrap();
        images.dict_put("Im", image).unwrap();
        let mut resources = doc.new_dict().unwrap();
        resources.dict_put("XObject", images).unwrap();
        form.clone().dict_put("Resources", resources).unwrap();
        assert!(!plain_contents(&page).unwrap());
    }

    #[test]
    fn coverage_counts_overlaps_once() {
        assert_eq!(
            union_area(&[Rect::new(0., 0., 4., 4.), Rect::new(2., 2., 6., 6.)]),
            28.
        );
    }

    #[test]
    fn covers_page_with_100k_rects_is_fast() {
        let frame = Rect::new(0., 0., 200., 300.);
        let rects: Vec<_> = (0..100_000).map(|i| Rect::new(0., 0., 150. + (i % 50) as f32, 300.)).collect();
        let started = std::time::Instant::now();
        assert!(covers_page(&rects, &frame));
        assert!(started.elapsed() < std::time::Duration::from_millis(500), "{:?}", started.elapsed());
    }
}
