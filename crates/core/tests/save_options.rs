use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mupdf::pdf::PdfDocument;
use mupdf::{Colorspace, MetadataName, Pixmap, Rect};
use pdf_core::{
    CompressLevel, CoreError, DocWorker, Document, DraftOp, FieldValue, Fill, Mark, MarkOp,
    PageRef, PointPt, SaveOptions, SaveTarget, Security, WriteWarning,
};

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "yadatas-save-options-{}-{name}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn pdf(&self, name: &str) -> PathBuf {
        self.0.join(format!("{name}.pdf"))
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn security(password: &str) -> Security {
    Security::Set {
        user_password: password.into(),
        allow_print: false,
        allow_copy: true,
        allow_modify: false,
    }
}

fn compression(level: CompressLevel) -> SaveOptions {
    SaveOptions {
        compress: Some(level),
        ..Default::default()
    }
}

fn set(
    worker: &DocWorker,
    target: SaveTarget,
    security: Security,
) -> Result<pdf_core::SaveOutcome, CoreError> {
    worker.save_with_options(
        target,
        false,
        SaveOptions {
            compress: None,
            security: Some(security),
        },
    )
}

fn image_streams(path: &Path, raw: bool) -> Vec<Vec<u8>> {
    let pdf = PdfDocument::open(path.to_str().unwrap()).unwrap();
    let mut streams = Vec::new();
    for number in 1..i32::try_from(pdf.xref_len().unwrap()).unwrap() {
        let Ok(object) = pdf.new_indirect(number, 0) else {
            continue;
        };
        if object
            .get_dict("Subtype")
            .ok()
            .flatten()
            .and_then(|x| x.as_name().ok())
            .as_deref()
            == Some(b"Image")
        {
            streams.push(
                if raw {
                    object.read_raw_stream()
                } else {
                    object.read_stream()
                }
                .unwrap(),
            );
        }
    }
    streams.sort();
    streams
}

fn photo(path: &Path, pages: usize) {
    photo_pages(path, pages, true);
}

fn photo_pages(path: &Path, pages: usize, shared: bool) {
    use mupdf::pdf::{InsertImageOptions, PageImageSource};
    let mut pixmap = Pixmap::new_with_w_h(&Colorspace::device_rgb(), 640, 480, false).unwrap();
    let mut pdf = PdfDocument::new();
    let area = Rect::new(0., 0., 144., 108.);
    let mut image = None;
    for page_no in 0..pages {
        if image.is_none() || !shared {
            for (i, pixel) in pixmap.samples_mut().chunks_exact_mut(3).enumerate() {
                let (x, y) = (i % 640, i / 640);
                pixel.copy_from_slice(&[
                    (x / 4 + y / 8 + page_no) as u8,
                    (x / 3) as u8,
                    (y / 2) as u8,
                ]);
            }
        }
        let mut page = pdf.new_page((144., 108.)).unwrap();
        let source = image.map_or(
            PageImageSource::Pixmap(&pixmap),
            PageImageSource::ExistingXref,
        );
        let placed = page
            .insert_image(&mut pdf, area, source, InsertImageOptions::default())
            .unwrap();
        if shared {
            image = Some(placed.xref);
        }
    }
    pdf.save(path.to_str().unwrap()).unwrap();
}

#[test]
fn light_keeps_decoded_image_samples_identical() {
    let dir = Temp::new("light");
    let raw = dir.pdf("raw");
    photo(&raw, 1);
    let jpeg = dir.pdf("jpeg");
    let worker = DocWorker::spawn(raw.clone(), None).unwrap();
    worker
        .save_with_options(
            SaveTarget::As(jpeg.clone()),
            false,
            compression(CompressLevel::Balanced),
        )
        .unwrap();
    assert!(std::fs::read(&jpeg)
        .unwrap()
        .windows(b"/DCTDecode".len())
        .any(|w| w == b"/DCTDecode"));
    drop(worker);
    for (index, input) in [jpeg, raw, fixture("redact_scan_ocr.pdf")]
        .into_iter()
        .enumerate()
    {
        let output = dir.pdf(&format!("light-{index}"));
        let worker = DocWorker::spawn(input.clone(), None).unwrap();
        worker
            .save_with_options(
                SaveTarget::As(output.clone()),
                false,
                compression(CompressLevel::Light),
            )
            .unwrap();
        let original = image_streams(&input, false);
        assert!(!original.is_empty());
        assert!(
            image_streams(&output, false) == original,
            "decoded image samples changed"
        );
        if index == 0 {
            assert!(
                image_streams(&output, true) == image_streams(&input, true),
                "DCT stream bytes changed"
            );
        }
        // İki minik dosyada nesne akışı kazandırmaz (41 ve 9 bayt büyür), uygulama düz kaydı tutar.
        if index == 2 {
            assert!(std::fs::read(&output)
                .unwrap()
                .windows(b"/ObjStm".len())
                .any(|w| w == b"/ObjStm"));
        }
    }
}

