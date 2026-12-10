use super::fake::FakeBackend;
use super::{
    ocr_languages, windows_backend, OcrBackend, OcrLang, OcrLangs, OcrLine, OcrPage, OcrWord,
};
use crate::CoreError;

#[test]
fn fake_engine_returns_configured_words() {
    let page = OcrPage {
        lines: vec![OcrLine {
            words: vec![OcrWord {
                text: "İğne".into(),
                rect: [1., 2., 3., 4.],
            }],
        }],
        text_angle: Some(2.),
    };
    let backend: Box<dyn OcrBackend> = Box::new(FakeBackend {
        page: page.clone(),
        max_dimension: 64,
    });
    assert_eq!(backend.recognize(&[255; 16], 2, 2).unwrap(), page);
    assert_eq!(backend.max_dimension(), 64);
}

#[test]
fn prefers_turkish_then_english() {
    for (tr, en, expected) in [
        (true, true, Some(OcrLang::Tr)),
        (true, false, Some(OcrLang::Tr)),
        (false, true, Some(OcrLang::En)),
        (false, false, None),
    ] {
        assert_eq!(OcrLangs { tr, en }.preferred(), expected);
    }
}

#[test]
fn languages_report_installed_set() {
    let OcrLangs { tr, en } = ocr_languages().expect("WinRT OCR language query failed");
    eprintln!("Windows OCR languages: tr={tr}, en={en}");
    if !tr && !en {
        eprintln!("SKIPPED real OCR language checks: no Turkish or English OCR language reported");
    }
    for (lang, installed) in [(OcrLang::Tr, tr), (OcrLang::En, en)] {
        match windows_backend(lang) {
            Ok(backend) => {
                assert!(installed, "the language query omitted {lang:?}");
                assert!(backend.max_dimension() > 0);
            }
            Err(err) => {
                assert!(
                    !installed,
                    "could not create the installed {lang:?} engine: {err}"
                );
                assert_eq!(err, CoreError::OcrUnavailable);
            }
        }
    }
}

#[cfg(windows)]
pub(super) mod real {
    use super::*;
    use crate::render::marks_draw::{Face, FontCache, FontFaces};
    use crate::FontName;
    use mupdf::pdf::PdfDocument;
    use mupdf::{Buffer, Colorspace, Matrix, Pixmap};
    use std::fmt::Write as _;
    use std::ops::Range;

    pub(in crate::ocr) const TURKISH: &str = "Çağrı şöyle dedi: İğne";
    const ENGLISH: &str = "The quick brown fox jumps over the lazy dog";
    pub(in crate::ocr) const PAGE_SIZE: (f32, f32) = (420., 110.);
    const ANCHOR: [f32; 2] = [36., 66.];
    pub(in crate::ocr) const SCALE: f32 = 300. / 72.;

    pub(in crate::ocr) fn render_line(text: &str, degrees: f32) -> Pixmap {
        let mut doc = PdfDocument::new();
        let page = doc.new_page(PAGE_SIZE).unwrap();
        let mut faces = FontFaces::default();
        let (face, _) = faces.resolve(Face(FontName::Arial, false, false)).unwrap();
        let font_object = FontCache::new(&mut faces, &doc)
            .object(&mut doc, face)
            .unwrap();
        let mut fonts = doc.new_dict().unwrap();
        fonts.dict_put("F1", font_object).unwrap();
        let mut resources = doc.new_dict().unwrap();
        resources.dict_put("Font", fonts).unwrap();

        let font = faces.font(face).unwrap();
        let (sin, cos) = degrees.to_radians().sin_cos();
        let [x, y] = ANCHOR;
        let mut commands = format!("BT /F1 18 Tf {cos} {} {sin} {cos} {x} {y} Tm <", -sin);
        for ch in text.chars() {
            let glyph = font.encode_character(ch as i32).unwrap();
            assert_ne!(glyph, 0, "missing fixture glyph {ch}");
            write!(commands, "{glyph:04X}").unwrap();
        }
        commands.push_str("> Tj ET");
        let stream = doc
            .add_stream(
                &Buffer::from_bytes(commands.as_bytes()).unwrap(),
                None,
                false,
            )
            .unwrap();
        let mut object = page.object();
        object.dict_put("Resources", resources).unwrap();
        object.dict_put("Contents", stream).unwrap();

        // OCR girdisi opak BGRA; MuPDF'in alfa kanalı boş alanları saydam bırakır.
        doc.load_pdf_page(0)
            .unwrap()
            .to_pixmap(
                &Matrix::new_scale(SCALE, SCALE),
                &Colorspace::device_bgr(),
                false,
                false,
            )
            .unwrap()
    }

