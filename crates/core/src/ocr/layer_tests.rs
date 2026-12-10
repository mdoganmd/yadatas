use super::tests::real::{
    backend_for, ink_bounds, recognize, render_line, PAGE_SIZE, SCALE, TURKISH,
};
use super::{
    finish_ocr_font, ocr_languages, write_ocr_layer as add_layer, OcrFontHandle, OcrLang, OcrLine,
    OcrPage, OcrPageImage, OcrWord,
};
use crate::{Document, RectPt};
use mupdf::pdf::{PdfDocument, PdfObject, PdfWriteOptions};
use mupdf::{Buffer, Colorspace, Image, Matrix, Pixmap, Rect, TextPageFlags};

const SIZE: (f32, f32) = (600., 800.);

fn fixture_scan(
    doc: &mut PdfDocument,
    size: (f32, f32),
    placement: Rect,
    pixels: &Pixmap,
) -> (PdfObject, PdfObject) {
    let page = doc.new_page(size).unwrap();
    let image = doc.add_image(&Image::from_pixmap(pixels).unwrap()).unwrap();
    let mut images = doc.new_dict().unwrap();
    images.dict_put("Im0", image.clone()).unwrap();
    let mut resources = doc.new_dict().unwrap();
    resources.dict_put("XObject", images).unwrap();
    // Sonraki akışa sızabilecek bir dönüşümü sınamak için q/Q yok.
    let contents = format!(
        "{} 0 0 {} {} {} cm /Im0 Do\n",
        placement.width(),
        placement.height(),
        placement.x0,
        placement.y0,
    );
    let stream = doc
        .add_stream(
            &Buffer::from_bytes(contents.as_bytes()).unwrap(),
            None,
            false,
        )
        .unwrap();
    let mut object = page.object();
    object.dict_put("Resources", resources).unwrap();
    object.dict_put("Contents", stream.clone()).unwrap();
    (image, stream)
}

fn scan(doc: &mut PdfDocument, placement: Rect) -> (PdfObject, PdfObject) {
    let mut pixmap = Pixmap::new_with_w_h(&Colorspace::device_gray(), 90, 120, false).unwrap();
    for (i, sample) in pixmap.samples_mut().iter_mut().enumerate() {
        *sample = (i % 251) as u8;
    }
    fixture_scan(doc, SIZE, placement, &pixmap)
}

fn full_scan() -> PdfDocument {
    let mut doc = PdfDocument::new();
    scan(&mut doc, Rect::new(0., 0., SIZE.0, SIZE.1));
    doc
}

fn image() -> OcrPageImage {
    OcrPageImage {
        width: SIZE.0 as u32,
        height: SIZE.1 as u32,
        to_page: Matrix::new(1., 0., 0., -1., 0., SIZE.1),
    }
}

fn ocr(words: &[(&str, [f32; 4])]) -> OcrPage {
    OcrPage {
        lines: vec![OcrLine {
            words: words
                .iter()
                .map(|(text, rect)| OcrWord {
                    text: (*text).into(),
                    rect: *rect,
                })
                .collect(),
        }],
        text_angle: None,
    }
}

fn sample_line() -> OcrPage {
    ocr(&[
        ("Çağrı", [36., 40., 76., 56.]),
        ("şöyle", [80., 40., 116., 56.]),
        ("dedi:", [120., 42., 154., 54.]),
        ("İğne", [158., 40., 191., 56.]),
    ])
}

fn write_ocr_layer(
    doc: &mut PdfDocument,
    index: u32,
    image: &OcrPageImage,
    page: &OcrPage,
    keep_out: &[RectPt],
) -> Result<u32, crate::CoreError> {
    let mut font = OcrFontHandle::new(doc)?;
    let count = add_layer(doc, &mut font, index, image, page, keep_out)?;
    finish_ocr_font(doc, font)?;
    Ok(count)
}

