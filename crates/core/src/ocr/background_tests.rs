//! Uydurma taranmış sayfalar; motor yok, okuma sonucu elle verilir.

use super::fake::FakeBackend;
use super::job_tests::{fixture, fixture_pages, SCAN, TEXT};
use super::{OcrLine, OcrPage, OcrWord};
use crate::export_text::TextExport;
use crate::produce::Hooks;
use crate::workspace::Workspace;
use crate::{
    DocWorker, DraftOp, Fill, FindQuery, FontName, Keep, Mark, MarkOp, MarkupKind, NumberFormat, PageInfo,
    PageNumbers, PageRef, QuadPt, RectPt, Rgb, SaveOptions, SaveTarget, Scope, Slot, TextStyle,
};
use mupdf::pdf::PdfDocument;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

// Uydurma, sağlaması geçerli numara: kalıp araması bulabilsin.
const TCKN: &str = "10000000146";
const SECRET: &str = "Gizlikelime";

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("yadatas-read-{}-{id}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn page(texts: &[&str], angle: Option<f32>) -> OcrPage {
    OcrPage {
        lines: vec![OcrLine {
            words: texts.iter().enumerate().map(|(i, text)| {
                let x = 20. + i as f32 * 90.;
                OcrWord { text: (*text).into(), rect: [x, 100., x + 80., 116.] }
            }).collect(),
        }],
        text_angle: angle,
    }
}

fn open(dir: &TestDir, stream: &str, count: usize) -> Workspace {
    Workspace::open(dir.file("scan.pdf", &fixture(stream, count)), None).unwrap()
}

fn read(ws: &mut Workspace, index: u32, words: &OcrPage) {
    let target = ws.read_target(index).unwrap().expect("taranmış sayfa");
    let image = ws.render_for_ocr(&target.target, 300).unwrap().image;
    ws.put_read_text(target, &image, words).unwrap();
}

fn text(ws: &Workspace, index: u32) -> String {
    ws.read_lines(index).iter().flat_map(|line| &line.chars).map(|ch| ch.c).collect()
}

fn highlight_add(quads: Vec<QuadPt>) -> MarkOp {
    MarkOp::Add(Mark::TextMarkup { kind: MarkupKind::Highlight, quads, color: Rgb(255, 230, 0) })
}

/// Aynı belge, biri okunmuş biri okunmamış.
fn pair(dir: &TestDir) -> (Workspace, Workspace) {
    let stream = format!("{SCAN}{TEXT}");
    let plain = Workspace::open(dir.file("a.pdf", &fixture(&stream, 2)), None).unwrap();
    let mut known = Workspace::open(dir.file("b.pdf", &fixture(&stream, 2)), None).unwrap();
    read(&mut known, 0, &page(&[SECRET, TCKN], None));
    read(&mut known, 1, &page(&[SECRET], None));
    assert!(text(&known, 0).contains(SECRET));
    (plain, known)
}

fn pixels(ws: &Workspace) -> Vec<u8> {
    let (list, ctm, _) = ws.display_list(ws.list[0], 1.0, false).unwrap();
    list.to_pixmap(&ctm, &mupdf::Colorspace::device_rgb(), false).unwrap().samples().to_vec()
}

#[test]
fn leak_workspace_text_search_and_scan_detection_ignore_read_text() {
    let dir = TestDir::new();
    let (plain, known) = pair(&dir);
    for index in 0..2 {
        assert_eq!(known.page_text(index).unwrap(), plain.page_text(index).unwrap());
        assert_eq!(known.edit_lines(index).unwrap().lines.len(), plain.edit_lines(index).unwrap().lines.len());
        let (a, b) = (known.ocr_target(index).unwrap().unwrap(), plain.ocr_target(index).unwrap().unwrap());
        assert_eq!((a.keep_out, a.regions), (b.keep_out, b.regions));
    }
    for needle in [SECRET, TCKN, "imza"] {
        assert_eq!(known.search(needle, 0, 2, 50).unwrap(), plain.search(needle, 0, 2, 50).unwrap());
    }
    assert!(known.search(SECRET, 0, 2, 50).unwrap().is_empty());
    assert_eq!(pixels(&known), pixels(&plain));
}

