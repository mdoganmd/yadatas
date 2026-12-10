//! Markdown → PDF toplu işi: her `.md` için bir PDF; bir dosyanın hatası ötekileri durdurmaz.
use super::markdown::{markdown_to_html_cancellable, markdown_to_html_text, read_markdown};
use super::story::{render_html_with, windows_fonts_dir, Fonts};
use super::PageSetup;
use crate::convert::path_stem;
use crate::names::unique_path_with_extension;
use crate::produce::{create_temp_file, io_err, rename_err};
use crate::CoreError;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum MdFileOutcome {
    Written { path: PathBuf, failed_images: u32, web_images: u32, decoded_1254: bool, empty: bool, overflowed_tables: u32 },
    Failed(CoreError),
}

pub enum MdProgress<'a> {
    Started { file: usize },
    Finished { file: usize, outcome: &'a MdFileOutcome },
}

pub struct MdResult {
    pub outcomes: Vec<MdFileOutcome>,
    pub cancelled: bool,
}

/// `dir == None`: çıktı kaynağın yanına. Sayfa olayı yok; arayüz belirsiz çubuk gösterir.
pub fn convert_markdown(
    inputs: Vec<PathBuf>,
    setup: PageSetup,
    dir: Option<&Path>,
    cancel: &Arc<AtomicBool>,
    mut emit: impl FnMut(MdProgress<'_>),
) -> MdResult {
    let mut result = MdResult { outcomes: Vec::with_capacity(inputs.len()), cancelled: false };
    // Yazı tipleri (~10 MB) bütün iş için bir kez okunur.
    if cancel.load(Relaxed) {
        result.cancelled = true;
        return result;
    }
    let fonts_dir = windows_fonts_dir();
    let fonts = Fonts::load(&fonts_dir);
    // Onay kutusu glif sınaması (Segoe UI Symbol) yazı tipleriyle birlikte bir kez yapılır.
    let mut symbols = None;
    for (file, input) in inputs.iter().enumerate() {
        if cancel.load(Relaxed) {
            result.cancelled = true;
            return result;
        }
        emit(MdProgress::Started { file });
        let outcome = match convert_one(input, setup, dir, cancel, &fonts, &fonts_dir, &mut symbols) {
            Ok(outcome) => outcome,
            Err(CoreError::Cancelled) => {
                result.cancelled = true;
                return result;
            }
            Err(error) => MdFileOutcome::Failed(error),
        };
        emit(MdProgress::Finished { file, outcome: &outcome });
        result.outcomes.push(outcome);
    }
    result.cancelled = cancel.load(Relaxed);
    result
}

fn convert_one(
    input: &Path,
    setup: PageSetup,
    dir: Option<&Path>,
    cancel: &AtomicBool,
    fonts: &Fonts,
    fonts_dir: &Path,
    symbols: &mut Option<bool>,
) -> Result<MdFileOutcome, CoreError> {
    let stem = path_stem(input)?;
    let source = read_markdown(input)?;
    if cancel.load(Relaxed) {
        return Err(CoreError::Cancelled);
    }
    // Göreli resim yolları .md'nin klasörüne göre çözülür; `canonicalize` ağ yolunu açabileceği için `absolute`.
    let md_dir = std::path::absolute(input).map_err(|e| io_err(&e))?.parent().map(Path::to_path_buf).ok_or(CoreError::InvalidName)?;
    let mut doc = markdown_to_html_cancellable(&source.text, &md_dir, fonts_dir, cancel, symbols)?;
    let empty = doc.blank;
    let images = doc.story_images();
    let folder = dir.or_else(|| input.parent()).ok_or(CoreError::InvalidName)?;
    let target = unique_path_with_extension(folder, &stem, "", ".pdf");
    let title = doc.title.as_deref().unwrap_or(&stem);
    let stats = render_html_with(&doc.html, setup, &images, &target, title, cancel, fonts, Some(&stem))?;
    Ok(MdFileOutcome::Written {
        path: stats.path,
        failed_images: doc.failed_images,
        web_images: doc.web_images,
        decoded_1254: source.decoded_1254,
        empty,
        overflowed_tables: stats.overflowed_tables,
    })
}

/// Bellekteki metinden PDF (kayıt penceresi üzerine yazmayı onayladı): aynı klasörde geçici dosyaya çizilir, sonra yerini alır.
pub fn markdown_text_to_pdf(text: &str, md_dir: Option<&Path>, setup: PageSetup, out: &Path, cancel: &AtomicBool) -> Result<MdFileOutcome, CoreError> {
    let fonts_dir = windows_fonts_dir();
    let fonts = Fonts::load(&fonts_dir);
    let mut doc = markdown_to_html_text(text, md_dir, &fonts_dir, cancel)?;
    let empty = doc.blank;
    let images = doc.story_images();
    let stem = out.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let title = doc.title.as_deref().unwrap_or(&stem);
    // `render_story` var olan hedefi reddeder: benzersiz geçici ad ayrılır, dosya silinir, çizim oraya yapılır.
    let (mut tmp, file) = create_temp_file(out)?;
    drop(file);
    std::fs::remove_file(&tmp.path).map_err(|e| io_err(&e))?;
    let stats = render_html_with(&doc.html, setup, &images, &tmp.path, title, cancel, &fonts, None)?;
    std::fs::rename(&tmp.path, out).map_err(|e| rename_err(&e, out))?;
    tmp.disarm();
    Ok(MdFileOutcome::Written {
        path: out.to_path_buf(),
        failed_images: doc.failed_images,
        web_images: doc.web_images,
        decoded_1254: false,
        empty,
        overflowed_tables: stats.overflowed_tables,
    })
}