fn saved(doc: &PdfDocument) -> Vec<u8> {
    let mut bytes = Vec::new();
    doc.write_to(&mut bytes).unwrap();
    bytes
}

fn search(doc: &PdfDocument, word: &str) -> Vec<Vec<RectPt>> {
    Document::open_bytes(&saved(doc), None)
        .unwrap()
        .search_page(0, word, 10)
        .unwrap()
}

fn assert_hit(doc: &PdfDocument, word: &str, [x0, y0, x1, y1]: [f32; 4]) {
    let hits = search(doc, word);
    let [[hit]] = hits.iter().map(Vec::as_slice).collect::<Vec<_>>()[..] else {
        panic!("expected one highlight for {word}, got {hits:?}");
    };
    let actual = [hit.x, hit.y, hit.x + hit.w, hit.y + hit.h];
    assert!(
        actual
            .into_iter()
            .zip([x0, y0, x1, y1])
            .all(|(a, e)| (a - e).abs() <= 1.),
        "{word}: actual {actual:?}, expected {:?}",
        [x0, y0, x1, y1]
    );
}

fn render_72(doc: &PdfDocument) -> Vec<u8> {
    doc.load_pdf_page(0)
        .unwrap()
        .to_pixmap(&Matrix::IDENTITY, &Colorspace::device_rgb(), false, false)
        .unwrap()
        .samples()
        .to_vec()
}

#[test]
fn layer_with_many_words_is_already_ocr_and_scan_like() {
    // C1: uygulamanın kendi katmanı 40'tan çok sözcük içerse de sayfa tarama gibi sayılır.
    let words: Vec<_> = (0..45)
        .map(|i| (format!("kel{i}"), [10. + (i % 9) as f32 * 60., 40. + (i / 9) as f32 * 20., 60. + (i % 9) as f32 * 60., 54. + (i / 9) as f32 * 20.]))
        .collect();
    let words: Vec<_> = words.iter().map(|(t, r)| (t.as_str(), *r)).collect();
    let mut doc = full_scan();
    assert_eq!(write_ocr_layer(&mut doc, 0, &image(), &ocr(&words), &[]).unwrap(), 45);
    let doc = Document::open_bytes(&saved(&doc), None).unwrap();
    assert_eq!(crate::ocr::classify_page(&doc, 0).unwrap(), crate::ocr::PageScan::AlreadyOcr);
    assert!(crate::ocr::scan_like(&doc, 0).unwrap());
}

#[test]
fn layer_words_are_searchable_at_their_rects() {
    let mut doc = full_scan();
    assert_eq!(
        write_ocr_layer(&mut doc, 0, &image(), &sample_line(), &[]).unwrap(),
        4
    );
    assert_hit(&doc, "Çağrı", [36., 40., 76., 56.]);
    assert_hit(&doc, "İğne", [158., 40., 191., 56.]);
}

#[test]
fn ocr_page_search_treats_dotted_and_dotless_i_alike() {
    let mut doc = full_scan();
    write_ocr_layer(&mut doc, 0, &image(), &ocr(&[("fınished", [36., 40., 100., 56.])]), &[]).unwrap();
    for needle in ["finished", "FINISHED", "fınished", "FİNİSHED"] {
        assert_eq!(search(&doc, needle).len(), 1, "{needle}");
    }
}

#[test]
fn normal_text_page_search_keeps_dotless_i_distinct() {
    let doc = Document::open_bytes(&super::job_tests::fixture(super::job_tests::TEXT, 1), None).unwrap();
    assert_eq!(doc.search_page(0, "elektronik", 10).unwrap().len(), 1);
    assert!(doc.search_page(0, "ELEKTRONİK", 10).unwrap().is_empty());
}

#[test]
fn multi_word_search_finds_phrase() {
    let mut doc = full_scan();
    let words = ocr(&[
        ("şöyle", [36., 40., 70., 56.]),
        ("dedi", [71., 42., 100., 53.]),
    ]);
    write_ocr_layer(&mut doc, 0, &image(), &words, &[]).unwrap();
    assert_hit(&doc, "şöyle dedi", [36., 40., 100., 56.]);
}