#[test]
fn leak_redaction_search_and_erase_ignore_read_text() {
    let dir = TestDir::new();
    let (mut plain, mut known) = pair(&dir);
    for query in [FindQuery::Text(SECRET.into()), FindQuery::Tckn] {
        let (a, b) = (known.find(query.clone(), 50).unwrap(), plain.find(query, 50).unwrap());
        assert!(a.hits.is_empty() && b.hits.is_empty());
        assert_eq!((a.no_text_pages, a.failed_pages), (b.no_text_pages, b.failed_pages));
    }
    // Okunan sözcüğün yerini de kapsayan alan silinir.
    for ws in [&mut known, &mut plain] {
        ws.apply_draft(DraftOp::Add(vec![(0, RectPt { x: 0., y: 0., w: 200., h: 150. }, Fill::Black)])).unwrap();
        ws.erase().unwrap();
    }
    assert_eq!(known.page_text(0).unwrap(), plain.page_text(0).unwrap());
    assert_eq!(known.applied[0].removed, plain.applied[0].removed);
    assert_eq!(pixels(&known), pixels(&plain));
    // Silinen sayfa yeni içeriktir: eski okunan metin görünmez.
    assert!(known.read_lines(0).is_empty());
}

/// Zip girdilerindeki yazım saati iki koşu arasında değişebilir.
fn without_zip_times(mut zip: Vec<u8>) -> Vec<u8> {
    for i in 0..zip.len().saturating_sub(16) {
        let at = match &zip[i..i + 4] {
            b"PK\x03\x04" => i + 10,
            b"PK\x01\x02" => i + 12,
            _ => continue,
        };
        zip[at..at + 4].fill(0);
    }
    zip
}

#[test]
fn leak_exports_save_print_and_recovery_ignore_read_text() {
    let dir = TestDir::new();
    let (mut plain, mut known) = pair(&dir);
    let cancel = AtomicBool::new(false);
    let mut out = Vec::new();
    for (name, ws) in [("plain", &mut plain), ("known", &mut known)] {
        let folder = dir.0.join(name);
        std::fs::create_dir(&folder).unwrap();
        ws.export_text(TextExport::Txt, &folder.join("o.txt"), &cancel).unwrap();
        ws.export_text(TextExport::Docx, &folder.join("o.docx"), &cancel).unwrap();
        let docx = without_zip_times(std::fs::read(folder.join("o.docx")).unwrap());
        let md = format!("{:?}", ws.export_markdown(&folder, &cancel).unwrap().pages);
        let print = pixels(ws);
        ws.write_recovery(&folder.join("r.pdf")).unwrap();
        ws.save(SaveTarget::As(folder.join("s.pdf")), u64::MAX, &Hooks::default(), false, SaveOptions::default()).unwrap();
        let saved: Vec<_> = ["r.pdf", "s.pdf"].into_iter().map(|file| {
            let doc = Workspace::open(folder.join(file), None).unwrap();
            assert!(doc.search(SECRET, 0, 2, 50).unwrap().is_empty());
            (doc.page_text(0).unwrap(), doc.page_text(1).unwrap(), pixels(&doc))
        }).collect();
        out.push((std::fs::read(folder.join("o.txt")).unwrap(), docx, md, print, saved));
    }
    assert!(out[0] == out[1]);
}

