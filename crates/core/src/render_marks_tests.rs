//! Eklemelerin ekranda çizimi: yerleşim, yön, yalıtım, dosya açıklamalarının görünümü.
use super::*;
use crate::marks::ImageMap;
use crate::text::RectPt;
use crate::{DocWorker, FontName, Mark, MarkOp, MarkupKind, PageRef, PointPt, QuadPt, Rgb};
use mupdf::color::AnnotationColor;
use mupdf::pdf::{PdfAnnotationType, PdfDocument};
use std::path::PathBuf;

struct Fixture(PathBuf);

impl Fixture {
    /// 200x150 sayfa; isteğe bağlı kaynak dönüşü ve CropBox.
    fn new(name: &str, rotation: i32, crop: Option<mupdf::Rect>, build: impl FnOnce(&mut PdfDocument, &mut mupdf::pdf::PdfPage)) -> Self {
        let path = std::env::temp_dir().join(format!("pdf-marks-{name}-{}.pdf", std::process::id()));
        let mut doc = PdfDocument::new();
        let mut page = doc.new_page(if crop.is_some() { (300., 400.) } else { (200., 150.) }).unwrap();
        if let Some(crop) = crop {
            page.set_crop_box(crop).unwrap();
        }
        build(&mut doc, &mut page);
        page.set_rotation(rotation).unwrap();
        doc.save(path.to_str().unwrap()).unwrap();
        Self(path)
    }