#[test]
fn layer_is_invisible_and_page_render_unchanged() {
    let mut doc = PdfDocument::new();
    let (image_stream, content_stream) = scan(&mut doc, Rect::new(0., 0., SIZE.0, SIZE.1));
    let before = render_72(&doc);
    let image_bytes = image_stream.read_raw_stream().unwrap();
    let content_bytes = content_stream.read_raw_stream().unwrap();
    write_ocr_layer(&mut doc, 0, &image(), &sample_line(), &[]).unwrap();
    let doc = PdfDocument::from_bytes(&saved(&doc)).unwrap();
    assert_eq!(before, render_72(&doc));
    let page = doc.load_pdf_page(0).unwrap();
    let image = page
        .resources()
        .unwrap()
        .get_dict("XObject")
        .unwrap()
        .unwrap()
        .get_dict("Im0")
        .unwrap()
        .unwrap();
    let contents = page.contents().unwrap().unwrap();
    assert_eq!(
        image.as_indirect().unwrap(),
        image_stream.as_indirect().unwrap()
    );
    assert_eq!(image_bytes, image.read_raw_stream().unwrap());
    assert_eq!(
        content_bytes,
        contents
            .get_array(1)
            .unwrap()
            .unwrap()
            .read_raw_stream()
            .unwrap()
    );
}

#[test]
fn layer_respects_page_rotation() {
    let [x0, y0, x1, y1] = [38., 41., 80., 58.];
    for (rotation, expected) in [
        (90, [SIZE.1 - y1, x0, SIZE.1 - y0, x1]),
        (180, [SIZE.0 - x1, SIZE.1 - y1, SIZE.0 - x0, SIZE.1 - y0]),
        (270, [y0, SIZE.0 - x1, y1, SIZE.0 - x0]),
    ] {
        let mut doc = full_scan();
        let page = doc.load_pdf_page(0).unwrap();
        page.object()
            .dict_put("Rotate", doc.new_int(rotation).unwrap())
            .unwrap();
        let rotated = doc.load_pdf_page(0).unwrap();
        let bounds = rotated.bounds().unwrap();
        let img = OcrPageImage {
            width: bounds.width() as u32,
            height: bounds.height() as u32,
            to_page: rotated.ctm().unwrap().invert().unwrap(),
        };
        write_ocr_layer(&mut doc, 0, &img, &ocr(&[("İğne", expected)]), &[]).unwrap();
        assert_hit(&doc, "İğne", expected);
    }
}

#[test]
fn layer_maps_scaled_and_offset_image_with_unbalanced_cm() {
    let mut doc = PdfDocument::new();
    scan(&mut doc, Rect::new(70., 100., 250., 460.));
    let page = doc.load_pdf_page(0).unwrap();
    for (key, edges) in [
        ("MediaBox", [10, 20, 610, 820]),
        ("CropBox", [30, 40, 530, 740]),
    ] {
        let mut array = doc.new_array().unwrap();
        for value in edges {
            array.array_push(doc.new_int(value).unwrap()).unwrap();
        }
        page.object().dict_put(key, array).unwrap();
    }
    let img = OcrPageImage {
        width: 90,
        height: 120,
        to_page: Matrix::new(2., 0., 0., -3., 70., 460.),
    };
    write_ocr_layer(
        &mut doc,
        0,
        &img,
        &ocr(&[("Çağrı", [5., 10., 25., 16.])]),
        &[],
    )
    .unwrap();
    assert_hit(&doc, "Çağrı", [50., 310., 90., 328.]);
}