#[test]
fn leak_select_highlight_save_writes_boxes_only() {
    let dir = TestDir::new();
    let mut ws = open(&dir, SCAN, 1);
    read(&mut ws, 0, &page(&[SECRET], None));
    let quads: Vec<_> = ws.read_lines(0)[0].chars.iter().map(|ch| ch.quad).collect();
    ws.apply_mark(0, highlight_add(quads)).unwrap();
    let out = dir.0.join("out.pdf");
    ws.save(SaveTarget::As(out.clone()), u64::MAX, &Hooks::default(), false, SaveOptions::default()).unwrap();
    let mut saved = Workspace::open(out.clone(), None).unwrap();
    assert!(matches!(&saved.marks(0).unwrap().marks[0].mark, Mark::TextMarkup { quads, .. } if !quads.is_empty()));
    assert!(saved.page_text(0).unwrap().is_empty());
    assert!(saved.search(SECRET, 0, 1, 10).unwrap().is_empty());
    // Sıkıştırılmış akışlar da açılıp bakılır.
    let doc = PdfDocument::open(out.to_str().unwrap()).unwrap();
    for number in 1..doc.count_objects().unwrap() {
        let Ok(object) = doc.new_indirect(number as i32, 0) else { continue };
        let mut bytes = format!("{object}").into_bytes();
        if object.is_stream().unwrap_or(false) {
            bytes.extend(object.read_stream().unwrap());
        }
        assert!(!bytes.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()));
    }
}

#[test]
fn requests_add_read_text_only_with_include_ocr() {
    let dir = TestDir::new();
    let path = dir.file("scan.pdf", &fixture(&format!("{SCAN}{TEXT}"), 2));
    let worker = DocWorker::spawn(path, None).unwrap();
    for index in [1, 0] {
        let target = worker.scan_list(index, 300).unwrap().unwrap().0;
        // Okuyucunun yapacağı: çizim ve yerleştirme aynı boyutla.
        let image = Workspace::open(worker.path(), None).unwrap().render_for_ocr(&target.target, 300).unwrap().image;
        worker.put_read_text(target, image, page(&["İğne", "imza"], None)).unwrap();
    }
    let plain = worker.page_text(0).unwrap();
    let with = worker.page_text_with(0, true).unwrap();
    assert_eq!(with[..plain.len()], plain[..]);
    let added: String = with[plain.len()..].iter().flat_map(|l| &l.chars).map(|c| c.c).collect();
    assert_eq!(added, "İğne imza");

    assert!(worker.search("iğne", 0, 2, 10).unwrap().is_empty());
    let hits = worker.search_with("iğne", 0, 2, 10, true).unwrap();
    assert_eq!(hits.iter().map(|h| h.page).collect::<Vec<_>>(), [0, 1]);
    // Arama kutusu seçim kutularının birleşimidir.
    let quads: Vec<_> = with[plain.len()].chars[..4].iter().map(|c| c.quad).collect();
    let hit = hits[0].rects[0];
    assert!((hit.x - quads[0].ul.x).abs() < 0.01 && (hit.x + hit.w - quads[3].ur.x).abs() < 0.01);
    assert!((hit.y - quads[0].ul.y).abs() < 0.01 && (hit.y + hit.h - quads[0].ll.y).abs() < 0.01);
    // Sayfa içinde önce gerçek metin; sınır ikisine ortaktır.
    let both = worker.search_with("imza", 0, 2, 10, true).unwrap();
    assert_eq!(both.iter().map(|h| h.page).collect::<Vec<_>>(), [0, 0, 1, 1]);
    assert_eq!(both[0], worker.search("imza", 0, 1, 1).unwrap()[0]);
    assert_eq!(worker.search_with("imza", 0, 2, 3, true).unwrap().len(), 3);
}

#[test]
fn reload_empties_store_and_drops_a_late_result() {
    let dir = TestDir::new();
    let mut ws = open(&dir, SCAN, 1);
    read(&mut ws, 0, &page(&[SECRET], None));
    let late = ws.read_target(0).unwrap().unwrap();
    let image = ws.render_for_ocr(&late.target, 300).unwrap().image;
    ws.reload().unwrap();
    assert!(ws.read_text.is_empty());
    ws.put_read_text(late, &image, &page(&[SECRET], None)).unwrap();
    assert!(ws.read_text.is_empty());
}

/// 0. sayfa "bir", 1. sayfa "iki".
fn two_read_pages(dir: &TestDir) -> Workspace {
    let mut ws = open(dir, SCAN, 2);
    read(&mut ws, 0, &page(&["bir"], None));
    read(&mut ws, 1, &page(&["iki"], None));
    ws
}

