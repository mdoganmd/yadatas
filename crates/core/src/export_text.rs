//! PDF → Word (.docx) ve PDF → metin (.txt). Taranmış sayfalar belleğe alınmış kopyada OCR'lanır; kaynak dosya değişmez.
use crate::batch_compress::PdfInput;
use crate::convert::{path_stem, publish};
use crate::names::unique_path_with_extension;
use crate::ocr::{classify_page, scan_like, OcrBackend, OcrLang, OcrLangs, OcrOutcome, PageScan};
use crate::produce::create_temp_file;
use crate::md_export::publish::{publish_markdown, Staging};
use crate::md_export::{kept_images, page_model, page_model_with, to_markdown, Block, ImageSink, MdOptions, MdPages};
use crate::text::is_allowed_external;
use crate::workspace::Workspace;
use crate::{CoreError, DocWorker};
use mupdf::text_page::TextBlockType;
use mupdf::{ColorParams, Colorspace, Device, DocumentWriter, Font, Matrix, Text, TextPageFlags};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextExport {
    Docx,
    Txt,
    Markdown { strip_headers: bool },
}

impl TextExport {
    fn extension(self) -> &'static str {
        match self {
            Self::Docx => ".docx",
            Self::Txt => ".txt",
            Self::Markdown { .. } => ".md",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExportFileOutcome {
    /// `ocr_failed`: tanınamayan sayfa sayısı; dosya yine de yazılır.
    /// `empty`: çıktıya boşluk dışı metin de resim de girmedi (ör. OCR kapalıyken yalnız taranmış sayfalar).
    /// `failed_images`: çıkarılamayan resim sayısı (yalnız Markdown; öbür türlerde 0).
    Written { path: PathBuf, ocr_pages: u32, ocr_failed: u32, empty: bool, failed_images: u32 },
    Failed(CoreError),
}

pub enum ExportProgress<'a> {
    Started {
        file: usize,
    },
    /// OCR aşaması; `total == 0`: sayfalar henüz sınıflandırılıyor ("hazırlanıyor").
    Page {
        file: usize,
        done: u32,
        total: u32,
    },
    /// OCR açık, sayfalar sınıflandı ve tanınacak sayfa yok: bundan sonra yalnız olaysız dışa aktarma sürer.
    NoOcrTargets {
        file: usize,
    },
    Finished {
        file: usize,
        outcome: &'a ExportFileOutcome,
    },
}

pub struct ExportResult {
    pub outcomes: Vec<ExportFileOutcome>,
    pub cancelled: bool,
    /// OCR kapalıysa boştur.
    pub missing_langs: Vec<OcrLang>,
}

/// `ocr == None`: "Taranmış sayfaları OCR ile tanı" kapalı.
pub fn export_pdfs(
    inputs: Vec<PdfInput>,
    kind: TextExport,
    dir: Option<&Path>,
    ocr: Option<(&dyn OcrBackend, OcrLangs)>,
    cancel: &Arc<AtomicBool>,
    emit: impl FnMut(ExportProgress<'_>),
) -> ExportResult {
    export_pdfs_named(inputs, kind, dir, false, ocr, cancel, emit)
}

/// `english_names`: Markdown resim klasörü `_images` (yoksa `_gorseller`).
pub fn export_pdfs_named(
    inputs: Vec<PdfInput>,
    kind: TextExport,
    dir: Option<&Path>,
    english_names: bool,
    ocr: Option<(&dyn OcrBackend, OcrLangs)>,
    cancel: &Arc<AtomicBool>,
    emit: impl FnMut(ExportProgress<'_>),
) -> ExportResult {
    export_pdfs_with(inputs, kind, dir, english_names, ocr, cancel, #[cfg(test)] &|_| None, #[cfg(test)] &|| {}, emit)
}

/// `before_write` (yalnız testlerde): geçici dosya yaratıldıktan sonra yazımdan önce çağrılır; döndürdüğü tutamak yazım bitene kadar yaşar.
/// `after_write` (yalnız testlerde): yazım bittikten sonra, yayımlamadan önce çağrılır.
#[allow(clippy::too_many_arguments)] // test-only hooks add two parameters
fn export_pdfs_with(
    inputs: Vec<PdfInput>,
    kind: TextExport,
    dir: Option<&Path>,
    english_names: bool,
    ocr: Option<(&dyn OcrBackend, OcrLangs)>,
    cancel: &Arc<AtomicBool>,
    #[cfg(test)] before_write: &dyn Fn(&Path) -> Option<std::fs::File>,
    #[cfg(test)] after_write: &dyn Fn(),
    mut emit: impl FnMut(ExportProgress<'_>),
) -> ExportResult {
    let mut result = ExportResult {
        outcomes: Vec::with_capacity(inputs.len()),
        cancelled: false,
        missing_langs: ocr.map(|(_, langs)| OcrOutcome::with_languages(langs).missing_langs).unwrap_or_default(),
    };
    for (file, input) in inputs.into_iter().enumerate() {
        if cancel.load(Relaxed) {
            result.cancelled = true;
            return result;
        }
        emit(ExportProgress::Started { file });
        let outcome = match export_one(input, kind, dir, english_names, ocr, cancel, #[cfg(test)] before_write, #[cfg(test)] after_write, |page| {
            emit(match page {
                Some((done, total)) => ExportProgress::Page { file, done, total },
                None => ExportProgress::NoOcrTargets { file },
            });
        }) {
            Ok(outcome) => outcome,
            Err(CoreError::Cancelled) => {
                result.cancelled = true;
                return result;
            }
            Err(error) => ExportFileOutcome::Failed(error),
        };
        emit(ExportProgress::Finished { file, outcome: &outcome });
        result.outcomes.push(outcome);
    }
    // Yayımlamadan sonra gelen iptal çıktıyı geri almaz; yalnız sonucu işaretler.
    result.cancelled = cancel.load(Relaxed);
    result
}

#[allow(clippy::too_many_arguments)] // test-only hooks add two parameters
fn export_one(
    input: PdfInput,
    kind: TextExport,
    dir: Option<&Path>,
    english_names: bool,
    ocr: Option<(&dyn OcrBackend, OcrLangs)>,
    cancel: &Arc<AtomicBool>,
    #[cfg(test)] before_write: &dyn Fn(&Path) -> Option<std::fs::File>,
    #[cfg(test)] after_write: &dyn Fn(),
    mut page: impl FnMut(Option<(u32, u32)>), // None: tanınacak sayfa yok
) -> Result<ExportFileOutcome, CoreError> {
    if let Some(password) = &input.password {
        crate::validate_password(password)?;
    }
    let stem = path_stem(&input.path)?;
    let source = input.path.clone();
    let worker = DocWorker::spawn(input.path, input.password)?;
    let (mut ocr_pages, mut ocr_failed) = (0, 0);
    if let Some((backend, langs)) = ocr {
        // OCR yalnız bellekteki belgede yürür; hiçbir yere kaydedilmez.
        let outcome = worker.run_ocr(backend, langs, cancel.clone(), |progress| page(Some((progress.done, progress.total))))?;
        if outcome.cancelled {
            return Err(CoreError::Cancelled);
        }
        if outcome.total == 0 {
            page(None);
        }
        (ocr_pages, ocr_failed) = (outcome.recognized, outcome.failed);
    }
    if cancel.load(Relaxed) {
        return Err(CoreError::Cancelled);
    }
    let folder = dir.or_else(|| source.parent()).ok_or(CoreError::InvalidName)?;
    if let TextExport::Markdown { strip_headers } = kind {
        let mut staging = Staging::create(folder)?;
        let md = worker.export_markdown(staging.path().to_owned(), cancel.clone())?;
        let empty = to_markdown(&md.pages, &MdOptions { strip_headers, images_dir: String::new() }).trim().is_empty();
        // Üst/alt bilgi sayılıp ayıklanan resim (her sayfadaki logo) dosyası da klasörden çıkar; kimse ona bağlanmaz.
        let kept = kept_images(&md.pages, strip_headers);
        prune_images(staging.path(), &kept)?;
        let path = publish_markdown(&md.pages, strip_headers, (!kept.is_empty()).then(|| staging.path()), folder, &stem, english_names, cancel)?;
        // Klasör son adına taşındı; resimsizse boş özel klasör `Drop`ta silinir.
        if !kept.is_empty() {
            staging.disarm();
        }
        return Ok(ExportFileOutcome::Written { path, ocr_pages, ocr_failed, empty, failed_images: md.failed });
    }
    let extension = kind.extension();
    let target = unique_path_with_extension(folder, &stem, "", extension);
    // Geçici dosya hedefle aynı klasörde; düşünce silinir (hata ya da iptalde artık kalmaz).
    let (tmp, file) = create_temp_file(&target)?;
    drop(file);
    #[cfg(test)]
    let _guard = before_write(&tmp.path);
    let has_content = worker.export_text(kind, tmp.path.clone(), cancel.clone())?;
    #[cfg(test)]
    after_write();
    let path = publish(tmp, target, folder, &stem, "", extension, cancel)?;
    Ok(ExportFileOutcome::Written { path, ocr_pages, ocr_failed, empty: !has_content, failed_images: 0 })
}

/// Klasörde yalnız `kept` dosyaları kalır.
fn prune_images(dir: &Path, kept: &[String]) -> Result<(), CoreError> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(()) };
    for entry in entries.flatten() {
        if !kept.iter().any(|name| entry.file_name().to_str() == Some(name)) {
            std::fs::remove_file(entry.path()).map_err(|e| crate::file_io_error(&e))?;
        }
    }
    Ok(())
}

fn export_failed<E>(_: E) -> CoreError {
    CoreError::Internal("export failed".into())
}

impl Workspace {
    /// Dönen değer: çıktıda boşluk dışı metin ya da resim var mı.
    pub(crate) fn export_text(&self, kind: TextExport, target: &Path, cancel: &AtomicBool) -> Result<bool, CoreError> {
        match kind {
            TextExport::Docx => self.export_docx(target, cancel),
            TextExport::Txt => self.export_txt(target, cancel),
            // Markdown çıktısı yayımlanana kadar bilinmeyen bir klasör adına bağlıdır: `export_markdown` ara modeli verir.
            TextExport::Markdown { .. } => Err(CoreError::Internal("markdown uses export_markdown".into())),
        }
    }

    /// Her sayfayı dışa aktarma anındaki sınıfına göre ara modele çevirir (3B kuralı); resimler `image_dir` içine yazılır.
    pub(crate) fn export_markdown(&self, image_dir: &Path, cancel: &AtomicBool) -> Result<MdPages, CoreError> {
        let mut sink = ImageSink::new(image_dir);
        let mut pages = Vec::with_capacity(self.list.len());
        for index in 0..self.list.len() as u32 {
            if cancel.load(Relaxed) {
                return Err(CoreError::Cancelled);
            }
            let page_ref = self.page_ref(index)?;
            let doc = &self.sources[page_ref.source as usize].doc;
            let page = doc.inner.load_page(page_ref.page as i32).map_err(export_failed)?;
            let links = page
                .links()
                .map_err(export_failed)?
                .filter(|link| link.dest.is_none() && is_allowed_external(&link.uri))
                .map(|link| (link.bounds, link.uri))
                .collect::<Vec<_>>();
            let model = match classify_page(doc, page_ref.page)? {
                PageScan::Text => page_model(&page, &links, &mut sink)?,
                PageScan::AlreadyOcr if !scan_like(doc, page_ref.page)? => page_model(&page, &links, &mut sink)?,
                // Tanınmış tarama (kaynaktaki ya da bellekteki OCR): görünür + OCR metni, resim yok.
                PageScan::AlreadyOcr => {
                    sink.set_skip(true);
                    let model = page_model_with(&page, &links, &mut sink, true);
                    sink.set_skip(false);
                    model?
                }
                // Hâlâ taranmış (OCR kapalı ya da tanıma başarısız): sayfa resmi + sayfadaki görünür metin.
                PageScan::Scanned { .. } => {
                    sink.set_skip(true);
                    let model = page_model(&page, &links, &mut sink);
                    sink.set_skip(false);
                    let mut model = model?;
                    if let Some(name) = sink.write_page(&page)? {
                        model.blocks.insert(0, Block::Image { name, bbox: [0., 0., model.width, model.height] });
                    }
                    model
                }
            };
            pages.push(model);
        }
        Ok(MdPages { pages, failed: sink.failed() })
    }

    fn export_txt(&self, target: &Path, cancel: &AtomicBool) -> Result<bool, CoreError> {
        let mut pages = Vec::new();
        for index in 0..self.list.len() as u32 {
            if cancel.load(Relaxed) {
                return Err(CoreError::Cancelled);
            }
            let lines: Vec<String> = self
                .page_text(index)?
                .iter()
                .map(|line| line.chars.iter().map(|ch| ch.c).collect::<String>().trim_end().to_owned())
                .filter(|line| !line.is_empty())
                .collect();
            // Metni olmayan sayfa ayraç üretmez: aralarda tek boş satır kalır.
            if !lines.is_empty() {
                pages.push(lines.join("\r\n"));
            }
        }
        let mut text = pages.join("\r\n\r\n");
        if !text.is_empty() {
            text.push_str("\r\n");
        }
        std::fs::write(target, &text).map_err(|error| crate::file_io_error(&error))?;
        Ok(!text.is_empty())
    }

    fn export_docx(&self, target: &Path, cancel: &AtomicBool) -> Result<bool, CoreError> {
        let path = target.to_str().ok_or_else(|| CoreError::Internal("path is not valid UTF-8".into()))?;
        let mut writer = DocumentWriter::new(path, "docx", "").map_err(export_failed)?;
        // Yalnız testlerde: yazıcı dosyayı açtıktan sonra kilitler; `close` gerçekten hata verir.
        #[cfg(all(test, windows))]
        let _lock = tests::lock_after_open(target);
        let font = Font::new("Helvetica").map_err(export_failed)?;
        let mut has_content = false;
        for index in 0..self.list.len() as u32 {
            if cancel.load(Relaxed) {
                return Err(CoreError::Cancelled);
            }
            let page_ref = self.page_ref(index)?;
            let doc = &self.sources[page_ref.source as usize].doc;
            // Görünmez sözcüklü ama tarama olmayan sayfa (resimli metin sayfası) normal çalışır; docx yazıcısı görünmez metni atar.
            let run_page = match classify_page(doc, page_ref.page)? {
                PageScan::Text => true,
                PageScan::AlreadyOcr => !scan_like(doc, page_ref.page)?,
                // OCR kapalıyken (ya da tanıma başarısızsa) tarama resmi Word'e gider.
                PageScan::Scanned { .. } => true,
            };
            let page = doc.inner.load_page(page_ref.page as i32).map_err(export_failed)?;
            let device = writer.begin_page(page.bounds().map_err(export_failed)?).map_err(export_failed)?;
            let drawn = if run_page {
                // Normal sayfa olduğu gibi çalışır; sayfadaki sıradan resimler Word'e gider.
                page.run(&device, &Matrix::IDENTITY).and_then(|()| {
                    if !has_content {
                        has_content = page_has_content(&page)?;
                    }
                    Ok(())
                })
            } else {
                // Tanınmış tarama: resim Word'e gitmesin diye sayfa çalıştırılmaz; gizli OCR katmanı görünür metin olarak verilir.
                visible_text(&page, &device, &font).map(|any| has_content |= any)
            };
            if let Err(error) = drawn {
                writer.abandon_page(device);
                return Err(export_failed(error));
            }
            writer.end_page(device).map_err(export_failed)?;
        }
        writer.close().map_err(export_failed)?;
        Ok(has_content)
    }
}

/// Sayfada boşluk dışı metin ya da resim var mı (Word çıktısı "boş" sayılır mı diye).
fn page_has_content(page: &mupdf::Page) -> Result<bool, mupdf::Error> {
    let text_page = page.to_text_page(TextPageFlags::PRESERVE_IMAGES)?;
    for block in text_page.blocks() {
        if block.r#type() == TextBlockType::Image || block.lines().any(|line| line.chars().any(|ch| ch.char().is_some_and(|c| !c.is_whitespace()))) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Sayfanın stext satırlarını (gizli OCR katmanı dahil) siyah, görünür metin olarak aygıta verir.
/// Dönen değer: en az bir satır çizildi mi.
fn visible_text(page: &mupdf::Page, device: &Device, font: &Font) -> Result<bool, mupdf::Error> {
    let mut any = false;
    let text_page = page.to_text_page(TextPageFlags::empty())?;
    let rgb = Colorspace::device_rgb();
    for block in text_page.blocks() {
        for line in block.lines() {
            let chars: Vec<_> = line.chars().collect();
            let Some(first) = chars.first() else { continue };
            let content: String = chars.iter().filter_map(|ch| ch.char()).filter(|c| !c.is_control()).collect();
            let size = first.size();
            if content.trim().is_empty() || !size.is_finite() {
                continue;
            }
            let (size, origin, dir) = (size.max(1.), first.origin(), line.direction());
            // Aygıt uzayı y-aşağıdır: yazı yönü `dir`, "yukarı" onun dikmesidir.
            let trm = Matrix::new(size * dir.x, size * dir.y, size * dir.y, -size * dir.x, origin.x, origin.y);
            let mut text = Text::new()?;
            text.show_string(font, &trm, &content)?;
            device.fill_text(&text, &Matrix::IDENTITY, &rgb, &[0., 0., 0.], 1., ColorParams::default())?;
            any = true;
        }
    }
    Ok(any)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::fake::FakeBackend;
    use crate::ocr::job_tests::{fixture, SCAN, TEXT};
    use crate::ocr::{OcrLine, OcrPage, OcrWord};
    use mupdf::archive::Archive;
    use mupdf::pdf::document::{Encryption, PdfWriteOptions, Permission};
    use mupdf::pdf::PdfDocument;
    use std::sync::atomic::AtomicU32;
    use std::sync::Mutex;

    /// `export_docx`in yazıcıyı açtıktan sonra kilitleyeceği klasörler (işçi iş parçacığı aynı kayıt defterini görür).
    static LOCK_DIRS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    #[cfg(windows)]
    #[link(name = "kernel32")]
    extern "system" {
        fn LockFile(file: *mut std::ffi::c_void, offset_low: u32, offset_high: u32, len_low: u32, len_high: u32) -> i32;
    }

    /// Kayıtlı klasördeki hedef için dosyanın tamamını başka bir tutamakla kilitler: MuPDF zip'i yalnız `close`da yazar, orada hata verir.
    #[cfg(windows)]
    pub(super) fn lock_after_open(target: &Path) -> Option<std::fs::File> {
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::AsRawHandle;
        if !LOCK_DIRS.lock().unwrap().iter().any(|dir| Some(dir.as_path()) == target.parent()) {
            return None;
        }
        let file = std::fs::OpenOptions::new().read(true).write(true).share_mode(7).open(target).unwrap();
        assert_ne!(unsafe { LockFile(file.as_raw_handle(), 0, 0, u32::MAX, u32::MAX) }, 0);
        Some(file)
    }

    const LANGS: OcrLangs = OcrLangs { tr: true, en: false };

    struct TestDir(PathBuf);
    impl TestDir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir()
                .join(format!("yadatas-export-{}-{}", std::process::id(), NEXT.fetch_add(1, Relaxed)));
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
        PdfInput { path: path.to_owned(), password: None }
    }

    fn fake(word: &str) -> FakeBackend {
        FakeBackend {
            page: OcrPage {
                lines: vec![OcrLine { words: vec![OcrWord { text: word.into(), rect: [10., 20., 90., 34.] }] }],
                text_angle: None,
            },
            max_dimension: 300,
        }
    }

    fn run(path: &Path, kind: TextExport, dir: &Path, ocr: Option<&FakeBackend>) -> ExportResult {
        export_pdfs(
            vec![input(path)],
            kind,
            Some(dir),
            ocr.map(|backend| (backend as &dyn OcrBackend, LANGS)),
            &Arc::new(AtomicBool::new(false)),
            |_| {},
        )
    }

    fn written(result: &ExportResult) -> (&Path, u32) {
        match result.outcomes.as_slice() {
            [ExportFileOutcome::Written { path, ocr_pages, .. }] => (path, *ocr_pages),
            other => panic!("expected one written file: {other:?}"),
        }
    }

    fn archive(path: &Path) -> Archive {
        Archive::open(path.to_str().unwrap()).unwrap()
    }

    /// Sayısal karakter başvuruları (`&#x11f;`) çözülmüş `word/document.xml`.
    fn document_xml(path: &Path) -> String {
        let xml = String::from_utf8(archive(path).read("word/document.xml").unwrap()).unwrap();
        let mut out = String::new();
        let mut rest = xml.as_str();
        while let Some(start) = rest.find("&#x") {
            out.push_str(&rest[..start]);
            let end = rest[start..].find(';').unwrap() + start;
            out.push(char::from_u32(u32::from_str_radix(&rest[start + 3..end], 16).unwrap()).unwrap());
            rest = &rest[end + 1..];
        }
        out + rest
    }

    /// Word `<wp:extent>` olmadan resimli dosyayı açmaz: `n` adet, görünen boyut (varsayılan 40 pt = 508000 EMU) ±%1.
    fn assert_extents(path: &Path, n: usize) {
        assert_extents_of(path, n, (508_000, 508_000));
    }

    /// Aynısı, beklenen `(cx, cy)` EMU ile (±%1).
    fn assert_extents_of(path: &Path, n: usize, (want_cx, want_cy): (i64, i64)) {
        let xml = document_xml(path);
        let found: Vec<&str> = xml.split("<wp:extent cx=\"").skip(1).collect();
        assert_eq!(found.len(), n, "{xml}");
        for part in found {
            let mut nums = part.split('"');
            let cx: i64 = nums.next().unwrap().parse().unwrap();
            let cy: i64 = nums.nth(1).unwrap().parse().unwrap();
            assert!((cx - want_cx).abs() * 100 <= want_cx && (cy - want_cy).abs() * 100 <= want_cy, "{cx} {cy}");
        }
        assert!(xml.matches("<a:ext cx=\"").count() >= n);
    }

    fn media(path: &Path) -> Vec<String> {
        archive(path).names().unwrap().into_iter().filter(|name| name.starts_with("word/media/")).collect()
    }

    fn fixture_file(name: &str) -> Vec<u8> {
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)).unwrap()
    }

    const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

    /// Her sayfada aynı `/Im` resim nesnesini (`data`, verilen süzgeçle) çizen metinli PDF.
    fn pdf_with_image(filter: &str, colorspace: &str, size: (i32, i32), data: &[u8], pages: usize) -> Vec<u8> {
        pdf_with_image_cm(filter, colorspace, size, data, pages, "40 0 0 40 20 100")
    }

    /// `cm`: resmi çizen matris (`a b c d e f`).
    fn pdf_with_image_cm(filter: &str, colorspace: &str, size: (i32, i32), data: &[u8], pages: usize, cm: &str) -> Vec<u8> {
        pdf_with_images(filter, colorspace, size, &[data], None, pages, cm, 0)
    }

    /// `datas`: her biri ayrı resim nesnesi; sayfa i, `datas[i % datas.len()]` resmini çizer. `smask`: her resme bağlanan Flate gri maske
    /// (veri, boyut, `/Matte` var mı). `rotate`: sayfanın `/Rotate` değeri (0: yok).
    #[allow(clippy::too_many_arguments)] // test yardımcısı
    fn pdf_with_images(filter: &str, colorspace: &str, size: (i32, i32), datas: &[&[u8]], smask: Option<(&[u8], (i32, i32), bool)>, pages: usize, cm: &str, rotate: i32) -> Vec<u8> {
        pdf_with_images_key(filter, colorspace, size, datas, smask, None, pages, cm, rotate)
    }

    /// `colorkey`: tek bileşenli resme `/Mask [en az en çok]` renk anahtarı.
    #[allow(clippy::too_many_arguments)] // test yardımcısı
    fn pdf_with_images_key(filter: &str, colorspace: &str, size: (i32, i32), datas: &[&[u8]], smask: Option<(&[u8], (i32, i32), bool)>, colorkey: Option<(i32, i32)>, pages: usize, cm: &str, rotate: i32) -> Vec<u8> {
        pdf_with_images_text(filter, colorspace, size, datas, smask, colorkey, pages, cm, rotate, "")
    }

    /// `extra`: metinden sonra, resimden önce sayfa akışına eklenen işleçler.
    #[allow(clippy::too_many_arguments)] // test yardımcısı
    fn pdf_with_images_text(filter: &str, colorspace: &str, (w, h): (i32, i32), datas: &[&[u8]], smask: Option<(&[u8], (i32, i32), bool)>, colorkey: Option<(i32, i32)>, pages: usize, cm: &str, rotate: i32, extra: &str) -> Vec<u8> {
        let mut doc = PdfDocument::new();
        let image_dict = |doc: &mut PdfDocument, colorspace: &str, filter: &str, (w, h): (i32, i32)| {
            let mut dict = doc.new_dict().unwrap();
            for (key, value) in [("Type", "XObject"), ("Subtype", "Image"), ("ColorSpace", colorspace), ("Filter", filter)] {
                dict.dict_put(key, doc.new_name(value).unwrap()).unwrap();
            }
            for (key, value) in [("Width", w), ("Height", h), ("BitsPerComponent", 8)] {
                dict.dict_put(key, doc.new_int(value).unwrap()).unwrap();
            }
            dict
        };
        let mask = smask.map(|(data, size, matte)| {
            let mut dict = image_dict(&mut doc, "DeviceGray", "FlateDecode", size);
            if matte {
                let mut array = doc.new_array().unwrap();
                array.array_push(doc.new_int(0).unwrap()).unwrap();
                dict.dict_put("Matte", array).unwrap();
            }
            doc.add_stream(&mupdf::Buffer::from_bytes(data).unwrap(), Some(&dict), true).unwrap()
        });
        let images: Vec<_> = datas
            .iter()
            .map(|data| {
                let mut dict = image_dict(&mut doc, colorspace, filter, (w, h));
                if let Some(mask) = &mask {
                    dict.dict_put("SMask", mask.clone()).unwrap();
                }
                if let Some((low, high)) = colorkey {
                    let mut array = doc.new_array().unwrap();
                    array.array_push(doc.new_int(low).unwrap()).unwrap();
                    array.array_push(doc.new_int(high).unwrap()).unwrap();
                    dict.dict_put("Mask", array).unwrap();
                }
                doc.add_stream(&mupdf::Buffer::from_bytes(data).unwrap(), Some(&dict), true).unwrap()
            })
            .collect();
        let font = doc.add_simple_font(&Font::new("Helvetica").unwrap(), mupdf::SimpleFontEncoding::Latin).unwrap();
        let stream = format!("{TEXT}{extra}q {cm} cm /Im Do Q\n");
        for index in 0..pages {
            // Büyük sayfa: resim sayfanın %60'ından fazlasını kaplarsa sayfa taranmış sayılır; OCR kapalıyken de resim gider ama sınıf değişir (testler `classify_page` sonucunu ayrıca sınar).
            let page = doc.new_page((1000., 1300.)).unwrap();
            let mut page = page.object();
            let (mut resources, mut fonts, mut xobjects) = (doc.new_dict().unwrap(), doc.new_dict().unwrap(), doc.new_dict().unwrap());
            fonts.dict_put("F", font.clone()).unwrap();
            xobjects.dict_put("Im", images[index % images.len()].clone()).unwrap();
            resources.dict_put("Font", fonts).unwrap();
            resources.dict_put("XObject", xobjects).unwrap();
            page.dict_put("Resources", resources).unwrap();
            if rotate != 0 {
                page.dict_put("Rotate", doc.new_int(rotate).unwrap()).unwrap();
            }
            let contents = doc.add_stream(&mupdf::Buffer::from_bytes(stream.as_bytes()).unwrap(), None, false).unwrap();
            page.dict_put("Contents", contents).unwrap();
        }
        let mut bytes = Vec::new();
        doc.write_to(&mut bytes).unwrap();
        bytes
    }

    /// 2x2 gri resim, zlib "stored" bloğunda (Flate süzgeci, ek bağımlılık yok).
    fn flate_gray_2x2() -> Vec<u8> {
        flate_stored(&[0u8, 0x80, 0x80, 0xFF])
    }

    fn flate_stored(raw: &[u8]) -> Vec<u8> {
        let len = raw.len() as u16;
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in raw {
            a = (a + u32::from(byte)) % 65521;
            b = (b + a) % 65521;
        }
        let mut data = vec![0x78, 0x01, 0x01];
        data.extend_from_slice(&len.to_le_bytes());
        data.extend_from_slice(&(!len).to_le_bytes());
        data.extend_from_slice(raw);
        data.extend_from_slice(&((b << 16) | a).to_be_bytes());
        data
    }

    fn first_word(path: &Path) -> String {
        let lines = DocWorker::spawn(path.to_owned(), None).unwrap().page_text(0).unwrap();
        let text: Vec<String> = lines.iter().map(|line| line.chars.iter().map(|ch| ch.c).collect()).collect();
        text.join(" ").split_whitespace().find(|word| word.chars().count() >= 4).unwrap().to_owned()
    }

    #[test]
    fn docx_opens_and_contains_text() {
        let dir = TestDir::new();
        let source = dir.file("edit_basic.pdf", &fixture_file("edit_basic.pdf"));
        let word = first_word(&source);
        let result = run(&source, TextExport::Docx, &dir.0, None);
        let (path, ocr_pages) = written(&result);
        assert_eq!((path, ocr_pages), (dir.0.join("edit_basic.docx").as_path(), 0));
        assert!(document_xml(path).contains(&word), "{word}");
    }

    #[test]
    fn docx_from_scan_has_ocr_text_and_no_page_image() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(SCAN, 1));
        let result = run(&source, TextExport::Docx, &dir.0, Some(&fake("iğne")));
        let (path, ocr_pages) = written(&result);
        assert_eq!(ocr_pages, 1);
        assert_eq!(result.missing_langs, [OcrLang::En]);
        assert!(document_xml(path).contains("iğne"));
        assert_eq!(media(path), Vec::<String>::new());
    }

    #[test]
    fn docx_from_already_ocr_scan_has_text_and_no_page_image() {
        let dir = TestDir::new();
        let source = dir.file("redact_scan_ocr.pdf", &fixture_file("redact_scan_ocr.pdf"));
        let word = first_word(&source);
        // OCR kapalı ve açık: sayfa zaten tanınmış, görünmez katman görünür metne dönüşür.
        let backend = fake("yeni");
        for ocr in [None, Some(&backend)] {
            let result = run(&source, TextExport::Docx, &dir.0, ocr);
            let (path, ocr_pages) = written(&result);
            assert_eq!(ocr_pages, 0);
            assert!(document_xml(path).contains(&word), "{word}");
            assert!(!document_xml(path).contains("yeni"));
            assert_eq!(media(path), Vec::<String>::new());
        }
    }

    #[test]
    fn docx_keeps_image_and_text_of_a_text_page_with_one_invisible_word() {
        let dir = TestDir::new();
        let pdf = pdf_with_images_text("FlateDecode", "DeviceGray", (2, 2), &[&flate_gray_2x2()], None, None, 1, "40 0 0 40 20 100", 0, "BT /F 12 Tf 3 Tr 20 60 Td (Gizli) Tj ET\n");
        let source = dir.file("hidden.pdf", &pdf);
        assert_eq!(classify_page(&crate::Document::open_bytes(&pdf, None).unwrap(), 0).unwrap(), PageScan::AlreadyOcr);
        let result = run(&source, TextExport::Docx, &dir.0, None);
        let (path, _) = written(&result);
        assert!(document_xml(path).contains("Elektronik"));
        assert_eq!(media(path).len(), 1);
        assert_extents(path, 1);
    }

    #[test]
    fn docx_keeps_image_and_visible_text_of_a_digital_page_with_background_image_and_one_invisible_word() {
        let dir = TestDir::new();
        // Sayfa 1000x1300: arka plan resmi tüm sayfada, 60 görünür sözcük, 1 görünmez sözcük.
        let words = "BT /F 8 Tf 20 1200 Td 10 TL (kelime kelime kelime kelime kelime kelime kelime kelime kelime kelime) Tj T* (kelime kelime kelime kelime kelime kelime kelime kelime kelime kelime) Tj T* (kelime kelime kelime kelime kelime kelime kelime kelime kelime kelime) Tj T* (kelime kelime kelime kelime kelime kelime kelime kelime kelime kelime) Tj T* (kelime kelime kelime kelime kelime kelime kelime kelime kelime kelime) Tj T* (kelime kelime kelime kelime kelime kelime kelime kelime kelime kelime) Tj ET
BT /F 12 Tf 3 Tr 20 60 Td (Gizli) Tj ET
";
        let pdf = pdf_with_images_text("FlateDecode", "DeviceGray", (2, 2), &[&flate_gray_2x2()], None, None, 1, "1000 0 0 1300 0 0", 0, words);
        let source = dir.file("bg.pdf", &pdf);
        assert_eq!(classify_page(&crate::Document::open_bytes(&pdf, None).unwrap(), 0).unwrap(), PageScan::AlreadyOcr);
        let result = run(&source, TextExport::Docx, &dir.0, None);
        let (path, _) = written(&result);
        assert!(document_xml(path).contains("kelime"));
        assert_eq!(media(path).len(), 1);
    }

    #[test]
    fn docx_of_full_page_scan_with_many_invisible_words_has_the_words_and_no_image() {
        let dir = TestDir::new();
        // C1: 45 görünmez (kip 3) sözcük, 0 görünür sözcük; "Elektronik imza" yok sayılacak kadar az (2 sözcük).
        let hidden = "BT /F 12 Tf 3 Tr 20 1200 Td 14 TL (kelime kelime kelime kelime kelime kelime kelime kelime kelime) Tj T* (kelime kelime kelime kelime kelime kelime kelime kelime kelime) Tj T* (kelime kelime kelime kelime kelime kelime kelime kelime kelime) Tj T* (kelime kelime kelime kelime kelime kelime kelime kelime kelime) Tj T* (kelime kelime kelime kelime kelime kelime kelime kelime kelime) Tj ET
";
        let pdf = pdf_with_images_text("FlateDecode", "DeviceGray", (2, 2), &[&flate_gray_2x2()], None, None, 1, "1000 0 0 1300 0 0", 0, hidden);
        let source = dir.file("ocr45.pdf", &pdf);
        assert_eq!(classify_page(&crate::Document::open_bytes(&pdf, None).unwrap(), 0).unwrap(), PageScan::AlreadyOcr);
        let result = run(&source, TextExport::Docx, &dir.0, None);
        let (path, _) = written(&result);
        assert!(document_xml(path).contains("kelime"));
        assert_eq!(media(path), Vec::<String>::new());
    }

    #[test]
    fn docx_keeps_normal_images_on_text_pages() {
        let dir = TestDir::new();
        let source = dir.file("mixed.pdf", &pdf_with_image("FlateDecode", "DeviceGray", (2, 2), &flate_gray_2x2(), 1));
        let result = run(&source, TextExport::Docx, &dir.0, None);
        let (path, _) = written(&result);
        assert!(document_xml(path).contains("Elektronik"));
        // Word yalnız PNG/JPEG açar: Flate resim `.flate` değil PNG olarak gitmeli.
        let names = media(path);
        assert_eq!(names.len(), 1, "{:?}", archive(path).names().unwrap());
        assert!(names[0].ends_with(".png"), "{names:?}");
        assert!(archive(path).read(&names[0]).unwrap().starts_with(PNG_SIGNATURE));
        assert_extents(path, 1);
        let types = String::from_utf8(archive(path).read("[Content_Types].xml").unwrap()).unwrap();
        assert!(types.contains("image/png") && !types.contains("flate") && !types.contains("raw"), "{types}");
    }

    #[test]
    fn docx_image_extent_follows_each_dimension() {
        let dir = TestDir::new();
        let flate = flate_gray_2x2();
        // Kare olmayan: cx/cy yer değiştirirse bozulur.
        let source = dir.file("tall.pdf", &pdf_with_image_cm("FlateDecode", "DeviceGray", (2, 2), &flate, 1, "40 0 0 60 20 100"));
        let result = run(&source, TextExport::Docx, &dir.0, None);
        assert_extents_of(written(&result).0, 1, (508_000, 762_000));
        // İnce resim (0,5 pt): piksel boyutuna dönmez, her boyut kendi değerinde kalır.
        let source = dir.file("thin.pdf", &pdf_with_image_cm("FlateDecode", "DeviceGray", (2, 2), &flate, 1, "200 0 0 0.5 20 100"));
        let result = run(&source, TextExport::Docx, &dir.0, None);
        assert_extents_of(written(&result).0, 1, (2_540_000, 6_350));
    }

    #[test]
    fn docx_keeps_jpeg_images_byte_for_byte() {
        let dir = TestDir::new();
        let jpeg = fixture_file("quadrants.jpg");
        let source = dir.file("jpeg.pdf", &pdf_with_image("DCTDecode", "DeviceRGB", (16, 32), &jpeg, 1));
        let result = run(&source, TextExport::Docx, &dir.0, None);
        let (path, _) = written(&result);
        let names = media(path);
        assert_eq!(names.len(), 1, "{:?}", archive(path).names().unwrap());
        assert!(names[0].ends_with(".jpeg"), "{names:?}");
        assert_eq!(archive(path).read(&names[0]).unwrap(), jpeg);
        assert_extents(path, 1);
    }

    /// Aynı JPEG iki sayfada: kopyalama yolu resmin kendi tamponunu boşaltmamalı.
    #[test]
    fn docx_shared_jpeg_on_two_pages_is_valid_in_both_uses() {
        let dir = TestDir::new();
        let jpeg = fixture_file("quadrants.jpg");
        let source = dir.file("sharedjpeg.pdf", &pdf_with_image("DCTDecode", "DeviceRGB", (16, 32), &jpeg, 2));
        let result = run(&source, TextExport::Docx, &dir.0, None);
        let (path, _) = written(&result);
        let names = media(path);
        assert!(!names.is_empty(), "{:?}", archive(path).names().unwrap());
        for name in &names {
            assert_eq!(archive(path).read(name).unwrap(), jpeg, "{name}");
        }
        assert_eq!(document_xml(path).matches("<w:drawing").count(), 2);
        assert_extents(path, 2);
    }

    /// CMYK JPEG Word'de açılmaz: ham kopyalanmaz, PNG'ye çevrilir.
    #[test]
    fn docx_cmyk_jpeg_becomes_png() {
        let mut pixmap = mupdf::Pixmap::new_with_w_h(&Colorspace::device_cmyk(), 16, 16, false).unwrap();
        pixmap.clear_with(100).unwrap();
        let mut jpeg = Vec::new();
        pixmap.write_jpeg(&mut jpeg, 90).unwrap();
        let dir = TestDir::new();
        let source = dir.file("cmyk.pdf", &pdf_with_image("DCTDecode", "DeviceCMYK", (16, 16), &jpeg, 1));
        let result = run(&source, TextExport::Docx, &dir.0, None);
        let (path, _) = written(&result);
        let names = media(path);
        assert_eq!(names.len(), 1, "{:?}", archive(path).names().unwrap());
        assert!(names[0].ends_with(".png"), "{names:?}");
        assert!(archive(path).read(&names[0]).unwrap().starts_with(PNG_SIGNATURE));
        assert_extents(path, 1);
    }

    /// Aynı resim nesnesi iki sayfada: ikinci kullanımda 0 baytlık medya girdisi çıkmamalı.
    #[test]
    fn docx_shared_image_on_two_pages_is_not_empty() {
        let dir = TestDir::new();
        let source = dir.file("shared.pdf", &pdf_with_image("FlateDecode", "DeviceGray", (2, 2), &flate_gray_2x2(), 2));
        let result = run(&source, TextExport::Docx, &dir.0, None);
        let (path, _) = written(&result);
        let names = media(path);
        assert!(!names.is_empty(), "{:?}", archive(path).names().unwrap());
        for name in &names {
            assert!(archive(path).read(name).unwrap().starts_with(PNG_SIGNATURE), "{name}");
        }
        let drawings = document_xml(path).matches("<w:drawing").count();
        assert_eq!(drawings, 2);
        assert_extents(path, 2);
    }

    /// Her sayfada ayrı resim: tüm `r:embed` kimlikleri ilişkiye ve var olan medya parçasına bağlanmalı (eskiden yalnız son sayfanınki kalıyordu).
    #[test]
    fn docx_distinct_image_per_page_keeps_every_image() {
        let jpegs: Vec<Vec<u8>> = [40, 120, 200, 250]
            .into_iter()
            .map(|value| {
                let mut pixmap = mupdf::Pixmap::new_with_w_h(&Colorspace::device_rgb(), 16, 16, false).unwrap();
                pixmap.clear_with(value).unwrap();
                let mut jpeg = Vec::new();
                pixmap.write_jpeg(&mut jpeg, 90).unwrap();
                jpeg
            })
            .collect();
        let dir = TestDir::new();
        let datas: Vec<&[u8]> = jpegs.iter().map(Vec::as_slice).collect();
        let source = dir.file("multi.pdf", &pdf_with_images("DCTDecode", "DeviceRGB", (16, 16), &datas, None, 4, "40 0 0 40 20 100", 0));
        let result = run(&source, TextExport::Docx, &dir.0, None);
        let (path, _) = written(&result);
        let xml = document_xml(path);
        let rels = String::from_utf8(archive(path).read("word/_rels/document.xml.rels").unwrap()).unwrap();
        let names = media(path);
        assert_eq!(names.len(), jpegs.len(), "{names:?}");
        let ids: Vec<&str> = xml.split("r:embed=\"").skip(1).map(|part| part.split('"').next().unwrap()).collect();
        assert_eq!(ids.len(), jpegs.len(), "{xml}");
        for id in ids {
            let rel = rels.split("<Relationship ").find(|rel| rel.contains(&format!("Id=\"{id}\""))).unwrap_or_else(|| panic!("{id}: {rels}"));
            let target = rel.split("Target=\"").nth(1).unwrap().split('"').next().unwrap();
            assert!(names.contains(&format!("word/{target}")), "{id} {target} {names:?}");
        }
        let mut stored: Vec<Vec<u8>> = names.iter().map(|name| archive(path).read(name).unwrap()).collect();
        let mut expected = jpegs.clone();
        stored.sort();
        expected.sort();
        assert_eq!(stored, expected);
    }

    /// SMask'li resim: PNG alfa kanalını korur (saydam yerler siyah kutu olmaz).
    #[test]
    fn docx_image_with_smask_keeps_alpha() {
        let dir = TestDir::new();
        let gray = flate_gray_2x2();
        let source = dir.file("alpha.pdf", &pdf_with_images("FlateDecode", "DeviceGray", (2, 2), &[&gray], Some((&gray, (2, 2), false)), 1, "40 0 0 40 20 100", 0));
        let result = run(&source, TextExport::Docx, &dir.0, None);
        let (path, _) = written(&result);
        let names = media(path);
        assert_eq!(names.len(), 1, "{:?}", archive(path).names().unwrap());
        let png = archive(path).read(&names[0]).unwrap();
        assert!(png.starts_with(PNG_SIGNATURE) && png[25] == 6, "renk türü {}", png[25]);
        let pixmap = mupdf::Image::from_bytes(&png).unwrap().to_pixmap().unwrap();
        assert!(pixmap.alpha());
        let alphas: Vec<u8> = pixmap.samples().chunks(usize::from(pixmap.n())).map(|pixel| pixel[pixel.len() - 1]).collect();
        assert_eq!(alphas, [0x00, 0x80, 0x80, 0xFF]);
    }

    /// Tek resimli PDF'yi Word'e çevirir, tek PNG'yi RGBA piksel matrisi olarak döndürür: (genişlik, yükseklik, kanal, örnekler).
    fn docx_png_pixels(dir: &TestDir, name: &str, pdf: &[u8]) -> (usize, usize, usize, Vec<u8>) {
        let source = dir.file(name, pdf);
        let result = run(&source, TextExport::Docx, &dir.0, None);
        let names = media(written(&result).0);
        assert_eq!(names.len(), 1, "{names:?}");
        let png = archive(written(&result).0).read(&names[0]).unwrap();
        assert!(png.starts_with(PNG_SIGNATURE) && png[25] == 6, "renk türü {}", png[25]);
        let pixmap = mupdf::Image::from_bytes(&png).unwrap().to_pixmap().unwrap();
        (pixmap.width() as usize, pixmap.height() as usize, usize::from(pixmap.n()), pixmap.samples().to_vec())
    }

    /// Dönmüş + SMask: saydam yerler siyah kutu olmaz; PNG kalır ve kaynak boyutunu aşmaz (4x2 kaynak, 90° -> 2x4).
    #[test]
    fn docx_rotated_image_with_smask_keeps_alpha_at_source_size() {
        let dir = TestDir::new();
        let data = flate_stored(&[0x40; 8]);
        let mask = flate_stored(&[0x00, 0x40, 0xC0, 0xFF, 0x20, 0x60, 0xA0, 0xE0]);
        let pdf = pdf_with_images("FlateDecode", "DeviceGray", (4, 2), &[&data], Some((&mask, (4, 2), false)), 1, "0 60 -40 0 100 100", 0);
        let (w, h, n, px) = docx_png_pixels(&dir, "rotmask.pdf", &pdf);
        assert_eq!((w, h), (2, 4));
        let alpha = |x: usize, y: usize| i32::from(px[(y * w + x) * n + 3]);
        // Ekran köşeleri: kaynağın sağ üst, sağ alt, sol üst, sol alt pikselleri.
        for (got, want) in [(alpha(0, 0), 0xFF), (alpha(w - 1, 0), 0xE0), (alpha(0, h - 1), 0x00), (alpha(w - 1, h - 1), 0x20)] {
            assert!((got - want).abs() <= 8, "{got} {want}");
        }
    }

    /// `/Matte`li SMask: maske atılmaz, alfa maskeden gelir.
    #[test]
    fn docx_smask_with_matte_keeps_alpha() {
        let dir = TestDir::new();
        let gray = flate_gray_2x2();
        let pdf = pdf_with_images("FlateDecode", "DeviceGray", (2, 2), &[&gray], Some((&gray, (2, 2), true)), 1, "40 0 0 40 20 100", 0);
        let (w, h, n, px) = docx_png_pixels(&dir, "matte.pdf", &pdf);
        let alpha = |x: usize, y: usize| i32::from(px[(y * w + x) * n + 3]);
        assert!(alpha(0, 0) < 24 && alpha(w - 1, h - 1) > 230, "{} {}", alpha(0, 0), alpha(w - 1, h - 1));
    }

    /// Maske resimden küçük (2x2 maske, 4x4 resim): ölçeklenip birleşir.
    #[test]
    fn docx_smask_of_different_size_keeps_alpha() {
        let dir = TestDir::new();
        let image = flate_stored(&[0x40; 16]);
        let pdf = pdf_with_images("FlateDecode", "DeviceGray", (4, 4), &[&image], Some((&flate_gray_2x2(), (2, 2), false)), 1, "40 0 0 40 20 100", 0);
        let (w, h, n, px) = docx_png_pixels(&dir, "smallmask.pdf", &pdf);
        let alpha = |x: usize, y: usize| i32::from(px[(y * w + x) * n + 3]);
        assert!(alpha(1, 1) < 64 && alpha(w - 2, h - 2) > 190, "{} {}", alpha(1, 1), alpha(w - 2, h - 2));
    }

    /// 16x8 gri kaynak; dört çeyreği 0x00 (sol üst), 0x80 (sağ üst), 0x80 (sol alt), 0xFF (sağ alt).
    fn quadrant_gray_16x8() -> Vec<u8> {
        let mut raw = Vec::new();
        for y in 0..8 {
            for x in 0..16 {
                raw.push(match (x < 8, y < 4) {
                    (true, true) => 0x00,
                    (false, false) => 0xFF,
                    _ => 0x80,
                });
            }
        }
        flate_stored(&raw)
    }

    /// Saydamlığı olmayan 90/180/270/ayna dönüşü: Word'e JPEG gider, piksel boyutu kaynakla aynı (90/270'te en/boy yer değiştirir),
    /// görünen kutu Word kutusudur, köşe pikselleri PDF'tekiyle aynı yönde.
    #[test]
    fn docx_rotated_images_are_jpeg_at_source_size_with_displayed_box_and_orientation() {
        let dir = TestDir::new();
        let data = quadrant_gray_16x8();
        // (cm, görünen kutu EMU, piksel boyutu, ekrandaki köşeler: sol üst, sağ üst, sol alt, sağ alt)
        let cases = [
            ("0 60 -40 0 100 100", (508_000, 762_000), (8, 16), [0x80, 0xFF, 0x00, 0x80]), // 90° saat yönü tersi
            ("-40 0 0 -40 60 140", (508_000, 508_000), (16, 8), [0xFF, 0x80, 0x80, 0x00]), // 180°
            ("0 -60 40 0 60 160", (508_000, 762_000), (8, 16), [0x80, 0x00, 0xFF, 0x80]),  // 270°
            ("-40 0 0 40 60 100", (508_000, 508_000), (16, 8), [0x80, 0x00, 0xFF, 0x80]),  // yatay ayna
        ];
        for (index, (cm, extent, size, corners)) in cases.into_iter().enumerate() {
            let source = dir.file(&format!("rot{index}.pdf"), &pdf_with_image_cm("FlateDecode", "DeviceGray", (16, 8), &data, 1, cm));
            check_jpeg_corners(&dir, &source, cm, extent, size, corners);
        }
        // Sayfa /Rotate 90 (saat yönü): görünen kutu 60x40 pt, köşeler saat yönünde döner.
        let pdf = pdf_with_images("FlateDecode", "DeviceGray", (16, 8), &[&data], None, 1, "40 0 0 60 20 100", 90);
        check_jpeg_corners(&dir, &dir.file("pagerot.pdf", &pdf), "Rotate 90", (762_000, 508_000), (8, 16), [0x80, 0x00, 0xFF, 0x80]);
    }

    /// Dönmüş JPEG kaynak: medya JPEG, piksel boyutu kaynağın yer değiştirmişi.
    #[test]
    fn docx_rotated_jpeg_source_stays_jpeg_at_swapped_source_size() {
        let dir = TestDir::new();
        let mut pixmap = mupdf::Pixmap::new_with_w_h(&Colorspace::device_rgb(), 24, 16, false).unwrap();
        pixmap.clear_with(120).unwrap();
        let mut jpeg = Vec::new();
        pixmap.write_jpeg(&mut jpeg, 90).unwrap();
        let pdf = pdf_with_image_cm("DCTDecode", "DeviceRGB", (24, 16), &jpeg, 1, "0 60 -40 0 100 100");
        let source = dir.file("rotjpeg.pdf", &pdf);
        let result = run(&source, TextExport::Docx, &dir.0, None);
        let (path, _) = written(&result);
        let names = media(path);
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(names[0].ends_with(".jpeg"), "{names:?}");
        let pixmap = mupdf::Image::from_bytes(&archive(path).read(&names[0]).unwrap()).unwrap().to_pixmap().unwrap();
        assert_eq!((pixmap.width(), pixmap.height()), (16, 24));
    }

    fn check_jpeg_corners(dir: &TestDir, source: &Path, cm: &str, extent: (i64, i64), size: (u32, u32), corners: [i32; 4]) {
        let result = run(source, TextExport::Docx, &dir.0, None);
        let (path, _) = written(&result);
        // Döndürülmüş sayfada metin kutuları da `wp:extent` taşır; yalnız resmin kutusu aranır.
        assert!(document_xml(path).contains(&format!("<wp:extent cx=\"{}\" cy=\"{}\"/>", extent.0, extent.1)), "{cm}");
        let names = media(path);
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(names[0].ends_with(".jpeg"), "{cm}: {names:?}");
        let pixmap = mupdf::Image::from_bytes(&archive(path).read(&names[0]).unwrap()).unwrap().to_pixmap().unwrap();
        assert_eq!((pixmap.width(), pixmap.height()), size, "{cm}");
        let (w, h, n) = (pixmap.width() as usize, pixmap.height() as usize, usize::from(pixmap.n()));
        assert_eq!(n, 1, "{cm}: gri kaynak gri JPEG olmalı");
        let red = |x: usize, y: usize| i32::from(pixmap.samples()[(y * w + x) * n]);
        for (got, want) in [(red(1, 1), corners[0]), (red(w - 2, 1), corners[1]), (red(1, h - 2), corners[2]), (red(w - 2, h - 2), corners[3])] {
            assert!((got - want).abs() <= 40, "{cm}: {got} {want}");
        }
    }

    /// RGB kaynak, 90° dönüş: JPEG'de kanallar yer değiştirmez (köşeler kırmızı/yeşil/mavi/beyaz kalır).
    #[test]
    fn docx_rotated_rgb_image_keeps_channels() {
        let dir = TestDir::new();
        let mut raw = Vec::new();
        for y in 0..8 {
            for x in 0..16 {
                raw.extend_from_slice(match (x < 8, y < 4) {
                    (true, true) => &[255u8, 0, 0],
                    (false, true) => &[0, 255, 0],
                    (true, false) => &[0, 0, 255],
                    (false, false) => &[255, 255, 255],
                });
            }
        }
        let pdf = pdf_with_image_cm("FlateDecode", "DeviceRGB", (16, 8), &flate_stored(&raw), 1, "0 60 -40 0 100 100");
        let result = run(&dir.file("rgb.pdf", &pdf), TextExport::Docx, &dir.0, None);
        let names = media(written(&result).0);
        assert!(names[0].ends_with(".jpeg"), "{names:?}");
        let pixmap = mupdf::Image::from_bytes(&archive(written(&result).0).read(&names[0]).unwrap()).unwrap().to_pixmap().unwrap();
        let (w, h, n) = (pixmap.width() as usize, pixmap.height() as usize, usize::from(pixmap.n()));
        assert_eq!((w, h, n), (8, 16, 3));
        let rgb = |x: usize, y: usize| [0, 1, 2].map(|c| i32::from(pixmap.samples()[(y * w + x) * n + c]));
        // Ekran köşeleri: kaynağın sağ üst (yeşil), sağ alt (beyaz), sol üst (kırmızı), sol alt (mavi).
        for (got, want) in [(rgb(1, 1), [0, 255, 0]), (rgb(w - 2, 1), [255, 255, 255]), (rgb(1, h - 2), [255, 0, 0]), (rgb(w - 2, h - 2), [0, 0, 255])] {
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 60), "{got:?} {want:?}");
        }
    }

    /// Renk anahtarlı döndürülmüş resim JPEG'e gitmez (saydam yer korunur): PNG, anahtarlanan çeyrek saydam.
    #[test]
    fn docx_rotated_colorkey_image_stays_png_with_transparency() {
        let dir = TestDir::new();
        let pdf = pdf_with_images_key("FlateDecode", "DeviceGray", (16, 8), &[&quadrant_gray_16x8()], None, Some((0, 0)), 1, "0 60 -40 0 100 100", 0);
        let (w, h, n, px) = docx_png_pixels(&dir, "key.pdf", &pdf);
        assert_eq!((w, h), (8, 16));
        let alpha = |x: usize, y: usize| i32::from(px[(y * w + x) * n + 3]);
        // Kaynağın sol üstü (0x00) anahtarlı: 90° sonrası sol alt köşe saydam, öteki köşeler opak.
        assert!(alpha(1, h - 2) < 10, "{}", alpha(1, h - 2));
        for (x, y) in [(1, 1), (w - 2, 1), (w - 2, h - 2)] {
            assert!(alpha(x, y) > 245, "({x},{y}) {}", alpha(x, y));
        }
    }

    /// Çok uzun döndürülmüş resim: en uzun kenar 8192 px'e kısılır (9000x2 kaynak, 90° -> 2x9000 -> 1x8192), JPEG kalır.
    #[test]
    fn docx_rotated_huge_image_is_capped_at_8192_px() {
        let dir = TestDir::new();
        let pdf = pdf_with_image_cm("FlateDecode", "DeviceGray", (9000, 2), &flate_stored(&vec![0x80; 18000]), 1, "0 60 -40 0 100 100");
        let result = run(&dir.file("huge.pdf", &pdf), TextExport::Docx, &dir.0, None);
        let names = media(written(&result).0);
        assert!(names[0].ends_with(".jpeg"), "{names:?}");
        let pixmap = mupdf::Image::from_bytes(&archive(written(&result).0).read(&names[0]).unwrap()).unwrap().to_pixmap().unwrap();
        assert_eq!((pixmap.width(), pixmap.height()), (1, 8192));
    }

    /// Döndürülmüş + yazı alanından uzun: görünen kutu orantılı küçülür, medya yine kaynak boyutunda JPEG.
    #[test]
    fn docx_rotated_oversize_image_is_jpeg_and_fits_text_area() {
        let dir = TestDir::new();
        // 400x800 pt görünen kutu (90°): yükseklik 13718 twip'e (8710930 EMU) indirilir, oran 1:2.
        let pdf = pdf_with_image_cm("FlateDecode", "DeviceGray", (16, 8), &quadrant_gray_16x8(), 1, "0 800 -400 0 500 100");
        let result = run(&dir.file("rotbig.pdf", &pdf), TextExport::Docx, &dir.0, None);
        let (path, _) = written(&result);
        assert_extents_of(path, 1, (4_355_465, 8_710_930));
        let names = media(path);
        assert!(names[0].ends_with(".jpeg"), "{names:?}");
        let pixmap = mupdf::Image::from_bytes(&archive(path).read(&names[0]).unwrap()).unwrap().to_pixmap().unwrap();
        assert_eq!((pixmap.width(), pixmap.height()), (8, 16));
    }

    /// Yuvarlak olmayan koordinatlı 90° dönüş, 1 piksellik dama deseni: PNG yolunda (maskeli) kaynak pikselleri kaymadan kopyalanır.
    #[test]
    fn docx_rotated_image_copies_pixels_exactly_at_fractional_coordinates() {
        let dir = TestDir::new();
        let value = |x: usize, y: usize| if (x + y) % 2 == 0 { 0x20u8 } else { 0xE0 };
        let raw: Vec<u8> = (0..2).flat_map(|y| (0..4).map(move |x| value(x, y))).collect();
        let pdf = pdf_with_images("FlateDecode", "DeviceGray", (4, 2), &[&flate_stored(&raw)], Some((&flate_stored(&[0xFF; 8]), (4, 2), false)), 1, "0 841.89 -595.28 0 595.28 0.37", 0);
        let (w, h, n, px) = docx_png_pixels(&dir, "checker.pdf", &pdf);
        assert_eq!((w, h), (2, 4));
        // Ekran (x, y) = kaynak (3 - y, x).
        for y in 0..h {
            for x in 0..w {
                let got = i32::from(px[(y * w + x) * n]);
                assert!((got - i32::from(value(3 - y, x))).abs() <= 1, "({x},{y}) {got}");
            }
        }
    }

    /// Eğik (rastgele açılı) resim: görünen kutu sınırlayıcı kutudur, paralelkenar dışı köşeler saydamdır, orta opaktır (PNG, kaynak çözünürlüğünde).
    #[test]
    fn docx_skewed_image_uses_bounding_box_with_transparent_corners() {
        let dir = TestDir::new();
        let pdf = pdf_with_image_cm("FlateDecode", "DeviceGray", (16, 16), &flate_stored(&[0x80; 256]), 1, "40 10 -10 40 20 100");
        let source = dir.file("skew.pdf", &pdf);
        let result = run(&source, TextExport::Docx, &dir.0, None);
        // Köşeler (0,0) (40,10) (-10,40) (30,50): kutu 50 x 50 pt = 635000 EMU.
        assert_extents_of(written(&result).0, 1, (635_000, 635_000));
        let (w, h, n, px) = docx_png_pixels(&dir, "skew2.pdf", &pdf);
        // Yoğunluk görünen alana (|det| = 1700 pt²) göre: 256 piksel / 1700 pt² -> kutu 50 pt = 20 piksel.
        assert_eq!((w, h), (20, 20));
        let alpha = |x: usize, y: usize| i32::from(px[(y * w + x) * n + 3]);
        for (x, y) in [(1, 1), (w - 2, 1), (1, h - 2), (w - 2, h - 2)] {
            assert!(alpha(x, y) < 10, "köşe ({x},{y}): {}", alpha(x, y));
        }
        assert!(alpha(w / 2, h / 2) > 240, "{}", alpha(w / 2, h / 2));
    }

    /// Neredeyse çökmüş eğik matris (|det| ≈ 2 pt²): piksel boyutu kaynağı (100x100) aşıp 8192'ye patlamaz.
    #[test]
    fn docx_nearly_collapsed_matrix_stays_near_source_resolution() {
        let dir = TestDir::new();
        let pdf = pdf_with_image_cm("FlateDecode", "DeviceGray", (100, 100), &flate_stored(&vec![0x80; 10_000]), 1, "100 100 100 100.02 0 0");
        let (w, h, _, _) = docx_png_pixels(&dir, "collapsed.pdf", &pdf);
        // Kutu 200x200 pt; eksen başına kaynak yoğunluğu 100/141,4 -> yaklaşık 142 piksel.
        assert!((100..=150).contains(&w) && (100..=150).contains(&h), "{w}x{h}");
    }

    /// Yazı alanından (A4, 2,54 cm kenar boşluğu) geniş ya da uzun resim orantılı küçülür.
    #[test]
    fn docx_oversize_image_is_scaled_to_fit_text_area() {
        let dir = TestDir::new();
        let flate = flate_gray_2x2();
        // Geniş: 800x400 pt -> genişlik 9026 twip (5731510 EMU), oran 2:1.
        let source = dir.file("wide.pdf", &pdf_with_image_cm("FlateDecode", "DeviceGray", (2, 2), &flate, 1, "800 0 0 400 0 0"));
        assert_extents_of(written(&run(&source, TextExport::Docx, &dir.0, None)).0, 1, (5_731_510, 2_865_755));
        // Uzun: 300x1200 pt -> yükseklik 13718 twip (yazı alanı 13958 eksi 240 pay), oran 1:4.
        let source = dir.file("tall.pdf", &pdf_with_image_cm("FlateDecode", "DeviceGray", (2, 2), &flate, 1, "300 0 0 1200 0 0"));
        assert_extents_of(written(&run(&source, TextExport::Docx, &dir.0, None)).0, 1, (2_177_733, 8_710_930));
    }

    /// Her PDF sayfası Word'de yeni sayfadan başlar: N sayfa, N-1 sayfa sonu (sonuncudan sonra yok).
    #[test]
    fn docx_every_pdf_page_starts_a_new_word_page() {
        let dir = TestDir::new();
        for pages in [1, 2, 5] {
            let source = dir.file(&format!("pages{pages}.pdf"), &fixture(TEXT, pages));
            let result = run(&source, TextExport::Docx, &dir.0, None);
            let xml = document_xml(written(&result).0);
            assert_eq!(xml.matches("<w:pageBreakBefore/>").count(), pages - 1, "{pages}");
            // Ayraç sayfanın içeriğinden önce gelir: her parçada tam bir sayfanın metni vardır.
            for part in xml.split("<w:pageBreakBefore/>") {
                assert_eq!(part.matches("Elektronik").count(), 1, "{pages}");
            }
        }
    }

    #[test]
    fn txt_pages_separated_by_blank_line_utf8_crlf() {
        let dir = TestDir::new();
        let source = dir.file("two.pdf", &fixture(TEXT, 2));
        let result = run(&source, TextExport::Txt, &dir.0, None);
        let (path, _) = written(&result);
        assert_eq!(path, dir.0.join("two.txt"));
        let bytes = std::fs::read(path).unwrap();
        assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        assert_eq!(bytes, b"Elektronik imza\r\n\r\nElektronik imza\r\n");
    }

    #[test]
    fn txt_lines_of_one_page_joined_with_crlf() {
        let dir = TestDir::new();
        let stream = "BT /F 12 Tf 20 100 Td (Birinci satir) Tj 0 -20 Td (Ikinci satir) Tj ET\n";
        let source = dir.file("lines.pdf", &fixture(stream, 1));
        let result = run(&source, TextExport::Txt, &dir.0, None);
        assert_eq!(std::fs::read(written(&result).0).unwrap(), b"Birinci satir\r\nIkinci satir\r\n");
    }

    #[test]
    fn txt_turkish_letters_roundtrip() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(SCAN, 1));
        let word = "ÇĞİÖŞÜçğıöşü";
        let result = run(&source, TextExport::Txt, &dir.0, Some(&fake(word)));
        let (path, ocr_pages) = written(&result);
        assert_eq!(ocr_pages, 1);
        assert_eq!(std::fs::read_to_string(path).unwrap(), format!("{word}\r\n"));
    }

    #[test]
    fn export_ocr_off_sends_scanned_pages_to_word_as_images() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(SCAN, 2));
        let docx = run(&source, TextExport::Docx, &dir.0, None);
        let (path, ocr_pages) = written(&docx);
        assert_eq!(ocr_pages, 0);
        assert!(docx.missing_langs.is_empty());
        assert!(!document_xml(path).contains("<w:t"));
        // OCR kapalı: tarama sayfası Word'e resim olarak gider (sayfa başına bir resim); .txt boş kalır.
        assert_eq!(media(path).len(), 2);
        assert!(!is_empty(&docx));
        let txt = run(&source, TextExport::Txt, &dir.0, None);
        assert_eq!(std::fs::read(written(&txt).0).unwrap(), b"");
    }

    /// Taramanın üstündeki görünür sözcükler (sayfa numarası gibi) Word'de de kalır; OCR kapalıyken tarama resmi de gider.
    #[test]
    fn export_ocr_off_keeps_visible_words_of_scanned_page() {
        let dir = TestDir::new();
        let source = dir.file("footer.pdf", &fixture(&format!("{SCAN}{TEXT}"), 1));
        let docx = run(&source, TextExport::Docx, &dir.0, None);
        let (path, _) = written(&docx);
        assert_eq!(document_xml(path).matches("Elektronik imza").count(), 1);
        assert_eq!(media(path).len(), 1);
        let txt = run(&source, TextExport::Txt, &dir.0, None);
        assert_eq!(std::fs::read(written(&txt).0).unwrap(), b"Elektronik imza\r\n");
    }

    /// Resim metnin önünde ya da arkasında çizilse de metin bir kez, resim bir kez gider (docx.c resimde döngüyü kesiyordu).
    #[test]
    fn docx_keeps_text_and_image_in_either_drawing_order() {
        let dir = TestDir::new();
        let logo = "q 40 0 0 40 20 250 cm BI /W 1 /H 1 /BPC 8 /CS /G /F /AHx ID FF>
EI Q
";
        for (name, stream) in [("scan-text", format!("{SCAN}{TEXT}")), ("text-scan", format!("{TEXT}{SCAN}")), ("logo-text", format!("{logo}{TEXT}"))] {
            let source = dir.file(&format!("{name}.pdf"), &fixture(&stream, 1));
            let docx = run(&source, TextExport::Docx, &dir.0, None);
            let (path, _) = written(&docx);
            if name == "logo-text" {
                // Ad dürüst kalsın: küçük logo tarama değil, sıradan metin sayfasıdır.
                let doc = crate::Document::open_bytes(&std::fs::read(&source).unwrap(), None).unwrap();
                assert_eq!(classify_page(&doc, 0).unwrap(), PageScan::Text);
            }
            assert_eq!(document_xml(path).matches("Elektronik imza").count(), 1, "{name}");
            assert_eq!(media(path).len(), 1, "{name}");
        }
    }

    fn is_empty(result: &ExportResult) -> bool {
        match result.outcomes.as_slice() {
            [ExportFileOutcome::Written { empty, .. }] => *empty,
            other => panic!("expected one written file: {other:?}"),
        }
    }

    #[test]
    fn export_marks_output_without_text_as_empty() {
        let dir = TestDir::new();
        let scan = dir.file("scan.pdf", &fixture(SCAN, 2));
        let text = dir.file("edit_basic.pdf", &fixture_file("edit_basic.pdf"));
        let footer = dir.file("footer.pdf", &fixture(&format!("{SCAN}{TEXT}"), 1));
        let backend = fake("iğne");
        for kind in [TextExport::Docx, TextExport::Txt] {
            // OCR kapalı: yalnız taranmış sayfalar var; .txt boş, Word'de sayfa resimleri içerik sayılır.
            assert_eq!(is_empty(&run(&scan, kind, &dir.0, None)), kind == TextExport::Txt, "{kind:?}");
            // OCR açık: tanınan metin çıktıya girer.
            assert!(!is_empty(&run(&scan, kind, &dir.0, Some(&backend))), "{kind:?}");
            assert!(!is_empty(&run(&text, kind, &dir.0, None)), "{kind:?}");
            // Taramanın üstündeki görünür sözcük de metindir.
            assert!(!is_empty(&run(&footer, kind, &dir.0, None)), "{kind:?}");
        }
    }

    struct FailingBackend;
    impl OcrBackend for FailingBackend {
        fn recognize(&self, _: &[u8], _: u32, _: u32) -> Result<OcrPage, CoreError> {
            Err(CoreError::Internal("ocr failed".into()))
        }
        fn max_dimension(&self) -> u32 {
            300
        }
    }

    #[test]
    fn export_reports_pages_ocr_could_not_read() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(SCAN, 3));
        for kind in [TextExport::Docx, TextExport::Txt] {
            let result = export_pdfs(
                vec![input(&source)],
                kind,
                Some(&dir.0),
                Some((&FailingBackend, LANGS)),
                &Arc::new(AtomicBool::new(false)),
                |_| {},
            );
            assert!(matches!(result.outcomes.as_slice(), [ExportFileOutcome::Written { ocr_pages: 0, ocr_failed: 3, .. }]), "{:?}", result.outcomes);
        }
    }

    /// Çıktı klasörü verilmezse dosya kaynağın yanına, ASCII dışı adlarla da yazılır.
    #[test]
    fn export_next_to_source_with_non_ascii_names() {
        let dir = TestDir::new();
        let folder = dir.0.join("çıktı");
        std::fs::create_dir(&folder).unwrap();
        let source = folder.join("şöyle.pdf");
        std::fs::write(&source, fixture(TEXT, 1)).unwrap();
        for (kind, name) in [(TextExport::Docx, "şöyle.docx"), (TextExport::Txt, "şöyle.txt")] {
            let result = export_pdfs(vec![input(&source)], kind, None, None, &Arc::new(AtomicBool::new(false)), |_| {});
            assert_eq!(written(&result).0, folder.join(name));
            assert!(folder.join(name).metadata().unwrap().len() > 0);
        }
    }

    #[test]
    fn export_encrypted_with_password_ok() {
        let dir = TestDir::new();
        let plain = dir.file("plain.pdf", &fixture(TEXT, 1));
        let path = dir.0.join("secret.pdf");
        let doc = PdfDocument::open(plain.to_str().unwrap()).unwrap();
        let mut options = PdfWriteOptions::default();
        options.set_encryption(Encryption::Aes256).set_user_password("user").set_owner_password("owner").set_permissions(Permission::PRINT);
        doc.save_with_options(path.to_str().unwrap(), options).unwrap();
        drop(doc);
        std::fs::remove_file(plain).unwrap();
        let export = |password: Option<&str>, kind| {
            let input = PdfInput { path: path.clone(), password: password.map(str::to_owned) };
            export_pdfs(vec![input], kind, Some(&dir.0), None, &Arc::new(AtomicBool::new(false)), |_| {})
        };
        assert_eq!(export(None, TextExport::Txt).outcomes, [ExportFileOutcome::Failed(CoreError::NeedsPassword)]);
        let docx = export(Some("user"), TextExport::Docx);
        // Çıktının parolası yoktur: doğrudan açılır.
        assert!(document_xml(written(&docx).0).contains("Elektronik"));
        let txt = export(Some("user"), TextExport::Txt);
        assert_eq!(std::fs::read(written(&txt).0).unwrap(), b"Elektronik imza\r\n");
    }

    #[test]
    fn export_signals_no_ocr_targets_only_for_text_pdfs() {
        let dir = TestDir::new();
        let text = dir.file("text.pdf", &fixture(TEXT, 1));
        let scan = dir.file("scan.pdf", &fixture(SCAN, 2));
        let backend = fake("iğne");
        let events = |source: &Path| {
            let mut seen = Vec::new();
            export_pdfs(vec![input(source)], TextExport::Txt, Some(&dir.0), Some((&backend, LANGS)), &Arc::new(AtomicBool::new(false)), |progress| {
                seen.push(match progress {
                    ExportProgress::Started { .. } => "started".to_owned(),
                    ExportProgress::Page { done, total, .. } => format!("page {done}/{total}"),
                    ExportProgress::NoOcrTargets { .. } => "none".to_owned(),
                    ExportProgress::Finished { .. } => "finished".to_owned(),
                });
            });
            seen
        };
        let text_events = events(&text);
        assert_eq!(text_events, ["started", "page 0/0", "page 0/0", "none", "finished"], "{text_events:?}");
        // OCR kapalıyken sinyal yok.
        let mut off = Vec::new();
        export_pdfs(vec![input(&text)], TextExport::Txt, Some(&dir.0), None, &Arc::new(AtomicBool::new(false)), |progress| {
            off.push(matches!(progress, ExportProgress::NoOcrTargets { .. }));
        });
        assert!(off.iter().all(|none| !none), "{off:?}");
        let scan_events = events(&scan);
        assert!(!scan_events.contains(&"none".to_owned()), "{scan_events:?}");
        assert!(scan_events.iter().any(|e| e == "page 2/2"), "{scan_events:?}");
    }

    #[test]
    fn export_cancel_no_partial_file() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(SCAN, 3));
        for kind in [TextExport::Docx, TextExport::Txt] {
            // OCR sürerken iptal.
            let cancel = Arc::new(AtomicBool::new(false));
            let backend = fake("iğne");
            let result = export_pdfs(vec![input(&source)], kind, Some(&dir.0), Some((&backend, LANGS)), &cancel, |progress| {
                if matches!(progress, ExportProgress::Page { done: 1, .. }) {
                    cancel.store(true, Relaxed);
                }
            });
            assert!(result.cancelled && result.outcomes.is_empty());
            assert_eq!(dir.count(), 1);
            // Yazım başlarken (OCR yok) iptal: işçi sayfa döngüsünde görür.
            let cancel = Arc::new(AtomicBool::new(false));
            let flag = cancel.clone();
            let result = export_pdfs_with(vec![input(&source)], kind, Some(&dir.0), false, None, &cancel, &move |_| {
                flag.store(true, Relaxed);
                None
            }, &|| {}, |_| {});
            assert!(result.cancelled && result.outcomes.is_empty());
            assert_eq!(dir.count(), 1);
        }
    }

    #[cfg(windows)]
    #[test]
    fn export_unwritable_target_is_failed_not_abort() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = TestDir::new();
        let source = dir.file("text.pdf", &fixture(TEXT, 1));
        // Geçici dosya başka bir tutamakla kilitli: yazıcı hiç açılamaz (kapanış değil, açılış hatası). Süreç yaşamalı, sonuç `Failed` olmalı.
        let result = export_pdfs_with(
            vec![input(&source)],
            TextExport::Docx,
            Some(&dir.0),
            false,
            None,
            &Arc::new(AtomicBool::new(false)),
            &|tmp| Some(std::fs::OpenOptions::new().write(true).share_mode(0).open(tmp).unwrap()),
            &|| {},
            |_| {},
        );
        assert!(matches!(result.outcomes.as_slice(), [ExportFileOutcome::Failed(_)]), "{:?}", result.outcomes);
        assert!(!result.cancelled);
        assert_eq!(dir.count(), 1);
    }

    /// Yazıcı açıldıktan sonra dosya kilitlenir: `close` gerçekten hata verir; süreç düşmez, geçici dosya kalmaz.
    #[cfg(windows)]
    #[test]
    fn export_writer_close_error_is_failed_not_abort() {
        let dir = TestDir::new();
        let source = dir.file("text.pdf", &fixture(TEXT, 1));
        LOCK_DIRS.lock().unwrap().push(dir.0.clone());
        let result = run(&source, TextExport::Docx, &dir.0, None);
        LOCK_DIRS.lock().unwrap().retain(|locked| locked != &dir.0);
        assert!(matches!(result.outcomes.as_slice(), [ExportFileOutcome::Failed(CoreError::Internal(_))]), "{:?}", result.outcomes);
        assert!(!result.cancelled);
        assert_eq!(dir.count(), 1);
    }

    /// Yazım bittikten sonra, yayımlamadan önce gelen iptal dosya bırakmaz.
    #[test]
    fn export_cancel_between_write_and_publish_leaves_nothing() {
        let dir = TestDir::new();
        let source = dir.file("text.pdf", &fixture(TEXT, 1));
        for kind in [TextExport::Docx, TextExport::Txt] {
            let cancel = Arc::new(AtomicBool::new(false));
            let flag = cancel.clone();
            let result = export_pdfs_with(vec![input(&source)], kind, Some(&dir.0), false, None, &cancel, &|_| None, &move || flag.store(true, Relaxed), |_| {});
            assert!(result.cancelled && result.outcomes.is_empty());
            assert_eq!(dir.count(), 1);
        }
    }

    /// Çizimi yarıda kalan sayfanın aygıtını yazıcı bırakır; ikinci bırakma süreci düşürürdü.
    #[test]
    fn docx_writer_abandoned_page_drops_cleanly() {
        let dir = TestDir::new();
        let path = dir.0.join("abandoned.docx");
        let mut writer = DocumentWriter::new(path.to_str().unwrap(), "docx", "").unwrap();
        let device = writer.begin_page(mupdf::Rect::new(0., 0., 200., 300.)).unwrap();
        writer.abandon_page(device);
        drop(writer);
    }

    #[test]
    fn export_never_overwrites_existing_output() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(TEXT, 1));
        dir.file("scan.docx", b"existing");
        let result = run(&source, TextExport::Docx, &dir.0, None);
        assert_eq!(written(&result).0, dir.0.join("scan (2).docx"));
        assert_eq!(std::fs::read(dir.0.join("scan.docx")).unwrap(), b"existing");
        // Ad seçildikten sonra, yayımlamadan önce başka bir işlem aynı adı alır.
        let taken = dir.0.join("scan.txt");
        let hook_taken = taken.clone();
        let result = export_pdfs_with(
            vec![input(&source)],
            TextExport::Txt,
            Some(&dir.0),
            false,
            None,
            &Arc::new(AtomicBool::new(false)),
            &move |_| {
                std::fs::write(&hook_taken, b"existing").unwrap();
                None
            },
            &|| {},
            |_| {},
        );
        assert_eq!(std::fs::read(&taken).unwrap(), b"existing");
        assert_eq!(written(&result).0, dir.0.join("scan (2).txt"));
        assert_eq!(dir.count(), 5);
    }

    #[test]
    fn export_source_unchanged_after_ocr() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(SCAN, 1));
        let original = std::fs::read(&source).unwrap();
        let result = run(&source, TextExport::Docx, &dir.0, Some(&fake("iğne")));
        assert_eq!(written(&result).1, 1);
        assert_eq!(std::fs::read(&source).unwrap(), original);
        assert_eq!(dir.count(), 2);
    }

    // ---- Markdown ----

    fn run_md(path: &Path, dir: &Path, strip_headers: bool, english: bool, ocr: Option<&FakeBackend>) -> ExportResult {
        export_pdfs_named(
            vec![input(path)],
            TextExport::Markdown { strip_headers },
            Some(dir),
            english,
            ocr.map(|backend| (backend as &dyn OcrBackend, LANGS)),
            &Arc::new(AtomicBool::new(false)),
            |_| {},
        )
    }

    fn md_text(result: &ExportResult) -> String {
        String::from_utf8(std::fs::read(written(result).0).unwrap()).unwrap()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut found: Vec<String> = dir.read_dir().unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        found.sort();
        found
    }

    fn image_pdf() -> Vec<u8> {
        pdf_with_image("FlateDecode", "DeviceGray", (2, 2), &flate_gray_2x2(), 1)
    }

    #[test]
    fn md_export_writes_md_and_images_folder() {
        let dir = TestDir::new();
        let source = dir.file("a.pdf", &image_pdf());
        let result = run_md(&source, &dir.0, false, false, None);
        assert_eq!(written(&result).0, dir.0.join("a.md"));
        let text = md_text(&result);
        assert!(text.contains("Elektronik imza") && text.contains("![](a_gorseller/resim-001.jpg)"), "{text}");
        assert_eq!(names(&dir.0), ["a.md", "a.pdf", "a_gorseller"]);
        assert_eq!(names(&dir.0.join("a_gorseller")), ["resim-001.jpg"]);
        assert!(matches!(result.outcomes.as_slice(), [ExportFileOutcome::Written { failed_images: 0, empty: false, .. }]));
        // İngilizce arayüz: klasör eki `_images`.
        let result = run_md(&source, &dir.0, false, true, None);
        assert_eq!(written(&result).0, dir.0.join("a (2).md"));
        assert!(md_text(&result).contains("![](a%20%282%29_images/resim-001.jpg)"));
        assert!(dir.0.join("a (2)_images").is_dir());
    }

    #[test]
    fn md_export_no_images_no_folder() {
        let dir = TestDir::new();
        let source = dir.file("t.pdf", &fixture(TEXT, 1));
        let result = run_md(&source, &dir.0, false, false, None);
        assert_eq!(md_text(&result), "Elektronik imza\r\n");
        assert_eq!(names(&dir.0), ["t.md", "t.pdf"]);
    }

    /// Review Focus 1: `.md` ya da klasör adı doluysa ikisi birlikte sonraki numarayı alır; var olana dokunulmaz.
    #[test]
    fn md_export_collision_picks_common_suffix() {
        let source_bytes = image_pdf();
        // .md var, klasör yok.
        let dir = TestDir::new();
        let source = dir.file("a.pdf", &source_bytes);
        dir.file("a.md", b"old");
        let result = run_md(&source, &dir.0, false, false, None);
        assert_eq!(written(&result).0, dir.0.join("a (2).md"));
        assert!(md_text(&result).contains("a%20%282%29_gorseller/resim-001.jpg"));
        assert_eq!(std::fs::read(dir.0.join("a.md")).unwrap(), b"old");
        assert!(dir.0.join("a (2)_gorseller/resim-001.jpg").is_file() && !dir.0.join("a_gorseller").exists());
        // Klasör var (eski çıktının resimleri), .md yok.
        let dir = TestDir::new();
        let source = dir.file("a.pdf", &source_bytes);
        std::fs::create_dir(dir.0.join("a_gorseller")).unwrap();
        dir.file("a_gorseller/keep.txt", b"keep");
        let result = run_md(&source, &dir.0, false, false, None);
        assert_eq!(written(&result).0, dir.0.join("a (2).md"));
        assert_eq!(names(&dir.0.join("a_gorseller")), ["keep.txt"]);
        assert!(dir.0.join("a (2)_gorseller/resim-001.jpg").is_file());
        // Resim yok: yalnız `.md` adı boş olmalı; eski klasör engel olmaz.
        let dir = TestDir::new();
        let source = dir.file("t.pdf", &fixture(TEXT, 1));
        std::fs::create_dir(dir.0.join("t_gorseller")).unwrap();
        let result = run_md(&source, &dir.0, false, false, None);
        assert_eq!(written(&result).0, dir.0.join("t.md"));
    }

    #[test]
    fn md_export_ocr_on_scanned_has_text_no_image() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(SCAN, 1));
        let result = run_md(&source, &dir.0, false, false, Some(&fake("iğne")));
        assert_eq!(written(&result).1, 1);
        assert_eq!(md_text(&result), "iğne\r\n");
        assert_eq!(names(&dir.0), ["scan.md", "scan.pdf"]);
    }

    #[test]
    fn md_export_ocr_off_scanned_has_page_image_and_visible_text() {
        let dir = TestDir::new();
        let source = dir.file("scan.pdf", &fixture(&format!("{SCAN}{TEXT}"), 1));
        let result = run_md(&source, &dir.0, false, false, None);
        let text = md_text(&result);
        assert!(text.contains("Elektronik imza") && text.contains("![](scan_gorseller/resim-001.jpg)"), "{text}");
        // Gömülü resim ayrıca yazılmaz: klasörde yalnız sayfa resmi var.
        assert_eq!(names(&dir.0.join("scan_gorseller")), ["resim-001.jpg"]);
        // OCR açıkken tanıma başarısızsa sayfa yine Scanned kalır: resim + görünür metin.
        let result = export_pdfs_named(
            vec![input(&source)],
            TextExport::Markdown { strip_headers: false },
            Some(&dir.0),
            false,
            Some((&FailingBackend, LANGS)),
            &Arc::new(AtomicBool::new(false)),
            |_| {},
        );
        assert!(matches!(result.outcomes.as_slice(), [ExportFileOutcome::Written { ocr_failed: 1, .. }]));
        assert!(md_text(&result).contains("scan%20%282%29_gorseller/resim-001.jpg"));
        assert_eq!(names(&dir.0.join("scan (2)_gorseller")), ["resim-001.jpg"]);
    }

    #[test]
    fn md_export_already_ocr_scan_text_only() {
        let dir = TestDir::new();
        let source = dir.file("redact_scan_ocr.pdf", &fixture_file("redact_scan_ocr.pdf"));
        let word = first_word(&source);
        let backend = fake("yeni");
        for ocr in [None, Some(&backend)] {
            let result = run_md(&source, &dir.0, false, false, ocr);
            let text = md_text(&result);
            assert!(text.contains(&word) && !text.contains("yeni") && !text.contains("!["), "{word}: {text}");
        }
        assert!(names(&dir.0).iter().all(|name| !name.ends_with("_gorseller")));
    }

    #[test]
    fn md_export_encrypted_with_password_ok() {
        let dir = TestDir::new();
        let plain = dir.file("plain.pdf", &fixture(TEXT, 1));
        let path = dir.0.join("secret.pdf");
        let doc = PdfDocument::open(plain.to_str().unwrap()).unwrap();
        let mut options = PdfWriteOptions::default();
        options.set_encryption(Encryption::Aes256).set_user_password("user").set_owner_password("owner").set_permissions(Permission::PRINT);
        doc.save_with_options(path.to_str().unwrap(), options).unwrap();
        drop(doc);
        std::fs::remove_file(plain).unwrap();
        let export = |password: Option<&str>| {
            let input = PdfInput { path: path.clone(), password: password.map(str::to_owned) };
            export_pdfs(vec![input], TextExport::Markdown { strip_headers: false }, Some(&dir.0), None, &Arc::new(AtomicBool::new(false)), |_| {})
        };
        assert_eq!(export(None).outcomes, [ExportFileOutcome::Failed(CoreError::NeedsPassword)]);
        assert_eq!(md_text(&export(Some("user"))), "Elektronik imza\r\n");
    }

    /// Review Focus 4: klasör yerine taşındı, `.md` henüz yok; iptal gelirse ne `.md` ne klasör kalır.
    #[test]
    fn md_export_cancel_leaves_no_md_and_no_folder() {
        let dir = TestDir::new();
        let source = dir.file("a.pdf", &image_pdf());
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        crate::md_export::publish::BETWEEN.with(|hook| *hook.borrow_mut() = Some(Box::new(move |_| flag.store(true, Relaxed))));
        let result = export_pdfs(vec![input(&source)], TextExport::Markdown { strip_headers: false }, Some(&dir.0), None, &cancel, |_| {});
        crate::md_export::publish::BETWEEN.with(|hook| *hook.borrow_mut() = None);
        assert!(result.cancelled && result.outcomes.is_empty());
        assert_eq!(names(&dir.0), ["a.pdf"]);
    }

    /// Üst bilgi iki sayfada tekrar ediyor; ayıklama seçeneği kurallara ulaşır.
    #[test]
    fn md_export_strip_headers_option_reaches_rules() {
        let dir = TestDir::new();
        let stream = "BT /F 12 Tf 20 285 Td (Ustbilgi) Tj ET\nBT /F 12 Tf 20 150 Td (Govde metni) Tj ET\n";
        let source = dir.file("h.pdf", &fixture(stream, 2));
        let kept = md_text(&run_md(&source, &dir.0, false, false, None));
        assert_eq!(kept.matches("Ustbilgi").count(), 2, "{kept}");
        let stripped = md_text(&run_md(&source, &dir.0, true, false, None));
        assert!(!stripped.contains("Ustbilgi") && stripped.contains("Govde metni"), "{stripped}");
    }

    /// Her sayfanın üstündeki aynı logo bir dosya olarak yazılır; üst/alt bilgi ayıklama açıkken dosya ve klasör hiç çıkmaz.
    #[test]
    fn md_export_repeated_logo_is_one_file_and_dropped_with_strip() {
        let dir = TestDir::new();
        // 1000x1300 sayfada üst %8 = 104 pt: logo y=1230..1290.
        let source = dir.file("l.pdf", &pdf_with_image_cm("FlateDecode", "DeviceGray", (2, 2), &flate_gray_2x2(), 2, "100 0 0 60 20 1230"));
        let kept = run_md(&source, &dir.0, false, false, None);
        let text = md_text(&kept);
        assert_eq!(text.matches("![](l_gorseller/resim-001.png)").count() + text.matches("![](l_gorseller/resim-001.jpg)").count(), 2, "{text}");
        assert_eq!(names(&dir.0.join("l_gorseller")).len(), 1);
        let stripped = run_md(&source, &dir.0, true, false, None);
        let text = md_text(&stripped);
        assert!(!text.contains("![]("), "{text}");
        assert_eq!(names(&dir.0).iter().filter(|n| n.starts_with("l (2)") && n.ends_with("_gorseller")).count(), 0, "{:?}", names(&dir.0));
    }

    /// Aynı resim hem her sayfanın üst bandında hem gövdede: üst bant kullanımları ayıklanır, gövdedeki kalır ve dosyası klasörde bulunur.
    #[test]
    fn md_export_header_image_dropped_but_body_use_and_file_survive() {
        let dir = TestDir::new();
        let body = "q 80 0 0 80 300 600 cm /Im Do Q
";
        let source = dir.file("m.pdf", &pdf_with_images_text("FlateDecode", "DeviceGray", (2, 2), &[&flate_gray_2x2()], None, None, 2, "100 0 0 60 20 1230", 0, body));
        let text = md_text(&run_md(&source, &dir.0, true, false, None));
        let links: Vec<&str> = text.lines().filter(|l| l.starts_with("![](")).collect();
        assert_eq!(links.len(), 2, "{text}");
        assert!(links.iter().all(|l| l == &links[0]), "{text}");
        let folder = dir.0.join("m_gorseller");
        assert_eq!(names(&folder).len(), 1, "{:?}", names(&dir.0));
    }

    #[test]
    fn md_export_empty_marks_empty() {
        let dir = TestDir::new();
        let source = dir.file("blank.pdf", &fixture("", 1));
        let result = run_md(&source, &dir.0, false, false, None);
        assert!(is_empty(&result));
        assert!(matches!(result.outcomes.as_slice(), [ExportFileOutcome::Written { failed_images: 0, .. }]));
        assert_eq!(names(&dir.0), ["blank.md", "blank.pdf"]);
    }

    /// Çözülemeyen (sınırı aşan) resim sayılır, atlanır; klasör oluşmaz.
    #[test]
    fn md_export_counts_failed_images() {
        let dir = TestDir::new();
        let pdf = pdf_with_image("FlateDecode", "DeviceGray", (20_000, 10_000), &flate_gray_2x2(), 1);
        let source = dir.file("big.pdf", &pdf);
        let result = run_md(&source, &dir.0, false, false, None);
        assert!(matches!(result.outcomes.as_slice(), [ExportFileOutcome::Written { failed_images: 1, .. }]), "{:?}", result.outcomes);
        assert!(md_text(&result).contains("Elektronik imza"));
        assert_eq!(names(&dir.0), ["big.md", "big.pdf"]);
    }

    /// Test kancasını kurar; aday `.md` yollarını kaydeder, `act` her çağrıda çalışır. Dönüş: kaydedilen yollar.
    fn with_publish_hook(act: impl Fn(&Path) + 'static, run: impl FnOnce()) -> Vec<PathBuf> {
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = seen.clone();
        crate::md_export::publish::BETWEEN.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |path| {
                log.borrow_mut().push(path.to_owned());
                act(path);
            }));
        });
        run();
        crate::md_export::publish::BETWEEN.with(|hook| *hook.borrow_mut() = None);
        let found = seen.borrow().clone();
        found
    }

    /// Markdown'daki `![](…)` hedeflerini yüzde kodundan çözüp `dir`e göre dosya yolu yapar.
    fn image_targets(text: &str, dir: &Path) -> Vec<PathBuf> {
        text.split("![](")
            .skip(1)
            .map(|part| {
                let raw = part.split(')').next().unwrap();
                let mut bytes = Vec::new();
                let mut it = raw.bytes();
                while let Some(b) = it.next() {
                    if b == b'%' {
                        let hex: Vec<u8> = it.by_ref().take(2).collect();
                        bytes.push(u8::from_str_radix(std::str::from_utf8(&hex).unwrap(), 16).unwrap());
                    } else {
                        bytes.push(b);
                    }
                }
                dir.join(String::from_utf8(bytes).unwrap())
            })
            .collect()
    }

    /// `.md` adı yayımlama sırasında başkasınca alınır: var olan dosyaya dokunulmaz, resimler kaybolmaz, yeni bağlantılar çözülür.
    #[test]
    fn md_export_name_taken_during_publish_keeps_images() {
        let dir = TestDir::new();
        let source = dir.file("a.pdf", &image_pdf());
        let claim = dir.0.join("a.md");
        let claim_in_hook = claim.clone();
        let mut result = None;
        let seen = with_publish_hook(
            move |path| {
                if path == claim_in_hook {
                    std::fs::write(path, b"old").unwrap();
                }
            },
            || result = Some(run_md(&source, &dir.0, false, false, None)),
        );
        let result = result.unwrap();
        assert_eq!(seen, [claim.clone(), dir.0.join("a (2).md")]);
        assert_eq!(written(&result).0, dir.0.join("a (2).md"));
        assert_eq!(std::fs::read(&claim).unwrap(), b"old");
        let targets = image_targets(&md_text(&result), &dir.0);
        assert_eq!(targets.len(), 1);
        assert!(targets[0].is_file(), "{targets:?}");
        assert_eq!(names(&dir.0), ["a (2).md", "a (2)_gorseller", "a.md", "a.pdf"]);
    }

    /// Dolu aday ad yayımlama aşamasına hiç ulaşmaz (erken denetim).
    #[test]
    fn md_export_occupied_candidate_never_reaches_publish() {
        let dir = TestDir::new();
        let source = dir.file("a.pdf", &image_pdf());
        dir.file("a.md", b"old");
        let mut result = None;
        let seen = with_publish_hook(|_| {}, || result = Some(run_md(&source, &dir.0, false, false, None)));
        assert_eq!(seen, [dir.0.join("a (2).md")]);
        assert_eq!(written(&result.unwrap()).0, dir.0.join("a (2).md"));
    }

    /// Aynı adlı klasördeki ilgisiz dosya hiçbir koşulda silinmez (iptal dahil).
    #[test]
    fn md_export_never_deletes_files_in_a_same_named_folder() {
        let dir = TestDir::new();
        let source = dir.file("a.pdf", &image_pdf());
        std::fs::create_dir(dir.0.join("a_gorseller")).unwrap();
        dir.file("a_gorseller/keep.txt", b"keep");
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let mut result = None;
        with_publish_hook(
            move |_| flag.store(true, Relaxed),
            || result = Some(export_pdfs(vec![input(&source)], TextExport::Markdown { strip_headers: false }, Some(&dir.0), None, &cancel, |_| {})),
        );
        assert!(result.unwrap().cancelled);
        assert_eq!(std::fs::read(dir.0.join("a_gorseller/keep.txt")).unwrap(), b"keep");
        assert_eq!(names(&dir.0), ["a.pdf", "a_gorseller"]);
    }

    /// Özel klasör adı kaynak adından bağımsız ve sabit uzunluktadır (bileşen sınırı). MuPDF 260 karakterlik yolu açamadığı için uçtan uca deneme 150 karakterle yapılır.
    #[test]
    fn md_export_long_stem_stages_and_publishes() {
        let dir = TestDir::new();
        let staging = crate::md_export::publish::Staging::create(&dir.0).unwrap();
        assert_eq!(staging.path().file_name().unwrap().len(), ".yd-00000000.tmp".len());
        drop(staging);
        let stem = "x".repeat(150);
        let source = dir.file(&format!("{stem}.pdf"), &image_pdf());
        let result = run_md(&source, &dir.0, false, false, None);
        let (md, _) = written(&result);
        assert!(md.is_file());
        let targets = image_targets(&md_text(&result), &dir.0);
        assert!(targets.len() == 1 && targets[0].is_file(), "{targets:?}");
        assert!(names(&dir.0).iter().all(|name| !name.starts_with(".yd-")), "{:?}", names(&dir.0));
    }

    /// Boşluk, `#`, `%` ve parantezli adlar Markdown → PDF içe aktarıcısında aynı dosyaya çözülür.
    #[test]
    fn md_export_image_links_round_trip_through_the_importer() {
        let dir = TestDir::new();
        let source = dir.file("tax#1 %5 (a).pdf", &image_pdf());
        let result = run_md(&source, &dir.0, false, false, None);
        let text = md_text(&result);
        assert!(text.contains("tax%231%20%255%20%28a%29_gorseller/resim-001.jpg"), "{text}");
        let doc = crate::md_pdf::markdown_to_html(&text, &dir.0);
        assert_eq!((doc.images.len(), doc.failed_images), (1, 0), "{text}");
        assert_eq!(doc.images[0].file_name().unwrap(), "resim-001.jpg");
        assert_eq!(doc.images[0].parent().unwrap().file_name().unwrap(), "tax#1 %5 (a)_gorseller");
    }

    /// Yuvarlanmış tam sayı boyut sınırı aşar (9999,5 x 10000,4 piksel → 10000 x 10001), kesirli alan aşmaz: sayfa resmi yazılmaz, sayılır.
    #[test]
    fn md_export_page_raster_cap_uses_rounded_size() {
        let dir = TestDir::new();
        let mut doc = PdfDocument::new();
        let page = doc.new_page((4799.76, 4800.192)).unwrap();
        let mut page = page.object();
        let (mut resources, mut fonts) = (doc.new_dict().unwrap(), doc.new_dict().unwrap());
        fonts.dict_put("F", doc.add_simple_font(&Font::new("Helvetica").unwrap(), mupdf::SimpleFontEncoding::Latin).unwrap()).unwrap();
        resources.dict_put("Font", fonts).unwrap();
        page.dict_put("Resources", resources).unwrap();
        let stream = format!("q 4800 0 0 4801 0 0 cm BI /W 1 /H 1 /BPC 8 /CS /G /F /AHx ID FF>\nEI Q\n{TEXT}");
        let contents = doc.add_stream(&mupdf::Buffer::from_bytes(stream.as_bytes()).unwrap(), None, false).unwrap();
        page.dict_put("Contents", contents).unwrap();
        let mut bytes = Vec::new();
        doc.write_to(&mut bytes).unwrap();
        let source = dir.file("huge.pdf", &bytes);
        let result = run_md(&source, &dir.0, false, false, None);
        assert!(matches!(result.outcomes.as_slice(), [ExportFileOutcome::Written { failed_images: 1, .. }]), "{:?}", result.outcomes);
        assert!(md_text(&result).contains("Elektronik imza"));
        assert_eq!(names(&dir.0), ["huge.md", "huge.pdf"]);
    }

    /// `/Rotate 90` + `/CropBox` + bağlantı ek açıklaması: bağlantı metni ve hedefi hizalı kalır.
    #[test]
    fn md_export_rotated_cropped_page_keeps_link_alignment() {
        let dir = TestDir::new();
        let content = "BT /F 20 Tf 100 110 Td (Baglanti metni) Tj ET\n";
        let pdf = format!(
            "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
             3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 400 300]/CropBox[50 50 350 250]/Rotate 90/Resources<</Font<</F 5 0 R>>>>/Contents 4 0 R/Annots[6 0 R]>>endobj\n\
             4 0 obj<</Length {}>>stream\n{content}endstream endobj\n\
             5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj\n\
             6 0 obj<</Type/Annot/Subtype/Link/Rect[100 100 260 130]/Border[0 0 0]/A<</S/URI/URI(https://example.com/)>>>>endobj\n\
             trailer<</Root 1 0 R>>\n%%EOF\n",
            content.len()
        );
        let source = dir.file("rot.pdf", pdf.as_bytes());
        let text = md_text(&run_md(&source, &dir.0, false, false, None));
        assert!(text.contains("[Baglanti metni](https://example.com/)"), "{text}");
    }
}