#[test]
fn layer_applies_text_angle() {
    for angle in [2_f32, 5.] {
        let mut doc = full_scan();
        let mut words = ocr(&[("Çağrı", [45., 70., 100., 87.])]);
        words.text_angle = Some(angle);
        write_ocr_layer(&mut doc, 0, &image(), &words, &[]).unwrap();
        let (sin, cos) = angle.to_radians().sin_cos();
        let rotate = |x: f32, y: f32| {
            (
                300. + (x - 300.) * cos - (y - 400.) * sin,
                400. + (x - 300.) * sin + (y - 400.) * cos,
            )
        };
        let (left, _) = rotate(45., 87.);
        let (_, top) = rotate(45., 70.);
        let (right, _) = rotate(100., 70.);
        let (_, bottom) = rotate(100., 87.);
        assert_hit(&doc, "Çağrı", [left, top, right, bottom]);
    }
}

#[test]
fn layer_skips_words_over_existing_text() {
    use crate::render::marks_draw::{Face, FontCache, FontFaces};
    use crate::FontName;
    use std::fmt::Write as _;

    let mut doc = full_scan();
    let mut faces = FontFaces::default();
    let (face, _) = faces.resolve(Face(FontName::Arial, false, false)).unwrap();
    let font_obj = FontCache::new(&mut faces, &doc)
        .object(&mut doc, face)
        .unwrap();
    let mut fonts = doc.new_dict().unwrap();
    fonts.dict_put("F1", font_obj).unwrap();
    let mut page = doc.load_pdf_page(0).unwrap();
    page.resources().unwrap().dict_put("Font", fonts).unwrap();
    let mut content = String::from("BT /F1 14 Tf 1 0 0 1 36 750 Tm <");
    for c in "Çağrı".chars() {
        write!(
            content,
            "{:04X}",
            faces
                .font(face)
                .unwrap()
                .encode_character(c as i32)
                .unwrap()
        )
        .unwrap();
    }
    content.push_str("> Tj ET\n");
    page.wrap_contents(&mut doc).unwrap();
    page.insert_contents(&mut doc, content.as_bytes(), true)
        .unwrap();
    let keep = search(&doc, "Çağrı").remove(0);
    let words = ocr(&[
        ("Çağrı", [36., 40., 70., 54.]),
        ("İğne", [140., 40., 180., 54.]),
    ]);
    assert_eq!(
        write_ocr_layer(&mut doc, 0, &image(), &words, &keep).unwrap(),
        1
    );
    assert_eq!(search(&doc, "Çağrı"), vec![keep]);
    assert_hit(&doc, "İğne", [140., 40., 180., 54.]);
}

#[test]
fn layer_overlap_counts_covered_area_once_and_keeps_half() {
    let mut doc = full_scan();
    let mut words = ocr(&[("yarım", [40., 40., 80., 60.])]);
    words
        .lines
        .extend(ocr(&[("ortak", [40., 80., 80., 100.])]).lines);
    let keep_out = [
        RectPt {
            x: 40.,
            y: 40.,
            w: 20.,
            h: 20.,
        },
        RectPt {
            x: 40.,
            y: 40.,
            w: 20.,
            h: 20.,
        },
        RectPt {
            x: 40.,
            y: 80.,
            w: 15.,
            h: 20.,
        },
        RectPt {
            x: 55.,
            y: 80.,
            w: 10.,
            h: 20.,
        },
    ];
    assert_eq!(
        write_ocr_layer(&mut doc, 0, &image(), &words, &keep_out).unwrap(),
        1
    );
    assert_hit(&doc, "yarım", [40., 40., 80., 60.]);
    assert!(search(&doc, "ortak").is_empty());
}

#[test]
fn layer_text_extracts_with_turkish_letters() {
    let mut doc = full_scan();
    write_ocr_layer(&mut doc, 0, &image(), &sample_line(), &[]).unwrap();
    assert_eq!(extracted(&doc, 0).trim(), TURKISH);
}

fn extracted(doc: &PdfDocument, index: i32) -> String {
    let reopened = PdfDocument::from_bytes(&saved(doc)).unwrap();
    extracted_in_memory(&reopened, index)
}

