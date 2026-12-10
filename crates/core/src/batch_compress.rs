use crate::convert::path_stem;
use crate::names::unique_path_with_extension;
use crate::produce::{write_compressed_copy, BatchWrite};
use crate::workspace::Workspace;
use crate::{CompressLevel, CoreError, SaveOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub struct PdfInput {
    pub path: PathBuf,
    pub password: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Written {
        path: PathBuf,
        before: u64,
        after: u64,
    },
    NoGain,
    Failed(CoreError),
}

pub enum Progress<'a> {
    Started {
        file: usize,
    },
    Verifying {
        file: usize,
        done: usize,
        total: usize,
    },
    Finished {
        file: usize,
        outcome: &'a Outcome,
    },
}

pub struct BatchResult {
    pub outcomes: Vec<Outcome>,
    pub cancelled: bool,
}

pub fn compress_pdfs(
    inputs: Vec<PdfInput>,
    level: CompressLevel,
    dir: Option<&Path>,
    english_names: bool,
    cancel: &AtomicBool,
    mut emit: impl FnMut(Progress<'_>),
) -> BatchResult {
    let suffix = if english_names {
        "-compressed"
    } else {
        "-sikistirilmis"
    };
    let mut outcomes = Vec::with_capacity(inputs.len());
    for (file, input) in inputs.into_iter().enumerate() {
        if cancel.load(Relaxed) {
            return BatchResult {
                outcomes,
                cancelled: true,
            };
        }
        emit(Progress::Started { file });
        if cancel.load(Relaxed) {
            return BatchResult {
                outcomes,
                cancelled: true,
            };
        }
        let result = compress_one(input, level, dir, suffix, cancel, |done, total| {
            emit(Progress::Verifying { file, done, total });
        });
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(CoreError::Cancelled) => {
                return BatchResult {
                    outcomes,
                    cancelled: true,
                }
            }
            Err(error) => Outcome::Failed(error),
        };
        emit(Progress::Finished {
            file,
            outcome: &outcome,
        });
        outcomes.push(outcome);
    }
    BatchResult {
        outcomes,
        cancelled: false,
    }
}

