//! UDF → PDF toplu işi: her `.udf` için bir PDF; bir dosyanın hatası ötekileri durdurmaz.
use super::render::{render_udf_with, UdfFonts};
use super::sign::{read_signers, udf_meta};
use super::{read_package, UdfMeta};
use crate::convert::path_stem;
use crate::md_pdf::windows_fonts_dir;
use crate::names::unique_path_with_extension;
use crate::CoreError;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum UdfFileOutcome {
    Written(PathBuf),
    Failed(CoreError),
}

pub enum UdfProgress<'a> {
    Started { file: usize },
    Finished { file: usize, outcome: &'a UdfFileOutcome },
}

pub struct UdfResult {
    pub outcomes: Vec<UdfFileOutcome>,
    pub cancelled: bool,
}

/// `dir == None`: çıktı kaynağın yanına.
pub fn convert_udf(inputs: Vec<PathBuf>, dir: Option<&Path>, cancel: &Arc<AtomicBool>, mut emit: impl FnMut(UdfProgress<'_>)) -> UdfResult {
    let mut result = UdfResult { outcomes: Vec::with_capacity(inputs.len()), cancelled: false };
    if cancel.load(Relaxed) {
        result.cancelled = true;
        return result;
    }
    // Yazı tipleri bütün iş için bir kez okunur.
    let fonts = UdfFonts::load(&windows_fonts_dir());
    for (file, input) in inputs.iter().enumerate() {
        if cancel.load(Relaxed) {
            result.cancelled = true;
            return result;
        }
        emit(UdfProgress::Started { file });
        let outcome = match convert_one(input, dir, cancel, &fonts) {
            Ok(path) => UdfFileOutcome::Written(path),
            Err(CoreError::Cancelled) => {
                result.cancelled = true;
                return result;
            }
            Err(error) => UdfFileOutcome::Failed(error),
        };
        emit(UdfProgress::Finished { file, outcome: &outcome });
        result.outcomes.push(outcome);
    }
    result.cancelled = cancel.load(Relaxed);
    result
}

fn convert_one(input: &Path, dir: Option<&Path>, cancel: &AtomicBool, fonts: &UdfFonts) -> Result<PathBuf, CoreError> {
    let stem = path_stem(input)?;
    let package = read_package(input)?;
    // İmza okunamazsa PDF yine yazılır; yalnız imza bilgisi düşer.
    let meta = match package.sign.as_deref().map(read_signers) {
        Some(Ok(signers)) => udf_meta(&signers, package.verify_code.as_deref()),
        _ => UdfMeta::default(),
    };
    let folder = dir.or_else(|| input.parent()).ok_or(CoreError::InvalidName)?;
    let target = unique_path_with_extension(folder, &stem, "", ".pdf");
    Ok(render_udf_with(&package.content, &meta, &target, &stem, cancel, Some(&stem), fonts)?.path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mupdf::{Document, MetadataName};
    use std::sync::atomic::AtomicU32;

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("yadatas-udfb-{}-{}", std::process::id(), COUNTER.fetch_add(1, Relaxed)));
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fx(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/udf-sentetik").join(name)
    }

    fn run(names: &[&str], dir: &Dir, cancel: &Arc<AtomicBool>) -> UdfResult {
        convert_udf(names.iter().map(|n| fx(n)).collect(), Some(&dir.0), cancel, |_| {})
    }

    fn not_cancelled() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    #[test]
    fn batch_writes_and_fails_per_file() {
        let dir = Dir::new();
        let r = run(&["duz-dilekce.udf", "bozuk-zip.udf", "iki-imzali.udf"], &dir, &not_cancelled());
        assert!(!r.cancelled);
        assert!(matches!(r.outcomes[0], UdfFileOutcome::Written(_)));
        assert!(matches!(r.outcomes[1], UdfFileOutcome::Failed(CoreError::UdfOpenFailed)));
        let UdfFileOutcome::Written(path) = &r.outcomes[2] else { panic!("{:?}", r.outcomes[2]) };
        let doc = Document::open(path.to_str().unwrap()).unwrap();
        assert!(doc.metadata(MetadataName::Keywords).unwrap().contains("AB12CD34"));
    }

    #[test]
    fn turkish_spaced_name() {
        let dir = Dir::new();
        let r = run(&["Örnek Dilekçe ğüşıöç.udf"], &dir, &not_cancelled());
        let UdfFileOutcome::Written(path) = &r.outcomes[0] else { panic!() };
        assert_eq!(path.file_name().unwrap().to_string_lossy(), "Örnek Dilekçe ğüşıöç.pdf");
    }

    #[test]
    fn collision_gets_suffix() {
        let dir = Dir::new();
        std::fs::write(dir.0.join("duz-dilekce.pdf"), b"x").unwrap();
        let r = run(&["duz-dilekce.udf"], &dir, &not_cancelled());
        let UdfFileOutcome::Written(path) = &r.outcomes[0] else { panic!() };
        assert_eq!(path.file_name().unwrap().to_string_lossy(), "duz-dilekce (2).pdf");
    }

    #[test]
    fn cancel_midway() {
        let dir = Dir::new();
        let cancel = not_cancelled();
        let flag = cancel.clone();
        let inputs = vec![fx("duz-dilekce.udf"), fx("turkce.udf")];
        let r = convert_udf(inputs, Some(&dir.0), &cancel, |e| {
            if matches!(e, UdfProgress::Finished { file: 0, .. }) {
                flag.store(true, Relaxed);
            }
        });
        assert!(r.cancelled);
        assert_eq!(r.outcomes.len(), 1);
        let files: Vec<_> = std::fs::read_dir(&dir.0).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(files.len(), 1, "{files:?}");
    }
}