fn extracted_in_memory(doc: &PdfDocument, index: i32) -> String {
    doc.load_pdf_page(index)
        .unwrap()
        .to_text_page(TextPageFlags::empty())
        .unwrap()
        .to_text()
        .unwrap()
}

#[test]
fn layer_skips_unsupported_and_zero_width_glyphs() {
    let mut doc = full_scan();
    let words = ocr(&[
        ("Ça\u{10FFFF}ğrı", [36., 40., 76., 56.]),
        ("\u{0301}", [80., 40., 116., 56.]),
        ("\u{10FFFF}", [120., 40., 154., 56.]),
        ("İğne", [158., 40., 191., 56.]),
    ]);
    assert_eq!(
        write_ocr_layer(&mut doc, 0, &image(), &words, &[]).unwrap(),
        2
    );
    assert_hit(&doc, "Çağrı", [36., 40., 76., 56.]);
    assert_hit(&doc, "İğne", [158., 40., 191., 56.]);
}

#[test]
fn layer_ignores_nonfinite_geometry() {
    for angle in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut doc = full_scan();
        let mut words = ocr(&[
            ("NaN", [f32::NAN, 40., 76., 56.]),
            ("sonsuz", [80., 40., f32::INFINITY, 56.]),
            ("İğne", [158., 40., 191., 56.]),
        ]);
        words.text_angle = Some(angle);
        assert_eq!(
            write_ocr_layer(&mut doc, 0, &image(), &words, &[]).unwrap(),
            1
        );
        assert_hit(&doc, "İğne", [158., 40., 191., 56.]);
        let stream = layer_stream(&doc);
        assert!(
            !stream.contains("NaN") && !stream.contains("inf"),
            "{stream}"
        );
    }
}

fn layer_stream(doc: &PdfDocument) -> String {
    let contents = doc.load_pdf_page(0).unwrap().contents().unwrap().unwrap();
    let layer = contents
        .get_array(contents.len().unwrap() as i32 - 1)
        .unwrap()
        .unwrap();
    String::from_utf8(layer.read_stream().unwrap()).unwrap()
}

#[test]
fn layer_breaks_run_at_kept_out_word() {
    let mut doc = full_scan();
    let words = ocr(&[
        ("önce", [36., 40., 76., 56.]),
        ("ortak", [80., 40., 116., 56.]),
        ("sonra", [120., 40., 154., 56.]),
    ]);
    let keep = RectPt {
        x: 80.,
        y: 40.,
        w: 36.,
        h: 16.,
    };
    assert_eq!(
        write_ocr_layer(&mut doc, 0, &image(), &words, &[keep]).unwrap(),
        2
    );
    assert_eq!(layer_stream(&doc).matches(" Tj").count(), 2);
}

#[test]
fn layer_keeps_out_words_on_rotated_or_cropped_pages() {
    for rotated in [true, false] {
        let mut doc = full_scan();
        let mut object = doc.load_pdf_page(0).unwrap().object();
        if rotated {
            object.dict_put("Rotate", doc.new_int(90).unwrap()).unwrap();
        } else {
            let mut crop = doc.new_array().unwrap();
            for value in [30, 40, 530, 740] {
                crop.array_push(doc.new_int(value).unwrap()).unwrap();
            }
            object.dict_put("CropBox", crop).unwrap();
        }
        let mut img = image();
        let (x, y) = if rotated {
            (744., 36.)
        } else {
            img.to_page.f -= 60.;
            (6., 40.)
        };
        let keep = RectPt {
            x,
            y,
            w: if rotated { 16. } else { 40. },
            h: if rotated { 40. } else { 16. },
        };
        let words = sample_line();
        assert_eq!(
            write_ocr_layer(&mut doc, 0, &img, &words, &[keep]).unwrap(),
            3
        );
        assert!(search(&doc, "Çağrı").is_empty());
        assert_eq!(search(&doc, "İğne").len(), 1);
    }
}