#[test]
fn light_not_larger_than_plain_save() {
    let dir = Temp::new("light-size");
    let raw = dir.pdf("raw");
    photo(&raw, 1);
    for (index, input) in [raw, fixture("report.pdf")].into_iter().enumerate() {
        let plain = dir.pdf(&format!("plain-{index}"));
        let light = dir.pdf(&format!("light-{index}"));
        let worker = DocWorker::spawn(input.clone(), None).unwrap();
        worker.save(SaveTarget::As(plain.clone())).unwrap();
        let worker = DocWorker::spawn(input, None).unwrap();
        worker
            .save_with_options(
                SaveTarget::As(light.clone()),
                false,
                compression(CompressLevel::Light),
            )
            .unwrap();
        assert!(std::fs::metadata(light).unwrap().len() <= std::fs::metadata(plain).unwrap().len());
    }
}

#[test]
fn balanced_shrinks_photo_fixture() {
    let dir = Temp::new("balanced");
    let input = dir.pdf("raw");
    photo(&input, 1);
    let output = dir.pdf("balanced");
    let worker = DocWorker::spawn(input.clone(), None).unwrap();
    let saved = worker
        .save_with_options(
            SaveTarget::As(output.clone()),
            false,
            compression(CompressLevel::Balanced),
        )
        .unwrap();
    assert!(!saved.warnings.contains(&WriteWarning::CompressionNoGain));
    assert!(
        std::fs::metadata(output).unwrap().len() * 10 < std::fs::metadata(input).unwrap().len() * 8
    );
}

#[test]
fn compression_without_image_gain_keeps_images() {
    let dir = Temp::new("no-gain");
    let worker = DocWorker::spawn(fixture("redact_scan_ocr.pdf"), None).unwrap();
    let first = dir.pdf("first");
    worker
        .save_with_options(
            SaveTarget::As(first.clone()),
            false,
            compression(CompressLevel::Strong),
        )
        .unwrap();
    let next = dir.pdf("next");
    worker
        .save_with_options(
            SaveTarget::As(next.clone()),
            false,
            compression(CompressLevel::Strong),
        )
        .unwrap();
    assert_eq!(image_streams(&next, true), image_streams(&first, true));
}

#[test]
fn edited_document_compression_compares_against_its_plain_save() {
    let dir = Temp::new("edited-compression");
    let input = fixture("small.pdf");
    let photo_input = dir.pdf("photo");
    photo(&photo_input, 1);
    let edited = || {
        let worker = DocWorker::spawn(input.clone(), None).unwrap();
        let source = worker.add_source(photo_input.clone(), None).unwrap().source;
        let mut pages = worker.pages().unwrap();
        pages.push(PageRef {
            source,
            page: 0,
            rotation: 0,
        });
        worker.apply(pages).unwrap();
        worker
    };

    let plain = dir.pdf("plain");
    let compressed = dir.pdf("compressed");
    let level = CompressLevel::Balanced;
    let worker = edited();
    let estimate = worker.estimate_size_request(level, 1).unwrap();
    edited().save(SaveTarget::As(plain.clone())).unwrap();
    let saved = worker
        .save_with_options(SaveTarget::As(compressed.clone()), false, compression(level))
        .unwrap();
    let size = |path: &Path| std::fs::metadata(path).unwrap().len();
    // MuPDF her yazımda /ID kimliğini rastgele seçer; ayrı yazımların boyutu birkaç bayt oynar.
    assert!(estimate.plain_bytes.abs_diff(size(&plain)) <= 64);
    assert!(size(&input) < estimate.bytes && estimate.bytes < estimate.plain_bytes);
    assert!(size(&compressed) < size(&plain));
    assert!(!saved.warnings.contains(&WriteWarning::CompressionNoGain));
}