    pub(in crate::ocr) fn recognize(backend: &dyn OcrBackend, pixmap: &Pixmap) -> OcrPage {
        let bgra: Vec<_> = pixmap
            .samples()
            .chunks_exact(3)
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
            .collect();
        backend
            .recognize(&bgra, pixmap.width(), pixmap.height())
            .expect("Windows OCR failed")
    }

    pub(in crate::ocr) fn backend_for(test: &str, lang: Option<OcrLang>) -> Option<Box<dyn OcrBackend>> {
        let Some(lang) = lang else {
            eprintln!("SKIPPED {test}: required Windows OCR language is not installed");
            return None;
        };
        Some(windows_backend(lang).expect("could not create the reported Windows OCR engine"))
    }

    fn words(page: &OcrPage) -> Vec<&OcrWord> {
        page.lines.iter().flat_map(|line| &line.words).collect()
    }

    fn word_rate(text: &str, actual: &[&OcrWord], equal: impl Fn(&str, &str) -> bool) -> f32 {
        let expected: Vec<_> = text.split_whitespace().collect();
        let mut matches = vec![0; expected.len() + 1];
        for word in actual {
            let mut diagonal = 0;
            for (i, expected_word) in expected.iter().enumerate() {
                let previous = matches[i + 1];
                matches[i + 1] = if equal(&word.text, expected_word) {
                    diagonal + 1
                } else {
                    previous.max(matches[i])
                };
                diagonal = previous;
            }
        }
        matches[expected.len()] as f32 / expected.len() as f32
    }

    fn turkish_lowercase(word: &str) -> String {
        // Noktalı ve noktasız I, Türkçede farklı harflerdir.
        word.replace('İ', "i").replace('I', "ı").to_lowercase()
    }

    pub(in crate::ocr) fn ink_bounds(pixmap: &Pixmap, columns: Range<usize>) -> [f32; 4] {
        let mut bounds = [columns.end, pixmap.height() as usize, 0, 0];
        for (y, row) in pixmap
            .samples()
            .chunks_exact(pixmap.stride() as usize)
            .enumerate()
        {
            for (x, pixel) in row
                .chunks_exact(3)
                .enumerate()
                .take(columns.end)
                .skip(columns.start)
            {
                if pixel[0] < 128 {
                    bounds = [
                        bounds[0].min(x),
                        bounds[1].min(y),
                        bounds[2].max(x + 1),
                        bounds[3].max(y + 1),
                    ];
                }
            }
        }
        assert!(
            bounds[0] < bounds[2] && bounds[1] < bounds[3],
            "fixture has no ink"
        );
        bounds.map(|edge| edge as f32)
    }

