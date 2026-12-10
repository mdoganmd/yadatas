use super::detect::{classify_page, scan_like, PageScan};
use super::fake::FakeBackend;
use super::{OcrBackend, OcrLangs, OcrLine, OcrPage, OcrWord};
use crate::Document;
use crate::{CoreError, DocWorker, SaveTarget};
use mupdf::pdf::PdfDocument;
use mupdf::Buffer;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc,
};

pub(crate) fn fixture(stream: &str, count: usize) -> Vec<u8> {
    let mut doc = PdfDocument::new();
    for _ in 0..count {
        let page = doc.new_page((200., 300.)).unwrap();
        let mut page = page.object();
        let mut resources = doc.new_dict().unwrap();
        let mut fonts = doc.new_dict().unwrap();
        let font = doc
            .add_simple_font(
                &mupdf::Font::new("Helvetica").unwrap(),
                mupdf::SimpleFontEncoding::Latin,
            )
            .unwrap();
        fonts.dict_put("F", font).unwrap();
        resources.dict_put("Font", fonts).unwrap();
        page.dict_put("Resources", resources).unwrap();
        let data = doc
            .add_stream(&Buffer::from_bytes(stream.as_bytes()).unwrap(), None, false)
            .unwrap();
        page.dict_put("Contents", data).unwrap();
    }
    let mut bytes = Vec::new();
    doc.write_to(&mut bytes).unwrap();
    bytes
}

pub(crate) const SCAN: &str = "q 200 0 0 300 0 0 cm BI /W 1 /H 1 /BPC 8 /CS /G /F /AHx ID FF>\nEI Q\n";
const MASK: &str = "q 200 0 0 300 0 0 cm BI /W 1 /H 1 /BPC 1 /IM true /F /AHx ID 00>\nEI Q\n";
pub(crate) const TEXT: &str = "BT /F 12 Tf 20 20 Td (Elektronik imza) Tj ET\n";

fn classify(stream: &str) -> PageScan {
    classify_page(&Document::open_bytes(&fixture(stream, 1), None).unwrap(), 0).unwrap()
}