    fn open(&self) -> DocWorker {
        DocWorker::spawn(self.0.clone(), None).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn blank(name: &str, rotation: i32) -> Fixture {
    Fixture::new(name, rotation, None, |_, _| {})
}

fn px(page: &RenderedPage, x: usize, y: usize) -> [u8; 3] {
    let i = (y * page.width as usize + x) * 4;
    [page.rgba[i], page.rgba[i + 1], page.rgba[i + 2]]
}

fn near(p: [u8; 3], want: [u8; 3]) -> bool {
    p.iter().zip(want).all(|(a, b)| a.abs_diff(b) < 70)
}

fn quadrant_png() -> Vec<u8> {
    let mut img = image::RgbaImage::new(8, 8);
    for (x, y, p) in img.enumerate_pixels_mut() {
        *p = image::Rgba(match (x < 4, y < 4) {
            (true, true) => [255, 0, 0, 255],
            (false, true) => [0, 255, 0, 255],
            (true, false) => [0, 0, 255, 255],
            (false, false) => [0, 0, 0, 255],
        });
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const BLACK: [u8; 3] = [0, 0, 0];

/// (kaynak /Rotate, sayfa dönüşü)
const VIEWS: [(i32, u16); 6] = [(0, 0), (90, 0), (270, 0), (0, 90), (0, 180), (90, 90)];

fn open_view(name: &str, source: i32, rotation: u16) -> (Fixture, DocWorker) {
    let fixture = blank(name, source);
    let worker = fixture.open();
    if rotation != 0 {
        let page = worker.pages().unwrap()[0];
        worker.apply(vec![PageRef { rotation, ..page }]).unwrap();
    }
    (fixture, worker)
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> RectPt {
    RectPt { x, y, w, h }
}

fn quad(r: RectPt) -> QuadPt {
    let p = |x, y| PointPt { x, y };
    QuadPt { ul: p(r.x, r.y), ur: p(r.x + r.w, r.y), ll: p(r.x, r.y + r.h), lr: p(r.x + r.w, r.y + r.h) }
}

fn markup(kind: MarkupKind, r: RectPt) -> Mark {
    Mark::TextMarkup { kind, quads: vec![quad(r)], color: Rgb(0, 0, 255) }
}

fn dark_bounds(page: &RenderedPage, within: RectPt) -> Option<(usize, usize, usize, usize)> {
    let (x0, y0) = (within.x.max(0.) as usize, within.y.max(0.) as usize);
    let (x1, y1) = (((within.x + within.w) as usize).min(page.width as usize), ((within.y + within.h) as usize).min(page.height as usize));
    let mut found: Option<(usize, usize, usize, usize)> = None;
    for y in y0..y1 {
        for x in x0..x1 {
            if px(page, x, y).iter().all(|c| *c < 110) {
                found = Some(match found {
                    None => (x, y, x, y),
                    Some((a, b, c, d)) => (a.min(x), b.min(y), c.max(x), d.max(y)),
                });
            }
        }
    }
    found
}

#[test]
fn signature_and_image_stay_upright_in_their_creation_view() {
    let png = quadrant_png();
    for (source, rotation) in VIEWS {
        for signature in [true, false] {
            let (_f, worker) = open_view("upright-img", source, rotation);
            let (image, _) = worker.add_image(png.clone()).unwrap();
            let target = rect(20., 30., 60., 40.);
            let mark = if signature { Mark::Signature { rect: target, image, upright: 0 } } else { Mark::Image { rect: target, image, upright: 0 } };
            let added = worker.apply_mark(0, MarkOp::Add(mark)).unwrap();
            let page = worker.render(0, 1., u64::MAX).unwrap();
            let got = [(35, 40), (65, 40), (35, 60), (65, 60)].map(|(x, y)| px(&page, x, y));
            assert!(
                near(got[0], RED) && near(got[1], GREEN) && near(got[2], BLUE) && near(got[3], BLACK),
                "source {source} view {rotation}: {got:?}"
            );
            // Kenarlar: dikdörtgenin dışı boş, içi dolu (oran bozulmaz).
            assert_eq!(px(&page, 18, 50), [255; 3], "{source}/{rotation}");
            assert_eq!(px(&page, 50, 28), [255; 3]);
            assert_eq!(px(&page, 50, 72), [255; 3]);
            assert_eq!(px(&page, 82, 50), [255; 3]);
            assert_ne!(px(&page, 22, 32), [255; 3]);
            assert_ne!(px(&page, 77, 67), [255; 3]);
            // Çekirdek, oluşturulduğu görünümün toplam dönüşünü saklar.
            let (Mark::Signature { upright, .. } | Mark::Image { upright, .. }) = added.marks[0].mark else { panic!() };
            assert_eq!(i32::from(upright), (source + i32::from(rotation)) % 360);
        }
    }
}

#[test]
fn object_turns_with_the_page_when_rotated_later() {
    let (_f, worker) = open_view("upright-later", 0, 0);
    let (image, _) = worker.add_image(quadrant_png()).unwrap();
    worker.apply_mark(0, MarkOp::Add(Mark::Signature { rect: rect(20., 30., 60., 40.), image, upright: 0 })).unwrap();
    let page = worker.pages().unwrap()[0];
    worker.apply(vec![PageRef { rotation: 90, ..page }]).unwrap();
    let view = worker.marks(0).unwrap().marks.remove(0);
    let Mark::Signature { rect: r, .. } = view.mark else { panic!() };
    // Saat yönünde 90 derece: sol üst (kırmızı) sağ üste, sağ üst (yeşil) sağ alta gider.
    let page = worker.render(0, 1., u64::MAX).unwrap();
    let at = |fx: f32, fy: f32| px(&page, (r.x + r.w * fx) as usize, (r.y + r.h * fy) as usize);
    assert!(near(at(0.75, 0.25), RED), "{:?}", at(0.75, 0.25));
    assert!(near(at(0.75, 0.75), GREEN));
    assert!(near(at(0.25, 0.25), BLUE));
    assert!(near(at(0.25, 0.75), BLACK));
}

fn text_box(r: RectPt, text: &str) -> Mark {
    Mark::TextBox { rect: r, text: text.into(), font: FontName::Arial, original: None, bake: false, size: 16., bold: false, italic: false, color: Rgb(0, 0, 0), upright: 0 }
}

#[test]
fn text_box_view_rotation_tracks_page_and_creation_view() {
    let (_f, worker) = open_view("text-view-rotation", 90, 90);
    let added = worker.apply_mark(0, MarkOp::Add(text_box(rect(20., 30., 120., 30.), "metin"))).unwrap();
    assert_eq!(added.marks[0].view_rotation, 0);
    let page = worker.pages().unwrap()[0];
    for rotation in [0, 90, 180, 270] {
        worker.apply(vec![PageRef { rotation, ..page }]).unwrap();
        assert_eq!(worker.marks(0).unwrap().marks[0].view_rotation, (rotation + 270) % 360);
    }
}

#[test]
fn text_box_is_upright_with_turkish_text() {
    for (source, rotation) in VIEWS {
        let (_f, worker) = open_view("upright-text", source, rotation);
        let target = rect(20., 30., 120., 30.);
        worker.apply_mark(0, MarkOp::Add(text_box(target, "ğüşıöç İ"))).unwrap();
        let page = worker.render(0, 1., u64::MAX).unwrap();
        let (x0, y0, x1, y1) = dark_bounds(&page, rect(0., 0., page.width as f32, page.height as f32)).expect("text drawn");
        assert!(x0 >= 19 && x1 <= 141 && y0 >= 29 && y1 <= 61, "source {source} view {rotation}: {x0},{y0} {x1},{y1}");
        // Dik: satır yatay uzanır ve üst kenara yakındır.
        assert!(x1 - x0 > 2 * (y1 - y0), "source {source} view {rotation}: {x0},{y0} {x1},{y1}");
        assert!(y0 < 40, "source {source} view {rotation}: top {y0}");
        // Aynı kutuda "g" ile "ğ" farklı çizilir; ikisi de .notdef kutusu değildir.
        let other = {
            let (_g, w2) = open_view("upright-text2", source, rotation);
            w2.apply_mark(0, MarkOp::Add(text_box(target, "gusiocI"))).unwrap();
            w2.render(0, 1., u64::MAX).unwrap()
        };
        assert_ne!(page.rgba, other.rgba);
    }
}

#[test]
fn long_text_wraps_and_the_box_grows_without_cutting() {
    let text = "Bu metin dar kutuya sığmaz ve aşağı uzar";
    for (source, rotation) in VIEWS {
        let (_f, worker) = open_view("grow", source, rotation);
        let target = rect(20., 30., 90., 12.);
        let added = worker.apply_mark(0, MarkOp::Add(text_box(target, text))).unwrap();
        let Mark::TextBox { rect: grown, .. } = added.marks[0].mark else { panic!() };
        assert!(grown.h > 2. * 16. * 1.2, "{grown:?}");
        // Üst kenar ve genişlik sabit, yükseklik arttı (ekran koordinatlarında).
        assert!((grown.x - 20.).abs() < 0.01 && (grown.y - 30.).abs() < 0.01 && (grown.w - 90.).abs() < 0.01, "{grown:?}");
        // Yeniden okununca aynı yükseklik döner; ikinci güncelleme büyütmeyi tekrarlamaz.
        let again = worker.marks(0).unwrap().marks.remove(0);
        assert_eq!(again.mark, added.marks[0].mark);
        let updated = worker.apply_mark(0, MarkOp::Update(added.marks[0].id, added.marks[0].mark.clone())).unwrap();
        assert_eq!(updated.marks[0].mark, added.marks[0].mark);
        // Metin kesilmedi: en alt satır büyüyen kutunun içinde çizildi.
        let page = worker.render(0, 1., u64::MAX).unwrap();
        let (_, _, _, y1) = dark_bounds(&page, rect(0., 0., page.width as f32, page.height as f32)).unwrap();
        assert!(y1 as f32 <= grown.y + grown.h + 1. && y1 as f32 > grown.y + grown.h - 20., "{y1} {grown:?}");
    }
}

#[test]
fn text_markup_ink_and_highlighter_are_placed() {
    let (_f, worker) = open_view("markup", 0, 0);
    let area = rect(20., 20., 100., 20.);
    worker.apply_mark(0, MarkOp::Add(markup(MarkupKind::Underline, area))).unwrap();
    let page = worker.render(0, 1., u64::MAX).unwrap();
    assert_eq!(px(&page, 70, 25), [255; 3]);
    assert!((34..=41).any(|y| near(px(&page, 70, y), BLUE)), "underline");
    let (_f, worker) = open_view("markup2", 0, 0);
    worker.apply_mark(0, MarkOp::Add(markup(MarkupKind::StrikeOut, area))).unwrap();
    let page = worker.render(0, 1., u64::MAX).unwrap();
    assert_eq!(px(&page, 70, 22), [255; 3]);
    assert!((26..=34).any(|y| near(px(&page, 70, y), BLUE)), "strikeout");
    let (_f, worker) = open_view("markup3", 0, 0);
    let stroke = vec![PointPt { x: 20., y: 60. }, PointPt { x: 120., y: 66. }];
    worker.apply_mark(0, MarkOp::Add(Mark::Ink { strokes: vec![stroke], color: Rgb(0, 0, 255), width: 4., highlighter: false, stamp: false })).unwrap();
    let page = worker.render(0, 1., u64::MAX).unwrap();
    assert!(near(px(&page, 70, 63), BLUE), "{:?}", px(&page, 70, 63));
    assert_eq!(px(&page, 70, 50), [255; 3]);
}

fn blue_square_fixture(name: &str, rotation: i32) -> Fixture {
    Fixture::new(name, rotation, None, |_, page| {
        let mut square = page.create_annotation(PdfAnnotationType::Square).unwrap();
        square.set_rect(mupdf::Rect::new(80., 80., 110., 110.)).unwrap();
        square.set_interior_color(AnnotationColor::Rgb { red: 0., green: 0., blue: 1. }).unwrap();
        square.update().unwrap();
    })
}

#[test]
fn highlighter_multiplies_with_the_page() {
    let fixture = blue_square_fixture("multiply", 0);
    let worker = fixture.open();
    // Highlighter bir kaydırma ya da ekleme geçmişi olmadan çizilmeli; sarı x mavi = siyah (opaklık payıyla koyu mavi).
    let stroke = vec![PointPt { x: 60., y: 95. }, PointPt { x: 130., y: 95. }];
    worker.apply_mark(0, MarkOp::Add(Mark::Ink { strokes: vec![stroke], color: Rgb(255, 255, 0), width: 12., highlighter: true, stamp: false })).unwrap();
    let page = worker.render(0, 1., u64::MAX).unwrap();
    let over = px(&page, 95, 95);
    assert!(over[0] < 30 && over[1] < 30, "{over:?}");
    let aside = px(&page, 70, 95);
    assert!(aside[0] > 240 && aside[1] > 240 && aside[2] < 200, "{aside:?}");
}

#[test]
fn rotated_and_cropped_pages_place_marks_in_the_view() {
    let crop = mupdf::Rect::new(50., 60., 250., 300.);
    for (name, rotation, cropped) in [("crop", 0, true), ("crop90", 90, true), ("rot270", 270, false)] {
        let fixture = Fixture::new(name, rotation, cropped.then_some(crop), |_, _| {});
        let worker = fixture.open();
        let target = rect(10., 10., 60., 20.);
        worker.apply_mark(0, MarkOp::Add(Mark::TextMarkup { kind: MarkupKind::Highlight, quads: vec![quad(target)], color: Rgb(255, 255, 0) })).unwrap();
        let (image, _) = worker.add_image(quadrant_png()).unwrap();
        worker.apply_mark(0, MarkOp::Add(Mark::Signature { rect: rect(80., 40., 60., 40.), image, upright: 0 })).unwrap();
        let page = worker.render(0, 1., u64::MAX).unwrap();
        assert!(near(px(&page, 40, 20), [255, 255, 0]) || px(&page, 40, 20)[2] < 200, "{name}: {:?}", px(&page, 40, 20));
        assert_eq!(px(&page, 40, 45), [255; 3], "{name}");
        let got = [(95, 50), (125, 50), (95, 70), (125, 70)].map(|(x, y)| px(&page, x, y));
        assert!(near(got[0], RED) && near(got[1], GREEN) && near(got[2], BLUE) && near(got[3], BLACK), "{name}: {got:?}");
    }
}

#[test]
fn unbalanced_page_content_does_not_distort_images() {
    let fixture = Fixture::new("unbalanced", 0, None, |doc, page| {
        page.insert_contents(doc, b"q 0.5 0 0 0.5 10 10 cm\n", true).unwrap();
    });
    let worker = fixture.open();
    let (image, _) = worker.add_image(quadrant_png()).unwrap();
    worker.apply_mark(0, MarkOp::Add(Mark::Image { rect: rect(20., 30., 60., 40.), image, upright: 0 })).unwrap();
    let page = worker.render(0, 1., u64::MAX).unwrap();
    assert!(near(px(&page, 35, 40), RED) && near(px(&page, 65, 60), BLACK), "{:?} {:?}", px(&page, 35, 40), px(&page, 65, 60));
}

fn file_annots_fixture(name: &str) -> Fixture {
    Fixture::new(name, 0, None, |_, page| {
        let mut note = page.add_text_annotation(mupdf::Rect::new(30., 30., 50., 50.), "Note").unwrap();
        note.update().unwrap();
        page.add_highlight_annotation(mupdf::Quad::from(mupdf::Rect::new(100., 100., 160., 120.))).unwrap();
    })
}

#[test]
fn reordering_only_file_annotations_renders_like_the_plain_page() {
    let fixture = file_annots_fixture("reorder");
    let worker = fixture.open();
    let before = worker.render(0, 1., u64::MAX).unwrap();
    let marks = worker.marks(0).unwrap().marks;
    assert_eq!(marks.len(), 2);
    worker.apply_mark(0, MarkOp::Raise(marks[0].id)).unwrap();
    let after = worker.render(0, 1., u64::MAX).unwrap();
    assert_eq!(after.rgba, before.rgba);
}

#[test]
fn moved_file_annotations_keep_their_own_appearance() {
    // Dosyadaki Ink'in görünümü bizim kurallarımızdan farklı (kalın mavi): taşınınca aynı kalmalı.
    let fixture = Fixture::new("move-ink", 0, None, |_, page| {
        let stroke = [mupdf::Point::new(40., 40.), mupdf::Point::new(100., 40.)];
        let mut ink = page.add_ink_annotation([stroke.iter().cloned()]).unwrap();
        ink.set_color(AnnotationColor::Rgb { red: 1., green: 0., blue: 0. }).unwrap();
        ink.set_border_width(2.).unwrap();
        ink.update().unwrap();
        let mut normal = ink.object().get_dict("AP").unwrap().unwrap().get_dict("N").unwrap().unwrap();
        // Kullanıcı uzayı: sayfa 150 yüksek, ekran y = 40 -> kullanıcı y = 110.
        normal.write_stream_string("0 0 1 RG 8 w 40 110 m 100 110 l S").unwrap();
    });
    let worker = fixture.open();
    let before = worker.render(0, 1., u64::MAX).unwrap();
    assert!(near(px(&before, 70, 40), BLUE), "{:?}", px(&before, 70, 40));
    let mark = worker.marks(0).unwrap().marks.remove(0);
    let Mark::Ink { strokes, color, width, highlighter, stamp } = mark.mark.clone() else { panic!() };
    let moved: Vec<Vec<PointPt>> = strokes.iter().map(|s| s.iter().map(|p| PointPt { x: p.x, y: p.y + 50. }).collect()).collect();
    worker.apply_mark(0, MarkOp::Update(mark.id, Mark::Ink { strokes: moved.clone(), color, width, highlighter, stamp })).unwrap();
    let after = worker.render(0, 1., u64::MAX).unwrap();
    assert!(near(px(&after, 70, 90), BLUE), "{:?}", px(&after, 70, 90));
    assert_eq!(px(&after, 70, 40), [255; 3]);
    // Renk değişince bizim kurallarımızla yeniden çizilir.
    worker.apply_mark(0, MarkOp::Update(mark.id, Mark::Ink { strokes: moved, color: Rgb(0, 160, 0), width, highlighter, stamp })).unwrap();
    let recolored = worker.render(0, 1., u64::MAX).unwrap();
    assert!(near(px(&recolored, 70, 90), [0, 160, 0]), "{:?}", px(&recolored, 70, 90));
}

#[test]
fn moved_file_note_keeps_its_icon() {
    let fixture = file_annots_fixture("move-note");
    let worker = fixture.open();
    let before = worker.render(0, 1., u64::MAX).unwrap();
    let marks = worker.marks(0).unwrap().marks;
    let note = marks.iter().find(|m| matches!(m.mark, Mark::Note { .. })).unwrap();
    let Mark::Note { at, text, created } = note.mark.clone() else { panic!() };
    worker.apply_mark(0, MarkOp::Update(note.id, Mark::Note { at: PointPt { x: at.x + 50., y: at.y + 40. }, text, created })).unwrap();
    let after = worker.render(0, 1., u64::MAX).unwrap();
    let mut moved = 0;
    for y in 0..20 {
        for x in 0..20 {
            assert_eq!(px(&after, 80 + x, 70 + y), px(&before, 30 + x, 30 + y), "({x},{y})");
            moved += usize::from(px(&before, 30 + x, 30 + y) != [255; 3]);
            assert_eq!(px(&after, 30 + x, 30 + y), [255; 3]);
        }
    }
    assert!(moved > 0);
}

#[test]
fn marks_report_failed_drawing_and_fall_back_to_the_plain_page() {
    let fixture = blank("fallback", 0);
    let mut ws = crate::workspace::Workspace::open(fixture.0.clone(), None).unwrap();
    ws.apply_mark(0, MarkOp::Add(markup(MarkupKind::Highlight, rect(20., 20., 100., 20.)))).unwrap();
    let page = ws.page_ref(0).unwrap();
    FAIL_TEMP_PAGE.with(|f| f.set(true));
    let result = ws.display_list(page, 1., false);
    FAIL_TEMP_PAGE.with(|f| f.set(false));
    let (list, ctm, _) = result.expect("plain fallback");
    let pix = list.to_pixmap(&ctm, &Colorspace::device_rgb(), false).unwrap();
    assert!(pix.samples().iter().all(|v| *v == 255), "page must be the unmarked one");
    assert!(ws.marks(0).unwrap().skipped);
}

#[test]
fn a_failing_mark_is_skipped_and_the_rest_still_draws() {
    let mut doc = PdfDocument::new();
    let mut page = doc.new_page((200., 150.)).unwrap();
    let marks = [
        PlacedMark { id: crate::MarkId(1), origin: Origin::New, mark: Mark::Signature { rect: rect(10., 10., 20., 20.), image: crate::ImageId(99), upright: 0 }, font_replaced: None, correction_font: None, view_rotation: 0, behind: false },
        PlacedMark { id: crate::MarkId(2), origin: Origin::New, mark: Mark::TextMarkup { kind: MarkupKind::Highlight, quads: vec![quad(rect(20., 60., 100., 20.))], color: Rgb(255, 255, 0) }, font_replaced: None, correction_font: None, view_rotation: 0, behind: false },
    ];
    let mut faces = FontFaces::default();
    let mut fonts = marks_draw::FontCache::new(&mut faces, &doc);
    let mut state = marks_draw::DrawState::default();
    marks_draw::add_page_marks(&mut doc, &mut page, &marks, &ImageMap::new(), &mut fonts, &mut state).unwrap();
    assert_eq!(state.failed, 1);
    drop(page);
    let pix = render_in_memory(&mut doc);
    let at = |x: usize, y: usize| pixmap_px(&pix, x, y);
    assert!(at(70, 70)[2] < 200, "highlight drawn: {:?}", at(70, 70));
    assert_eq!(at(20, 20), [255; 3]);
}

fn render_in_memory(doc: &mut PdfDocument) -> mupdf::Pixmap {
    let page = doc.load_pdf_page(0).unwrap();
    page.to_pixmap(&Matrix::new_scale(1., 1.), &Colorspace::device_rgb(), false, true).unwrap()
}

fn pixmap_px(pix: &mupdf::Pixmap, x: usize, y: usize) -> [u8; 3] {
    let n = pix.n() as usize;
    let i = (y * pix.width() as usize + x) * n;
    let s = pix.samples();
    [s[i], s[i + 1], s[i + 2]]
}

#[test]
fn note_on_rotated_page_reads_back_to_the_same_anchor() {
    for rotation in [0, 90, 180, 270] {
        let path = std::env::temp_dir().join(format!("pdf-note-roundtrip-{rotation}-{}.pdf", std::process::id()));
        let mut doc = PdfDocument::new();
        let mut page = doc.new_page((200., 150.)).unwrap();
        page.set_rotation(rotation).unwrap();
        let note = PlacedMark {
            id: crate::MarkId(1),
            origin: Origin::New,
            mark: Mark::Note { at: PointPt { x: 30., y: 40. }, text: "n".into(), created: String::new() },
            font_replaced: None,
            correction_font: None,
            view_rotation: 0,
            behind: false,
        };
        let mut faces = FontFaces::default();
        let mut fonts = marks_draw::FontCache::new(&mut faces, &doc);
        let mut state = marks_draw::DrawState::default();
        marks_draw::add_page_marks(&mut doc, &mut page, &[note], &ImageMap::new(), &mut fonts, &mut state).unwrap();
        assert_eq!(state.failed, 0);
        drop(page);
        doc.save(path.to_str().unwrap()).unwrap();
        let mut ws = crate::workspace::Workspace::open(path.clone(), None).unwrap();
        ws.marks(0).unwrap();
        let Mark::Note { at, .. } = &ws.mark_store.file[&(0, 0)][0].mark else { panic!() };
        assert!((at.x - 30.).abs() < 0.01 && (at.y - 40.).abs() < 0.01, "rotation {rotation}: {at:?}");
        drop(ws);
        let _ = std::fs::remove_file(path);
    }
}

/// Exif yön etiketli JPEG: ham bayt gömülür, dik duruş yerleşim matrisinden gelir (sol üst, sağ üst, sol alt, sağ alt).
#[test]
fn exif_oriented_jpeg_is_upright_on_screen_and_saved() {
    const YELLOW: [u8; 3] = [255, 255, 0];
    let jpeg = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/quadrants.jpg")).unwrap();
    let expected = [
        (1, [RED, GREEN, BLUE, YELLOW]),
        (2, [GREEN, RED, YELLOW, BLUE]),
        (3, [YELLOW, BLUE, GREEN, RED]),
        (4, [BLUE, YELLOW, RED, GREEN]),
        (5, [RED, BLUE, GREEN, YELLOW]),
        (6, [BLUE, RED, YELLOW, GREEN]),
        (7, [YELLOW, GREEN, BLUE, RED]),
        (8, [GREEN, YELLOW, RED, BLUE]),
    ];
    for (exif, want) in expected {
        let mut bytes = vec![];
        bytes.extend_from_slice(&jpeg[..2]);
        bytes.extend_from_slice(&[0xff, 0xe1, 0x00, 0x22, b'E', b'x', b'i', b'f', 0, 0, b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, exif, 0, 0, 0, 0, 0, 0]);
        bytes.extend_from_slice(&jpeg[2..]);
        let (_f, worker) = open_view("exif-upright", 0, 0);
        let (image, size) = worker.add_image(bytes.clone()).unwrap();
        let (w, h) = if exif >= 5 { (32., 64.) } else { (64., 32.) };
        assert_eq!((size.width * 2., size.height * 2.), (w, h), "exif {exif}: oriented size");
        worker.apply_mark(0, MarkOp::Add(Mark::Image { rect: rect(20., 30., w, h), image, upright: 0 })).unwrap();
        let page = worker.render(0, 1., u64::MAX).unwrap();
        let at = |fx: f32, fy: f32| px(&page, (20. + w * fx) as usize, (30. + h * fy) as usize);
        for (got, want) in [at(0.25, 0.25), at(0.75, 0.25), at(0.25, 0.75), at(0.75, 0.75)].into_iter().zip(want) {
            assert!(near(got, want), "exif {exif}: {got:?} vs {want:?}");
        }
    }
}