    #[test]
    fn engine_recognizes_rendered_turkish_line() {
        let Some(backend) = backend_for(
            "engine_recognizes_rendered_turkish_line",
            ocr_languages().unwrap().tr.then_some(OcrLang::Tr),
        ) else {
            return;
        };
        let pixmap = render_line(TURKISH, 0.);
        let page = recognize(&*backend, &pixmap);
        let words = words(&page);
        let exact = word_rate(TURKISH, &words, |actual, expected| actual == expected);
        let rate = word_rate(TURKISH, &words, |actual, expected| {
            turkish_lowercase(actual) == turkish_lowercase(expected)
        });
        eprintln!(
            "Turkish line word recognition: {:.0}% ignoring case, {:.0}% exact",
            rate * 100.,
            exact * 100.
        );
        assert!(rate >= 0.8, "recognized words: {words:?}");

        let ink = ink_bounds(&pixmap, 0..pixmap.width() as usize);
        let tolerance = (ink[3] - ink[1]) * 0.3;
        let mut line = words[0].rect;
        for word in words {
            let [x0, y0, x1, y1] = word.rect;
            assert!(x0 < x1 && y0 < y1, "invalid word rectangle: {word:?}");
            assert!(
                x0 < ink[2] && x1 > ink[0] && y0 < ink[3] && y1 > ink[1],
                "word misses the line: {word:?}"
            );
            line = [
                line[0].min(x0),
                line[1].min(y0),
                line[2].max(x1),
                line[3].max(y1),
            ];
        }
        eprintln!("OCR line {line:?}, ink {ink:?}, tolerance {tolerance:.1} px");
        assert!(
            line.iter()
                .zip(ink)
                .all(|(actual, expected)| (actual - expected).abs() <= tolerance),
            "OCR line {line:?}, ink {ink:?}, tolerance {tolerance:.1} px"
        );
    }

    #[test]
    fn english_line_recognized_by_turkish_engine() {
        let lang = ocr_languages().unwrap().tr.then_some(OcrLang::Tr);
        let Some(backend) = backend_for("english_line_recognized_by_turkish_engine", lang) else {
            return;
        };
        let page = recognize(&*backend, &render_line(ENGLISH, 0.));
        let words = words(&page);
        let rate = word_rate(ENGLISH, &words, |actual, expected| actual == expected);
        eprintln!(
            "English line word recognition with Turkish engine: {:.1}%",
            rate * 100.
        );
        assert!(rate >= 0.8, "recognized words: {words:?}");
    }