#[test]
fn no_gain_over_plain_save_warns_for_all_levels() {
    let dir = Temp::new("no-gain-all-levels");
    let input = dir.pdf("input");
    let mut pdf = PdfDocument::new();
    pdf.new_page((144., 108.)).unwrap();
    pdf.save(input.to_str().unwrap()).unwrap();
    drop(pdf);
    let plain = dir.pdf("plain");
    let open = || DocWorker::spawn(input.clone(), None).unwrap();
    open().save(SaveTarget::As(plain.clone())).unwrap();
    for level in [CompressLevel::Light, CompressLevel::Balanced, CompressLevel::Strong] {
        let worker = open();
        let estimate = worker.estimate_size_request(level, 1).unwrap();
        let saved = worker
            .save_with_options(SaveTarget::As(dir.pdf(&format!("{level:?}"))), false, compression(level))
            .unwrap();
        assert_eq!(estimate.plain_bytes, std::fs::metadata(&plain).unwrap().len());
        assert_eq!(estimate.bytes, estimate.plain_bytes, "{level:?}");
        assert!(saved.warnings.contains(&WriteWarning::CompressionNoGain), "{level:?}");
    }
}

#[test]
fn set_password_aes256_opens_with_password_only() {
    let dir = Temp::new("aes");
    let path = dir.pdf("aes");
    let password = "Güçlü-Şifre-ığü";
    let worker = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    set(&worker, SaveTarget::As(path.clone()), security(password)).unwrap();
    assert_eq!(
        Document::open(&path, None).err(),
        Some(CoreError::NeedsPassword)
    );
    assert_eq!(
        Document::open(&path, Some("yanlış")).err(),
        Some(CoreError::WrongPassword)
    );
    assert!(Document::open(&path, Some(password)).is_ok());
    let pdf = PdfDocument::open(path.to_str().unwrap()).unwrap();
    assert_eq!(
        pdf.metadata(MetadataName::Encryption).unwrap(),
        "Standard V5 R6 256-bit AES"
    );
}

#[test]
fn permissions_bits_written() {
    use mupdf::pdf::document::Permission;
    let dir = Temp::new("permissions");
    let path = dir.pdf("permissions");
    let worker = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    let saved = set(&worker, SaveTarget::As(path.clone()), security("izin")).unwrap();
    assert!(!saved.info.permissions.print);
    assert!(saved.info.permissions.copy);
    assert!(!saved.info.permissions.modify);
    let mut pdf = PdfDocument::open(path.to_str().unwrap()).unwrap();
    assert!(pdf.authenticate("izin").unwrap());
    assert_eq!(
        pdf.permissions().bits(),
        (Permission::COPY | Permission::ACCESSIBILITY).bits()
    );
}

#[test]
fn remove_password_opens_without() {
    let dir = Temp::new("remove");
    let path = dir.pdf("plain");
    let worker = DocWorker::spawn(fixture("forms_encrypted.pdf"), Some("test123".into())).unwrap();
    let saved = set(&worker, SaveTarget::As(path.clone()), Security::Remove).unwrap();
    assert!(!saved.info.encrypted);
    assert!(!saved.warnings.contains(&WriteWarning::EncryptionRemoved));
    assert!(Document::open(&path, None).is_ok());
}

