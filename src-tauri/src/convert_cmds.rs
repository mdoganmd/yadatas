use crate::dto::{CompressLevelDto, ConvertJobDto, ConvertProgressDto, ConvertResultDto, ErrorDto, ImageProbeDto};
use crate::windows::{Phase, Windows};
use pdf_core::convert::{self, InputOutcome, InputProgress, PdfInput};
use pdf_core::batch_compress as batch;
use pdf_core::export_text::{self, ExportFileOutcome, ExportProgress, TextExport};
use pdf_core::md_pdf::{self, MdFileOutcome, MdProgress};
use crate::office::{self, runner::{OfficeOutcome, OfficeProgress}};
use pdf_core::udf::{self, UdfFileOutcome, UdfProgress};
use pdf_core::ocr::batch::{self as ocr_batch, OcrBatchProgress, OcrFileOutcome};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering, Ordering::Relaxed},
    Arc, Condvar, Mutex,
};
use tauri::{AppHandle, Emitter, EventTarget, Manager, State, WebviewWindow};

#[derive(Default, Clone)]
pub(crate) struct ConvertState(Arc<Jobs>);

#[derive(Default)]
struct Jobs {
    windows: Mutex<HashMap<String, WindowJob>>,
    finished: Condvar,
}

#[derive(Default)]
struct WindowJob {
    active: Option<Arc<Job>>,
    pending_cancel: Option<String>,
    last_id: Option<String>,
}

struct Job {
    id: String,
    cancel: Arc<AtomicBool>,
}

struct ActiveJob {
    state: ConvertState,
    window: String,
    job: Arc<Job>,
}

impl ConvertState {
    fn begin(&self, windows: &Windows, label: &str, id: String) -> Result<ActiveJob, ErrorDto> {
        // Pencere kaydı ile iş kaydı arasında kapanış araya girmesin.
        let windows = windows.lock();
        if windows.phase(label) != Some(Phase::Open) {
            return Err(ErrorDto::code("cancelled"));
        }
        let mut jobs = self.0.windows.lock().unwrap_or_else(|e| e.into_inner());
        let slot = jobs.entry(label.to_owned()).or_default();
        if let Some(active) = &slot.active {
            // Pencerede zaten OCR varsa arayüz ayrı bir kod görür.
            let both_ocr = active.id.starts_with("ocr:") && id.starts_with("ocr:");
            return Err(ErrorDto::code(if both_ocr { "ocr_busy" } else { "convert_busy" }));
        }
        let cancelled = slot.pending_cancel.take().as_ref() == Some(&id);
        slot.last_id = Some(id.clone());
        let job = Arc::new(Job {
            id,
            cancel: Arc::new(AtomicBool::new(cancelled)),
        });
        slot.active = Some(job.clone());
        Ok(ActiveJob {
            state: self.clone(),
            window: label.to_owned(),
            job,
        })
    }

    fn request_cancel(&self, windows: &Windows, label: &str, id: String) {
        let windows = windows.lock();
        if windows.phase(label) != Some(Phase::Open) {
            return;
        }
        let mut jobs = self.0.windows.lock().unwrap_or_else(|e| e.into_inner());
        let slot = jobs.entry(label.to_owned()).or_default();
        if let Some(job) = slot.active.as_ref().filter(|job| job.id == id) {
            job.cancel.store(true, Relaxed);
        } else if slot.last_id.as_ref() != Some(&id) {
            // İptal komutu asenkron iş kaydından önce ulaşabilir.
            slot.pending_cancel = Some(id);
        }
    }

    pub(crate) fn cancel(&self, label: &str) {
        let jobs = self.0.windows.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(job) = jobs.get(label).and_then(|slot| slot.active.as_ref()) {
            job.cancel.store(true, Relaxed);
        }
    }

    pub(crate) fn cancel_and_wait(&self, label: &str) {
        let mut jobs = self.0.windows.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(job) = jobs.get(label).and_then(|slot| slot.active.as_ref()) {
            job.cancel.store(true, Relaxed);
            jobs = self
                .0
                .finished
                .wait_while(jobs, |jobs| {
                    jobs.get(label).is_some_and(|slot| slot.active.is_some())
                })
                .unwrap_or_else(|e| e.into_inner());
        }
        jobs.remove(label);
    }
}

impl Drop for ActiveJob {
    fn drop(&mut self) {
        let mut jobs = self
            .state
            .0
            .windows
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = jobs.get_mut(&self.window) {
            slot.active = None;
            self.state.0.finished.notify_all();
        }
    }
}

#[tauri::command]
pub(crate) async fn file_sizes(paths: Vec<PathBuf>) -> Result<Vec<Option<u64>>, ErrorDto> {
    tauri::async_runtime::spawn_blocking(move || {
        paths.iter().map(|p| std::fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.len())).collect()
    })
    .await
    .map_err(|_| ErrorDto::code("internal"))
}

#[tauri::command]
pub(crate) async fn probe_images(paths: Vec<PathBuf>) -> Result<Vec<ImageProbeDto>, ErrorDto> {
    tauri::async_runtime::spawn_blocking(move || {
        paths
            .into_iter()
            .map(|path| {
                let result = convert::probe_image(&path);
                ImageProbeDto::new(path, result)
            })
            .collect()
    })
    .await
    .map_err(|_| ErrorDto::code("internal"))
}