fn save(ws: &mut Workspace, target: SaveTarget, limit: u64) {
    ws.save(target, limit, &Hooks::default(), false, SaveOptions::default()).unwrap();
}

#[test]
fn text_follows_its_page_through_move_rotate_delete_undo_and_redo() {
    let dir = TestDir::new();
    let mut ws = two_read_pages(&dir);
    let [a, b] = [ws.list[0], ws.list[1]];
    ws.apply(vec![b, a]).unwrap();
    assert_eq!((text(&ws, 0), text(&ws, 1)), ("iki".into(), "bir".into()));
    ws.apply(vec![PageRef { rotation: 90, ..b }, a]).unwrap();
    assert_eq!(text(&ws, 0), "");
    ws.undo().unwrap();
    assert_eq!(text(&ws, 0), "iki");
    ws.redo().unwrap();
    assert_eq!(text(&ws, 0), "");
    ws.apply(vec![a]).unwrap();
    assert_eq!(text(&ws, 0), "bir");
    ws.undo().unwrap();
    ws.undo().unwrap();
    assert_eq!((text(&ws, 0), text(&ws, 1)), ("iki".into(), "bir".into()));
}

#[test]
fn overwrite_after_delete_never_shows_the_old_page_text() {
    for limit in [0, u64::MAX] {
        let dir = TestDir::new();
        let mut ws = two_read_pages(&dir);
        ws.apply(vec![ws.list[1]]).unwrap();
        save(&mut ws, SaveTarget::Overwrite, limit);
        assert_eq!(text(&ws, 0), "iki", "limit {limit}");
        if ws.undo().is_some() {
            assert_eq!((text(&ws, 0), text(&ws, 1)), ("bir".into(), "iki".into()));
        }
    }
}

#[test]
fn plain_save_keeps_the_text_without_reading_again() {
    for limit in [0, u64::MAX] {
        let dir = TestDir::new();
        let mut ws = two_read_pages(&dir);
        // Görünüm dönüşü kayıtta sayfaya işlenir; kutular yerinde kalır.
        ws.apply(vec![PageRef { rotation: 90, ..ws.list[0] }, ws.list[1]]).unwrap();
        read(&mut ws, 0, &page(&["yan"], None));
        let before = (ws.read_lines(0), ws.read_lines(1));
        save(&mut ws, SaveTarget::Overwrite, limit);
        assert_eq!((ws.read_lines(0), ws.read_lines(1)), before, "overwrite {limit}");
        save(&mut ws, SaveTarget::Overwrite, limit);
        assert_eq!((ws.read_lines(0), ws.read_lines(1)), before, "second {limit}");
        save(&mut ws, SaveTarget::As(dir.0.join("copy.pdf")), limit);
        assert_eq!((ws.read_lines(0), ws.read_lines(1)), before, "save as {limit}");
        // Geri almanın istemediği kaynakların metni bellekte kalmaz.
        let used: Vec<u64> = ws.list.iter().chain(ws.history.pages()).map(|r| ws.sources[r.source as usize].uid).collect();
        assert!(ws.read_text.keys().all(|key| used.contains(&key.0)), "eski metin {limit}");
    }
}

#[test]
fn save_does_not_carry_stamped_or_redacted_pages() {
    let dir = TestDir::new();
    let mut ws = two_read_pages(&dir);
    ws.set_page_info(PageInfo {
        numbers: Some(PageNumbers {
            format: NumberFormat::Plain,
            slot: Slot::BottomCenter,
            start: 1,
            style: TextStyle { font: FontName::Arial, size_pt: 10., color: [0; 3] },
            scope: Scope::All,
            keep: Keep::Removable,
        }),
        ..PageInfo::default()
    }).unwrap();
    save(&mut ws, SaveTarget::Overwrite, u64::MAX);
    assert_eq!((text(&ws, 0), text(&ws, 1)), (String::new(), String::new()));

    let dir = TestDir::new();
    let mut ws = two_read_pages(&dir);
    ws.apply_draft(DraftOp::Add(vec![(0, RectPt { x: 0., y: 0., w: 50., h: 50. }, Fill::Black)])).unwrap();
    ws.erase().unwrap();
    // Silinmiş kopyadan okunan metin de kayıttan sonra yeniden okunur.
    read(&mut ws, 0, &page(&["kalan"], None));
    read(&mut ws, 1, &page(&["diger"], None));
    save(&mut ws, SaveTarget::As(dir.0.join("out.pdf")), u64::MAX);
    assert_eq!((text(&ws, 0), text(&ws, 1)), (String::new(), "diger".into()));
}