#[test]
fn scan_like_counts_only_visible_words_not_mode_3_ocr_words() {
    // C1: tam sayfa görsel + 50 görünmez (kip 3) sözcük, 0 görünür sözcük: AlreadyOcr ve tarama gibi.
    let hidden = format!("BT /F 8 Tf 20 280 Td 10 TL {} ET
", "(a a a a a a a a a a) Tj T* ".repeat(5));
    let hidden = hidden.replace("Tf", "Tf 3 Tr");
    let doc = Document::open_bytes(&fixture(&format!("{SCAN}{hidden}"), 1), None).unwrap();
    assert_eq!(classify_page(&doc, 0).unwrap(), PageScan::AlreadyOcr);
    assert!(scan_like(&doc, 0).unwrap());
    // Aynı sayfada 41 görünür sözcük: tarama gibi değil.
    let visible = format!("BT /F 8 Tf 20 280 Td 10 TL {}(a) Tj ET
", "(a a a a a a a a a a) Tj T* ".repeat(4));
    let doc = Document::open_bytes(&fixture(&format!("{SCAN}{visible}{hidden}"), 1), None).unwrap();
    assert!(!scan_like(&doc, 0).unwrap());
    // Tam 40 görünür sözcük: sınırda, hâlâ tarama gibi.
    let forty = format!("BT /F 8 Tf 20 280 Td 10 TL {} ET
", "(a a a a a a a a a a) Tj T* ".repeat(4));
    let doc = Document::open_bytes(&fixture(&format!("{SCAN}{forty}{hidden}"), 1), None).unwrap();
    assert!(scan_like(&doc, 0).unwrap());
}

#[test]
fn scan_like_counts_a_rotated_visible_line_by_words_not_glyphs() {
    // I1: Tm ile döndürülmüş ~60 karakterlik görünür satır 8 sözcüktür; her harf sözcük sayılmamalı.
    let hidden = format!("BT /F 8 Tf 3 Tr 20 280 Td 10 TL {} ET
", "(a a a a a a a a a a) Tj T* ".repeat(5));
    let rotated = "BT /F 8 Tf 0 1 -1 0 150 20 Tm (aaaaaaa aaaaaaa aaaaaaa aaaaaaa aaaaaaa aaaaaaa aaaaaaa aaaaaaa) Tj ET
";
    let doc = Document::open_bytes(&fixture(&format!("{SCAN}{rotated}{hidden}"), 1), None).unwrap();
    assert!(scan_like(&doc, 0).unwrap());
}

#[test]
fn classify_blank_scan_as_scanned() {
    assert_eq!(classify(SCAN), PageScan::Scanned { keep_out: vec![] });
}

#[test]
fn classify_text_page_as_text() {
    assert_eq!(classify(TEXT), PageScan::Text);
}

#[test]
fn classify_full_page_scan_with_overlaid_footer() {
    let PageScan::Scanned { keep_out } = classify(&format!("{SCAN}{TEXT}")) else {
        panic!("e-imza tarama sayfasını engellememeli");
    };
    assert_eq!(keep_out.len(), 2);
    assert!(keep_out.iter().all(|r| r.y > 250.));
}

#[test]
fn classify_stencil_mask_scan_as_scanned() {
    assert!(matches!(classify(MASK), PageScan::Scanned { .. }));
}

#[test]
fn classify_scan_uses_coverage_and_visible_word_limits() {
    let scan = SCAN.replace("200 0 0 300", "120 0 0 300");
    let under = scan.replace("120 0 0 300", "119 0 0 300");
    assert_eq!(classify(&under), PageScan::Text);
    let block = format!(
        "BT /F 8 Tf 20 260 Td 12 TL {}",
        "(a a a a a a a a a a) Tj T* ".repeat(4)
    );
    assert!(
        matches!(classify(&format!("{scan}{block} ET")), PageScan::Scanned { keep_out } if keep_out.len() == 40)
    );
    assert_eq!(
        classify(&format!("{scan}{block} (a) Tj ET")),
        PageScan::Text
    );
}

#[test]
fn classify_ocr_layer_page_as_already_ocr() {
    let invisible = "BT /F 12 Tf 3 Tr 20 20 Td (Tek) Tj ET";
    for prefix in ["", SCAN] {
        assert_eq!(
            classify(&format!("{prefix}{invisible}")),
            PageScan::AlreadyOcr
        );
    }
    for bytes in [
        include_bytes!("../../../../tests/fixtures/redact_scan_ocr.pdf").as_slice(),
        include_bytes!("../../../../tests/fixtures/edit_ocr.pdf").as_slice(),
    ] {
        assert_eq!(
            classify_page(&Document::open_bytes(bytes, None).unwrap(), 0).unwrap(),
            PageScan::AlreadyOcr
        );
    }
}

/// 100k görsel çizimi: MuPDF'in yorumlaması (derleme türüne ve yüke göre) saniyeler sürer; süre sınırı 30 sn.
fn assert_fast(size: f32, step: f32, want_scanned: bool) {
    let draws: String = (0..100_000)
        .map(|i| format!("q {size} 0 0 {size} {} {} cm BI /W 1 /H 1 /BPC 8 /CS /G /F /AHx ID FF>\nEI Q\n", (i % 100) as f32 * step + i as f32 * 1e-4, (i / 100 % 100) as f32 * step))
        .collect();
    let doc = Document::open_bytes(&fixture(&draws, 1), None).unwrap();
    let started = std::time::Instant::now();
    let scan = classify_page(&doc, 0).unwrap();
    eprintln!("classify_page, 100k çizim: {:?}", started.elapsed());
    assert!(started.elapsed() < std::time::Duration::from_secs(30), "{:?}", started.elapsed());
    assert_eq!(matches!(scan, PageScan::Scanned { .. }), want_scanned);
}

#[test]
fn classify_page_with_100k_tiny_image_draws_stays_fast() {
    // Alanların toplamı eşiğin altında: birleşim hesabına hiç girilmez.
    assert_fast(0.1, 1.9, false);
}

#[test]
fn classify_many_overlapping_images_that_cover_the_page_is_scanned() {
    // Kaba ızgara yolu (256'dan çok görsel): iki yarım sayfa üst üste yüzlerce kez.
    let half = |y: u32| format!("q 200 0 0 150 0 {y} cm BI /W 1 /H 1 /BPC 8 /CS /G /F /AHx ID FF>\nEI Q\n");
    let draws = format!("{}{}", half(0).repeat(150), half(150).repeat(150));
    assert!(matches!(classify(&draws), PageScan::Scanned { .. }));
}

#[test]
fn classify_stacked_half_page_draws_that_do_not_cover_the_page_stay_text() {
    // Izgara yolu (256'dan çok çizim): alan toplamı eşiği geçer ama birleşim %50.
    let half = "q 200 0 0 150 0 0 cm BI /W 1 /H 1 /BPC 8 /CS /G /F /AHx ID FF>
EI Q
";
    assert_eq!(classify(&half.repeat(300)), PageScan::Text);
}

#[test]
fn classify_page_exactly_at_the_image_draw_cap_still_decides() {
    // 65 536 çizim sınırın içinde: sayfayı kaplıyorsa taranmış sayılır.
    assert!(matches!(classify(&SCAN.repeat(65_536)), PageScan::Scanned { .. }));
}

#[test]
fn classify_page_over_the_image_draw_cap_is_text() {
    // Sınırın üstünde toplama durur; çizimler sayfayı kaplasa da tarama sayılmaz.
    assert_eq!(classify(&SCAN.repeat(65_537)), PageScan::Text);
}

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("yadatas-ocr-{}-{id}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scan_worker(count: usize) -> (TestDir, DocWorker) {
    let dir = TestDir::new();
    let path = dir.0.join("scan.pdf");
    std::fs::write(&path, fixture(SCAN, count)).unwrap();
    let worker = DocWorker::spawn(path, None).unwrap();
    (dir, worker)
}

fn words(text: &str) -> OcrPage {
    OcrPage {
        lines: vec![OcrLine {
            words: vec![OcrWord {
                text: text.into(),
                rect: [10., 20., 60., 34.],
            }],
        }],
        text_angle: None,
    }
}

fn fake() -> FakeBackend {
    FakeBackend {
        page: words("iğne"),
        max_dimension: 300,
    }
}

const LANGS: OcrLangs = OcrLangs {
    tr: true,
    en: false,
};

#[test]
fn run_ocr_twice_touches_nothing_the_second_time() {
    let (_dir, worker) = scan_worker(2);
    assert!(worker.has_scanned_pages().unwrap());
    assert_eq!(worker.scanned_pages().unwrap(), [0, 1]);
    let first = worker
        .run_ocr(&fake(), LANGS, Arc::default(), |_| {})
        .unwrap();
    assert_eq!((first.recognized, first.total, first.failed), (2, 2, 0));
    assert_eq!(first.missing_langs, [super::OcrLang::En]);
    let keys = worker.info().keys;
    let second = worker
        .run_ocr(&fake(), LANGS, Arc::default(), |_| {})
        .unwrap();
    assert_eq!((second.recognized, second.total, second.failed), (0, 0, 0));
    assert_eq!(worker.info().keys, keys);
    assert!(!worker.has_scanned_pages().unwrap());
    worker.undo().unwrap();
    assert!(!worker.info().can_undo);
}

#[test]
fn run_ocr_is_one_undo_step_and_undo_restores_bytes() {
    let (_dir, worker) = scan_worker(2);
    let original = std::fs::read(worker.path()).unwrap();
    let before = worker.info();
    worker
        .run_ocr(&fake(), LANGS, Arc::default(), |_| {})
        .unwrap();
    let after = worker.info();
    assert_ne!(before.keys, after.keys);
    worker.undo().unwrap();
    assert_eq!(worker.info().page_uids, before.page_uids);
    assert!(!worker.info().can_undo);
    assert!(worker.search("iğne", 0, 2, 10).unwrap().is_empty());
    assert_eq!(std::fs::read(worker.path()).unwrap(), original);
    worker.redo().unwrap();
    assert_eq!(worker.info().keys, after.keys);
    assert_eq!(worker.search("iğne", 0, 2, 10).unwrap().len(), 2);
}

#[test]
fn run_ocr_dropped_history_when_over_backup_limit() {
    let (_dir, worker) = scan_worker(1);
    worker.set_backup_limit_for_tests(1);
    let out = worker
        .run_ocr(&fake(), LANGS, Arc::default(), |_| {})
        .unwrap();
    assert!(out.dropped_history);
    assert_eq!(out.recognized, 1);
    assert!(!worker.info().can_undo);
    assert_eq!(worker.search("iğne", 0, 1, 1).unwrap().len(), 1);
}

#[test]
fn search_finds_ocr_text_case_insensitively() {
    let (_dir, worker) = scan_worker(1);
    worker
        .run_ocr(&fake(), LANGS, Arc::default(), |_| {})
        .unwrap();
    assert_eq!(worker.search("İğne", 0, 1, 10).unwrap().len(), 1);
}

struct Backend<F>(F);

impl<F> OcrBackend for Backend<F>
where
    F: Fn(&[u8], u32, u32) -> Result<OcrPage, CoreError> + Send,
{
    fn recognize(&self, pixels: &[u8], width: u32, height: u32) -> Result<OcrPage, CoreError> {
        (self.0)(pixels, width, height)
    }

    fn max_dimension(&self) -> u32 {
        300
    }
}

#[test]
fn run_ocr_uses_view_rotation() {
    let (_dir, worker) = scan_worker(1);
    let mut pages = worker.pages().unwrap();
    pages[0].rotation = 90;
    worker.apply(pages).unwrap();
    let backend = Backend(|pixels: &[u8], w, h| {
        assert_eq!((w, h), (300, 200));
        assert_eq!(pixels.len(), 300 * 200 * 4);
        Ok(words("rotated"))
    });
    worker
        .run_ocr(&backend, LANGS, Arc::default(), |_| {})
        .unwrap();
    let hits = worker.search("rotated", 0, 1, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert!((hits[0].rects[0].x - 10.).abs() < 3.);
}

#[test]
fn run_ocr_failed_page_counts_and_continues() {
    let (_dir, worker) = scan_worker(2);
    let count = std::sync::atomic::AtomicU32::new(0);
    let backend = Backend(|_: &[u8], _, _| {
        if count.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 {
            Err(CoreError::OcrUnavailable)
        } else {
            Ok(words("second"))
        }
    });
    let result = worker
        .run_ocr(&backend, LANGS, Arc::default(), |_| {})
        .unwrap();
    assert_eq!((result.recognized, result.total, result.failed), (1, 2, 1));
    assert_eq!(worker.search("second", 0, 2, 10).unwrap()[0].page, 1);
}

#[test]
fn edits_and_save_refused_while_ocr_runs() {
    let (_dir, worker) = scan_worker(1);
    let backend = Backend(|_: &[u8], _, _| {
        assert_eq!(worker.undo().unwrap_err(), CoreError::OcrBusy);
        assert_eq!(worker.apply(vec![]).unwrap_err(), CoreError::OcrBusy);
        assert_eq!(
            worker.save(SaveTarget::Overwrite).unwrap_err(),
            CoreError::OcrBusy
        );
        Ok(words("readable"))
    });
    worker
        .run_ocr(&backend, LANGS, Arc::default(), |_| {})
        .unwrap();
    assert!(worker.undo().unwrap().is_some());
}

#[test]
fn renders_continue_while_ocr_runs() {
    let (_dir, worker) = scan_worker(1);
    let worker = Arc::new(worker);
    let renderer = Arc::clone(&worker);
    let backend = Backend(move |_: &[u8], _, _| {
        // Tanıma belge iş parçacığında yürürse çizim kendi arkasında kuyruğa girip kilitlenir;
        // zaman aşımı bunu askıda kalmak yerine iletiyle başarısızlığa çevirir.
        let (tx, rx) = std::sync::mpsc::channel();
        let renderer = Arc::clone(&renderer);
        std::thread::spawn(move || {
            let _ = tx.send(renderer.render(0, 1., 0));
        });
        let rendered = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("tanıma sürerken çizim yanıtlanmadı: belge iş parçacığı meşgul")
            .unwrap();
        assert_eq!((rendered.width, rendered.height), (200, 300));
        Ok(words("readable"))
    });
    worker
        .run_ocr(&backend, LANGS, Arc::default(), |_| {})
        .unwrap();
}

fn write_scan(doc: &mut PdfDocument, index: i32, pixels: &mupdf::Pixmap) {
    let page = doc.load_pdf_page(index).unwrap();
    let bounds = page.bounds().unwrap();
    let placement = bounds.transform(&page.ctm().unwrap().invert().unwrap());
    let image = doc
        .add_image(&mupdf::Image::from_pixmap(pixels).unwrap())
        .unwrap();
    let mut images = doc.new_dict().unwrap();
    images.dict_put("Scan", image).unwrap();
    let mut resources = page.resources().unwrap();
    resources.dict_put("XObject", images).unwrap();
    let commands = format!(
        "q {} 0 0 {} {} {} cm /Scan Do Q\n",
        placement.width(),
        placement.height(),
        placement.x0,
        placement.y0
    );
    let stream = doc
        .add_stream(
            &Buffer::from_bytes(commands.as_bytes()).unwrap(),
            None,
            false,
        )
        .unwrap();
    page.object().dict_put("Contents", stream).unwrap();
}

#[test]
fn run_ocr_multi_source_document() {
    use crate::{DraftOp, FieldKind, FieldValue, Fill, Mark, MarkOp, PointPt, RectPt};
    let dir = TestDir::new();
    let primary = dir.0.join("with-fields.pdf");
    let other = dir.0.join("other.pdf");
    let mut pdf =
        PdfDocument::from_bytes(include_bytes!("../../../../tests/fixtures/forms.pdf")).unwrap();
    let mut gray =
        mupdf::Pixmap::new_with_w_h(&mupdf::Colorspace::device_gray(), 2, 2, false).unwrap();
    gray.clear_with(240).unwrap();
    write_scan(&mut pdf, 0, &gray);
    pdf.save(primary.to_str().unwrap()).unwrap();
    std::fs::write(&other, fixture(SCAN, 1)).unwrap();
    let worker = DocWorker::spawn(primary, None).unwrap();
    let second = worker.add_source(other, None).unwrap();
    let mut pages = worker.pages().unwrap();
    pages.truncate(1);
    pages.push(crate::PageRef {
        source: second.source,
        page: 0,
        rotation: 90,
    });
    worker.apply(pages.clone()).unwrap();
    let field = worker
        .fields(0)
        .unwrap()
        .fields
        .into_iter()
        .find(|field| {
            !field.readonly
                && matches!(
                    field.kind,
                    FieldKind::Text {
                        password: false,
                        ..
                    }
                )
        })
        .unwrap();
    let value = FieldValue::Text("OCR".into());
    worker.set_field(0, field.obj, value.clone()).unwrap();
    let note = Mark::Note {
        at: PointPt { x: 90., y: 90. },
        text: "Koru".into(),
        created: String::new(),
    };
    worker.apply_mark(1, MarkOp::Add(note)).unwrap();
    worker
        .apply_draft(DraftOp::Add(vec![(
            1,
            RectPt {
                x: 50.,
                y: 80.,
                w: 10.,
                h: 12.,
            },
            Fill::White,
        )]))
        .unwrap();
    let before = worker.info();
    let marks = worker.marks(1).unwrap().marks;
    let drafts = worker.drafts().unwrap();
    let verify = || {
        assert!(worker
            .fields(0)
            .unwrap()
            .fields
            .iter()
            .any(|f| f.name == field.name && f.value == value && !f.readonly));
        assert_eq!(worker.marks(1).unwrap().marks, marks);
        assert_eq!(worker.drafts().unwrap(), drafts);
        assert_eq!(worker.pages().unwrap()[1].rotation, 90);
    };
    let result = worker
        .run_ocr(&fake(), LANGS, Arc::default(), |_| {})
        .unwrap();
    assert_eq!((result.recognized, result.total, result.failed), (2, 2, 0));
    assert!(worker
        .pages()
        .unwrap()
        .iter()
        .zip(&pages)
        .all(|(a, b)| a.source != b.source));
    verify();
    assert!(!worker.has_unsaved_erasures().unwrap());
    let split = worker.split(vec![vec![0, 1]], dir.0.clone(), "split".into());
    assert!(split.failed.is_none(), "{:?}", split.failed);
    let split = DocWorker::spawn(split.written[0].clone(), None).unwrap();
    assert_eq!(split.search("iğne", 0, 2, 10).unwrap().len(), 2);
    assert!(split
        .fields(0)
        .unwrap()
        .fields
        .iter()
        .any(|f| f.name == field.name && f.value == value));
    let merged = dir.0.join("merged.pdf");
    worker
        .merge(vec![0, second.source], merged.clone())
        .unwrap();
    let merged = DocWorker::spawn(merged, None).unwrap();
    assert_eq!(
        merged
            .search("iğne", 0, merged.info().page_count, 10)
            .unwrap()
            .len(),
        2
    );
    worker.undo().unwrap();
    assert_eq!(worker.info().page_uids, before.page_uids);
    assert_eq!(worker.pages().unwrap(), pages);
    assert!(worker.search("iğne", 0, 2, 10).unwrap().is_empty());
    verify();
}

pub(super) fn font_file(doc: &PdfDocument, index: i32) -> mupdf::pdf::PdfObject {
    let font = doc
        .load_pdf_page(index)
        .unwrap()
        .resources()
        .unwrap()
        .get_dict("Font")
        .unwrap()
        .unwrap()
        .get_dict("YadatasOcr1")
        .unwrap()
        .unwrap();
    font.get_dict("DescendantFonts")
        .unwrap()
        .unwrap()
        .get_array(0)
        .unwrap()
        .unwrap()
        .get_dict("FontDescriptor")
        .unwrap()
        .unwrap()
        .get_dict("FontFile2")
        .unwrap()
        .unwrap()
}

#[test]
fn run_ocr_cancel_keeps_finished_pages_and_finishes_font() {
    let (dir, worker) = scan_worker(3);
    let cancel = Arc::<std::sync::atomic::AtomicBool>::default();
    let mut updates = Vec::new();
    let out = worker
        .run_ocr(&fake(), LANGS, cancel.clone(), |progress| {
            updates.push((progress.done, progress.total));
            if progress.done == 1 {
                cancel.store(true, Ordering::Relaxed);
            }
        })
        .unwrap();
    assert_eq!(updates, [(0, 0), (0, 3), (1, 3)]);
    assert!(out.cancelled);
    assert_eq!((out.recognized, out.failed), (1, 0));
    assert_eq!(worker.scanned_pages().unwrap(), [1, 2]);
    let output = dir.0.join("cancelled.pdf");
    worker.save(SaveTarget::As(output.clone())).unwrap();
    let pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
    let font = font_file(&pdf, 0);
    assert!(font.read_stream().unwrap().len() < 100_000);
    let reopened = DocWorker::spawn(output, None).unwrap();
    assert_eq!(reopened.search("iğne", 0, 3, 10).unwrap().len(), 1);
}

#[test]
fn closing_worker_cancels_ocr_and_refuses_late_start() {
    let (_dir, worker) = scan_worker(2);
    let backend = Backend(|_: &[u8], _, _| {
        worker.close_ocr();
        Ok(words("closed"))
    });
    let out = worker
        .run_ocr(&backend, LANGS, Arc::default(), |_| {})
        .unwrap();
    assert!(out.cancelled);
    assert_eq!(out.recognized, 0);
    assert_eq!(
        worker
            .run_ocr(&fake(), LANGS, Arc::default(), |_| {})
            .unwrap_err(),
        CoreError::Cancelled
    );
}

fn remove_ocr_word(fill: crate::Fill) {
    let (dir, worker) = scan_worker(1);
    let secret = "A०Z";
    let backend = FakeBackend {
        page: words(secret),
        max_dimension: 300,
    };
    assert_eq!(
        worker
            .run_ocr(&backend, LANGS, Arc::default(), |_| {})
            .unwrap()
            .recognized,
        1
    );
    let with_ocr = dir.0.join("with-ocr.pdf");
    worker.save(SaveTarget::As(with_ocr.clone())).unwrap();
    assert!(has_actual_text(&with_ocr));
    let worker = DocWorker::spawn(with_ocr, None).unwrap();
    let before = worker.render(0, 1., 0).unwrap();
    let hits = worker.search(secret, 0, 1, 10).unwrap();
    assert_eq!(hits.len(), 1);
    let mut rect = hits[0].rects[0];
    rect.x -= 2.;
    rect.y -= 2.;
    rect.w += 4.;
    rect.h += 4.;
    worker
        .apply_draft(crate::DraftOp::Add(vec![(0, rect, fill)]))
        .unwrap();
    worker.erase().unwrap();
    if fill == crate::Fill::TextOnly {
        assert_eq!(worker.render(0, 1., 0).unwrap().rgba, before.rgba);
    }
    let out = dir.0.join("erased.pdf");
    worker.save(SaveTarget::As(out.clone())).unwrap();
    let doc = Document::open(&out, None).unwrap();
    assert!(doc.search_page(0, secret, 10).unwrap().is_empty());
    assert!(doc.search_page(0, "०", 10).unwrap().is_empty());
    assert!(!has_actual_text(&out));
}

fn has_actual_text(path: &std::path::Path) -> bool {
    let pdf = PdfDocument::open(path.to_str().unwrap()).unwrap();
    let raw = pdf.load_pdf_page(0).unwrap().contents().unwrap().unwrap();
    let streams = if raw.is_array().unwrap() {
        (0..raw.len().unwrap())
            .map(|n| raw.get_array(n as i32).unwrap().unwrap())
            .collect()
    } else {
        vec![raw]
    };
    streams.into_iter().any(|s| {
        s.read_stream()
            .unwrap()
            .windows(b"/ActualText".len())
            .any(|bytes| bytes == b"/ActualText")
    })
}

#[test]
fn redaction_after_ocr_removes_ocr_word_from_saved_file() {
    remove_ocr_word(crate::Fill::White);
}

#[test]
fn text_only_erase_after_ocr_removes_ocr_word() {
    remove_ocr_word(crate::Fill::TextOnly);
}

fn blank() -> OcrPage {
    OcrPage {
        lines: vec![],
        text_angle: None,
    }
}

#[test]
fn blank_pages_count_as_recognized_not_failed() {
    let (_dir, worker) = scan_worker(3);
    let calls = AtomicU32::new(0);
    let backend = Backend(|_: &[u8], _, _| {
        Ok(match calls.fetch_add(1, Ordering::Relaxed) {
            0 => blank(),
            // Sözcük var ama görselin dışında: katman yazılamaz, yine de hata değildir.
            1 => OcrPage {
                lines: vec![OcrLine {
                    words: vec![OcrWord {
                        text: "dışarı".into(),
                        rect: [900., 900., 950., 920.],
                    }],
                }],
                text_angle: None,
            },
            _ => words("sonuncu"),
        })
    });
    let out = worker
        .run_ocr(&backend, LANGS, Arc::default(), |_| {})
        .unwrap();
    assert_eq!((out.recognized, out.total, out.failed), (3, 3, 0));
    assert!(!worker.has_scanned_pages().unwrap());
    let hits = worker.search("sonuncu", 0, 3, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].page, 2);
}

#[test]
fn all_blank_run_remembers_pages_without_text_or_fonts() {
    let (dir, worker) = scan_worker(2);
    let before = worker.render(0, 1., 0).unwrap();
    let out = worker
        .run_ocr(&Backend(|_: &[u8], _, _| Ok(blank())), LANGS, Arc::default(), |_| {})
        .unwrap();
    assert_eq!((out.recognized, out.total, out.failed), (2, 2, 0));
    assert!(!out.dropped_history);
    assert!(!worker.has_scanned_pages().unwrap());
    assert_eq!(worker.render(0, 1., 0).unwrap().rgba, before.rgba);
    let path = dir.0.join("remembered.pdf");
    worker.save(SaveTarget::As(path.clone())).unwrap();
    let reopened = DocWorker::spawn(path.clone(), None).unwrap();
    assert!(!reopened.has_scanned_pages().unwrap());
    let out = reopened
        .run_ocr(&Backend(|_: &[u8], _, _| panic!("boş sayfa yeniden tanınmamalı")), LANGS, Arc::default(), |_| {})
        .unwrap();
    assert_eq!((out.recognized, out.total, out.failed), (0, 0, 0));
    let bytes = std::fs::read(path).unwrap();
    let doc = Document::open_bytes(&bytes, None).unwrap();
    let pdf = PdfDocument::from_bytes(&bytes).unwrap();
    for index in 0..2 {
        assert_eq!(classify_page(&doc, index).unwrap(), PageScan::AlreadyOcr);
        assert!(reopened.page_text(index).unwrap().is_empty());
        let page = pdf.load_pdf_page(index as i32).unwrap();
        assert!(!super::layer::has_ocr_font(&page).unwrap());
    }
}

fn set_rotate(bytes: &[u8], rotate: i32) -> Vec<u8> {
    let pdf = PdfDocument::from_bytes(bytes).unwrap();
    let mut page = pdf.load_pdf_page(0).unwrap().object();
    page.dict_put("Rotate", mupdf::pdf::PdfObject::new_int(rotate).unwrap()).unwrap();
    let mut out = Vec::new();
    pdf.write_to(&mut out).unwrap();
    out
}

fn blank_marked_worker() -> (TestDir, DocWorker) {
    let (dir, worker) = scan_worker(1);
    let out = worker
        .run_ocr(&Backend(|_: &[u8], _, _| Ok(blank())), LANGS, Arc::default(), |_| {})
        .unwrap();
    assert_eq!(out.recognized, 1);
    assert!(!worker.has_scanned_pages().unwrap());
    (dir, worker)
}

#[test]
fn blank_marker_is_ignored_after_view_rotation() {
    let (_dir, worker) = blank_marked_worker();
    let mut pages = worker.pages().unwrap();
    pages[0].rotation = 180;
    worker.apply(pages).unwrap();
    assert!(worker.has_scanned_pages().unwrap());
    let calls = AtomicU32::new(0);
    let backend = Backend(|_: &[u8], _, _| {
        calls.fetch_add(1, Ordering::Relaxed);
        Ok(words("ters"))
    });
    let out = worker.run_ocr(&backend, LANGS, Arc::default(), |_| {}).unwrap();
    assert_eq!((out.recognized, out.total, calls.load(Ordering::Relaxed)), (1, 1, 1));
    assert!(!worker.has_scanned_pages().unwrap());
}

#[test]
fn blank_marker_is_ignored_after_saved_rotate() {
    let (dir, worker) = blank_marked_worker();
    let path = dir.0.join("marked.pdf");
    worker.save(SaveTarget::As(path.clone())).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let doc = Document::open_bytes(&bytes, None).unwrap();
    assert_eq!(classify_page(&doc, 0).unwrap(), PageScan::AlreadyOcr);
    // Dosyadaki /Rotate değişince işaret geçersizdir; aynı döndürme geri gelince yeniden geçerlidir.
    let rotated = set_rotate(&bytes, 180);
    let doc = Document::open_bytes(&rotated, None).unwrap();
    assert!(matches!(classify_page(&doc, 0).unwrap(), PageScan::Scanned { .. }));
    let back = set_rotate(&rotated, 0);
    let doc = Document::open_bytes(&back, None).unwrap();
    assert_eq!(classify_page(&doc, 0).unwrap(), PageScan::AlreadyOcr);
    // Görünüm döndürmesi kayıtla /Rotate'a yazılır; yeniden açılan dosyada sayfa yine taranmış sayılır.
    let mut pages = worker.pages().unwrap();
    pages[0].rotation = 180;
    worker.apply(pages).unwrap();
    let turned = dir.0.join("turned.pdf");
    worker.save(SaveTarget::As(turned.clone())).unwrap();
    assert!(DocWorker::spawn(turned, None).unwrap().has_scanned_pages().unwrap());
}

#[test]
fn undo_removes_blank_marker() {
    let (_dir, worker) = blank_marked_worker();
    worker.undo().unwrap();
    assert!(worker.has_scanned_pages().unwrap());
}

#[test]
fn redaction_on_blank_marked_page_drops_marker_and_keeps_other_content() {
    let dir = TestDir::new();
    let path = dir.0.join("content.pdf");
    // Taramanın üstünde kırmızı bir şerit: karartma bölgesinin dışında kalır.
    std::fs::write(&path, fixture(&format!("{SCAN}1 0 0 rg 100 100 50 50 re f
"), 1)).unwrap();
    let worker = DocWorker::spawn(path, None).unwrap();
    worker
        .run_ocr(&Backend(|_: &[u8], _, _| Ok(blank())), LANGS, Arc::default(), |_| {})
        .unwrap();
    assert!(!worker.has_scanned_pages().unwrap());
    let before = worker.render(0, 1., 0).unwrap();
    worker
        .apply_draft(crate::DraftOp::Add(vec![(
            0,
            crate::RectPt { x: 10., y: 10., w: 50., h: 50. },
            crate::Fill::Black,
        )]))
        .unwrap();
    worker.erase().unwrap();
    let out = dir.0.join("erased-blank.pdf");
    worker.save(SaveTarget::As(out.clone())).unwrap();
    let after = DocWorker::spawn(out.clone(), None).unwrap().render(0, 1., 0).unwrap();
    let px = |page: &crate::RenderedPage, x: u32, y: u32| {
        let i = ((y * page.width + x) * 4) as usize;
        page.rgba[i..i + 3].to_vec()
    };
    // Karartılan alan değişti; şerit (PDF 100..150 x 100..150 -> görüntüde y 150..200) aynı kaldı.
    assert_ne!(px(&before, 30, 30), px(&after, 30, 30));
    assert_eq!(px(&after, 30, 30), vec![0, 0, 0]);
    assert_eq!(px(&before, 125, 175), px(&after, 125, 175));
    assert_eq!(px(&before, 150, 250), px(&after, 150, 250));
    // İçerik süzgeci işareti düşürür: sayfa yeniden Scanned olur, veri kaybı yoktur.
    let doc = Document::open(&out, None).unwrap();
    assert!(matches!(classify_page(&doc, 0).unwrap(), PageScan::Scanned { .. }));
    assert_eq!(doc.page_count(), 1);
}

#[test]
fn second_blank_marker_does_not_shadow_the_first_after_rotation() {
    let (dir, worker) = blank_marked_worker();
    let mut pages = worker.pages().unwrap();
    pages[0].rotation = 180;
    worker.apply(pages).unwrap();
    let blank_backend = Backend(|_: &[u8], _, _| Ok(blank()));
    let out = worker.run_ocr(&blank_backend, LANGS, Arc::default(), |_| {}).unwrap();
    assert_eq!(out.recognized, 1);
    assert!(!worker.has_scanned_pages().unwrap());
    // Üçüncü çalıştırma hiçbir sayfaya dokunmaz: 0 ve 180 işaretlerinden ikincisi de okunur.
    let out = worker
        .run_ocr(&Backend(|_: &[u8], _, _| panic!("yeniden tanınmamalı")), LANGS, Arc::default(), |_| {})
        .unwrap();
    assert_eq!((out.recognized, out.total), (0, 0));
    let path = dir.0.join("two-markers.pdf");
    worker.save(SaveTarget::As(path.clone())).unwrap();
    assert!(!DocWorker::spawn(path, None).unwrap().has_scanned_pages().unwrap());
}

#[test]
fn blank_marker_rotation_is_normalised_without_overflow() {
    let dir = TestDir::new();
    let path = dir.0.join("huge.pdf");
    std::fs::write(&path, set_rotate(&fixture(SCAN, 1), 2147483610)).unwrap(); // 90° etkin
    let worker = DocWorker::spawn(path, None).unwrap();
    let mut pages = worker.pages().unwrap();
    pages[0].rotation = 90;
    worker.apply(pages).unwrap();
    worker
        .run_ocr(&Backend(|_: &[u8], _, _| Ok(blank())), LANGS, Arc::default(), |_| {})
        .unwrap();
    assert!(!worker.has_scanned_pages().unwrap());
    let out = dir.0.join("huge-saved.pdf");
    worker.save(SaveTarget::As(out.clone())).unwrap();
    let bytes = std::fs::read(out).unwrap();
    let pdf = PdfDocument::from_bytes(&bytes).unwrap();
    let page = pdf.load_pdf_page(0).unwrap();
    assert_eq!(page.rotation().unwrap(), 180);
    let props = page.object().get_dict_inheritable("Resources").unwrap().unwrap().get_dict("Properties").unwrap().unwrap();
    let rot = props.get_dict_val(0).unwrap().unwrap().get_dict("Rot").unwrap().unwrap().as_int().unwrap();
    assert_eq!(rot, 180);
}

#[test]
fn plain_save_with_huge_rotate_and_view_rotation_does_not_overflow() {
    let dir = TestDir::new();
    let path = dir.0.join("huge-plain.pdf");
    std::fs::write(&path, set_rotate(&fixture(SCAN, 1), 2147483610)).unwrap();
    let worker = DocWorker::spawn(path, None).unwrap();
    let mut pages = worker.pages().unwrap();
    pages[0].rotation = 90;
    worker.apply(pages).unwrap();
    let out = dir.0.join("huge-plain-saved.pdf");
    worker.save(SaveTarget::As(out.clone())).unwrap();
    let pdf = PdfDocument::from_bytes(&std::fs::read(out).unwrap()).unwrap();
    assert_eq!(pdf.load_pdf_page(0).unwrap().rotation().unwrap(), 180);
}

#[test]
fn blank_marker_stores_negative_source_rotate_plus_view_rotation() {
    let dir = TestDir::new();
    let path = dir.0.join("neg.pdf");
    std::fs::write(&path, set_rotate(&fixture(SCAN, 1), -90)).unwrap();
    let worker = DocWorker::spawn(path, None).unwrap();
    let mut pages = worker.pages().unwrap();
    pages[0].rotation = 180;
    worker.apply(pages).unwrap();
    worker
        .run_ocr(&Backend(|_: &[u8], _, _| Ok(blank())), LANGS, Arc::default(), |_| {})
        .unwrap();
    let out = dir.0.join("neg-saved.pdf");
    worker.save(SaveTarget::As(out.clone())).unwrap();
    let bytes = std::fs::read(out).unwrap();
    // Kayıttan sonra /Rotate yeniden hesaplanır; işaret 90 ile eşleşmeli.
    let doc = Document::open_bytes(&bytes, None).unwrap();
    assert_eq!(classify_page(&doc, 0).unwrap(), PageScan::AlreadyOcr);
    let pdf = PdfDocument::from_bytes(&bytes).unwrap();
    let page = pdf.load_pdf_page(0).unwrap();
    let props = page.object().get_dict_inheritable("Resources").unwrap().unwrap().get_dict("Properties").unwrap().unwrap();
    let rot = props.get_dict_val(0).unwrap().unwrap().get_dict("Rot").unwrap().unwrap().as_int().unwrap();
    assert_eq!(rot, 90);
}

#[test]
fn legacy_blank_marker_without_rot_counts_as_zero() {
    let (dir, worker) = blank_marked_worker();
    let path = dir.0.join("m.pdf");
    worker.save(SaveTarget::As(path.clone())).unwrap();
    let pdf = PdfDocument::open(path.to_str().unwrap()).unwrap();
    let page = pdf.load_pdf_page(0).unwrap();
    let mut props = page.object().get_dict_inheritable("Resources").unwrap().unwrap().get_dict("Properties").unwrap().unwrap();
    let mut marker = props.get_dict_val(0).unwrap().unwrap();
    marker.dict_delete("Rot").unwrap();
    let _ = &mut props;
    let mut bytes = Vec::new();
    pdf.write_to(&mut bytes).unwrap();
    let doc = Document::open_bytes(&bytes, None).unwrap();
    assert_eq!(classify_page(&doc, 0).unwrap(), PageScan::AlreadyOcr);
    let rotated = set_rotate(&bytes, 180);
    let doc = Document::open_bytes(&rotated, None).unwrap();
    assert!(matches!(classify_page(&doc, 0).unwrap(), PageScan::Scanned { .. }));
}

#[test]
fn recovery_write_during_ocr_succeeds_without_uncommitted_pages() {
    let (dir, worker) = scan_worker(2);
    let target = dir.0.join("recovery.pdf");
    let calls = AtomicU32::new(0);
    let backend = Backend(|_: &[u8], _, _| {
        // İkinci çağrıda ilk sayfa işçide hazırlanmış ama işlenmemiştir.
        if calls.fetch_add(1, Ordering::Relaxed) == 1 {
            assert!(matches!(
                worker.write_recovery(target.clone()),
                Ok(crate::RecoveryOutcome::Written { .. })
            ));
        }
        Ok(words("iğne"))
    });
    let out = worker
        .run_ocr(&backend, LANGS, Arc::default(), |_| {})
        .unwrap();
    assert_eq!(out.recognized, 2);
    let recovery = Document::open(&target, None).unwrap();
    for page in 0..2 {
        assert!(recovery.search_page(page, "iğne", 10).unwrap().is_empty());
    }
    assert_eq!(worker.search("iğne", 0, 2, 10).unwrap().len(), 2);
}

#[test]
fn closing_during_ocr_writes_no_source_copy() {
    for first in [blank(), words("kapandı")] {
        let (_dir, worker) = scan_worker(2);
        let original = std::fs::read(worker.path()).unwrap();
        let keys = worker.info().keys;
        let calls = AtomicU32::new(0);
        let backend = Backend(|_: &[u8], _, _| {
            if calls.fetch_add(1, Ordering::Relaxed) == 0 {
                return Ok(first.clone());
            }
            worker.close_ocr();
            Ok(words("kapandı"))
        });
        let out = worker
            .run_ocr(&backend, LANGS, Arc::default(), |_| {})
            .unwrap();
        // İlk sayfa hazırdı; kapanışta yine de mühürlenmez ve geçmişe girmez.
        assert!(out.cancelled);
        assert_eq!((out.recognized, out.total, out.failed), (0, 0, 0));
        assert_eq!(worker.info().keys, keys);
        assert!(!worker.info().can_undo);
        assert_eq!(std::fs::read(worker.path()).unwrap(), original);
        assert_eq!(worker.has_scanned_pages().unwrap_err(), CoreError::Cancelled);
    }
}

#[test]
fn panic_in_recognition_releases_the_ocr_lock() {
    let (_dir, worker) = scan_worker(1);
    let boom = Backend(|_: &[u8], _, _| -> Result<OcrPage, CoreError> { panic!("deneme") });
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        worker.run_ocr(&boom, LANGS, Arc::default(), |_| {})
    }));
    assert!(result.is_err());
    assert!(worker.undo().unwrap().is_none());
    let out = worker
        .run_ocr(&fake(), LANGS, Arc::default(), |_| {})
        .unwrap();
    assert_eq!(out.recognized, 1);
}

#[test]
fn text_only_erase_right_after_ocr_without_saving() {
    let (dir, worker) = scan_worker(1);
    let secret = "A०Z";
    let backend = FakeBackend {
        page: words(secret),
        max_dimension: 300,
    };
    worker
        .run_ocr(&backend, LANGS, Arc::default(), |_| {})
        .unwrap();
    let rect = worker.search(secret, 0, 1, 10).unwrap()[0].rects[0];
    let before = worker.render(0, 1., 0).unwrap();
    worker
        .apply_draft(crate::DraftOp::Add(vec![(0, rect, crate::Fill::TextOnly)]))
        .unwrap();
    worker.erase().unwrap();
    assert!(worker.search(secret, 0, 1, 10).unwrap().is_empty());
    assert_eq!(worker.render(0, 1., 0).unwrap().rgba, before.rgba);
    let out = dir.0.join("erased-unsaved.pdf");
    worker.save(SaveTarget::As(out.clone())).unwrap();
    assert!(!has_actual_text(&out));
}

#[test]
fn scan_layer_matches_ink_on_a_skewed_page() {
    // Görsel, düzeltilmiş çerçevedeki dikdörtgenin görüntü merkezi çevresinde `angle`
    // derece döndürülmüş hâlidir; mürekkep konumu piksellerden ölçülür, formülden değil.
    for angle in [2_f32, -2.] {
        let (width, height) = (200_usize, 300_usize);
        let rect = [120_f32, 255., 180., 271.];
        let (sin, cos) = angle.to_radians().sin_cos();
        let (cx, cy) = (width as f32 / 2., height as f32 / 2.);
        let mut gray =
            mupdf::Pixmap::new_with_w_h(&mupdf::Colorspace::device_gray(), width as i32, height as i32, false)
                .unwrap();
        gray.clear_with(255).unwrap();
        let (mut sum, mut count) = ([0_f32; 2], 0_f32);
        for (n, pixel) in gray.samples_mut().iter_mut().enumerate() {
            let (x, y) = ((n % width) as f32 + 0.5 - cx, (n / width) as f32 + 0.5 - cy);
            // Ters döndürme: ekran pikselinden düzeltilmiş çerçeveye.
            let (u, v) = (cx + cos * x + sin * y, cy - sin * x + cos * y);
            if u >= rect[0] && u < rect[2] && v >= rect[1] && v < rect[3] {
                *pixel = 0;
                sum[0] += x + cx;
                sum[1] += y + cy;
                count += 1.;
            }
        }
        let ink = [sum[0] / count, sum[1] / count];
        let dir = TestDir::new();
        let path = dir.0.join("skew.pdf");
        let mut pdf = PdfDocument::new();
        pdf.new_page((width as f32, height as f32)).unwrap();
        write_scan(&mut pdf, 0, &gray);
        pdf.save(path.to_str().unwrap()).unwrap();
        let worker = DocWorker::spawn(path, None).unwrap();
        let mut page = words("iğne");
        page.lines[0].words[0].rect = rect;
        page.text_angle = Some(angle);
        let backend = FakeBackend {
            page,
            max_dimension: 300,
        };
        let out = worker
            .run_ocr(&backend, LANGS, Arc::default(), |_| {})
            .unwrap();
        assert_eq!(out.recognized, 1, "{angle}°");
        let hit = worker.search("iğne", 0, 1, 10).unwrap()[0].rects[0];
        let centre = [hit.x + hit.w / 2., hit.y + hit.h / 2.];
        let error = (centre[0] - ink[0]).hypot(centre[1] - ink[1]);
        assert!(
            error <= 2.,
            "{angle}°: katman merkezi {centre:?}, mürekkep {ink:?}, hata {error:.2} pt"
        );
    }
}

/// Word/Chrome çıktısı gibi: ExtGState, iç içe Form XObject ve "Tr"/"BI" içeren metin dizeleri.
pub(super) fn text_pdf_with_forms(count: usize) -> Vec<u8> {
    let mut doc = PdfDocument::new();
    let font = doc
        .add_simple_font(
            &mupdf::Font::new("Helvetica").unwrap(),
            mupdf::SimpleFontEncoding::Latin,
        )
        .unwrap();
    let mut bbox = doc.new_array().unwrap();
    for value in [0, 0, 10, 10] {
        bbox.array_push(mupdf::pdf::PdfObject::new_int(value).unwrap())
            .unwrap();
    }
    let mut form_dict = doc.new_dict().unwrap();
    form_dict
        .dict_put("Subtype", mupdf::pdf::PdfObject::new_name("Form").unwrap())
        .unwrap();
    form_dict.dict_put("BBox", bbox).unwrap();
    let form = doc
        .add_stream(
            &Buffer::from_bytes(b"0.5 g 0 0 10 10 re f (BI Tr) Tj").unwrap(),
            Some(&form_dict),
            false,
        )
        .unwrap();
    for _ in 0..count {
        let page = doc.new_page((200., 300.)).unwrap();
        let mut page = page.object();
        let mut resources = doc.new_dict().unwrap();
        let mut fonts = doc.new_dict().unwrap();
        fonts.dict_put("F", font.clone()).unwrap();
        resources.dict_put("Font", fonts).unwrap();
        let mut states = doc.new_dict().unwrap();
        let mut state = doc.new_dict().unwrap();
        state
            .dict_put("ca", mupdf::pdf::PdfObject::new_real(0.5).unwrap())
            .unwrap();
        states.dict_put("GS", state).unwrap();
        resources.dict_put("ExtGState", states).unwrap();
        let mut forms = doc.new_dict().unwrap();
        forms.dict_put("Fm", form.clone()).unwrap();
        resources.dict_put("XObject", forms).unwrap();
        page.dict_put("Resources", resources).unwrap();
        let content = "/GS gs q 1 0 0 1 10 10 cm /Fm Do Q BT /F 12 Tf 20 20 Td (Trabzon BI Tr transfer) Tj ET\n";
        let data = doc
            .add_stream(&Buffer::from_bytes(content.as_bytes()).unwrap(), None, false)
            .unwrap();
        page.dict_put("Contents", data).unwrap();
    }
    let mut bytes = Vec::new();
    doc.write_to(&mut bytes).unwrap();
    bytes
}

#[test]
fn opening_query_is_fast_on_a_300_page_text_pdf_with_forms() {
    let dir = TestDir::new();
    let path = dir.0.join("text.pdf");
    std::fs::write(&path, text_pdf_with_forms(300)).unwrap();
    let worker = DocWorker::spawn(path, None).unwrap();
    let started = std::time::Instant::now();
    assert!(!worker.has_scanned_pages().unwrap());
    let elapsed = started.elapsed();
    eprintln!("has_scanned_pages on 300 text pages with forms: {elapsed:?}");
    // Hata ayıklama derlemesinde de sınır geçerli: tam yorumlama bunun çok üstünde kalır.
    assert!(elapsed < std::time::Duration::from_millis(300), "{elapsed:?}");
}

#[cfg(windows)]
#[test]
fn live_turkish_ocr_job_finds_word_after_save_and_reopen() {
    use super::tests::real::{backend_for, render_line, PAGE_SIZE, TURKISH};
    let langs = super::ocr_languages().unwrap();
    let Some(backend) = backend_for(
        "live_turkish_ocr_job_finds_word_after_save_and_reopen",
        langs.preferred().filter(|lang| *lang == super::OcrLang::Tr),
    ) else {
        return;
    };
    let dir = TestDir::new();
    let input = dir.0.join("scan.pdf");
    let output = dir.0.join("recognized.pdf");
    let mut pdf = PdfDocument::new();
    pdf.new_page(PAGE_SIZE).unwrap();
    let bgr = render_line(TURKISH, 0.);
    let mut gray = mupdf::Pixmap::new_with_w_h(
        &mupdf::Colorspace::device_gray(),
        bgr.width() as i32,
        bgr.height() as i32,
        false,
    )
    .unwrap();
    for (out, pixel) in gray
        .samples_mut()
        .iter_mut()
        .zip(bgr.samples().chunks_exact(3))
    {
        *out = pixel[0];
    }
    write_scan(&mut pdf, 0, &gray);
    pdf.save(input.to_str().unwrap()).unwrap();
    let worker = DocWorker::spawn(input, None).unwrap();
    assert_eq!(
        worker
            .run_ocr(&*backend, langs, Arc::default(), |_| {})
            .unwrap()
            .recognized,
        1
    );
    worker.save(SaveTarget::As(output.clone())).unwrap();
    let reopened = DocWorker::spawn(output, None).unwrap();
    assert_eq!(reopened.search("İğne", 0, 1, 10).unwrap().len(), 1);
    eprintln!("Turkish OCR job completed and found İğne after reopening");
}