fn compress_one(
    input: PdfInput,
    level: CompressLevel,
    dir: Option<&Path>,
    suffix: &str,
    cancel: &AtomicBool,
    mut verifying: impl FnMut(usize, usize),
) -> Result<Outcome, CoreError> {
    if let Some(password) = &input.password {
        crate::validate_password(password)?;
    }
    let stem = path_stem(&input.path)?;
    let mut ws = Workspace::open(input.path, input.password)?;
    let (before, _) = ws.sources[ws.primary]
        .stamp
        .ok_or(CoreError::SourceChanged)?;
    let mut batch = BatchWrite {
        before,
        cancelled: cancel,
        check_source: true,
        verifying: &mut verifying,
    };
    loop {
        let folder = dir
            .or_else(|| ws.path().parent())
            .ok_or(CoreError::InvalidName)?;
        let path = unique_path_with_extension(folder, &stem, suffix, ".pdf");
        let mut req = ws.save_request(
            path.clone(),
            false,
            SaveOptions {
                compress: Some(level),
                security: None,
            },
        );
        req.allow_replace = false;
        match write_compressed_copy(&mut ws, req, &mut batch) {
            Ok(Some(after)) => {
                return Ok(Outcome::Written {
                    path,
                    before,
                    after,
                })
            }
            Ok(None) => return Ok(Outcome::NoGain),
            Err(CoreError::TargetExists) => continue,
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{compress_pdfs, Outcome, PdfInput, Progress};
    use crate::{workspace::Workspace, CompressLevel, CoreError};
    use mupdf::pdf::document::{Encryption, PdfWriteOptions, Permission};
    use mupdf::pdf::PdfDocument;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(name)
    }

    struct TestDir(PathBuf);
    impl TestDir {
        fn new(tag: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("yadatas-batch-{tag}-{}", std::process::id()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for TestDir {
        fn drop(&mut self) {
            for file in self.0.read_dir().unwrap().flatten() {
                let _ = std::fs::remove_file(file.path());
            }
            let _ = std::fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn writes_smaller_copy_with_sizes_after_corrupt_input_and_keeps_collision() {
        let dir = TestDir::new("mixed");
        let corrupt = dir.path().join("broken.pdf");
        std::fs::write(&corrupt, b"broken").unwrap();
        let existing = dir.path().join("redact_scan_ocr-sikistirilmis.pdf");
        let mut collided = false;
        let pdf = fixture("redact_scan_ocr.pdf");
        let original = std::fs::read(&pdf).unwrap();
        let result = compress_pdfs(
            vec![
                PdfInput {
                    path: corrupt,
                    password: None,
                },
                PdfInput {
                    path: pdf.clone(),
                    password: None,
                },
            ],
            CompressLevel::Balanced,
            Some(dir.path()),
            false,
            &AtomicBool::new(false),
            |progress| {
                if !collided && matches!(progress, Progress::Verifying { file: 1, .. }) {
                    std::fs::write(&existing, b"existing").unwrap();
                    collided = true;
                }
            },
        );
        assert!(matches!(
            result.outcomes[0],
            Outcome::Failed(CoreError::Corrupt)
        ));
        let Outcome::Written {
            before,
            after,
            ref path,
        } = result.outcomes[1]
        else {
            panic!("expected a compressed copy");
        };
        assert_eq!(
            path,
            &dir.path().join("redact_scan_ocr-sikistirilmis (2).pdf")
        );
        assert_eq!(before, original.len() as u64);
        assert_eq!(after, path.metadata().unwrap().len());
        assert!(after < before);
        assert_eq!(std::fs::read(pdf).unwrap(), original);
        assert_eq!(std::fs::read(existing).unwrap(), b"existing");
    }

    #[test]
    fn no_gain_creates_no_file() {
        let dir = TestDir::new("no-gain");
        let path = dir.path().join("small.pdf");
        // Boş sayfada nesne akışı ek yük getirir; yeni belgede rastgele /ID de yoktur.
        let mut doc = PdfDocument::new();
        doc.new_page(mupdf::Size::A4).unwrap();
        let options = crate::produce::final_options(false, false);
        doc.save_with_options(path.to_str().unwrap(), options)
            .unwrap();
        drop(doc);
        let result = compress_pdfs(
            vec![PdfInput {
                path,
                password: None,
            }],
            CompressLevel::Light,
            Some(dir.path()),
            true,
            &AtomicBool::new(false),
            |_| {},
        );
        assert_eq!(result.outcomes, [Outcome::NoGain]);
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn source_mode_writes_each_copy_beside_its_source() {
        let first = TestDir::new("source-first");
        let second = TestDir::new("source-second");
        let fixture = fixture("redact_scan_ocr.pdf");
        let inputs = [&first, &second].map(|dir| {
            let path = dir.path().join("source.pdf");
            std::fs::copy(&fixture, &path).unwrap();
            PdfInput {
                path,
                password: None,
            }
        });
        let result = compress_pdfs(
            Vec::from(inputs),
            CompressLevel::Balanced,
            None,
            true,
            &AtomicBool::new(false),
            |_| {},
        );
        assert_eq!(result.outcomes.len(), 2);
        for (outcome, dir) in result.outcomes.iter().zip([&first, &second]) {
            assert!(matches!(outcome, Outcome::Written { path, .. }
                if *path == dir.path().join("source-compressed.pdf") && path.is_file()));
        }
    }

    #[test]
    fn incremental_revisions_count_toward_batch_gain() {
        let dir = TestDir::new("incremental");
        let path = dir.path().join("revisions.pdf");
        let filename = path.to_str().unwrap();
        // Boş sayfanın nesne akışı düz yazımdan büyük, artımlı geçmişten küçüktür.
        let mut doc = PdfDocument::new();
        doc.new_page(mupdf::Size::A4).unwrap();
        let options = crate::produce::final_options(false, false);
        doc.save_with_options(filename, options).unwrap();
        drop(doc);
        let base_size = path.metadata().unwrap().len();
        let mut incremental = PdfWriteOptions::default();
        incremental.set_incremental(true);
        for revision in 0..20 {
            let mut doc = PdfDocument::open(filename).unwrap();
            let mut page = doc.find_page(0).unwrap();
            let text = format!("{revision}-{}", "history".repeat(1024));
            let value = doc.new_string(&text).unwrap();
            let revision = doc.add_object(&value).unwrap();
            page.dict_put("BatchTest", revision).unwrap();
            doc.save_with_options(filename, incremental).unwrap();
        }
        let doc = PdfDocument::open(filename).unwrap();
        let mut page = doc.find_page(0).unwrap();
        page.dict_delete("BatchTest").unwrap();
        doc.save_with_options(filename, incremental).unwrap();
        drop(page);
        drop(doc);
        let original = std::fs::read(&path).unwrap();
        let before = original.len() as u64;
        assert_eq!(
            original
                .windows(5)
                .filter(|window| *window == b"%%EOF")
                .count(),
            22
        );
        assert!(before > base_size + 100_000, "{base_size} → {before}");
        let cancel = AtomicBool::new(false);
        let ws = Workspace::open(path.clone(), None).unwrap();
        let request = ws.save_request(
            dir.path().join("plain.pdf"),
            false,
            crate::SaveOptions {
                compress: Some(CompressLevel::Light),
                security: None,
            },
        );
        let plain = crate::produce::estimate(&ws, request, false, &cancel)
            .unwrap()
            .plain_bytes;
        drop(ws);

        let result = compress_pdfs(
            vec![PdfInput {
                path: path.clone(),
                password: None,
            }],
            CompressLevel::Light,
            Some(dir.path()),
            true,
            &cancel,
            |_| {},
        );
        let [Outcome::Written { before: source, after, .. }] = result.outcomes.as_slice() else {
            panic!("expected a compressed copy: {:?}", result.outcomes);
        };
        assert_eq!(*source, before);
        assert!(plain <= *after && *after < before, "{plain} <= {after} < {before}");
        assert_eq!(std::fs::read(path).unwrap(), original);
    }

    #[test]
    fn changed_source_fails_during_verification_and_later_files_continue() {
        use std::io::Write;
        let dir = TestDir::new("changed");
        let changed = dir.path().join("changed.pdf");
        let original = fixture("redact_scan_ocr.pdf");
        std::fs::copy(&original, &changed).unwrap();
        let mut modified = false;
        let result = compress_pdfs(
            vec![
                PdfInput {
                    path: changed.clone(),
                    password: None,
                },
                PdfInput {
                    path: original,
                    password: None,
                },
            ],
            CompressLevel::Balanced,
            Some(dir.path()),
            true,
            &AtomicBool::new(false),
            |progress| {
                if !modified && matches!(progress, Progress::Verifying { file: 0, .. }) {
                    std::fs::OpenOptions::new()
                        .append(true)
                        .open(&changed)
                        .unwrap()
                        .write_all(b"\n% changed\n")
                        .unwrap();
                    modified = true;
                }
            },
        );
        assert!(modified);
        assert!(matches!(
            result.outcomes.as_slice(),
            [
                Outcome::Failed(CoreError::SourceChanged),
                Outcome::Written { .. }
            ]
        ));
        assert_eq!(dir.path().read_dir().unwrap().count(), 2);
    }

    #[test]
    fn verification_progress_reaches_total_before_finishing() {
        let dir = TestDir::new("progress");
        let mut last_page = None;
        let result = compress_pdfs(
            vec![PdfInput {
                path: fixture("redact_scan_ocr.pdf"),
                password: None,
            }],
            CompressLevel::Balanced,
            Some(dir.path()),
            true,
            &AtomicBool::new(false),
            |progress| match progress {
                Progress::Verifying { done, total, .. } => last_page = Some((done, total)),
                Progress::Finished { .. } => {
                    assert!(matches!(last_page, Some((done, total)) if done > 0 && done == total))
                }
                Progress::Started { .. } => (),
            },
        );
        assert!(matches!(
            result.outcomes.as_slice(),
            [Outcome::Written { .. }]
        ));
    }

    #[test]
    fn encrypted_copy_keeps_password_and_permissions() {
        let dir = TestDir::new("encrypted");
        let path = dir.path().join("secret.pdf");
        let doc = PdfDocument::open(fixture("redact_scan_ocr.pdf").to_str().unwrap()).unwrap();
        let mut options = PdfWriteOptions::default();
        options
            .set_encryption(Encryption::Aes256)
            .set_user_password("user")
            .set_owner_password("owner")
            .set_permissions(Permission::PRINT);
        doc.save_with_options(path.to_str().unwrap(), options)
            .unwrap();
        drop(doc);
        let permissions = Workspace::open(path.clone(), Some("user".into()))
            .unwrap()
            .info()
            .permissions;
        let result = compress_pdfs(
            vec![PdfInput {
                path,
                password: Some("user".into()),
            }],
            CompressLevel::Balanced,
            Some(dir.path()),
            true,
            &AtomicBool::new(false),
            |_| {},
        );
        let Outcome::Written { ref path, .. } = result.outcomes[0] else {
            panic!("expected encrypted copy");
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
    fn wrong_password_fails_only_that_file() {
        let dir = TestDir::new("wrong-password");
        let path = dir.path().join("secret.pdf");
        let original = fixture("redact_scan_ocr.pdf");
        let doc = PdfDocument::open(original.to_str().unwrap()).unwrap();
        let mut options = PdfWriteOptions::default();
        options
            .set_encryption(Encryption::Aes256)
            .set_user_password("user");
        doc.save_with_options(path.to_str().unwrap(), options)
            .unwrap();
        drop(doc);
        let result = compress_pdfs(
            vec![
                PdfInput {
                    path,
                    password: Some("wrong".into()),
                },
                PdfInput {
                    path: original,
                    password: None,
                },
            ],
            CompressLevel::Balanced,
            Some(dir.path()),
            true,
            &AtomicBool::new(false),
            |_| {},
        );
        assert!(matches!(
            result.outcomes.as_slice(),
            [
                Outcome::Failed(CoreError::WrongPassword),
                Outcome::Written { .. }
            ]
        ));
        assert_eq!(dir.path().read_dir().unwrap().count(), 2);
    }

    #[test]
    fn cancellation_during_verification_cleans_current_file_and_keeps_finished_file() {
        let dir = TestDir::new("cancel");
        let cancel = AtomicBool::new(false);
        let input = || PdfInput {
            path: fixture("redact_scan_ocr.pdf"),
            password: None,
        };
        let result = compress_pdfs(
            vec![input(), input()],
            CompressLevel::Balanced,
            Some(dir.path()),
            true,
            &cancel,
            |progress| {
                if matches!(progress, Progress::Verifying { file: 1, .. }) {
                    cancel.store(true, Relaxed);
                }
            },
        );
        assert!(result.cancelled);
        assert!(matches!(
            result.outcomes.as_slice(),
            [Outcome::Written { .. }]
        ));
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
        assert!(dir.path().join("redact_scan_ocr-compressed.pdf").is_file());
    }
}