#[test]
fn permanent_ocr_replaces_the_read_text() {
    let dir = TestDir::new();
    let path = dir.file("scan.pdf", &fixture(SCAN, 1));
    let worker = DocWorker::spawn(path.clone(), None).unwrap();
    let target = worker.scan_list(0, 300).unwrap().unwrap().0;
    let image = Workspace::open(path, None).unwrap().render_for_ocr(&target.target, 300).unwrap().image;
    worker.put_read_text(target, image, page(&["okunan"], None)).unwrap();
    let backend = FakeBackend { page: page(&["kalici"], None), max_dimension: 300 };
    worker.run_ocr(&backend, Arc::default(), |_| {}).unwrap();
    assert_eq!(worker.page_text_with(0, true).unwrap(), worker.page_text(0).unwrap());
    assert!(worker.search_with("okunan", 0, 1, 10, true).unwrap().is_empty());
    assert!(worker.scan_list(0, 300).unwrap().is_none());
}

#[test]
fn read_boxes_match_the_permanent_layer_on_skewed_and_rotated_pages() {
    for (angle, rotation) in [(2., 0), (5., 0), (-5., 90), (2., 270)] {
        let dir = TestDir::new();
        let mut ws = open(&dir, SCAN, 1);
        ws.apply(vec![PageRef { rotation, ..ws.list[0] }]).unwrap();
        let words = page(&["Birinci", "ikinci"], Some(angle));
        read(&mut ws, 0, &words);
        let stored = ws.read_lines(0);
        let path = dir.0.join("scan.pdf");
        let worker = DocWorker::spawn(path, None).unwrap();
        worker.apply(vec![PageRef { rotation, ..ws.list[0] }]).unwrap();
        worker.run_ocr(&FakeBackend { page: words, max_dimension: 300 }, Arc::default(), |_| {}).unwrap();
        let written = worker.page_text(0).unwrap();
        for word in ["Birinci", "ikinci"] {
            let (a, b) = (word_box(&stored, word), word_box(&written, word));
            assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1.), "{angle}° {rotation}: {word} {a:?} {b:?}");
        }
    }
}

fn word_box(lines: &[crate::text::TextLine], word: &str) -> [f32; 4] {
    let chars: Vec<_> = lines.iter().flat_map(|line| &line.chars).collect();
    let start = (0..chars.len()).find(|&i| chars[i..].iter().map(|c| c.c).collect::<String>().starts_with(word)).unwrap();
    chars[start..start + word.chars().count()].iter()
        .flat_map(|c| [c.quad.ul, c.quad.ur, c.quad.ll, c.quad.lr])
        .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)])
}

#[test]
fn copy_order_keeps_the_first_column_before_the_second() {
    let dir = TestDir::new();
    let worker = DocWorker::spawn(dir.file("scan.pdf", &fixture(SCAN, 1)), None).unwrap();
    let line = |text: &str, x: f32, y: f32| OcrLine { words: vec![OcrWord { text: text.into(), rect: [x, y, x + 60., y + 16.] }] };
    let words = OcrPage {
        lines: vec![line("sol1", 20., 100.), line("sol2", 20., 140.), line("sag1", 120., 100.), line("sag2", 120., 140.)],
        text_angle: None,
    };
    let target = worker.scan_list(0, 300).unwrap().unwrap().0;
    let image = Workspace::open(worker.path(), None).unwrap().render_for_ocr(&target.target, 300).unwrap().image;
    worker.put_read_text(target, image, words).unwrap();
    let lines: Vec<String> = worker.page_text_with(0, true).unwrap().iter().map(|l| l.chars.iter().map(|c| c.c).collect()).collect();
    assert_eq!(lines, ["sol1", "sol2", "sag1", "sag2"]);
}