#[test]
fn save_options_reencrypt_with_marks_and_fields() {
    let dir = Temp::new("combo");
    let path = dir.pdf("combo");
    let worker = DocWorker::spawn(fixture("forms_encrypted.pdf"), Some("test123".into())).unwrap();
    let field = worker
        .fields(0)
        .unwrap()
        .fields
        .into_iter()
        .find(|f| f.name == "adsoyad")
        .unwrap();
    let value = FieldValue::Text("Gizli Ad".into());
    worker.set_field(0, field.obj, value.clone()).unwrap();
    worker
        .apply_mark(
            0,
            MarkOp::Add(Mark::Note {
                at: PointPt { x: 28., y: 40. },
                text: "Denetim notu".into(),
                created: "2026-12-01T12:00:00Z".into(),
            }),
        )
        .unwrap();
    worker
        .save_with_options(
            SaveTarget::As(path.clone()),
            false,
            SaveOptions {
                compress: Some(CompressLevel::Balanced),
                security: Some(security("yeni")),
            },
        )
        .unwrap();
    let reopened = DocWorker::spawn(path, Some("yeni".into())).unwrap();
    assert!(reopened
        .fields(0)
        .unwrap()
        .fields
        .iter()
        .any(|f| f.name == "adsoyad" && f.value == value));
    assert!(reopened
        .marks(0)
        .unwrap()
        .marks
        .iter()
        .any(|m| matches!(&m.mark, Mark::Note { text, .. } if text == "Denetim notu")));
}

#[test]
#[cfg(windows)]
fn failed_place_keeps_old_password() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = Temp::new("place-failure");
    let path = dir.pdf("locked");
    std::fs::copy(fixture("forms_encrypted.pdf"), &path).unwrap();
    let worker = DocWorker::spawn(path.clone(), Some("test123".into())).unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(&path)
        .unwrap();
    assert_eq!(
        set(&worker, SaveTarget::Overwrite, security("yeni")).unwrap_err(),
        CoreError::Locked
    );
    drop(lock);
    assert!(worker.reload().is_ok());
    assert!(Document::open(&path, Some("test123")).is_ok());
    assert_eq!(
        Document::open(&path, Some("yeni")).err(),
        Some(CoreError::WrongPassword)
    );
}

#[test]
fn redaction_save_with_light_has_no_objstm() {
    let dir = Temp::new("light-redaction");
    let worker = DocWorker::spawn(fixture("redact_personal.pdf"), None).unwrap();
    let hits = worker.search("28491057310", 0, 1, 20).unwrap();
    assert!(!hits.is_empty());
    worker
        .apply_draft(DraftOp::Add(
            hits.into_iter()
                .flat_map(|h| h.rects.into_iter().map(move |r| (h.page, r, Fill::White)))
                .collect(),
        ))
        .unwrap();
    worker.erase().unwrap();
    let output = dir.pdf("redacted");
    let saved = worker
        .save_with_options(
            SaveTarget::As(output.clone()),
            false,
            compression(CompressLevel::Light),
        )
        .unwrap();
    assert!(saved.redaction_verified);
    assert!(!std::fs::read(output)
        .unwrap()
        .windows(b"/ObjStm".len())
        .any(|w| w == b"/ObjStm"));
}

#[test]
fn password_over_127_bytes_refused() {
    let dir = Temp::new("long");
    let worker = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    assert_eq!(
        set(
            &worker,
            SaveTarget::As(dir.pdf("long")),
            security(&"ş".repeat(64))
        )
        .unwrap_err(),
        CoreError::PasswordTooLong
    );
}

#[test]
fn password_nul_refused() {
    let dir = Temp::new("nul");
    let worker = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    assert_eq!(
        set(&worker, SaveTarget::As(dir.pdf("nul")), security("a\0b")).unwrap_err(),
        CoreError::PasswordInvalid
    );
}

#[test]
fn reencrypt_reopens_with_new_password() {
    let dir = Temp::new("reopen");
    let path = dir.pdf("locked");
    std::fs::copy(fixture("forms_encrypted.pdf"), &path).unwrap();
    let worker = DocWorker::spawn(path.clone(), Some("test123".into())).unwrap();
    assert!(matches!(
        set(&worker, SaveTarget::Overwrite, security("yeni")).unwrap(),
        pdf_core::SaveOutcome::Reopened(_)
    ));
    assert!(worker.info().user_password_required);
    assert!(worker.reload().is_ok());
    assert!(Document::open(&path, Some("yeni")).is_ok());
    assert_eq!(
        Document::open(&path, Some("test123")).err(),
        Some(CoreError::WrongPassword)
    );
}