#[test]
fn layer_preserves_multiple_lines_in_order() {
    let mut doc = full_scan();
    let mut words = sample_line();
    words
        .lines
        .extend(ocr(&[("İkinci satır.", [36., 62., 110., 78.])]).lines);
    assert_eq!(
        write_ocr_layer(&mut doc, 0, &image(), &words, &[]).unwrap(),
        5
    );
    assert_eq!(
        extracted(&doc, 0).trim(),
        "Çağrı şöyle dedi: İğne\nİkinci satır."
    );
}

#[test]
fn layer_rejects_invalid_page_without_changing_document() {
    let mut doc = full_scan();
    let before = saved(&doc);
    assert!(matches!(
        write_ocr_layer(&mut doc, 1, &image(), &sample_line(), &[]),
        Err(crate::CoreError::PageOutOfRange)
    ));
    assert_eq!(saved(&doc), before);
}

#[test]
fn layer_uses_first_unicode_mapping_across_pages_and_preserves_fallback_text() {
    let mut doc = full_scan();
    scan(&mut doc, Rect::new(0., 0., SIZE.0, SIZE.1));
    let mut font = OcrFontHandle::new(&doc).unwrap();
    // Arial'da Ə ve Ә aynı glif; ० yalnız Segoe UI'da bulunur.
    for (index, word) in ["AƏZ", "AӘ०ĞZ"].into_iter().enumerate() {
        let words = ocr(&[(word, [36., 40., 76., 56.])]);
        assert_eq!(
            add_layer(&mut doc, &mut font, index as u32, &image(), &words, &[]).unwrap(),
            1
        );
    }
    finish_ocr_font(&mut doc, font).unwrap();
    assert_eq!(
        ocr_font(&doc, 0).as_indirect().unwrap(),
        ocr_font(&doc, 1).as_indirect().unwrap()
    );
    assert_eq!(extracted_in_memory(&doc, 0).trim(), "AƏZ");
    assert_eq!(extracted(&doc, 0).trim(), "AƏZ");
    assert_eq!(extracted(&doc, 1).trim(), "AƏ०ĞZ");
}

#[test]
fn layer_tag_requires_the_font_named_by_the_ocr_resource() {
    let mut doc = full_scan();
    let mut font = OcrFontHandle::new(&doc).unwrap();
    let words = ocr(&[("Tarama", [36., 40., 76., 56.])]);
    assert_eq!(add_layer(&mut doc, &mut font, 0, &image(), &words, &[]).unwrap(), 1);
    finish_ocr_font(&mut doc, font).unwrap();
    let page = doc.load_pdf_page(0).unwrap();
    assert_eq!(super::layer::own_ocr_text_bounds(&page).unwrap().len(), 1);

    let mut fonts = page.resources().unwrap().get_dict("Font").unwrap().unwrap();
    fonts.dict_put("Other", ocr_font(&doc, 0)).unwrap();
    let other = doc.add_simple_font(&mupdf::Font::new("Helvetica").unwrap(), mupdf::SimpleFontEncoding::Latin).unwrap();
    fonts.dict_put("YadatasOcr1", other).unwrap();
    let contents = page.contents().unwrap().unwrap();
    let mut layer = contents.get_array(contents.len().unwrap() as i32 - 1).unwrap().unwrap();
    let data = String::from_utf8(layer.read_stream().unwrap()).unwrap();
    assert!(data.contains("/YadatasOcr1 "));
    layer.write_stream_string(&data.replace("/YadatasOcr1 ", "/Other ")).unwrap();
    assert!(super::layer::has_ocr_font(&page).unwrap());
    assert_eq!(extracted_in_memory(&doc, 0).trim(), "Tarama");
    assert!(super::layer::own_ocr_text_bounds(&page).unwrap().is_empty());
}