#[tauri::command]
pub(crate) async fn convert_files(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, ConvertState>,
    job: ConvertJobDto,
    job_id: String,
) -> Result<ConvertResultDto, ErrorDto> {
    if let ConvertJobDto::PdfToImages { dpi, .. } = &job {
        convert::validate_dpi(*dpi)?;
    }
    let active = state.begin(&app.state::<Windows>(), window.label(), job_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let cancel = &active.job.cancel;
        if cancel.load(Relaxed) {
            return Ok(convert::ConvertResult {
                cancelled: true,
                ..Default::default()
            }
            .into());
        }
        // Koruyucu iş bitene ve çıktıların temizliği tamamlanana kadar kalır.
        let mut emit = |progress| {
            if !cancel.load(Relaxed) {
                let _ = app.emit_to(
                    EventTarget::webview_window(&active.window),
                    "convert-progress",
                    ConvertProgressDto::new(&active.job.id, progress),
                );
            }
        };
        let result = match job {
            ConvertJobDto::ImagesToPdf {
                inputs,
                size,
                out_dir,
                out_stem,
                separate,
            } => {
                if separate {
                    convert::images_to_pdfs(&inputs, size.into(), &out_dir, cancel, &mut emit)
                } else {
                    let out = convert::image_pdf_target(
                        &out_dir,
                        out_stem.as_deref().ok_or(ErrorDto::code("invalid_name"))?,
                    )?;
                    let mut completed = Vec::new();
                    let result = convert::images_to_pdf(
                        &inputs,
                        size.into(),
                        &out,
                        cancel,
                        &mut |event: InputProgress| {
                            if matches!(event.outcome, Some(InputOutcome::Done { .. })) {
                                completed.push(ConvertProgressDto::new(&active.job.id, event));
                            } else {
                                emit(event);
                            }
                        },
                    )?;
                    if !completed.is_empty() && !cancel.load(Relaxed) {
                        let _ = app.emit_to(
                            EventTarget::webview_window(&active.window),
                            "convert-progress",
                            completed,
                        );
                    }
                    result
                }
            }
            ConvertJobDto::PdfToImages {
                inputs,
                dpi,
                format,
                out_dir,
                language,
            } => {
                let inputs: Vec<_> = inputs
                    .into_iter()
                    .map(|input| PdfInput {
                        path: input.path,
                        password: input.password,
                        pages: input.pages,
                    })
                    .collect();
                convert::pdfs_to_images_named(&inputs, dpi, format.into(), &out_dir, language == Some(crate::store::Lang::En), cancel, &mut emit)
            }
        };
        Ok(result.into())
    })
    .await
    .map_err(|_| ErrorDto::code("internal"))?
}

#[tauri::command]
pub(crate) fn cancel_convert(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, ConvertState>,
    job_id: String,
) {
    state.request_cancel(&app.state::<Windows>(), window.label(), job_id);
}

#[tauri::command]
pub(crate) async fn run_ocr(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, ConvertState>,
    session: u32,
    request_id: String,
) -> Result<crate::dto::OcrOutcomeDto, ErrorDto> {
    let worker = crate::ocr_cmds::worker(&app, window.label(), session)?;
    app.state::<crate::sessions::Sessions>().get_rw(session)?;
    let active = state.begin(&app.state::<Windows>(), window.label(), format!("ocr:{request_id}"))?;
    tauri::async_runtime::spawn_blocking(move || {
        use pdf_core::ocr::{ocr_languages, windows_backend};
        let langs = ocr_languages()?;
        let backend = windows_backend(langs.preferred().ok_or(pdf_core::CoreError::OcrUnavailable)?)?;
        let cancel = &active.job.cancel;
        let outcome = worker.run_ocr(&*backend, langs, Arc::clone(cancel), |progress| {
            if !cancel.load(Relaxed) {
                let _ = app.emit_to(EventTarget::webview_window(&active.window), "ocr-progress",
                    crate::dto::OcrProgressDto { request_id: request_id.clone(), done: progress.done, total: progress.total });
            }
        })?;
        let doc = crate::edit_cmds::dto(session, &worker, &worker.info());
        Ok(crate::dto::OcrOutcomeDto::new(outcome, doc))
    })
    .await
    .map_err(|_| ErrorDto::code("internal"))?
}