#[test]
fn empty_user_password_restrictions_survive_resave_and_recovery() {
    let dir = Temp::new("empty");
    let path = dir.pdf("locked");
    let worker = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    set(&worker, SaveTarget::As(path.clone()), security("")).unwrap();
    drop(worker);
    let worker = DocWorker::spawn(path, None).unwrap();
    worker.save(SaveTarget::Overwrite).unwrap();
    let next = dir.pdf("next");
    worker.save(SaveTarget::As(next.clone())).unwrap();
    let recovery = dir.pdf("recovery");
    worker.write_recovery(recovery.clone()).unwrap();
    for file in [next, recovery] {
        let reopened = DocWorker::spawn(file, None).unwrap();
        assert!(reopened.info().encrypted);
        assert!(!reopened.info().user_password_required);
        assert!(!reopened.info().permissions.print);
        assert!(reopened.info().permissions.copy);
        assert!(!reopened.info().permissions.modify);
    }
}

#[test]
fn undo_then_save_keeps_encryption_policy() {
    let dir = Temp::new("undo");
    let worker = DocWorker::spawn(fixture("report.pdf"), None).unwrap();
    let mut pages = worker.pages().unwrap();
    assert!(pages.len() > 1);
    pages.reverse();
    worker.apply(pages).unwrap();
    set(
        &worker,
        SaveTarget::As(dir.pdf("encrypted")),
        security("yeni"),
    )
    .unwrap();
    assert!(worker.undo().unwrap().unwrap().encrypted);
    let recovery = dir.pdf("undo-recovery");
    worker.write_recovery(recovery.clone()).unwrap();
    assert!(Document::open(&recovery, Some("yeni")).is_ok());
    let output = dir.pdf("undo");
    worker.save(SaveTarget::As(output.clone())).unwrap();
    assert_eq!(
        Document::open(&output, None).err(),
        Some(CoreError::NeedsPassword)
    );
    assert!(Document::open(&output, Some("yeni")).is_ok());
    assert!(!worker.info().permissions.print);
}