fn ocr_font(doc: &PdfDocument, index: i32) -> PdfObject {
    doc.load_pdf_page(index)
        .unwrap()
        .resources()
        .unwrap()
        .get_dict("Font")
        .unwrap()
        .unwrap()
        .get_dict("YadatasOcr1")
        .unwrap()
        .unwrap()
}

fn realistic_page(variant: u32) -> OcrPage {
    const WORDS: &[&str] = &[
        "pijamalı",
        "hasta,",
        "yağız",
        "şoföre",
        "çabucak",
        "güvendi.",
        "PİJAMALI",
        "HASTA,",
        "YAĞIZ",
        "ŞOFÖRE",
        "ÇABUCAK",
        "GÜVENDİ!",
        "sanat",
        "öykü",
        "fikir",
        "bahçe",
        "sevgi",
        "12345",
        "67890",
        "(evet?)",
    ];
    let lines = (0..30)
        .map(|line| {
            let y = 36. + 23. * line as f32;
            let mut x = 36.;
            let words = (0..10)
                .map(|col| {
                    let text = WORDS[(line * 10 + col + variant as usize) % WORDS.len()];
                    let width = 7. * text.chars().count() as f32;
                    let word = OcrWord {
                        text: text.into(),
                        rect: [x, y, x + width, y + 15.],
                    };
                    x += width + 6.;
                    word
                })
                .collect();
            OcrLine { words }
        })
        .collect();
    OcrPage {
        lines,
        text_angle: None,
    }
}

fn layer_growth(pages: u32) -> (usize, usize) {
    let mut doc = PdfDocument::new();
    for _ in 0..pages {
        scan(&mut doc, Rect::new(0., 0., SIZE.0, SIZE.1));
    }
    let mut options = PdfWriteOptions::default();
    options.set_compress(true).set_garbage_level(4);
    let length = |doc: &PdfDocument| {
        let mut bytes = Vec::new();
        doc.write_to_with_options(&mut bytes, options).unwrap();
        bytes.len()
    };
    let before = length(&doc);
    let mut font = OcrFontHandle::new(&doc).unwrap();
    for index in 0..pages {
        let mut recognized = realistic_page(index);
        recognized.lines[0].words[0].text = if index == 0 { "Ж0".into() } else { index.to_string() };
        assert_eq!(
            add_layer(
                &mut doc,
                &mut font,
                index,
                &image(),
                &recognized,
                &[]
            )
            .unwrap(),
            300
        );
    }
    finish_ocr_font(&mut doc, font).unwrap();
    let font = ocr_font(&doc, 0);
    let xref = font.as_indirect().unwrap();
    for index in 1..pages {
        assert_eq!(
            ocr_font(&doc, index as i32).as_indirect().unwrap(),
            xref,
            "page {index}"
        );
    }
    let name = font
        .get_dict("BaseFont")
        .unwrap()
        .unwrap()
        .as_name()
        .unwrap();
    assert_eq!(name.get(6), Some(&b'+'));
    let growth = length(&doc) - before;
    let mut bytes = Vec::new();
    doc.write_to_with_options(&mut bytes, options).unwrap();
    let reopened = PdfDocument::from_bytes(&bytes).unwrap();
    let file = super::job_tests::font_file(&reopened, 0);
    let file_id = file.as_indirect().unwrap();
    for index in 1..pages {
        assert_eq!(super::job_tests::font_file(&reopened, index as i32).as_indirect().unwrap(), file_id);
    }
    let mut faces = crate::render::marks_draw::FontFaces::default();
    let (primary, _) = faces.resolve(crate::render::marks_draw::Face(crate::FontName::Arial, false, false)).unwrap();
    let glyph = faces.font(primary).unwrap().encode_character('Ж' as i32).unwrap();
    assert_ne!(glyph, 0);
    let embedded = mupdf::Font::from_bytes("OCR subset", &file.read_stream().unwrap()).unwrap();
    let outline = embedded.outline_glyph(glyph).unwrap().unwrap();
    let bounds = outline.bounds(&mupdf::StrokeState::default(), &Matrix::IDENTITY).unwrap();
    assert!(bounds.width() > 0. && bounds.height() > 0., "missing page 1 glyph outline");
    let font_bytes = file.read_raw_stream().unwrap().len();
    eprintln!("{pages}-page OCR layer grew by {growth} bytes; FontFile2 = {font_bytes} bytes");
    (growth, font_bytes)
}