#[test]
fn reader_raster_equals_the_permanent_render() {
    let dir = TestDir::new();
    let mut ws = open(&dir, &format!("{SCAN}{TEXT}"), 1);
    for rotation in [0, 90, 270] {
        ws.apply(vec![PageRef { rotation, ..ws.list[0] }]).unwrap();
        let target = ws.read_target(0).unwrap().unwrap();
        let direct = ws.render_for_ocr(&target.target, 900).unwrap();
        let listed = ws.ocr_list(&target.target, 900).unwrap().rasterise().unwrap();
        assert_eq!((direct.image.width, direct.image.height), (listed.image.width, listed.image.height));
        assert!(direct.pixels == listed.pixels, "{rotation}: piksel farkı");
    }
}

#[test]
fn released_sources_lose_their_read_text() {
    let dir = TestDir::new();
    let mut ws = two_read_pages(&dir);
    ws.apply(vec![ws.list[0]]).unwrap();
    ws.release_unreferenced();
    // Geri alınabilen sayfanın metni durur.
    assert_eq!(ws.read_text.len(), 2);
    ws.history.clear();
    ws.release_unreferenced();
    assert_eq!(ws.read_text.len(), 2, "kaynak hâlâ listede");
    ws.list.clear();
    ws.release_unreferenced();
    assert!(ws.read_text.is_empty());
}

#[test]
fn carried_boxes_match_a_fresh_placement_on_rotated_and_cropped_pages() {
    let dir = TestDir::new();
    let doc = PdfDocument::from_bytes(&fixture(SCAN, 1)).unwrap();
    let mut object = doc.load_pdf_page(0).unwrap().object();
    object.dict_put("Rotate", mupdf::pdf::PdfObject::new_int(90).unwrap()).unwrap();
    let mut crop = doc.new_array().unwrap();
    for edge in [10, 20, 190, 280] {
        crop.array_push(mupdf::pdf::PdfObject::new_int(edge).unwrap()).unwrap();
    }
    object.dict_put("CropBox", crop).unwrap();
    let mut bytes = Vec::new();
    doc.write_to(&mut bytes).unwrap();
    let mut ws = Workspace::open(dir.file("rotated.pdf", &bytes), None).unwrap();
    ws.apply(vec![PageRef { rotation: 90, ..ws.list[0] }]).unwrap();
    let words = page(&["Birinci", "ikinci"], None);
    read(&mut ws, 0, &words);
    save(&mut ws, SaveTarget::Overwrite, u64::MAX);
    let carried = ws.read_lines(0);
    ws.read_text.clear();
    read(&mut ws, 0, &words);
    for word in ["Birinci", "ikinci"] {
        let (a, b) = (word_box(&carried, word), word_box(&ws.read_lines(0), word));
        assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01), "{word}: {a:?} {b:?}");
    }
}

#[test]
fn a_page_with_a_baked_mark_is_read_again_after_saving() {
    for target in [None, Some("copy.pdf")] {
        let dir = TestDir::new();
        let mut ws = two_read_pages(&dir);
        let png = mupdf::Pixmap::new_with_w_h(&mupdf::Colorspace::device_rgb(), 4, 4, false).map(|mut pixmap| {
            pixmap.clear_with(0).unwrap();
            let mut bytes = Vec::new();
            pixmap.write_to(&mut bytes, mupdf::ImageFormat::PNG).unwrap();
            bytes
        }).unwrap();
        let (image, _) = ws.add_image(png).unwrap();
        ws.apply_mark(0, MarkOp::Add(Mark::Image { rect: RectPt { x: 60., y: 10., w: 40., h: 20. }, image, upright: 0 })).unwrap();
        let target = target.map_or(SaveTarget::Overwrite, |name| SaveTarget::As(dir.0.join(name)));
        save(&mut ws, target, u64::MAX);
        assert!(ws.read_lines(0).is_empty());
        assert!(ws.read_target(0).unwrap().is_some());
        assert_eq!(text(&ws, 1), "iki");
    }
}