#[test]
fn shared_resources_fonts_survive_rewrite() {
    use mupdf::{Buffer, Font};
    let dir = Temp::new("fonts");
    let input = dir.pdf("shared");
    photo(&input, 3);
    let with_text = dir.pdf("shared-text");
    {
        let mut pdf = PdfDocument::open(input.to_str().unwrap()).unwrap();
        let mut resources = pdf
            .find_page(0)
            .unwrap()
            .get_dict("Resources")
            .unwrap()
            .unwrap();
        let mut fonts = pdf.new_dict().unwrap();
        let font = Font::new("Helvetica").unwrap();
        fonts.dict_put("F1", pdf.add_font(&font).unwrap()).unwrap();
        resources.dict_put("Font", fonts).unwrap();
        let resources = if resources.is_indirect().unwrap() {
            resources
        } else {
            pdf.add_object(&resources).unwrap()
        };
        let xobjects = resources.get_dict("XObject").unwrap().unwrap();
        let name = xobjects.get_dict_key(0).unwrap().unwrap();
        let name = String::from_utf8(name.as_name().unwrap()).unwrap();
        for page_no in 0..3 {
            let contents = format!(
                "q 144 0 0 108 0 0 cm /{name} Do Q\nBT /F1 12 Tf 15 20 Td (Page {page_no}) Tj ET"
            );
            let contents = pdf
                .add_stream(
                    &Buffer::from_bytes(contents.as_bytes()).unwrap(),
                    None,
                    false,
                )
                .unwrap();
            let mut page = pdf.find_page(page_no).unwrap();
            page.dict_put("Resources", resources.try_clone().unwrap())
                .unwrap();
            page.dict_put("Contents", contents).unwrap();
            assert!(page
                .get_dict("Resources")
                .unwrap()
                .unwrap()
                .is_indirect()
                .unwrap());
        }
        pdf.save(with_text.to_str().unwrap()).unwrap();
    }
    for input in [
        with_text.clone(),
        fixture("report.pdf"),
        fixture("redact_100.pdf"),
    ] {
        let worker = DocWorker::spawn(input.clone(), None).unwrap();
        let texts = |w: &DocWorker| {
            (0..w.info().page_count)
                .map(|i| {
                    w.page_text(i)
                        .unwrap()
                        .into_iter()
                        .map(|line| line.chars.into_iter().map(|c| c.c).collect::<String>())
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        let before = texts(&worker);
        assert!(before.iter().all(|page| !page.is_empty()));
        let output = dir.pdf(&format!(
            "out-{}",
            input.file_stem().unwrap().to_string_lossy()
        ));
        let saved = worker
            .save_with_options(
                SaveTarget::As(output.clone()),
                false,
                compression(CompressLevel::Balanced),
            )
            .unwrap();
        if input == with_text {
            assert!(!saved.warnings.contains(&WriteWarning::CompressionNoGain));
            let output_pdf = PdfDocument::open(output.to_str().unwrap()).unwrap();
            for page_no in 0..3 {
                let font = output_pdf
                    .find_page(page_no)
                    .unwrap()
                    .get_dict("Resources")
                    .unwrap()
                    .unwrap()
                    .get_dict("Font")
                    .unwrap()
                    .unwrap()
                    .get_dict("F1")
                    .unwrap()
                    .unwrap();
                assert!(font.is_dict().unwrap());
            }
        }
        assert_eq!(before, texts(&worker), "{input:?}");
    }
}

#[test]
fn estimate_within_two_percent() {
    let dir = Temp::new("estimate");
    let worker = DocWorker::spawn(fixture("redact_scan_ocr.pdf"), None).unwrap();
    let before = worker.estimate_size(CompressLevel::Balanced).unwrap();
    worker
        .apply_mark(
            0,
            MarkOp::Add(Mark::Note {
                at: PointPt { x: 28., y: 40. },
                text: "Tahmine katılan not".into(),
                created: "2026-12-01T12:00:00Z".into(),
            }),
        )
        .unwrap();
    let estimated = worker.estimate_size(CompressLevel::Balanced).unwrap();
    assert!(estimated > before);
    let output = dir.pdf("compressed");
    worker
        .save_with_options(
            SaveTarget::As(output.clone()),
            false,
            compression(CompressLevel::Balanced),
        )
        .unwrap();
    let size = std::fs::metadata(output).unwrap().len();
    assert!(
        estimated.abs_diff(size) * 100 <= size * 2,
        "{estimated} vs {size}"
    );
}

#[test]
fn estimate_shared_images_within_two_percent() {
    let dir = Temp::new("estimate-shared");
    let path = dir.pdf("300");
    photo(&path, 300);
    for level in [CompressLevel::Balanced, CompressLevel::Strong] {
        check_large_estimate(&dir, &path, level, true, 2);
    }
}

#[test]
fn estimate_distinct_images_within_10_percent() {
    let dir = Temp::new("estimate-distinct");
    let path = dir.pdf("60");
    photo_pages(&path, 60, false);
    // Örneklem ilk 20 sayfa; sayfa başına farklı görsellerde sapma ~%2,7 (Task 3'teki sınır %10).
    check_large_estimate(&dir, &path, CompressLevel::Balanced, false, 10);
}

fn check_large_estimate(dir: &Temp, input: &Path, level: CompressLevel, timed: bool, max_percent: u64) {
    let worker = DocWorker::spawn(input.to_owned(), None).unwrap();
    let start = Instant::now();
    let estimated = worker.estimate_size(level).unwrap();
    let elapsed = start.elapsed();
    let output = dir.pdf(&format!("{level:?}"));
    let save_start = Instant::now();
    let saved = worker
        .save_with_options(SaveTarget::As(output.clone()), false, compression(level))
        .unwrap();
    let save_elapsed = save_start.elapsed();
    assert!(!saved.warnings.contains(&WriteWarning::CompressionNoGain));
    // Yük altında mutlak süre dalgalanır; tahmin aynı belgenin tam kaydından hızlı olmalı (3 sn tabanı, 10 sn üst sınır).
    assert!(!timed || elapsed < Duration::from_secs(3).max(save_elapsed).min(Duration::from_secs(10)), "{elapsed:?} vs save {save_elapsed:?}");
    let size = std::fs::metadata(output).unwrap().len();
    eprintln!("{level:?}: {estimated} vs {size}, {elapsed:?}, save {save_elapsed:?}");
    assert!(
        estimated.abs_diff(size) * 100 <= size * max_percent,
        "{estimated} vs {size}"
    );
}