#[tauri::command]
pub(crate) fn cancel_ocr(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, ConvertState>,
    request_id: String,
) {
    state.request_cancel(&app.state::<Windows>(), window.label(), format!("ocr:{request_id}"));
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BatchJobDto {
    inputs: Vec<BatchInputDto>,
    level: CompressLevelDto,
    out_dir: Option<PathBuf>,
    language: crate::store::Lang,
}

#[derive(Deserialize)]
struct BatchInputDto {
    path: PathBuf,
    password: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum BatchOutcomeDto {
    Written { path: PathBuf, before: u64, after: u64 },
    NoGain,
    Failed { code: &'static str },
}

impl From<batch::Outcome> for BatchOutcomeDto {
    fn from(value: batch::Outcome) -> Self {
        match value {
            batch::Outcome::Written { path, before, after } => Self::Written { path, before, after },
            batch::Outcome::NoGain => Self::NoGain,
            batch::Outcome::Failed(error) => Self::Failed { code: ErrorDto::from(error).code },
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum BatchProgressDto {
    Started { file: usize },
    Verifying { file: usize, done: usize, total: usize },
    Finished { file: usize, outcome: BatchOutcomeDto },
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScopedBatchProgress<'a> {
    job_id: &'a str,
    #[serde(flatten)]
    progress: BatchProgressDto,
}

#[derive(Serialize)]
pub(crate) struct BatchResultDto {
    outcomes: Vec<BatchOutcomeDto>,
    cancelled: bool,
}

#[tauri::command]
pub(crate) async fn batch_compress(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, ConvertState>,
    job: BatchJobDto,
    job_id: String,
) -> Result<BatchResultDto, ErrorDto> {
    let active = state.begin(&app.state::<Windows>(), window.label(), job_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let inputs = job.inputs.into_iter().map(|input| batch::PdfInput {
            path: input.path,
            password: input.password,
        }).collect();
        let result = batch::compress_pdfs(inputs, job.level.into(), job.out_dir.as_deref(),
            job.language == crate::store::Lang::En, &active.job.cancel, |event| {
                let progress = match event {
                    batch::Progress::Started { file } => BatchProgressDto::Started { file },
                    batch::Progress::Verifying { file, done, total } => BatchProgressDto::Verifying { file, done, total },
                    batch::Progress::Finished { file, outcome } => BatchProgressDto::Finished { file, outcome: outcome.clone().into() },
                };
                let _ = app.emit_to(EventTarget::webview_window(&active.window), "batch-compress-progress",
                    ScopedBatchProgress { job_id: &active.job.id, progress });
            });
        BatchResultDto { outcomes: result.outcomes.into_iter().map(Into::into).collect(), cancelled: result.cancelled }
    })
    .await
    .map_err(|_| ErrorDto::code("internal"))
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum OcrBatchOutcomeDto {
    Written { path: PathBuf, recognized: u32, failed: u32 },
    NoScannedPages,
    /// `pages`: hiçbir sayfa tanınamadıysa tanınamayan sayfa sayısı (arayüz "x sayfa tanınamadı" yazar).
    Failed { code: &'static str, #[serde(skip_serializing_if = "Option::is_none")] pages: Option<u32> },
}

impl From<OcrFileOutcome> for OcrBatchOutcomeDto {
    fn from(value: OcrFileOutcome) -> Self {
        match value {
            OcrFileOutcome::Written { path, recognized, failed } => Self::Written { path, recognized, failed },
            OcrFileOutcome::NoScannedPages => Self::NoScannedPages,
            OcrFileOutcome::NoneRecognized { failed } => Self::Failed { code: "internal", pages: Some(failed) },
            OcrFileOutcome::Failed(error) => Self::Failed { code: ErrorDto::from(error).code, pages: None },
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum OcrBatchProgressDto {
    Started { file: usize },
    Page { file: usize, done: u32, total: u32 },
    Finished { file: usize, outcome: OcrBatchOutcomeDto },
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScopedOcrBatchProgress<'a> {
    job_id: &'a str,
    #[serde(flatten)]
    progress: OcrBatchProgressDto,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OcrBatchResultDto {
    outcomes: Vec<OcrBatchOutcomeDto>,
    cancelled: bool,
    missing_langs: Vec<crate::store::Lang>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OcrBatchJobDto {
    inputs: Vec<BatchInputDto>,
    out_dir: Option<PathBuf>,
}

#[tauri::command]
pub(crate) async fn batch_ocr(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, ConvertState>,
    job: OcrBatchJobDto,
    job_id: String,
) -> Result<OcrBatchResultDto, ErrorDto> {
    let active = state.begin(&app.state::<Windows>(), window.label(), job_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        use pdf_core::ocr::{ocr_languages, windows_backend, OcrLang};
        // Arka uç bir kez kurulur; kurulamazsa hiçbir dosyaya başlanmaz.
        // Kurulumdaki her hata bütün iş için `ocr_unavailable` sayılır.
        let setup = || -> Result<_, pdf_core::CoreError> {
            let langs = ocr_languages()?;
            let backend = windows_backend(langs.preferred().ok_or(pdf_core::CoreError::OcrUnavailable)?)?;
            Ok((langs, backend))
        };
        let (langs, backend) = setup().map_err(|_| ErrorDto::code("ocr_unavailable"))?;
        let inputs = job.inputs.into_iter().map(|input| batch::PdfInput {
            path: input.path,
            password: input.password,
        }).collect();
        let result = ocr_batch::ocr_pdfs(inputs, job.out_dir.as_deref(), &*backend, langs, &active.job.cancel, |event| {
            let progress = match event {
                OcrBatchProgress::Started { file } => OcrBatchProgressDto::Started { file },
                OcrBatchProgress::Page { file, done, total } => OcrBatchProgressDto::Page { file, done, total },
                OcrBatchProgress::Finished { file, outcome } => OcrBatchProgressDto::Finished { file, outcome: outcome.clone().into() },
            };
            let _ = app.emit_to(EventTarget::webview_window(&active.window), "batch-ocr-progress",
                ScopedOcrBatchProgress { job_id: &active.job.id, progress });
        });
        Ok(OcrBatchResultDto {
            outcomes: result.outcomes.into_iter().map(Into::into).collect(),
            cancelled: result.cancelled,
            missing_langs: result.missing_langs.into_iter().map(|lang| match lang {
                OcrLang::Tr => crate::store::Lang::Tr,
                OcrLang::En => crate::store::Lang::En,
            }).collect(),
        })
    })
    .await
    .map_err(|_| ErrorDto::code("internal"))?
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum ExportOutcomeDto {
    Written { path: PathBuf, ocr_pages: u32, ocr_failed: u32, empty: bool, failed_images: u32 },
    Failed { code: &'static str },
}

impl From<ExportFileOutcome> for ExportOutcomeDto {
    fn from(value: ExportFileOutcome) -> Self {
        match value {
            ExportFileOutcome::Written { path, ocr_pages, ocr_failed, empty, failed_images } => Self::Written { path, ocr_pages, ocr_failed, empty, failed_images },
            ExportFileOutcome::Failed(error) => Self::Failed { code: ErrorDto::from(error).code },
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum ExportProgressDto {
    Started { file: usize },
    Page { file: usize, done: u32, total: u32 },
    NoOcrTargets { file: usize },
    Finished { file: usize, outcome: ExportOutcomeDto },
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScopedExportProgress<'a> {
    job_id: &'a str,
    #[serde(flatten)]
    progress: ExportProgressDto,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExportResultDto {
    outcomes: Vec<ExportOutcomeDto>,
    cancelled: bool,
    missing_langs: Vec<crate::store::Lang>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ExportKindDto {
    Docx,
    Txt,
    Md,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExportJobDto {
    inputs: Vec<BatchInputDto>,
    out_dir: Option<PathBuf>,
    kind: ExportKindDto,
    /// "Taranmış sayfaları OCR ile tanı" seçeneği.
    ocr: bool,
    /// Yalnız Markdown: tekrarlayan üst/alt bilgiyi ayıkla.
    #[serde(default)]
    strip_headers: bool,
    /// Arayüz dili; Markdown resim klasörü eki buradan (`_images` / `_gorseller`).
    #[serde(default)]
    language: Option<crate::store::Lang>,
}

#[tauri::command]
pub(crate) async fn batch_export(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, ConvertState>,
    job: ExportJobDto,
    job_id: String,
) -> Result<ExportResultDto, ErrorDto> {
    let active = state.begin(&app.state::<Windows>(), window.label(), job_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        use pdf_core::ocr::{ocr_languages, windows_backend, OcrBackend, OcrLang};
        // Arka uç yalnız seçenek açıksa ve bir kez kurulur; kurulumdaki her hata bütün iş için `ocr_unavailable` sayılır.
        let setup = || -> Result<_, pdf_core::CoreError> {
            let langs = ocr_languages()?;
            let backend = windows_backend(langs.preferred().ok_or(pdf_core::CoreError::OcrUnavailable)?)?;
            Ok((langs, backend))
        };
        let ocr = job.ocr.then(setup).transpose().map_err(|_| ErrorDto::code("ocr_unavailable"))?;
        let inputs = job.inputs.into_iter().map(|input| batch::PdfInput {
            path: input.path,
            password: input.password,
        }).collect();
        let kind = match job.kind {
            ExportKindDto::Docx => TextExport::Docx,
            ExportKindDto::Txt => TextExport::Txt,
            ExportKindDto::Md => TextExport::Markdown { strip_headers: job.strip_headers },
        };
        let backend = ocr.as_ref().map(|(langs, backend)| (&**backend as &dyn OcrBackend, *langs));
        let result = export_text::export_pdfs_named(inputs, kind, job.out_dir.as_deref(), job.language == Some(crate::store::Lang::En), backend, &active.job.cancel, |event| {
            let progress = match event {
                ExportProgress::Started { file } => ExportProgressDto::Started { file },
                ExportProgress::Page { file, done, total } => ExportProgressDto::Page { file, done, total },
                ExportProgress::NoOcrTargets { file } => ExportProgressDto::NoOcrTargets { file },
                ExportProgress::Finished { file, outcome } => ExportProgressDto::Finished { file, outcome: outcome.clone().into() },
            };
            let _ = app.emit_to(EventTarget::webview_window(&active.window), "batch-export-progress",
                ScopedExportProgress { job_id: &active.job.id, progress });
        });
        Ok(ExportResultDto {
            outcomes: result.outcomes.into_iter().map(Into::into).collect(),
            cancelled: result.cancelled,
            missing_langs: result.missing_langs.into_iter().map(|lang| match lang {
                OcrLang::Tr => crate::store::Lang::Tr,
                OcrLang::En => crate::store::Lang::En,
            }).collect(),
        })
    })
    .await
    .map_err(|_| ErrorDto::code("internal"))?
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum MarkdownOutcomeDto {
    Written { path: PathBuf, failed_images: u32, web_images: u32, decoded_1254: bool, empty: bool, overflowed_tables: u32 },
    Failed { code: &'static str },
}

impl From<&MdFileOutcome> for MarkdownOutcomeDto {
    fn from(value: &MdFileOutcome) -> Self {
        match value {
            MdFileOutcome::Written { path, failed_images, web_images, decoded_1254, empty, overflowed_tables } => Self::Written {
                path: path.clone(),
                failed_images: *failed_images,
                web_images: *web_images,
                decoded_1254: *decoded_1254,
                empty: *empty,
                overflowed_tables: *overflowed_tables,
            },
            MdFileOutcome::Failed(error) => Self::Failed { code: ErrorDto::from(error.clone()).code },
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum MarkdownProgressDto {
    Started { file: usize },
    Finished { file: usize, outcome: MarkdownOutcomeDto },
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScopedMarkdownProgress<'a> {
    job_id: &'a str,
    #[serde(flatten)]
    progress: MarkdownProgressDto,
}

#[derive(Serialize)]
pub(crate) struct MarkdownResultDto {
    outcomes: Vec<MarkdownOutcomeDto>,
    cancelled: bool,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum PaperDto {
    A4,
    Letter,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum MarginDto {
    Narrow,
    Normal,
    Wide,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum FontSizeDto {
    Small,
    Normal,
    Large,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MarkdownJobDto {
    inputs: Vec<PathBuf>,
    out_dir: Option<PathBuf>,
    paper: PaperDto,
    margin: MarginDto,
    size: FontSizeDto,
}

impl MarkdownJobDto {
    fn setup(&self) -> md_pdf::PageSetup {
        md_pdf::PageSetup {
            paper: match self.paper {
                PaperDto::A4 => md_pdf::Paper::A4,
                PaperDto::Letter => md_pdf::Paper::Letter,
            },
            margin: match self.margin {
                MarginDto::Narrow => md_pdf::Margin::Narrow,
                MarginDto::Normal => md_pdf::Margin::Normal,
                MarginDto::Wide => md_pdf::Margin::Wide,
            },
            size: match self.size {
                FontSizeDto::Small => md_pdf::FontSize::Small,
                FontSizeDto::Normal => md_pdf::FontSize::Normal,
                FontSizeDto::Large => md_pdf::FontSize::Large,
            },
        }
    }
}

#[tauri::command]
pub(crate) async fn batch_markdown_pdf(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, ConvertState>,
    job: MarkdownJobDto,
    job_id: String,
) -> Result<MarkdownResultDto, ErrorDto> {
    let active = state.begin(&app.state::<Windows>(), window.label(), job_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let setup = job.setup();
        let result = md_pdf::convert_markdown(job.inputs, setup, job.out_dir.as_deref(), &active.job.cancel, |event| {
            let progress = match event {
                MdProgress::Started { file } => MarkdownProgressDto::Started { file },
                MdProgress::Finished { file, outcome } => MarkdownProgressDto::Finished { file, outcome: outcome.into() },
            };
            let _ = app.emit_to(EventTarget::webview_window(&active.window), "batch-markdown-progress",
                ScopedMarkdownProgress { job_id: &active.job.id, progress });
        });
        MarkdownResultDto { outcomes: result.outcomes.iter().map(Into::into).collect(), cancelled: result.cancelled }
    })
    .await
    .map_err(|_| ErrorDto::code("internal"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OfficeJobDto {
    inputs: Vec<PathBuf>,
    out_dir: Option<PathBuf>,
}

#[derive(Serialize)]
pub(crate) struct OfficeAppsDto {
    word: bool,
    excel: bool,
    powerpoint: bool,
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum OfficeOutcomeDto {
    Written { path: PathBuf },
    Failed { code: &'static str },
}

impl From<&OfficeOutcome> for OfficeOutcomeDto {
    fn from(value: &OfficeOutcome) -> Self {
        match value {
            OfficeOutcome::Written { path } => Self::Written { path: path.clone() },
            OfficeOutcome::Failed { code } => Self::Failed { code },
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum OfficeProgressDto {
    Started { file: usize },
    Finished { file: usize, outcome: OfficeOutcomeDto },
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScopedOfficeProgress<'a> {
    job_id: &'a str,
    #[serde(flatten)]
    progress: OfficeProgressDto,
}

#[derive(Serialize)]
pub(crate) struct OfficeResultDto {
    outcomes: Vec<OfficeOutcomeDto>,
    cancelled: bool,
}

/// Yalnız kayıt defterine bakar; Office'i başlatmaz.
#[tauri::command]
pub(crate) fn office_apps() -> OfficeAppsDto {
    let apps = office::detect::detect();
    OfficeAppsDto { word: apps.word, excel: apps.excel, powerpoint: apps.powerpoint }
}

/// Office yardımcılarının süreç kaydı tek işe göre kurulu; pencerelerden bağımsız tek iş.
static OFFICE_RUNNING: AtomicBool = AtomicBool::new(false);

struct OfficeGate;

impl OfficeGate {
    fn acquire() -> Option<Self> {
        OFFICE_RUNNING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok().map(|_| Self)
    }
}

impl Drop for OfficeGate {
    fn drop(&mut self) {
        OFFICE_RUNNING.store(false, Ordering::Release);
    }
}

#[tauri::command]
pub(crate) async fn batch_office_pdf(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, ConvertState>,
    job: OfficeJobDto,
    job_id: String,
) -> Result<OfficeResultDto, ErrorDto> {
    let active = state.begin(&app.state::<Windows>(), window.label(), job_id)?;
    let gate = OfficeGate::acquire().ok_or_else(|| ErrorDto::code("convert_busy"))?;
    // İptal, takılmış Office yüzünden ~25 sn sürebilir; iş UI iş parçacığında koşmaz.
    tauri::async_runtime::spawn_blocking(move || {
        let _gate = gate;
        // `helper_cmd` exe yolu alınamazsa paniklerdi; burada her dosya açılamadı sayılır.
        if std::env::current_exe().is_err() {
            let outcomes = job.inputs.iter().map(|_| OfficeOutcomeDto::Failed { code: "office_open_failed" }).collect();
            return OfficeResultDto { outcomes, cancelled: false };
        }
        let result = office::runner::convert_office(&job.inputs, job.out_dir.as_deref(), &office::helper_cmd(), office::runner::FILE_TIMEOUT, &active.job.cancel, |event| {
            let progress = match &event {
                OfficeProgress::Started { file } => OfficeProgressDto::Started { file: *file },
                OfficeProgress::Finished { file, outcome } => OfficeProgressDto::Finished { file: *file, outcome: outcome.into() },
            };
            let _ = app.emit_to(EventTarget::webview_window(&active.window), "batch-office-progress",
                ScopedOfficeProgress { job_id: &active.job.id, progress });
        });
        OfficeResultDto { outcomes: result.outcomes.iter().map(Into::into).collect(), cancelled: result.cancelled }
    })
    .await
    .map_err(|_| ErrorDto::code("internal"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UdfJobDto {
    inputs: Vec<PathBuf>,
    out_dir: Option<PathBuf>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum UdfOutcomeDto {
    Written { path: PathBuf },
    Failed { code: &'static str },
}

impl From<&UdfFileOutcome> for UdfOutcomeDto {
    fn from(value: &UdfFileOutcome) -> Self {
        match value {
            UdfFileOutcome::Written(path) => Self::Written { path: path.clone() },
            UdfFileOutcome::Failed(error) => Self::Failed { code: ErrorDto::from(error.clone()).code },
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum UdfProgressDto {
    Started { file: usize },
    Finished { file: usize, outcome: UdfOutcomeDto },
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScopedUdfProgress<'a> {
    job_id: &'a str,
    #[serde(flatten)]
    progress: UdfProgressDto,
}

#[derive(Serialize)]
pub(crate) struct UdfResultDto {
    outcomes: Vec<UdfOutcomeDto>,
    cancelled: bool,
}

#[tauri::command]
pub(crate) async fn batch_udf_pdf(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, ConvertState>,
    job: UdfJobDto,
    job_id: String,
) -> Result<UdfResultDto, ErrorDto> {
    let active = state.begin(&app.state::<Windows>(), window.label(), job_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let result = udf::convert_udf(job.inputs, job.out_dir.as_deref(), &active.job.cancel, |event| {
            let progress = match event {
                UdfProgress::Started { file } => UdfProgressDto::Started { file },
                UdfProgress::Finished { file, outcome } => UdfProgressDto::Finished { file, outcome: outcome.into() },
            };
            let _ = app.emit_to(EventTarget::webview_window(&active.window), "batch-udf-progress",
                ScopedUdfProgress { job_id: &active.job.id, progress });
        });
        UdfResultDto { outcomes: result.outcomes.iter().map(Into::into).collect(), cancelled: result.cancelled }
    })
    .await
    .map_err(|_| ErrorDto::code("internal"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pending::PendingPaths;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn office_gate_is_exclusive_until_dropped() {
        let first = OfficeGate::acquire().expect("free");
        assert!(OfficeGate::acquire().is_none());
        drop(first);
        assert!(OfficeGate::acquire().is_some());
    }

    #[test]
    fn office_job_reads_and_progress_serializes() {
        let job: OfficeJobDto = serde_json::from_str(r#"{"inputs":["a.docx"],"outDir":null}"#).unwrap();
        assert_eq!(job.inputs.len(), 1);
        assert!(job.out_dir.is_none());
        let progress = OfficeProgressDto::Finished { file: 0, outcome: OfficeOutcomeDto::from(&OfficeOutcome::Failed { code: "office_timeout" }) };
        let json = serde_json::to_value(ScopedOfficeProgress { job_id: "j1", progress }).unwrap();
        assert_eq!(json, serde_json::json!({ "jobId": "j1", "kind": "finished", "file": 0, "outcome": { "kind": "failed", "code": "office_timeout" } }));
    }

    #[test]
    fn no_ocr_targets_progress_serializes_as_the_ts_kind() {
        let json = serde_json::to_value(ScopedExportProgress { job_id: "j", progress: ExportProgressDto::NoOcrTargets { file: 2 } }).unwrap();
        assert_eq!(json, serde_json::json!({ "jobId": "j", "kind": "noOcrTargets", "file": 2 }));
    }

    #[test]
    fn ocr_failed_outcome_carries_pages_only_when_present() {
        let json = |pages| serde_json::to_value(OcrBatchOutcomeDto::Failed { code: "internal", pages }).unwrap();
        assert_eq!(json(Some(3)), serde_json::json!({ "kind": "failed", "code": "internal", "pages": 3 }));
        assert_eq!(json(None), serde_json::json!({ "kind": "failed", "code": "internal" }));
    }

    #[test]
    fn markdown_outcome_serializes_camel_case_keys() {
        let json = serde_json::to_value(MarkdownOutcomeDto::Written {
            path: "a.pdf".into(), failed_images: 1, web_images: 2, decoded_1254: true, empty: false, overflowed_tables: 3,
        }).unwrap();
        assert_eq!(json, serde_json::json!({
            "kind": "written", "path": "a.pdf", "failedImages": 1, "webImages": 2, "decoded1254": true, "empty": false, "overflowedTables": 3,
        }));
        let failed = serde_json::to_value(MarkdownOutcomeDto::from(&MdFileOutcome::Failed(pdf_core::CoreError::FileTooLarge))).unwrap();
        assert_eq!(failed["kind"], "failed");
        assert!(failed["code"].is_string());
    }

    #[test]
    fn export_outcome_serializes_camel_case_keys() {
        let json = serde_json::to_value(ExportOutcomeDto::Written { path: "a.docx".into(), ocr_pages: 2, ocr_failed: 1, empty: true, failed_images: 3 }).unwrap();
        assert_eq!((json["kind"].as_str(), json["ocrPages"].as_u64(), json["ocrFailed"].as_u64(), json["empty"].as_bool(), json["failedImages"].as_u64()), (Some("written"), Some(2), Some(1), Some(true), Some(3)));
    }

    #[test]
    fn export_kind_md_deserializes_with_strip_headers() {
        let job: ExportJobDto = serde_json::from_str(r#"{"inputs":[],"outDir":null,"kind":"md","ocr":false,"stripHeaders":true,"language":"en"}"#).unwrap();
        assert!(matches!(job.kind, ExportKindDto::Md) && job.strip_headers && job.language == Some(crate::store::Lang::En));
    }

    /// 3B'nin Word ve metin çağrıları yeni alanlar olmadan da çözülür.
    #[test]
    fn old_docx_and_txt_jobs_still_deserialize() {
        for (kind, ok) in [("docx", true), ("txt", true)] {
            let job: ExportJobDto = serde_json::from_str(&format!(r#"{{"inputs":[],"outDir":null,"kind":"{kind}","ocr":true}}"#)).unwrap();
            assert!(ok && !job.strip_headers && job.language.is_none());
        }
    }

    #[test]
    fn outcome_payload_uses_job_identity_and_one_based_page() {
        let payload = ConvertProgressDto::new(
            "job",
            convert::InputProgress {
                file: 1,
                done: 3,
                total: 3,
                outcome: Some(convert::InputOutcome::Failed {
                    error: pdf_core::CoreError::ImageInvalid,
                    page: Some(2),
                }),
            },
        );
        assert_eq!(
            serde_json::to_value(payload).unwrap(),
            serde_json::json!({
                "jobId": "job", "file": 1, "done": 3, "total": 3,
                "outcome": { "kind": "failed", "code": "image_invalid", "page": 3 },
            })
        );
    }

    #[test]
    fn second_ocr_in_the_same_window_reports_ocr_busy() {
        let windows = Windows::default();
        assert!(windows.lock().open("main"));
        let state = ConvertState::default();
        let ocr = state.begin(&windows, "main", "ocr:one".into()).unwrap();
        let code = |id: &str| state.begin(&windows, "main", id.into()).err().unwrap().code;
        assert_eq!(code("ocr:two"), "ocr_busy");
        assert_eq!(code("busy"), "convert_busy");
        drop(ocr);
        let convert = state.begin(&windows, "main", "job".into()).unwrap();
        assert_eq!(code("ocr:three"), "convert_busy");
        drop(convert);
    }

    #[test]
    fn closing_tab_or_window_discards_staged_ocr() {
        use crate::sessions::Sessions;
        use pdf_core::ocr::{OcrBackend, OcrLangs, OcrLine, OcrPage, OcrWord};

        struct Backend<'a>(&'a (dyn Fn() + Sync));
        impl OcrBackend for Backend<'_> {
            fn recognize(&self, _: &[u8], _: u32, _: u32) -> Result<OcrPage, pdf_core::CoreError> {
                (self.0)();
                Ok(OcrPage {
                    lines: vec![OcrLine { words: vec![OcrWord { text: "kapandi".into(), rect: [10., 20., 60., 34.] }] }],
                    text_angle: None,
                })
            }
            fn max_dimension(&self) -> u32 { 300 }
        }

        let dir = std::env::temp_dir().join(format!("yadatas-ocr-close-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let scan = dir.join("scan.pdf");
        let stream = "q 200 0 0 300 0 0 cm BI /W 1 /H 1 /BPC 8 /CS /G /F /AHx ID FF> EI Q\n";
        let original = format!(concat!(
            "%PDF-1.4\n",
            "1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n",
            "2 0 obj<</Type/Pages/Kids[3 0 R 5 0 R]/Count 2>>endobj\n",
            "3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 300]/Contents 4 0 R>>endobj\n",
            "4 0 obj<</Length {}>>stream\n{}endstream endobj\n",
            "5 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 300]/Contents 4 0 R>>endobj\n",
            "trailer<</Root 1 0 R/Size 6>>\n%%EOF\n",
        ), stream.len(), stream).into_bytes();
        std::fs::write(&scan, &original).unwrap();
        for window_close in [false, true] {
            let windows = Windows::default();
            assert!(windows.lock().open("main"));
            let pending = PendingPaths::new();
            let sessions = Sessions::new();
            let state = ConvertState::default();
            let (id, worker, _) = sessions.open(scan.clone(), None, "main", |_| true).unwrap();
            assert_eq!(worker.scanned_pages().unwrap(), [0, 1]);
            let keys = worker.info().keys;
            let active = state.begin(&windows, "main", "ocr:close".into()).unwrap();
            let cancel = active.job.cancel.clone();
            let (staged, ready) = mpsc::channel();
            let calls = std::sync::atomic::AtomicU32::new(0);
            let recognize = || {
                // İkinci tanıma, ilk sayfanın yazma yanıtından sonra başlar.
                if calls.fetch_add(1, Relaxed) == 1 {
                    staged.send(()).unwrap();
                    let deadline = std::time::Instant::now() + Duration::from_secs(5);
                    while !cancel.load(Relaxed) && std::time::Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    assert!(cancel.load(Relaxed));
                }
            };
            let backend = Backend(&recognize);
            let result = std::thread::scope(|scope| {
                let (finished, done) = mpsc::channel();
                let worker = &worker;
                let backend = &backend;
                scope.spawn(move || {
                    let result = worker.run_ocr(backend, OcrLangs::default(), active.job.cancel.clone(), |_| {});
                    drop(active);
                    finished.send(result).unwrap();
                });
                ready.recv_timeout(Duration::from_secs(5)).unwrap();
                let started = std::time::Instant::now();
                if window_close {
                    assert!(windows.destroyed("main", &pending, |_| {}));
                    crate::window_state::cancel_destroyed_jobs("main", &sessions, &state);
                    windows.finish_destroyed(&pending, || {
                        state.cancel_and_wait("main");
                        assert_eq!(sessions.close_owned("main"), [id]);
                    }, |_| {});
                } else {
                    sessions.close(id);
                }
                let result = done.recv_timeout(Duration::from_secs(2)).unwrap().unwrap();
                assert!(started.elapsed() < Duration::from_secs(2));
                result
            });
            assert!(result.cancelled);
            assert_eq!((result.recognized, result.failed), (0, 0));
            assert_eq!(worker.info().keys, keys);
            assert!(!worker.info().can_undo);
            assert!(worker.search("kapandi", 0, 2, 10).unwrap().is_empty());
            assert_eq!(std::fs::read(&scan).unwrap(), original);
            assert_eq!(worker.run_ocr(&backend, OcrLangs::default(), Arc::default(), |_| {}).unwrap_err(), pdf_core::CoreError::Cancelled);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cancel_before_start_and_on_window_close() {
        let windows = Windows::default();
        assert!(windows.lock().open("main"));
        let state = ConvertState::default();
        state.request_cancel(&windows, "main", "early".into());
        let early = state.begin(&windows, "main", "early".into()).unwrap();
        assert_eq!(
            state
                .begin(&windows, "main", "busy".into())
                .err()
                .unwrap()
                .code,
            "convert_busy"
        );
        assert!(early.job.cancel.load(Relaxed));
        drop(early);

        state.request_cancel(&windows, "main", "next".into());
        state.request_cancel(&windows, "main", "early".into());
        let next = state.begin(&windows, "main", "next".into()).unwrap();
        assert!(next.job.cancel.load(Relaxed));
        drop(next);
        let current = state.begin(&windows, "main", "current".into()).unwrap();
        assert!(!current.job.cancel.load(Relaxed));
        let pending = PendingPaths::new();
        assert!(windows.destroyed("main", &pending, |_| {}));
        assert!(state.begin(&windows, "main", "closed".into()).is_err());
        let (finished_tx, finished_rx) = mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                windows.finish_destroyed(
                    &pending,
                    || state.cancel_and_wait("main"),
                    |_| {
                        finished_tx.send(()).unwrap();
                    },
                );
            });
            let until = std::time::Instant::now() + Duration::from_secs(5);
            while !current.job.cancel.load(Relaxed) && std::time::Instant::now() < until {
                std::thread::yield_now();
            }
            let was_cancelled = current.job.cancel.load(Relaxed);
            let deferred = windows.defer_exit();
            let premature = finished_rx.try_recv().is_ok();
            drop(current);
            assert!(was_cancelled);
            assert!(deferred);
            assert!(!premature);
            finished_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        });
        assert!(!windows.defer_exit());
    }
}