#[test]
fn a_late_result_for_a_released_source_is_dropped() {
    let dir = TestDir::new();
    let mut ws = open(&dir, SCAN, 1);
    let late = ws.read_target(0).unwrap().unwrap();
    let image = ws.render_for_ocr(&late.target, 300).unwrap().image;
    ws.sources[0].sizes.clear();
    ws.put_read_text(late, &image, &page(&[SECRET], None)).unwrap();
    assert!(ws.read_text.is_empty());
}

#[test]
fn a_filtered_word_does_not_glue_its_neighbours() {
    let dir = TestDir::new();
    // Ortadaki sözcüğün yerinde gerçek metin var: katman onu eler.
    let mut ws = open(&dir, &format!("{SCAN}BT /F 12 Tf 85 188 Td (bar) Tj ET\n"), 1);
    let word = |text: &str, x: f32| OcrWord { text: text.into(), rect: [x, 100., x + 40., 116.] };
    let line = OcrLine { words: vec![word("foo", 10.), OcrWord { text: "bar".into(), rect: [84., 101., 104., 115.] }, word("baz", 150.)] };
    read(&mut ws, 0, &OcrPage { lines: vec![line], text_angle: None });
    assert_eq!(text(&ws, 0), "foo baz");
    assert!(ws.search_with_read_text("foobaz", 0, 1, 10).unwrap().is_empty());
    let hit = ws.search_with_read_text("baz", 0, 1, 10).unwrap()[0].rects[0];
    let chars = &ws.read_lines(0)[0].chars;
    assert!((hit.x - chars[4].quad.ul.x).abs() < 0.01 && (hit.x + hit.w - chars[6].quad.ur.x).abs() < 0.01);
}

/// Üç okunmuş sayfa; 0. sayfanın üst yarısı Kalıcı sil ile silinir.
fn erase_first(ws: &mut Workspace) {
    ws.apply_draft(DraftOp::Add(vec![(0, RectPt { x: 0., y: 0., w: 200., h: 150. }, Fill::Black)])).unwrap();
    ws.erase().unwrap();
}

#[test]
fn erase_keeps_the_text_of_untouched_pages_and_undo_restores_the_rest() {
    let dir = TestDir::new();
    let mut ws = open(&dir, SCAN, 3);
    for (index, word) in ["bir", "iki", "üç"].into_iter().enumerate() {
        read(&mut ws, index as u32, &page(&[word], None));
    }
    let texts = |ws: &Workspace| [text(ws, 0), text(ws, 1), text(ws, 2)];
    erase_first(&mut ws);
    assert_eq!(texts(&ws), ["", "iki", "üç"]);
    ws.undo().unwrap();
    assert_eq!(texts(&ws), ["bir", "iki", "üç"]);
    ws.redo().unwrap();
    assert_eq!(texts(&ws), ["", "iki", "üç"]);
    save(&mut ws, SaveTarget::Overwrite, u64::MAX);
    assert_eq!(texts(&ws), ["", "iki", "üç"]);
}

