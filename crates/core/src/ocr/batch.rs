use super::OcrBackend;
use crate::batch_compress::PdfInput;
use crate::convert::path_stem;
use crate::names::unique_path_with_extension;
#[cfg(test)]
use crate::worker::VerifyHook;
use crate::{CoreError, DocWorker};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub enum OcrFileOutcome {
    Written {
        path: PathBuf,
        recognized: u32,
        failed: u32,
    },
    NoScannedPages,
    /// Taranmış sayfalar vardı ama hiçbiri tanınamadı; dosya yazılmaz.
    NoneRecognized { failed: u32 },
    Failed(CoreError),
}

pub enum OcrBatchProgress<'a> {
    Started {
        file: usize,
    },
    /// `total == 0`: sayfalar henüz sınıflandırılıyor ("hazırlanıyor").
    Page {
        file: usize,
        done: u32,
        total: u32,
    },
    Finished {
        file: usize,
        outcome: &'a OcrFileOutcome,
    },
}

pub struct OcrBatchResult {
    pub outcomes: Vec<OcrFileOutcome>,
    pub cancelled: bool,
}

pub fn ocr_pdfs(
    inputs: Vec<PdfInput>,
    dir: Option<&Path>,
    backend: &dyn OcrBackend,
    cancel: &Arc<AtomicBool>,
    emit: impl FnMut(OcrBatchProgress<'_>),
) -> OcrBatchResult {
    ocr_pdfs_with(inputs, dir, backend, cancel, #[cfg(test)] Arc::new(|_, _| {}), emit)
}

/// `verifying` (yalnız testlerde): çıktı doğrulanırken işçiden çağrılır (yayımlama yarışını kurmak için).
fn ocr_pdfs_with(
    inputs: Vec<PdfInput>,
    dir: Option<&Path>,
    backend: &dyn OcrBackend,
    cancel: &Arc<AtomicBool>,
    #[cfg(test)] verifying: VerifyHook,
    mut emit: impl FnMut(OcrBatchProgress<'_>),
) -> OcrBatchResult {
    let mut result = OcrBatchResult {
        outcomes: Vec::with_capacity(inputs.len()),
        cancelled: false,
    };
    for (file, input) in inputs.into_iter().enumerate() {
        if cancel.load(Relaxed) {
            result.cancelled = true;
            return result;
        }
        emit(OcrBatchProgress::Started { file });
        let outcome = match ocr_one(input, dir, backend, cancel, #[cfg(test)] &verifying, |done, total| {
            emit(OcrBatchProgress::Page { file, done, total });
        }) {
            Ok(outcome) => outcome,
            Err(CoreError::Cancelled) => {
                result.cancelled = true;
                return result;
            }
            Err(error) => OcrFileOutcome::Failed(error),
        };
        emit(OcrBatchProgress::Finished {
            file,
            outcome: &outcome,
        });
        result.outcomes.push(outcome);
    }
    // Yayımlamadan sonra gelen iptal çıktıyı geri almaz; yalnız sonucu işaretler.
    result.cancelled = cancel.load(Relaxed);
    result
}

fn ocr_one(
    input: PdfInput,
    dir: Option<&Path>,
    backend: &dyn OcrBackend,
    cancel: &Arc<AtomicBool>,
    #[cfg(test)] verifying: &VerifyHook,
    mut page: impl FnMut(u32, u32),
) -> Result<OcrFileOutcome, CoreError> {
    if let Some(password) = &input.password {
        crate::validate_password(password)?;
    }
    let stem = path_stem(&input.path)?;
    let source = input.path.clone();
    let worker = DocWorker::spawn(input.path, input.password)?;
    // İşin iptal bayrağı doğrudan işçiye verilir: sınıflandırma dahil her denetim onu görür.
    let outcome = worker.run_ocr(backend, cancel.clone(), |progress| {
        page(progress.done, progress.total)
    })?;
    // Yarım kalan dosya yazılmaz (belge içi OCR'dan farklı).
    if outcome.cancelled || cancel.load(Relaxed) {
        return Err(CoreError::Cancelled);
    }
    if outcome.total == 0 {
        return Ok(OcrFileOutcome::NoScannedPages);
    }
    if outcome.recognized == 0 {
        return Ok(OcrFileOutcome::NoneRecognized { failed: outcome.failed });
    }
    loop {
        let folder = dir
            .or_else(|| source.parent())
            .ok_or(CoreError::InvalidName)?;
        let path = unique_path_with_extension(folder, &stem, "-ocr", ".pdf");
        match worker.write_copy(path.clone(), cancel.clone(), #[cfg(test)] verifying.clone()) {
            Ok(_) => {
                return Ok(OcrFileOutcome::Written {
                    path,
                    recognized: outcome.recognized,
                    failed: outcome.failed,
                })
            }
            Err(CoreError::TargetExists) => continue,
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fake::FakeBackend;
    use super::super::job_tests::{fixture, SCAN, TEXT};
    use super::super::{OcrLine, OcrPage, OcrWord};
    use super::*;
    use crate::export_text::{export_pdfs, ExportFileOutcome, TextExport};
    use crate::workspace::Workspace;
    use mupdf::pdf::document::{Encryption, PdfWriteOptions, Permission};
    use mupdf::pdf::PdfDocument;
    use std::sync::atomic::AtomicU32;


    struct TestDir(PathBuf);
    impl TestDir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let id = NEXT.fetch_add(1, Relaxed);
            let path = std::env::temp_dir()
                .join(format!("yadatas-ocrbatch-{}-{id}", std::process::id()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        }
        fn count(&self) -> usize {
            self.0.read_dir().unwrap().count()
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn input(path: &Path) -> PdfInput {
        PdfInput {
            path: path.to_owned(),
            password: None,
        }
    }

    fn fake() -> FakeBackend {
        FakeBackend {
            page: OcrPage {
                lines: vec![OcrLine {
                    words: vec![OcrWord {
                        text: "iğne".into(),
                        rect: [10., 20., 60., 34.],
                    }],
                }],
                text_angle: None,
            },
            max_dimension: 300,
        }
    }

    struct Failing;
    impl OcrBackend for Failing {
        fn recognize(&self, _: &[u8], _: u32, _: u32, _: &std::sync::atomic::AtomicBool) -> Result<OcrPage, CoreError> {
            Err(CoreError::OcrUnavailable)
        }
        fn max_dimension(&self) -> u32 {
            300
        }
    }

    /// Tanıma çağrılarını sayar (iptalin işçiye ulaştığını göstermek için).
    struct Counting(std::sync::atomic::AtomicUsize);
    impl OcrBackend for Counting {
        fn recognize(&self, image: &[u8], w: u32, h: u32, cancel: &std::sync::atomic::AtomicBool) -> Result<OcrPage, CoreError> {
            self.0.fetch_add(1, Relaxed);
            fake().recognize(image, w, h, cancel)
        }
        fn max_dimension(&self) -> u32 {
            300
        }
    }

    fn run(inputs: Vec<PdfInput>, dir: Option<&Path>) -> OcrBatchResult {
        ocr_pdfs(inputs, dir, &fake(), &Arc::new(AtomicBool::new(false)), |_| {})
    }

    fn found(path: &Path) -> usize {
        DocWorker::spawn(path.to_owned(), None)
            .unwrap()
            .search("iğne", 0, 10, 10)
            .unwrap()
            .len()
    }

    #[test]
    fn ocr_batch_writes_ocr_suffix_and_keeps_source() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(SCAN, 1));
        let original = std::fs::read(&source).unwrap();
        let first = run(vec![input(&source)], Some(&dir.0));
        assert_eq!(
            first.outcomes,
            [OcrFileOutcome::Written {
                path: dir.0.join("scan-ocr.pdf"),
                recognized: 1,
                failed: 0
            }]
        );
        assert_eq!(found(&dir.0.join("scan-ocr.pdf")), 1);
        // Var olan çıktı yerinde kalır, yenisi " (2)" adını alır.
        let existing = std::fs::read(dir.0.join("scan-ocr.pdf")).unwrap();
        let second = run(vec![input(&source)], Some(&dir.0));
        assert!(matches!(&second.outcomes[0], OcrFileOutcome::Written { path, .. }
            if *path == dir.0.join("scan-ocr (2).pdf") && path.is_file()));
        assert_eq!(std::fs::read(dir.0.join("scan-ocr.pdf")).unwrap(), existing);
        assert_eq!(std::fs::read(source).unwrap(), original);
    }

    #[test]
    fn ocr_batch_skips_text_only_pdf_without_writing() {
        let dir = TestDir::new();
        let source = dir.file("text.pdf", &fixture(TEXT, 1));
        let result = run(vec![input(&source)], Some(&dir.0));
        assert_eq!(result.outcomes, [OcrFileOutcome::NoScannedPages]);
        assert_eq!(dir.count(), 1);
    }

    #[test]
    fn ocr_batch_encrypted_keeps_password_and_permissions() {
        let dir = TestDir::new();
        let plain = dir.file("plain.pdf", &fixture(SCAN, 1));
        let path = dir.0.join("secret.pdf");
        let doc = PdfDocument::open(plain.to_str().unwrap()).unwrap();
        let mut options = PdfWriteOptions::default();
        options
            .set_encryption(Encryption::Aes256)
            .set_user_password("user")
            .set_owner_password("owner")
            .set_permissions(Permission::PRINT);
        doc.save_with_options(path.to_str().unwrap(), options).unwrap();
        drop(doc);
        std::fs::remove_file(plain).unwrap();
        let permissions = Workspace::open(path.clone(), Some("user".into()))
            .unwrap()
            .info()
            .permissions;
        let result = run(
            vec![PdfInput {
                path,
                password: Some("user".into()),
            }],
            Some(&dir.0),
        );
        let [OcrFileOutcome::Written { path, .. }] = result.outcomes.as_slice() else {
            panic!("expected encrypted copy: {:?}", result.outcomes);
        };
        assert!(matches!(
            Workspace::open(path.clone(), None),
            Err(CoreError::NeedsPassword)
        ));
        assert_eq!(
            Workspace::open(path.clone(), Some("user".into()))
                .unwrap()
                .info()
                .permissions,
            permissions
        );
        assert!(Workspace::open(path.clone(), Some("owner".into())).is_ok());
    }

    #[test]
    fn ocr_batch_corrupt_fails_others_continue() {
        let dir = TestDir::new();
        let broken = dir.file("broken.pdf", b"broken");
        let scan = dir.file("scan.pdf", &fixture(SCAN, 1));
        let result = run(vec![input(&broken), input(&scan)], Some(&dir.0));
        assert!(matches!(
            result.outcomes.as_slice(),
            [OcrFileOutcome::Failed(CoreError::Corrupt), OcrFileOutcome::Written { .. }]
        ));
        assert!(!result.cancelled);
    }

    #[test]
    fn ocr_batch_cancel_leaves_no_partial_file() {
        let dir = TestDir::new();
        let first = dir.file("a.pdf", &fixture(SCAN, 3));
        let cancel = Arc::new(AtomicBool::new(false));
        let backend = Counting(Default::default());
        let result = ocr_pdfs(
            vec![input(&first)],
            Some(&dir.0),
            &backend,
            &cancel,
            |progress| {
                if matches!(progress, OcrBatchProgress::Page { done: 1, .. }) {
                    cancel.store(true, Relaxed);
                }
            },
        );
        assert!(result.cancelled);
        assert!(result.outcomes.is_empty());
        assert_eq!(dir.count(), 1);
        // İşçi iptali kendisi görür: kalan sayfalar tanınmaz.
        assert!(backend.0.load(Relaxed) < 3);
    }

    #[test]
    fn ocr_batch_cancel_during_classification_reaches_worker() {
        let dir = TestDir::new();
        let source = dir.file("a.pdf", &fixture(SCAN, 3));
        let cancel = Arc::new(AtomicBool::new(false));
        let backend = Counting(Default::default());
        // İlk olay `total == 0` ("hazırlanıyor"): sınıflandırma başlamadan iptal.
        let result = ocr_pdfs(vec![input(&source)], Some(&dir.0), &backend, &cancel, |progress| {
            if matches!(progress, OcrBatchProgress::Page { done: 0, total: 0, .. }) {
                cancel.store(true, Relaxed);
            }
        });
        assert!(result.cancelled);
        assert_eq!(backend.0.load(Relaxed), 0);
        assert_eq!(dir.count(), 1);
    }

    #[test]
    fn ocr_batch_cancel_before_placement_writes_nothing() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(SCAN, 1));
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        // Çıktı doğrulanırken (yayımlamadan önce) iptal.
        let result = ocr_pdfs_with(
            vec![input(&source)],
            Some(&dir.0),
            &fake(),
            &cancel,
            Arc::new(move |_, _| flag.store(true, Relaxed)),
            |_| {},
        );
        assert!(result.cancelled);
        assert!(result.outcomes.is_empty());
        assert_eq!(dir.count(), 1);
    }

    #[test]
    fn ocr_batch_cancel_at_last_verify_step_writes_nothing() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(SCAN, 1));
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        // Tek sayfa: (1, 1) doğrulamanın son adımıdır; iptal doğrulama ile yayımlama arasına düşer.
        let result = ocr_pdfs_with(
            vec![input(&source)],
            Some(&dir.0),
            &fake(),
            &cancel,
            Arc::new(move |done, total| {
                if done == total {
                    flag.store(true, Relaxed)
                }
            }),
            |_| {},
        );
        assert!(result.cancelled);
        assert!(result.outcomes.is_empty());
        assert_eq!(dir.count(), 1);
    }

    #[test]
    fn ocr_classification_stops_when_cancelled_on_preparing_event() {
        let dir = TestDir::new();
        let source = dir.file("a.pdf", &fixture(SCAN, 3));
        let cancel = Arc::new(AtomicBool::new(false));
        let worker = DocWorker::spawn(source, None).unwrap();
        let outcome = worker
            .run_ocr(&fake(), cancel.clone(), |progress| {
                if progress.total == 0 {
                    cancel.store(true, Relaxed);
                }
            })
            .unwrap();
        // Sınıflandırma döngüsü ilk sayfadan önce durur: hiç sayfa taranmadı.
        assert!(outcome.cancelled);
        assert_eq!(outcome.total, 0);
    }

    #[test]
    fn ocr_batch_cancel_after_placement_keeps_written_outcome() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(SCAN, 1));
        let cancel = Arc::new(AtomicBool::new(false));
        // Dosya yazıldıktan sonra (son girdi) iptal.
        let result = ocr_pdfs(vec![input(&source)], Some(&dir.0), &fake(), &cancel, |progress| {
            if matches!(progress, OcrBatchProgress::Finished { .. }) {
                cancel.store(true, Relaxed);
            }
        });
        assert!(result.cancelled);
        assert!(matches!(result.outcomes.as_slice(), [OcrFileOutcome::Written { path, .. }]
            if *path == dir.0.join("scan-ocr.pdf") && path.is_file()));
    }

    #[test]
    fn ocr_batch_name_taken_after_choice_is_never_overwritten() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(SCAN, 1));
        let taken = dir.0.join("scan-ocr.pdf");
        let hook_taken = taken.clone();
        // Ad seçildikten sonra, yayımlamadan önce başka bir işlem aynı adı alır.
        let result = ocr_pdfs_with(
            vec![input(&source)],
            Some(&dir.0),
            &fake(),
            &Arc::new(AtomicBool::new(false)),
            Arc::new(move |_, _| {
                if !hook_taken.exists() {
                    std::fs::write(&hook_taken, b"existing").unwrap();
                }
            }),
            |_| {},
        );
        assert_eq!(std::fs::read(&taken).unwrap(), b"existing");
        assert!(matches!(result.outcomes.as_slice(), [OcrFileOutcome::Written { path, .. }]
            if *path == dir.0.join("scan-ocr (2).pdf") && path.is_file()));
        assert_eq!(dir.count(), 3);
    }

    #[test]
    fn ocr_batch_output_dir_differs_from_source_folder() {
        let (from, to) = (TestDir::new(), TestDir::new());
        let source = from.file("scan.pdf", &fixture(SCAN, 1));
        let result = run(vec![input(&source)], Some(&to.0));
        assert!(matches!(result.outcomes.as_slice(), [OcrFileOutcome::Written { path, .. }]
            if *path == to.0.join("scan-ocr.pdf") && path.is_file()));
        assert_eq!(from.count(), 1);
    }

    #[test]
    fn ocr_batch_source_mode_writes_beside_each_source() {
        let (one, two) = (TestDir::new(), TestDir::new());
        let inputs = [&one, &two].map(|dir| input(&dir.file("source.pdf", &fixture(SCAN, 1))));
        let result = run(Vec::from(inputs), None);
        assert_eq!(result.outcomes.len(), 2);
        for (outcome, dir) in result.outcomes.iter().zip([&one, &two]) {
            assert!(matches!(outcome, OcrFileOutcome::Written { .. }));
            assert!(matches!(outcome, OcrFileOutcome::Written { path, .. }
                if *path == dir.0.join("source-ocr.pdf") && path.is_file()));
        }
    }

    #[test]
    fn ocr_batch_second_run_on_output_reports_no_scanned_pages() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(SCAN, 1));
        let first = run(vec![input(&source)], None);
        let [OcrFileOutcome::Written { path, .. }] = first.outcomes.as_slice() else {
            panic!("expected output");
        };
        let again = run(vec![input(path)], None);
        assert_eq!(again.outcomes, [OcrFileOutcome::NoScannedPages]);
        assert_eq!(dir.count(), 2);
    }

    #[test]
    fn ocr_batch_all_pages_failed_is_failed_and_writes_nothing() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(SCAN, 2));
        let result = ocr_pdfs(
            vec![input(&source)],
            Some(&dir.0),
            &Failing,
            &Arc::new(AtomicBool::new(false)),
            |_| {},
        );
        assert_eq!(result.outcomes, [OcrFileOutcome::Failed(CoreError::OcrUnavailable)]);
        assert_eq!(dir.count(), 1);
    }

    /// İlk `left` sayfayı tanır, sonra motor tükenir.
    struct Exhausting(std::sync::atomic::AtomicUsize, std::sync::atomic::AtomicUsize);
    impl OcrBackend for Exhausting {
        fn recognize(&self, image: &[u8], w: u32, h: u32, cancel: &AtomicBool) -> Result<OcrPage, CoreError> {
            self.1.fetch_add(1, Relaxed);
            self.0.try_update(Relaxed, Relaxed, |left| left.checked_sub(1)).map_err(|_| CoreError::OcrUnavailable)?;
            fake().recognize(image, w, h, cancel)
        }
        fn max_dimension(&self) -> u32 {
            300
        }
    }

    fn exhausting(left: usize) -> Exhausting {
        Exhausting(left.into(), 0.into())
    }

    #[test]
    fn exhausted_engine_stops_asking_and_leaves_an_unread_document_unchanged() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(SCAN, 3));
        let worker = DocWorker::spawn(source.clone(), None).unwrap();
        let (keys, backend) = (worker.info().keys, exhausting(0));
        assert_eq!(worker.run_ocr(&backend, Arc::default(), |_| {}).unwrap_err(), CoreError::OcrUnavailable);
        assert_eq!(backend.1.load(Relaxed), 1);
        assert_eq!(worker.info().keys, keys);
        assert!(!worker.info().can_undo);
        // Yarım iş bırakılmadı: yeni tanıma başlayabilir.
        assert_eq!(worker.run_ocr(&fake(), Arc::default(), |_| {}).unwrap().recognized, 3);

        let worker = DocWorker::spawn(source, None).unwrap();
        let backend = exhausting(1);
        let outcome = worker.run_ocr(&backend, Arc::default(), |_| {}).unwrap();
        assert_eq!((outcome.recognized, outcome.failed, outcome.total), (1, 2, 3));
        assert_eq!(backend.1.load(Relaxed), 2);
        assert_eq!(worker.search("iğne", 0, 3, 10).unwrap().len(), 1);
    }

    #[test]
    fn exhausted_engine_ends_batch_and_export_with_its_code() {
        let dir = TestDir::new();
        let inputs = |dir: &TestDir| ["a.pdf", "b.pdf", "c.pdf"].map(|name| input(&dir.file(name, &fixture(SCAN, 2)))).into();
        let backend = exhausting(1);
        let result = ocr_pdfs(inputs(&dir), Some(&dir.0), &backend, &Arc::default(), |_| {});
        assert!(matches!(&result.outcomes[0], OcrFileOutcome::Written { recognized: 1, failed: 1, .. }));
        assert_eq!(result.outcomes[1..], [0, 0].map(|_| OcrFileOutcome::Failed(CoreError::OcrUnavailable)));
        assert_eq!(dir.count(), 4);

        let dir = TestDir::new();
        for kind in [TextExport::Txt, TextExport::Docx] {
            let result = export_pdfs(inputs(&dir), kind, Some(&dir.0), Some(&exhausting(0)), &Arc::default(), |_| {});
            assert!(result.outcomes.iter().all(|o| *o == ExportFileOutcome::Failed(CoreError::OcrUnavailable)), "{:?}", result.outcomes);
        }
        // Yalnız kaynaklar: metinsiz dosya yazılmaz.
        assert_eq!(dir.count(), 3);
    }
}