#[test]
fn layer_shares_one_subset_across_realistic_pages() {
    let (ten, ten_font) = layer_growth(10);
    let (_, hundred_font) = layer_growth(100);
    assert!(ten <= 300_000);
    assert!(hundred_font * 2 <= ten_font * 3, "{hundred_font} > 1.5 × {ten_font}");
}

#[test]
fn live_turkish_ocr_layer_is_searchable() {
    live_layer("live_turkish_ocr_layer_is_searchable", 0.);
}

#[test]
fn live_turkish_ocr_layer_tracks_two_degree_skew() {
    live_layer("live_turkish_ocr_layer_tracks_two_degree_skew", 2.);
}

fn live_layer(test_name: &str, degrees: f32) {
    let Some(backend) = backend_for(
        test_name,
        ocr_languages().unwrap().tr.then_some(OcrLang::Tr),
    ) else {
        return;
    };
    let bgr = render_line(TURKISH, degrees);
    let mut pixels = Pixmap::new_with_w_h(
        &Colorspace::device_rgb(),
        bgr.width() as i32,
        bgr.height() as i32,
        false,
    )
    .unwrap();
    pixels.samples_mut().copy_from_slice(bgr.samples());
    for sample in pixels.samples_mut().chunks_exact_mut(3) {
        sample.swap(0, 2);
    }
    let mut doc = PdfDocument::new();
    let width = pixels.width() as f32 / SCALE;
    let height = pixels.height() as f32 / SCALE;
    fixture_scan(
        &mut doc,
        PAGE_SIZE,
        Rect::new(0., PAGE_SIZE.1 - height, width, PAGE_SIZE.1),
        &pixels,
    );
    assert!(search(&doc, "dedi").is_empty());
    let pixels = doc
        .load_pdf_page(0)
        .unwrap()
        .to_pixmap(
            &Matrix::new_scale(SCALE, SCALE),
            &Colorspace::device_bgr(),
            false,
            false,
        )
        .unwrap();
    let words = recognize(&*backend, &pixels);
    if degrees != 0. {
        let detected = words.text_angle.expect("OCR returned no skew angle");
        assert!((detected - degrees).abs() <= 1., "{detected}");
    }
    let word = words
        .lines
        .iter()
        .flat_map(|line| &line.words)
        .find(|word| word.text.to_lowercase().starts_with("dedi"))
        .expect("dedi not recognized");
    let [x0, _, x1, _] = word.rect;
    let ink = ink_bounds(&pixels, x0 as usize..x1.ceil() as usize);
    let img = OcrPageImage {
        width: pixels.width(),
        height: pixels.height(),
        to_page: Matrix::new(1. / SCALE, 0., 0., -1. / SCALE, 0., PAGE_SIZE.1),
    };
    write_ocr_layer(&mut doc, 0, &img, &words, &[]).unwrap();
    let hits = search(&doc, &word.text);
    assert_eq!(hits.len(), 1, "{hits:?}");
    let hit = hits[0][0];
    let ink_center = [
        (ink[0] + ink[2]) / (2. * SCALE),
        (ink[1] + ink[3]) / (2. * SCALE),
    ];
    assert!(
        (hit.x + hit.w / 2. - ink_center[0]).abs() <= 3.
            && (hit.y + hit.h / 2. - ink_center[1]).abs() <= 3.,
        "{hit:?}, ink center {ink_center:?}",
    );
}