/// İki sayfa aynı görsel nesnesini boyar.
fn shared_image() -> Vec<u8> {
    let mut doc = PdfDocument::new();
    let pixels = mupdf::Pixmap::new_with_w_h(&mupdf::Colorspace::device_gray(), 40, 60, false).map(|mut p| {
        p.clear_with(128).unwrap();
        p
    }).unwrap();
    let image = doc.add_image(&mupdf::Image::from_pixmap(&pixels).unwrap()).unwrap();
    let mut images = doc.new_dict().unwrap();
    images.dict_put("I", image).unwrap();
    let mut resources = doc.new_dict().unwrap();
    resources.dict_put("XObject", images).unwrap();
    let resources = doc.add_object(&resources).unwrap();
    let content = doc.add_stream(&mupdf::Buffer::from_bytes(b"q 200 0 0 300 0 0 cm /I Do Q").unwrap(), None, false).unwrap();
    for _ in 0..2 {
        let mut page = doc.new_page((200., 300.)).unwrap().object();
        page.dict_put("Resources", resources.clone()).unwrap();
        page.dict_put("Contents", content.clone()).unwrap();
    }
    let mut bytes = Vec::new();
    doc.write_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn erase_leaves_a_page_sharing_the_image_and_content_as_it_was() {
    let dir = TestDir::new();
    let mut ws = Workspace::open(dir.file("shared.pdf", &shared_image()), None).unwrap();
    read(&mut ws, 0, &page(&["bir"], None));
    read(&mut ws, 1, &page(&["iki"], None));
    let raster = |ws: &Workspace, index| ws.render_for_ocr(&ws.ocr_target(index).unwrap().unwrap(), 300).unwrap().pixels;
    let (first, second) = (raster(&ws, 0), raster(&ws, 1));
    erase_first(&mut ws);
    assert!(raster(&ws, 0) != first);
    assert!(raster(&ws, 1) == second);
    assert_eq!((text(&ws, 0), text(&ws, 1)), (String::new(), "iki".into()));
}

#[test]
fn a_text_edit_keeps_the_text_of_the_other_pages() {
    let dir = TestDir::new();
    let typed = format!("{SCAN}{TEXT}");
    let mut ws = Workspace::open(dir.file("edit.pdf", &fixture_pages(&[&typed, SCAN])), None).unwrap();
    read(&mut ws, 0, &page(&["bir"], None));
    read(&mut ws, 1, &page(&["iki"], None));
    let line = ws.edit_lines(0).unwrap().lines.remove(0);
    ws.edit_line(0, crate::LineEdit {
        line: line.rect, text: "Yeni".into(), font: line.nearest, original: line.original,
        size: line.size, bold: line.bold, italic: line.italic, color: line.color,
    }).unwrap();
    assert_eq!((text(&ws, 0), text(&ws, 1)), (String::new(), "iki".into()));
}

#[test]
fn permanent_ocr_carries_nothing_to_its_copy() {
    let dir = TestDir::new();
    let worker = DocWorker::spawn(dir.file("scan.pdf", &fixture(SCAN, 2)), None).unwrap();
    let target = worker.scan_list(1, 300).unwrap().unwrap().0;
    let image = Workspace::open(worker.path(), None).unwrap().render_for_ocr(&target.target, 300).unwrap().image;
    worker.put_read_text(target, image, page(&["okunan"], None)).unwrap();
    let backend = FakeBackend { page: page(&["kalici"], None), max_dimension: 300 };
    worker.run_ocr(&backend, Arc::default(), |_| {}).unwrap();
    assert!(worker.read_pages().unwrap().iter().all(|(_, read, _)| !read));
}

#[test]
fn a_page_without_a_scan_is_marked_read_under_its_own_key() {
    let dir = TestDir::new();
    let mut ws = Workspace::open(dir.file("mixed.pdf", &fixture_pages(&[TEXT, SCAN])), None).unwrap();
    let before = (ws.page_text(0).unwrap(), ws.search_with_read_text("imza", 0, 2, 10).unwrap());
    assert!(ws.scan_for_read(0).unwrap().is_none());
    assert!(ws.scan_for_read(1).unwrap().is_some());
    assert_eq!(ws.read_pages().iter().map(|p| p.1).collect::<Vec<_>>(), [true, false]);
    assert!(ws.read_lines(0).is_empty());
    assert_eq!((ws.page_text(0).unwrap(), ws.search_with_read_text("imza", 0, 2, 10).unwrap()), before);
    // Taşınma ve bırakma okunan metinle aynı kurallarladır.
    save(&mut ws, SaveTarget::Overwrite, u64::MAX);
    assert!(ws.read_pages()[0].1);
    ws.apply(vec![ws.list[1]]).unwrap();
    ws.history.clear();
    ws.release_unreferenced();
    ws.list.clear();
    ws.release_unreferenced();
    assert!(ws.read_text.is_empty());
}