    #[test]
    fn sta_thread_matches_mta_for_language_query_and_recognition() {
        use ::windows::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED,
        };

        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe { CoUninitialize() };
            }
        }

        let results = [COINIT_MULTITHREADED, COINIT_APARTMENTTHREADED].map(|mode| {
            std::thread::spawn(move || {
                unsafe { CoInitializeEx(None, mode).ok() }.unwrap();
                let _apartment = Apartment;
                let languages = ocr_languages().unwrap();
                let page = languages.preferred().map(|lang| {
                    let backend = windows_backend(lang).unwrap();
                    let page = recognize(&*backend, &render_line(ENGLISH, 0.));
                    assert!(!words(&page).is_empty());
                    page
                });
                (languages, page)
            })
            .join()
            .unwrap()
        });
        assert_eq!(results[0], results[1]);
        if results[0].1.is_none() {
            eprintln!(
                "SKIPPED STA/MTA recognition: no Turkish or English Windows OCR language installed"
            );
        }
    }

    #[test]
    fn recognizes_bgra_colors_with_correct_channel_order() {
        let Some(backend) = backend_for(
            "recognizes_bgra_colors_with_correct_channel_order",
            ocr_languages().unwrap().preferred(),
        ) else {
            return;
        };
        let pixmap = render_line(ENGLISH, 0.);
        // Kırmızı ve mavi yer değiştirince yazıyla arka planın parlaklığı yakınlaşır.
        let bgra: Vec<_> = pixmap
            .samples()
            .chunks_exact(3)
            .flat_map(|pixel| {
                let gray = u16::from(pixel[0]);
                [255 - pixel[0], (gray * 96 / 255) as u8, pixel[0], 255]
            })
            .collect();
        let page = backend
            .recognize(&bgra, pixmap.width(), pixmap.height())
            .unwrap();
        let rate = word_rate(ENGLISH, &words(&page), |actual, expected| {
            actual == expected
        });
        eprintln!("Color fixture word recognition: {:.0}%", rate * 100.);
        assert!(rate >= 0.8, "recognized words: {:?}", words(&page));
    }

    #[test]
    fn unavailable_language_tag_maps_null_engine_to_ocr_unavailable() {
        let tag = ::windows::core::HSTRING::from("xx-XX");
        assert!(matches!(
            super::super::windows::backend_for_language_tag(&tag),
            Err(CoreError::OcrUnavailable)
        ));
    }

    fn center(rect: [f32; 4]) -> [f32; 2] {
        [(rect[0] + rect[2]) / 2., (rect[1] + rect[3]) / 2.]
    }

    fn rotate([x, y]: [f32; 2], [cx, cy]: [f32; 2], degrees: f32) -> [f32; 2] {
        let (sin, cos) = degrees.to_radians().sin_cos();
        [
            cx + cos * (x - cx) - sin * (y - cy),
            cy + sin * (x - cx) + cos * (y - cy),
        ]
    }

    #[test]
    fn skewed_line_rect_frame_measurement() {
        let Some(backend) = backend_for(
            "skewed_line_rect_frame_measurement",
            ocr_languages().unwrap().tr.then_some(OcrLang::Tr),
        ) else {
            return;
        };
        let upright = recognize(&*backend, &render_line(TURKISH, 0.));
        let flat_words = words(&upright);
        assert_eq!(flat_words.len(), TURKISH.split_whitespace().count());
        let anchor = [ANCHOR[0] * SCALE, (PAGE_SIZE.1 - ANCHOR[1]) * SCALE];
        for degrees in [2_f32, 5.] {
            let pixmap = render_line(TURKISH, degrees);
            let page = recognize(&*backend, &pixmap);
            let skewed_words = words(&page);
            assert_eq!(skewed_words.len(), flat_words.len());
            let angle = page
                .text_angle
                .expect("Windows OCR did not report the text angle");
            assert!(
                (angle - degrees).abs() <= 1.,
                "rendered {degrees}°, OCR returned {angle}°"
            );
            let image_center = [pixmap.width() as f32 / 2., pixmap.height() as f32 / 2.];
            // Düz satırdaki sözcük aralarını döndürerek eğik görüntüdeki mürekkebi ayır.
            let columns: Vec<_> = std::iter::once(0)
                .chain(flat_words.windows(2).map(|pair| {
                    let [_, y0, x1, y1] = pair[0].rect;
                    let gap = [(x1 + pair[1].rect[0]) / 2., (y0 + y1) / 2.];
                    rotate(gap, anchor, degrees)[0].round() as usize
                }))
                .chain(std::iter::once(pixmap.width() as usize))
                .collect();
            let ink: Vec<_> = columns
                .windows(2)
                .map(|pair| ink_bounds(&pixmap, pair[0]..pair[1]))
                .collect();
            let line_ink = ink_bounds(&pixmap, 0..pixmap.width() as usize);
            let tolerance = (line_ink[3] - line_ink[1]) * 0.1;

            for (name, pivot) in [
                ("center", image_center),
                ("origin", [0., 0.]),
                ("anchor", anchor),
            ] {
                let max_error = ink
                    .iter()
                    .zip(&skewed_words)
                    .map(|(&bounds, skewed)| {
                        let [x, y] = center(bounds);
                        let [actual_x, actual_y] = rotate(center(skewed.rect), pivot, angle);
                        (actual_x - x).hypot(actual_y - y)
                    })
                    .fold(0_f32, f32::max);
                eprintln!("{degrees}°, TextAngle {angle:.2}°, {name} pivot: {max_error:.1} px maximum ink center error, tolerance {tolerance:.1} px");
                assert_eq!(max_error <= tolerance, name == "center", "{name} pivot");
            }
        }
    }
}
