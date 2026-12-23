use crate::store::{Lang, Resume};
use pdf_core::convert::{ConvertResult, ImageFormat3a, ImageInfo, InputOutcome, InputProgress, PageSize};
use pdf_core::{
    ChoiceOption, CoreError, DocInfo, DraftId, DraftOp, DraftView, EditLines, EditRefusal, FieldKind, FieldValue, FieldView, Fill, FindHit, FindQuery, FindResult, FontName, FontRefusal, ImageId, LineEdit, LineInfo, LineStatus, LinkTarget, Mark, MarkId, MarkOp, MarkView, MarkupKind,
    Origin, PageLink, PageRef, PointPt, QuadPt, RectPt, RedactRefusal, Rgb, SearchHit, SourceInfo, WriteWarning,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize)]
pub(crate) struct OcrLanguagesDto {
    tr: bool,
    en: bool,
}

impl From<pdf_core::ocr::OcrLangs> for OcrLanguagesDto {
    fn from(langs: pdf_core::ocr::OcrLangs) -> Self {
        Self { tr: langs.tr, en: langs.en }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OcrProgressDto {
    pub request_id: String,
    pub done: u32,
    pub total: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OcrOutcomeDto {
    recognized: u32,
    total: u32,
    failed: u32,
    cancelled: bool,
    dropped_history: bool,
    missing_langs: Vec<Lang>,
    doc: DocInfoDto,
}

impl OcrOutcomeDto {
    pub(crate) fn new(outcome: pdf_core::ocr::OcrOutcome, doc: DocInfoDto) -> Self {
        use pdf_core::ocr::OcrLang;
        Self {
            recognized: outcome.recognized, total: outcome.total, failed: outcome.failed,
            cancelled: outcome.cancelled, dropped_history: outcome.dropped_history,
            missing_langs: outcome.missing_langs.into_iter().map(|lang| match lang {
                OcrLang::Tr => Lang::Tr,
                OcrLang::En => Lang::En,
            }).collect(),
            doc,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum RefusalDto {
    Redact(RedactRefusal),
    Edit(EditRefusal),
}

/// Dosya damgası (boyut + değiştirilme zamanı); arayüz yalnız eşitlik karşılaştırması için saklar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FileStampDto {
    pub size: u64,
    pub mtime_ms: u64,
}

impl From<crate::store::FileStamp> for FileStampDto {
    fn from(s: crate::store::FileStamp) -> Self {
        Self { size: s.size, mtime_ms: s.mtime_ms }
    }
}

/// Hata metni taşınmaz; arayüz metni `code` üzerinden i18n'den gelir.
#[derive(Debug, Serialize)]
pub struct ErrorDto {
    pub code: &'static str,
    /// 1'den başlayan sayfa numarası.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<RefusalDto>,
}

impl ErrorDto {
    pub(crate) fn code(code: &'static str) -> Self {
        Self { code, page: None, draft: None, reason: None }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RecoveryWriteDto {
    Written,
    Skipped,
    Mixed,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryItemDto {
    pub kind: &'static str,
    pub id: String,
    pub file_name: String,
    pub folder: String,
    pub original: Option<PathBuf>,
    pub edited_at: u64,
    pub encrypted: bool,
    pub broken: bool,
}

impl RecoveryItemDto {
    pub(crate) fn new(id: &str, original: PathBuf, edited_at: u64, encrypted: bool, broken: bool) -> Self {
        let file_name = original.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let folder = original.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        Self { kind: "pdf", id: id.to_owned(), file_name, folder, original: Some(original), edited_at, encrypted, broken }
    }

    pub(crate) fn md(id: &str, file_name: String, original: Option<PathBuf>, edited_at: u64, broken: bool) -> Self {
        let folder = original.as_ref().and_then(|p| p.parent()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        Self { kind: "md", id: id.to_owned(), file_name, folder, original, edited_at, encrypted: false, broken }
    }

    pub(crate) fn broken(id: &str, edited_at: u64) -> Self {
        Self::new(id, PathBuf::new(), edited_at, false, true)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryOpenDto {
    pub doc: DocInfoDto,
    pub path: PathBuf,
    pub external: &'static str,
    pub resume_page: u32,
}

/// Kaydetme başarısız olsa da geçmiş değişmiş olabilir; arayüz gerçek durumu alır.
#[derive(Debug, Serialize)]
pub struct SaveErrorDto {
    pub code: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<RefusalDto>,
    pub doc: Option<Box<DocInfoDto>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<&'static str>,
}

impl From<ErrorDto> for SaveErrorDto {
    fn from(error: ErrorDto) -> Self {
        Self { code: error.code, page: error.page, draft: error.draft, reason: error.reason, doc: None, warnings: Vec::new() }
    }
}

impl From<CoreError> for ErrorDto {
    fn from(e: CoreError) -> Self {
        let page = if let CoreError::MarkWriteFailed(p) | CoreError::RedactFailed(p) | CoreError::RedactUnsupportedContent(p) | CoreError::PageTooLarge { page: p } = e { Some(p + 1) } else { None };
        let (draft, reason) = match e {
            CoreError::RedactRefused { draft, reason } => (Some(draft.0), Some(RefusalDto::Redact(reason))),
            CoreError::EditRefused(reason) => (None, Some(RefusalDto::Edit(reason))),
            _ => (None, None),
        };
        let code = match e {
            CoreError::NotFound => "not_found",
            CoreError::NeedsPassword => "needs_password",
            CoreError::WrongPassword => "wrong_password",
            CoreError::PasswordTooLong => "password_too_long",
            CoreError::PasswordInvalid => "password_invalid",
            CoreError::Corrupt => "corrupt",
            CoreError::PageOutOfRange => "page_out_of_range",
            CoreError::Cancelled => "cancelled",
            CoreError::InvalidPages => "invalid_pages",
            CoreError::InvalidDpi => "invalid_dpi",
            CoreError::InvalidName => "invalid_name",
            CoreError::TargetExists => "target_exists",
            CoreError::Locked => "locked",
            CoreError::DiskFull => "disk_full",
            CoreError::ReadOnly => "read_only",
            CoreError::SourceChanged => "source_changed",
            CoreError::VerifyFailed => "verify_failed",
            CoreError::EncryptionKeepFailed => "encryption_keep_failed",
            CoreError::ImageTooLarge => "image_too_large",
            CoreError::ImageInvalid => "image_invalid",
            CoreError::OcrUnavailable => "ocr_unavailable",
            CoreError::OcrBusy => "ocr_busy",
            CoreError::ImageUnsupported => "image_unsupported",
            CoreError::PageTooLarge { .. } => "page_too_large",
            CoreError::FileTooLarge => "file_too_large",
            CoreError::PageInfoInvalid => "page_info_invalid",
            CoreError::ForeignWatermarkNotFound => "foreign_watermark_not_found",
            CoreError::PageInfoSlotConflict => "page_info_slot_conflict",
            CoreError::InvalidMark => "invalid_mark",
            CoreError::MarkNotFound => "mark_not_found",
            CoreError::SavedReopenFailed => "saved_reopen_failed",
            CoreError::UdfOpenFailed => "udf_open_failed",
            CoreError::MarksVerifyFailed => "marks_verify_failed",
            CoreError::MarkWriteFailed(_) => "mark_write_failed",
            CoreError::FieldNotFound => "field_not_found",
            CoreError::InvalidField => "field_invalid",
            CoreError::FormVerifyFailed => "form_verify_failed",
            CoreError::FlattenSameFile => "flatten_same_file",
            CoreError::DraftNotFound => "draft_not_found",
            CoreError::InvalidDraft => "draft_invalid",
            CoreError::RedactRefused { .. } => "redact_refused",
            CoreError::CorrectionPending => "correction_pending",
            CoreError::RedactFailed(_) => "redact_failed",
            CoreError::RedactUnsupportedContent(_) => "redact_unsupported_content",
            CoreError::RedactVerifyFailed => "redact_verify_failed",
            CoreError::RedactUnsupportedImage => "redact_unsupported_image",
            CoreError::RedactPending => "redact_pending",
            CoreError::EditPending => "edit_pending",
            CoreError::EditRefused(_) => "edit_refused",
            CoreError::Internal(_) => "internal",
        };
        ErrorDto { code, page, draft, reason }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ConvertPageSizeDto {
    A4,
    Letter,
    Native,
}

impl From<ConvertPageSizeDto> for PageSize {
    fn from(value: ConvertPageSizeDto) -> Self {
        match value {
            ConvertPageSizeDto::A4 => Self::A4,
            ConvertPageSizeDto::Letter => Self::Letter,
            ConvertPageSizeDto::Native => Self::Native,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(crate) enum ConvertImageFormatDto {
    Png,
    Jpeg,
    Tiff { single_file: bool },
}

impl From<ConvertImageFormatDto> for ImageFormat3a {
    fn from(value: ConvertImageFormatDto) -> Self {
        match value {
            ConvertImageFormatDto::Png => Self::Png,
            ConvertImageFormatDto::Jpeg => Self::Jpeg,
            ConvertImageFormatDto::Tiff { single_file } => Self::Tiff { single_file },
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConvertPdfInputDto {
    pub path: PathBuf,
    pub password: Option<String>,
    #[serde(default)]
    pub pages: Vec<u32>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(crate) enum ConvertJobDto {
    ImagesToPdf {
        inputs: Vec<PathBuf>,
        size: ConvertPageSizeDto,
        out_dir: PathBuf,
        out_stem: Option<String>,
        separate: bool,
    },
    PdfToImages {
        inputs: Vec<ConvertPdfInputDto>,
        dpi: u16,
        format: ConvertImageFormatDto,
        out_dir: PathBuf,
        language: Option<Lang>,
    },
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConvertProgressDto {
    job_id: String,
    file: usize,
    done: usize,
    total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    outcome: Option<ConvertOutcomeDto>,
}

impl ConvertProgressDto {
    pub(crate) fn new(job_id: &str, progress: InputProgress) -> Self {
        Self {
            job_id: job_id.to_owned(),
            file: progress.file,
            done: progress.done,
            total: progress.total,
            outcome: progress.outcome.map(|outcome| match outcome {
                InputOutcome::Done { files } => ConvertOutcomeDto::Done { files },
                InputOutcome::Failed { error, page } => ConvertOutcomeDto::Failed {
                    code: ErrorDto::from(error).code,
                    page: page.map(|page| u64::from(page) + 1),
                },
                InputOutcome::Skipped => ConvertOutcomeDto::Skipped,
            }),
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum ConvertOutcomeDto {
    Done { files: usize },
    Failed {
        code: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        page: Option<u64>,
    },
    Skipped,
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum ImageProbeDto {
    Info { path: PathBuf, kind: &'static str, width: u32, height: Option<u32>, frames: usize, bytes: u64 },
    Failed {
        path: PathBuf,
        code: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        format: Option<&'static str>,
    },
}

impl ImageProbeDto {
    pub(crate) fn new(path: PathBuf, result: Result<ImageInfo, pdf_core::convert::ImageProbeError>) -> Self {
        match result {
            Ok(ImageInfo { kind, width, height, frames, bytes }) =>
                Self::Info { path, kind: kind.as_str(), width, height, frames, bytes },
            Err(error) => Self::Failed { path, code: ErrorDto::from(error.code).code, format: error.format },
        }
    }
}

#[derive(Serialize)]
pub(crate) struct ConvertFailureDto {
    path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    page: Option<u64>,
    code: &'static str,
}

#[derive(Serialize)]
pub(crate) struct ConvertResultDto {
    files: Vec<PathBuf>,
    failed: Vec<ConvertFailureDto>,
    skipped: Vec<PathBuf>,
    cancelled: bool,
}

impl From<ConvertResult> for ConvertResultDto {
    fn from(value: ConvertResult) -> Self {
        Self {
            files: value.files,
            failed: value.failed.into_iter().map(|(path, page, error)| ConvertFailureDto {
                path,
                page: page.map(|page| u64::from(page) + 1),
                code: ErrorDto::from(error).code,
            }).collect(),
            skipped: value.skipped,
            cancelled: value.cancelled,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSizeDto {
    pub width_pt: f32,
    pub height_pt: f32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocInfoDto {
    pub doc_id: u32,
    pub page_count: u32,
    pub pages: Vec<PageSizeDto>,
    /// Yalnız dosya adı (yol değil); başlık çubuğu için.
    pub file_name: String,
    pub resume: Option<Resume>,
    pub keys: Vec<String>,
    /// Küçük resim ve izleyici önbelleği anahtarları.
    pub render_keys: Vec<String>,
    pub page_uids: Vec<pdf_core::PageUid>,
    pub signed: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub has_marks: bool,
    pub drafts: u32,
    pub redacted: u32,
    pub redacted_objects: u32,
    pub encrypted: bool,
    pub user_password_required: bool,
    pub permissions: DocPermissionsDto,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub udf: Option<UdfInfoDto>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UdfInfoDto {
    pub signed: bool,
    pub sign_read: bool,
    pub signers: Vec<UdfSignerDto>,
    pub verify_code: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UdfSignerDto {
    pub name: String,
    pub issuer: String,
    pub signed_at: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DocPermissionsDto {
    pub print: bool,
    pub copy: bool,
    pub modify: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartupDto {
    pub path: String,
    pub file_name: String,
    pub doc: Option<DocInfoDto>,
    pub error: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentDto {
    pub path: String,
    pub file_name: String,
    pub folder: String,
    pub page: u32,
}

impl DocInfoDto {
    pub fn new(doc_id: u32, info: &DocInfo, file_name: String, resume: Option<Resume>) -> Self {
        DocInfoDto {
            doc_id,
            page_count: info.page_count,
            pages: info.pages.iter().map(|p| PageSizeDto { width_pt: p.width, height_pt: p.height }).collect(),
            file_name,
            resume,
            keys: info.keys.clone(),
            render_keys: info.render_keys.clone(),
            page_uids: info.page_uids.clone(),
            signed: info.signed,
            can_undo: info.can_undo,
            can_redo: info.can_redo,
            has_marks: info.has_marks,
            drafts: info.drafts,
            redacted: info.redacted,
            redacted_objects: info.redacted_objects,
            encrypted: info.encrypted,
            user_password_required: info.user_password_required,
            permissions: DocPermissionsDto { print: info.permissions.print, copy: info.permissions.copy, modify: info.permissions.modify },
            udf: None,
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageRefDto {
    pub source: u32,
    pub page: u32,
    pub rotation: u16,
    pub uid: Option<pdf_core::PageUid>,
}

impl From<PageRefDto> for PageRef {
    fn from(r: PageRefDto) -> Self {
        PageRef { source: r.source, page: r.page, rotation: r.rotation }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceDto {
    pub source: u32,
    pub pages: Vec<PageSizeDto>,
    pub file_name: String,
}

impl From<SourceInfo> for SourceDto {
    fn from(s: SourceInfo) -> Self {
        SourceDto { source: s.source, pages: s.pages.iter().map(|p| PageSizeDto { width_pt: p.width, height_pt: p.height }).collect(), file_name: s.file_name }
    }
}

pub fn warning_codes(w: Vec<WriteWarning>) -> Vec<&'static str> {
    w.into_iter()
        .map(|w| match w {
            WriteWarning::TagsRemoved => "tags_removed",
            WriteWarning::FormFieldsDropped => "form_fields_dropped",
            WriteWarning::EncryptionRemoved => "encryption_removed",
            WriteWarning::FontFallback => "font_fallback",
            WriteWarning::CompressionNoGain => "compression_no_gain",
            WriteWarning::CompressionFailed => "compression_failed",
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CompressLevelDto {
    Light,
    Balanced,
    Strong,
}

impl From<CompressLevelDto> for pdf_core::CompressLevel {
    fn from(value: CompressLevelDto) -> Self {
        match value {
            CompressLevelDto::Light => Self::Light,
            CompressLevelDto::Balanced => Self::Balanced,
            CompressLevelDto::Strong => Self::Strong,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum SecurityDto {
    Set { user_password: String, allow_print: bool, allow_copy: bool, allow_modify: bool },
    Remove,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveOptionsDto {
    pub compress: Option<CompressLevelDto>,
    pub security: Option<SecurityDto>,
}

impl TryFrom<SaveOptionsDto> for pdf_core::SaveOptions {
    type Error = CoreError;

    fn try_from(options: SaveOptionsDto) -> Result<Self, Self::Error> {
        let security = match options.security {
            Some(SecurityDto::Set { user_password, allow_print, allow_copy, allow_modify }) => {
                pdf_core::validate_password(&user_password)?;
                Some(pdf_core::Security::Set { user_password, allow_print, allow_copy, allow_modify })
            }
            Some(SecurityDto::Remove) => Some(pdf_core::Security::Remove),
            None => None,
        };
        Ok(Self { compress: options.compress.map(Into::into), security })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EstimateSizeDto {
    pub request_id: u64,
    pub bytes: u64,
    pub plain_bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveDto {
    pub doc: DocInfoDto,
    pub history_cleared: bool,
    pub warnings: Vec<&'static str>,
    pub redaction_verified: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractDto {
    pub file_name: String,
    pub warnings: Vec<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeDto {
    pub file_name: String,
    pub warnings: Vec<&'static str>,
}

/// `written`: yalnız dosya adları. `failed_at`: ilk başarısız bölümün 0 tabanlı sırası; `error`: hata kodu.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitDto {
    pub written: Vec<String>,
    pub failed_at: Option<u32>,
    pub error: Option<&'static str>,
    pub warnings: Vec<&'static str>,
}

#[derive(Serialize, Deserialize)]
pub struct RectDto {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl From<RectPt> for RectDto {
    fn from(r: RectPt) -> Self {
        RectDto { x: r.x, y: r.y, w: r.w, h: r.h }
    }
}

impl From<RectDto> for RectPt {
    fn from(r: RectDto) -> Self {
        Self { x: r.x, y: r.y, w: r.w, h: r.h }
    }
}

#[derive(Serialize, Deserialize)]
pub struct PointDto {
    x: f32,
    y: f32,
}

impl From<PointPt> for PointDto {
    fn from(p: PointPt) -> Self {
        Self { x: p.x, y: p.y }
    }
}

impl From<PointDto> for PointPt {
    fn from(p: PointDto) -> Self {
        Self { x: p.x, y: p.y }
    }
}

#[derive(Serialize, Deserialize)]
pub struct QuadDto {
    ul: PointDto,
    ur: PointDto,
    ll: PointDto,
    lr: PointDto,
}

impl From<QuadPt> for QuadDto {
    fn from(q: QuadPt) -> Self {
        Self { ul: q.ul.into(), ur: q.ur.into(), ll: q.ll.into(), lr: q.lr.into() }
    }
}

impl From<QuadDto> for QuadPt {
    fn from(q: QuadDto) -> Self {
        Self { ul: q.ul.into(), ur: q.ur.into(), ll: q.ll.into(), lr: q.lr.into() }
    }
}

#[derive(Serialize)]
pub struct TextCharDto {
    pub c: char,
    pub quad: QuadDto,
}

#[derive(Serialize)]
pub struct TextLineDto {
    pub chars: Vec<TextCharDto>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MarkupKindDto {
    Highlight,
    Underline,
    StrikeOut,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FontNameDto {
    Arial,
    Calibri,
    TimesNewRoman,
    SegoeUi,
    CourierNew,
}

impl From<FontName> for FontNameDto {
    fn from(font: FontName) -> Self {
        match font {
            FontName::Arial => Self::Arial,
            FontName::Calibri => Self::Calibri,
            FontName::TimesNewRoman => Self::TimesNewRoman,
            FontName::SegoeUi => Self::SegoeUi,
            FontName::CourierNew => Self::CourierNew,
        }
    }
}

impl From<FontNameDto> for FontName {
    fn from(font: FontNameDto) -> Self {
        match font {
            FontNameDto::Arial => Self::Arial,
            FontNameDto::Calibri => Self::Calibri,
            FontNameDto::TimesNewRoman => Self::TimesNewRoman,
            FontNameDto::SegoeUi => Self::SegoeUi,
            FontNameDto::CourierNew => Self::CourierNew,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum MarkDto {
    TextMarkup { markup: MarkupKindDto, quads: Vec<QuadDto>, color: [u8; 3] },
    Ink { strokes: Vec<Vec<PointDto>>, color: [u8; 3], width: f32, highlighter: bool, #[serde(default)] stamp: bool },
    Note { at: PointDto, text: String, created: String },
    TextBox { rect: RectDto, text: String, font: FontNameDto, size: f32, bold: bool, italic: bool, color: [u8; 3], #[serde(default)] upright: u16, #[serde(default, skip_serializing_if = "Option::is_none")] font_replaced: Option<String>, #[serde(default, skip_serializing_if = "Option::is_none")] original: Option<String>, #[serde(skip_deserializing)] bake: bool },
    Image { rect: RectDto, image: u64, #[serde(default)] upright: u16 },
    Signature { rect: RectDto, image: u64, #[serde(default)] upright: u16 },
}

fn convert_vec<From, To: std::convert::From<From>>(items: Vec<From>) -> Vec<To> {
    items.into_iter().map(Into::into).collect()
}

impl From<Mark> for MarkDto {
    fn from(mark: Mark) -> Self {
        match mark {
            Mark::TextMarkup { kind, quads, color: Rgb(r, g, b) } => Self::TextMarkup {
                markup: match kind {
                    MarkupKind::Highlight => MarkupKindDto::Highlight,
                    MarkupKind::Underline => MarkupKindDto::Underline,
                    MarkupKind::StrikeOut => MarkupKindDto::StrikeOut,
                },
                quads: convert_vec(quads), color: [r, g, b],
            },
            Mark::Ink { strokes, color: Rgb(r, g, b), width, highlighter, stamp } => Self::Ink {
                strokes: strokes.into_iter().map(convert_vec).collect(), color: [r, g, b], width, highlighter, stamp,
            },
            Mark::Note { at, text, created } => Self::Note { at: at.into(), text, created },
            Mark::TextBox { rect, text, font, original, size, bold, italic, color: Rgb(r, g, b), upright, bake } => Self::TextBox {
                rect: rect.into(), text, font: font.into(),
                size, bold, italic, color: [r, g, b], upright, font_replaced: None, original, bake,
            },
            Mark::Image { rect, image, upright } => Self::Image { rect: rect.into(), image: image.0, upright },
            Mark::Signature { rect, image, upright } => Self::Signature { rect: rect.into(), image: image.0, upright },
        }
    }
}

impl From<MarkDto> for Mark {
    fn from(mark: MarkDto) -> Self {
        match mark {
            MarkDto::TextMarkup { markup, quads, color: [r, g, b] } => Self::TextMarkup {
                kind: match markup {
                    MarkupKindDto::Highlight => MarkupKind::Highlight,
                    MarkupKindDto::Underline => MarkupKind::Underline,
                    MarkupKindDto::StrikeOut => MarkupKind::StrikeOut,
                },
                quads: convert_vec(quads), color: Rgb(r, g, b),
            },
            MarkDto::Ink { strokes, color: [r, g, b], width, highlighter, stamp } => Self::Ink {
                strokes: strokes.into_iter().map(convert_vec).collect(), color: Rgb(r, g, b), width, highlighter, stamp,
            },
            MarkDto::Note { at, text, created } => Self::Note { at: at.into(), text, created },
            MarkDto::TextBox { rect, text, font, original, size, bold, italic, color: [r, g, b], upright, .. } => Self::TextBox {
                rect: rect.into(), text, font: font.into(),
                size, bold, italic, color: Rgb(r, g, b), upright, original, bake: false,
            },
            MarkDto::Image { rect, image, upright } => Self::Image { rect: rect.into(), image: ImageId(image), upright },
            MarkDto::Signature { rect, image, upright } => Self::Signature { rect: rect.into(), image: ImageId(image), upright },
        }
    }
}

/// Görselin tamamına oranlı kırpma (0–1).
#[derive(Deserialize)]
pub struct CropDto { x: f32, y: f32, w: f32, h: f32 }

impl From<CropDto> for pdf_core::CropRect {
    fn from(c: CropDto) -> Self {
        Self { x: c.x, y: c.y, w: c.w, h: c.h }
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MarkOpDto {
    Add { mark: MarkDto },
    Update { id: u64, mark: MarkDto },
    Delete { id: u64 },
    Raise { id: u64 },
    Lower { id: u64 },
}

impl From<MarkOpDto> for MarkOp {
    fn from(op: MarkOpDto) -> Self {
        match op {
            MarkOpDto::Add { mark } => Self::Add(mark.into()),
            MarkOpDto::Update { id, mark } => Self::Update(MarkId(id), mark.into()),
            MarkOpDto::Delete { id } => Self::Delete(MarkId(id)),
            MarkOpDto::Raise { id } => Self::Raise(MarkId(id)),
            MarkOpDto::Lower { id } => Self::Lower(MarkId(id)),
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum OriginDto {
    File { obj: i32 },
    New,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CorrectionFontDto {
    name: String,
    nearest: FontNameDto,
    refusals: [Option<FontRefusal>; 4],
}

impl From<pdf_core::CorrectionFont> for CorrectionFontDto {
    fn from(font: pdf_core::CorrectionFont) -> Self {
        Self { name: font.name, nearest: font.nearest.into(), refusals: font.refusals }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkViewDto {
    id: u64,
    origin: OriginDto,
    mark: MarkDto,
    behind: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    correction_font: Option<CorrectionFontDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    view_rotation: Option<u16>,
}

impl From<MarkView> for MarkViewDto {
    fn from(view: MarkView) -> Self {
        Self {
            id: view.id.0,
            behind: view.behind,
            correction_font: view.correction_font.as_deref().cloned().map(Into::into),
            view_rotation: (view.view_rotation != 0).then_some(view.view_rotation),
            origin: match view.origin {
                Origin::File { obj } => OriginDto::File { obj },
                Origin::New => OriginDto::New,
            },
            mark: {
                let mut mark = MarkDto::from(view.mark);
                if let MarkDto::TextBox { font_replaced, .. } = &mut mark {
                    *font_replaced = view.font_replaced;
                }
                mark
            },
        }
    }
}

#[derive(Serialize)]
pub struct PageMarksDto {
    pub marks: Vec<MarkViewDto>,
    pub skipped: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyMarkDto {
    pub info: DocInfoDto,
    pub marks: Vec<MarkViewDto>,
    pub dropped_history: bool,
    pub behind_hidden: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_warning: Option<FontRefusal>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineInfoDto {
    rect: RectDto,
    baseline: f32,
    text: String,
    size: f32,
    color: [u8; 3],
    bold: bool,
    italic: bool,
    font: String,
    nearest: FontNameDto,
    #[serde(skip_serializing_if = "Option::is_none")]
    original: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    font_warning: Option<FontRefusal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    correction_font: Option<CorrectionFontDto>,
    status: LineStatus,
}

impl From<LineInfo> for LineInfoDto {
    fn from(line: LineInfo) -> Self {
        let Rgb(r, g, b) = line.color;
        Self {
            rect: line.rect.into(), baseline: line.baseline, text: line.text, size: line.size,
            color: [r, g, b], bold: line.bold, italic: line.italic, font: line.font,
            nearest: line.nearest.into(), original: line.original, font_warning: line.font_warning,
            correction_font: line.correction_font.map(Into::into), status: line.status,
        }
    }
}

#[derive(Serialize)]
pub struct EditLinesDto {
    lines: Vec<LineInfoDto>,
    scanned: bool,
}

impl From<EditLines> for EditLinesDto {
    fn from(result: EditLines) -> Self {
        Self { lines: convert_vec(result.lines), scanned: result.scanned }
    }
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(Serialize))]
pub struct LineEditDto {
    line: RectDto,
    text: String,
    font: FontNameDto,
    #[serde(skip_serializing_if = "Option::is_none")]
    original: Option<String>,
    size: f32,
    bold: bool,
    italic: bool,
    color: [u8; 3],
}

impl From<LineEditDto> for LineEdit {
    fn from(edit: LineEditDto) -> Self {
        let [r, g, b] = edit.color;
        Self {
            line: edit.line.into(), text: edit.text, font: edit.font.into(), original: edit.original,
            size: edit.size, bold: edit.bold, italic: edit.italic, color: Rgb(r, g, b),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddedImageDto {
    pub image_id: u64,
    pub width_pt: f32,
    pub height_pt: f32,
}

#[derive(Serialize)]
pub struct ChoiceOptionDto {
    pub export: String,
    pub label: String,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum FieldKindDto {
    Text { multiline: bool, comb: bool, max_len: Option<u32>, password: bool },
    Checkbox { on: String },
    Radio { on: String, no_toggle_off: bool, in_unison: bool },
    Combo { options: Vec<ChoiceOptionDto>, editable: bool },
    List { options: Vec<ChoiceOptionDto>, multi: bool },
    Button,
    Signature,
}

fn options(o: Vec<ChoiceOption>) -> Vec<ChoiceOptionDto> {
    o.into_iter().map(|o| ChoiceOptionDto { export: o.export, label: o.label }).collect()
}

impl From<FieldKind> for FieldKindDto {
    fn from(kind: FieldKind) -> Self {
        match kind {
            FieldKind::Text { multiline, comb, max_len, password } => Self::Text { multiline, comb, max_len, password },
            FieldKind::Checkbox { on } => Self::Checkbox { on },
            FieldKind::Radio { on, no_toggle_off, in_unison } => Self::Radio { on, no_toggle_off, in_unison },
            FieldKind::Combo { options: o, editable } => Self::Combo { options: options(o), editable },
            FieldKind::List { options: o, multi } => Self::List { options: options(o), multi },
            FieldKind::Button => Self::Button,
            FieldKind::Signature => Self::Signature,
        }
    }
}

/// `{ "text": s }`, `{ "toggle": s | null }` ya da `{ "choice": [s] }`.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FieldValueDto {
    Text(String),
    Toggle(Option<String>),
    Choice(Vec<String>),
}

impl From<FieldValue> for FieldValueDto {
    fn from(v: FieldValue) -> Self {
        match v {
            FieldValue::Text(s) => Self::Text(s),
            FieldValue::Toggle(s) => Self::Toggle(s),
            FieldValue::Choice(c) => Self::Choice(c),
        }
    }
}

impl From<FieldValueDto> for FieldValue {
    fn from(v: FieldValueDto) -> Self {
        match v {
            FieldValueDto::Text(s) => Self::Text(s),
            FieldValueDto::Toggle(s) => Self::Toggle(s),
            FieldValueDto::Choice(c) => Self::Choice(c),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldViewDto {
    pub obj: i32,
    pub name: String,
    pub kind: FieldKindDto,
    pub rect: RectDto,
    pub value: FieldValueDto,
    pub readonly: bool,
    pub required: bool,
    pub tab: u32,
    pub font_size: f32,
    pub align: u8,
}

impl From<FieldView> for FieldViewDto {
    fn from(f: FieldView) -> Self {
        Self {
            obj: f.obj, name: f.name, kind: f.kind.into(), rect: f.rect.into(), value: f.value.into(),
            readonly: f.readonly, required: f.required, tab: f.tab, font_size: f.font_size, align: f.align,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormInfoDto {
    pub has_fields: bool,
    pub has_scripts: bool,
    pub xfa: bool,
}

#[derive(Serialize)]
pub struct PageFieldsDto {
    pub fields: Vec<FieldViewDto>,
    pub skipped: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetFieldDto {
    pub info: DocInfoDto,
    pub fields: Vec<FieldViewDto>,
    pub dropped_history: bool,
}

#[derive(Serialize)]
pub struct FlattenedDto {
    pub warnings: Vec<&'static str>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FillDto {
    White,
    Black,
    #[serde(rename = "textOnly")]
    TextOnly,
}

impl From<FillDto> for Fill {
    fn from(f: FillDto) -> Self {
        match f {
            FillDto::White => Self::White,
            FillDto::Black => Self::Black,
            FillDto::TextOnly => Self::TextOnly,
        }
    }
}

impl From<Fill> for FillDto {
    fn from(f: Fill) -> Self {
        match f {
            Fill::White => Self::White,
            Fill::Black => Self::Black,
            Fill::TextOnly => Self::TextOnly,
        }
    }
}

#[derive(Deserialize)]
pub struct DraftAddDto {
    page: u32,
    rect: RectDto,
    fill: FillDto,
}

#[derive(Deserialize)]
pub struct DraftUpdateDto {
    /// Liste sırası: dikdörtgenin ait olduğu sayfa.
    page: u32,
    id: u64,
    rect: RectDto,
    fill: FillDto,
}

/// `{ add: [...] }`, `{ update: {...} }`, `{ updateFill: "white" }` ya da `{ delete: [id] }`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DraftOpDto {
    Add(Vec<DraftAddDto>),
    Update(DraftUpdateDto),
    UpdateFill(FillDto),
    Delete(Vec<u64>),
}

impl From<DraftOpDto> for DraftOp {
    fn from(op: DraftOpDto) -> Self {
        match op {
            DraftOpDto::Add(v) => Self::Add(v.into_iter().map(|a| (a.page, a.rect.into(), a.fill.into())).collect()),
            DraftOpDto::Update(u) => Self::Update(u.page, DraftId(u.id), u.rect.into(), u.fill.into()),
            DraftOpDto::UpdateFill(fill) => Self::UpdateFill(fill.into()),
            DraftOpDto::Delete(ids) => Self::Delete(ids.into_iter().map(DraftId).collect()),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PatternDto {
    Tckn,
    Iban,
    Phone,
    Email,
}

/// `{ text }` ya da `{ pattern }`.
#[derive(Deserialize)]
#[serde(untagged)]
pub enum FindQueryDto {
    Text { text: String },
    Pattern { pattern: PatternDto },
}

impl From<FindQueryDto> for FindQuery {
    fn from(q: FindQueryDto) -> Self {
        match q {
            FindQueryDto::Text { text } => Self::Text(text),
            FindQueryDto::Pattern { pattern } => match pattern {
                PatternDto::Tckn => Self::Tckn,
                PatternDto::Iban => Self::Iban,
                PatternDto::Phone => Self::Phone,
                PatternDto::Email => Self::Email,
            },
        }
    }
}

#[derive(Serialize)]
pub struct DraftViewDto {
    page: u32,
    id: u64,
    rect: RectDto,
    fill: FillDto,
}

impl From<DraftView> for DraftViewDto {
    fn from(v: DraftView) -> Self {
        Self { page: v.page, id: v.id.0, rect: v.rect.into(), fill: v.fill.into() }
    }
}

#[derive(Serialize)]
pub struct FindHitDto {
    page: u32,
    text: String,
    rects: Vec<RectDto>,
}

impl From<FindHit> for FindHitDto {
    fn from(h: FindHit) -> Self {
        Self { page: h.page, text: h.text, rects: convert_vec(h.rects) }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FindResultDto {
    hits: Vec<FindHitDto>,
    no_text_pages: Vec<u32>,
    failed_pages: Vec<u32>,
    truncated: bool,
    hidden_hits: u32,
}

impl From<FindResult> for FindResultDto {
    fn from(r: FindResult) -> Self {
        Self { hits: convert_vec(r.hits), no_text_pages: r.no_text_pages, failed_pages: r.failed_pages, truncated: r.truncated, hidden_hits: r.hidden_hits }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftsDto {
    pub info: DocInfoDto,
    pub drafts: Vec<DraftViewDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EraseDto {
    pub info: DocInfoDto,
    pub drafts: Vec<DraftViewDto>,
    pub dropped_history: bool,
}

#[derive(Serialize)]
pub struct SearchHitDto {
    pub page: u32,
    pub rects: Vec<RectDto>,
}

impl From<SearchHit> for SearchHitDto {
    fn from(h: SearchHit) -> Self {
        SearchHitDto { page: h.page, rects: h.rects.into_iter().map(Into::into).collect() }
    }
}

#[derive(Serialize)]
pub struct PageLinkDto {
    pub rect: RectDto,
    pub page: Option<u32>,
    pub uri: Option<String>,
}

impl From<PageLink> for PageLinkDto {
    fn from(l: PageLink) -> Self {
        let (page, uri) = match l.target {
            LinkTarget::Page(p) => (Some(p), None),
            LinkTarget::Uri(u) => (None, Some(u)),
        };
        PageLinkDto { rect: l.rect.into(), page, uri }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PropertiesDto {
    pub file_name: String,
    pub path: String,
    pub folder: String,
    pub file_size: Option<u64>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub created: Option<String>,
    pub modified: Option<String>,
    pub pdf_version: Option<String>,
    pub encrypted: bool,
    pub signed: bool,
    pub can_print: bool,
    pub can_copy: bool,
    pub can_annotate: bool,
    pub can_fill_forms: bool,
    pub can_modify: bool,
}

impl PropertiesDto {
    pub fn new(p: pdf_core::DocProperties, path: &std::path::Path, signed: bool) -> Self {
        let name = |s: Option<&std::ffi::OsStr>| s.map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        PropertiesDto {
            file_name: name(path.file_name()),
            path: path.to_string_lossy().into_owned(),
            folder: name(path.parent().map(|d| d.as_os_str())),
            file_size: p.file_size,
            title: p.title,
            author: p.author,
            subject: p.subject,
            keywords: p.keywords,
            creator: p.creator,
            producer: p.producer,
            created: p.created,
            modified: p.modified,
            pdf_version: p.pdf_version,
            encrypted: p.encrypted,
            signed,
            can_print: p.can_print,
            can_copy: p.can_copy,
            can_annotate: p.can_annotate,
            can_fill_forms: p.can_fill_forms,
            can_modify: p.can_modify,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FontDto {
    pub name: String,
    pub kind: String,
    pub embedded: bool,
}

impl From<pdf_core::FontInfo> for FontDto {
    fn from(f: pdf_core::FontInfo) -> Self {
        FontDto { name: f.name, kind: f.kind, embedded: f.embedded }
    }
}

#[derive(Serialize)]
pub struct PrintersDto {
    pub printers: Vec<String>,
    pub default: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaperDto {
    pub width_pt: f32,
    pub height_pt: f32,
    pub printable: RectDto,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OrientationDto {
    Auto,
    Portrait,
    Landscape,
}

/// `"fit"`, `"actual"` ya da `{ "percent": 80 }`.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScaleDto {
    Fit,
    Actual,
    Percent(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorDto {
    Color,
    Mono,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DuplexDto {
    Simplex,
    Long,
    Short,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaperSizeDto {
    pub id: u16,
    pub name: String,
    pub width_mm: f32,
    pub height_mm: f32,
}

#[derive(Serialize)]
pub struct CurrentDto {
    pub color: ColorDto,
    pub duplex: DuplexDto,
    pub paper: Option<u16>,
}

#[derive(Serialize)]
pub struct PrinterCapsDto {
    pub color: bool,
    pub duplex: bool,
    pub papers: Vec<PaperSizeDto>,
    pub current: CurrentDto,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrintRequestDto {
    pub printer: String,
    pub copies: u16,
    /// Ekran sırası, 0 tabanlı.
    pub pages: Vec<u32>,
    pub orientation: OrientationDto,
    /// Eksik ayar saklı DEVMODE ya da yazıcı varsayılanını korur.
    #[serde(default)]
    pub color: Option<ColorDto>,
    #[serde(default)]
    pub duplex: Option<DuplexDto>,
    #[serde(default)]
    pub paper: Option<u16>,
    pub scale: ScaleDto,
    /// Kâğıt başına sayfa: 1, 2, 4 ya da 6 (eksikse 1).
    #[serde(default = "one_per_sheet")]
    pub pages_per_sheet: u8,
    /// Dosya adı (yol değil).
    pub job_name: String,
}

fn one_per_sheet() -> u8 {
    1
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrintResultDto {
    pub sent: u32,
    pub total: u32,
    pub cancelled: bool,
    pub error: Option<&'static str>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrintProgressDto {
    pub doc_id: u32,
    pub sent: u32,
    pub total: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn font_fallback_warning_code() {
        assert_eq!(warning_codes(vec![WriteWarning::FontFallback]), ["font_fallback"]);
    }

    fn pt(x: f32, y: f32) -> Value {
        json!({ "x": x, "y": y })
    }

    fn quad_json() -> Value {
        json!({ "ul": pt(1., 2.), "ur": pt(5., 2.), "ll": pt(1., 4.), "lr": pt(5., 4.) })
    }

    fn quad() -> QuadPt {
        let p = |x, y| PointPt { x, y };
        QuadPt { ul: p(1., 2.), ur: p(5., 2.), ll: p(1., 4.), lr: p(5., 4.) }
    }

    fn rect_json() -> Value {
        json!({ "x": 1., "y": 2., "w": 30., "h": 40. })
    }

    fn rect() -> RectPt {
        RectPt { x: 1., y: 2., w: 30., h: 40. }
    }

    /// TS `Mark` biçiminde JSON ve karşılığı olan çekirdek değeri; her tür için.
    fn marks() -> Vec<(Value, Mark)> {
        let p = |x, y| PointPt { x, y };
        vec![
            (json!({ "kind": "textMarkup", "markup": "highlight", "quads": [quad_json()], "color": [255, 255, 0] }),
                Mark::TextMarkup { kind: MarkupKind::Highlight, quads: vec![quad()], color: Rgb(255, 255, 0) }),
            (json!({ "kind": "textMarkup", "markup": "underline", "quads": [], "color": [0, 0, 255] }),
                Mark::TextMarkup { kind: MarkupKind::Underline, quads: vec![], color: Rgb(0, 0, 255) }),
            (json!({ "kind": "textMarkup", "markup": "strikeOut", "quads": [quad_json()], "color": [1, 2, 3] }),
                Mark::TextMarkup { kind: MarkupKind::StrikeOut, quads: vec![quad()], color: Rgb(1, 2, 3) }),
            (json!({ "kind": "ink", "strokes": [[pt(1., 2.), pt(3., 4.)], [pt(5., 6.)]], "color": [0, 0, 0], "width": 2.5, "highlighter": true, "stamp": true }),
                Mark::Ink { strokes: vec![vec![p(1., 2.), p(3., 4.)], vec![p(5., 6.)]], color: Rgb(0, 0, 0), width: 2.5, highlighter: true, stamp: true }),
            (json!({ "kind": "note", "at": pt(10., 20.), "text": "metin", "created": "D:20261118" }),
                Mark::Note { at: p(10., 20.), text: "metin".into(), created: "D:20261118".into() }),
            (json!({ "kind": "textBox", "rect": rect_json(), "text": "Çğİş", "font": "timesNewRoman", "size": 12., "bold": true, "italic": false, "color": [0, 0, 255], "upright": 90, "bake": false }),
                Mark::TextBox { rect: rect(), text: "Çğİş".into(), font: FontName::TimesNewRoman, original: None, bake: false, size: 12., bold: true, italic: false, color: Rgb(0, 0, 255), upright: 90 }),
            (json!({ "kind": "textBox", "rect": rect_json(), "text": "", "font": "segoeUi", "size": 9., "bold": false, "italic": true, "color": [0, 0, 0], "upright": 0, "bake": false }),
                Mark::TextBox { rect: rect(), text: String::new(), font: FontName::SegoeUi, original: None, bake: false, size: 9., bold: false, italic: true, color: Rgb(0, 0, 0), upright: 0 }),
            (json!({ "kind": "image", "rect": rect_json(), "image": 7, "upright": 180 }),
                Mark::Image { rect: rect(), image: ImageId(7), upright: 180 }),
            (json!({ "kind": "signature", "rect": rect_json(), "image": 8, "upright": 270 }),
                Mark::Signature { rect: rect(), image: ImageId(8), upright: 270 }),
        ]
    }

    #[test]
    fn every_mark_kind_roundtrips_in_ts_shape() {
        for (json, mark) in marks() {
            let dto: MarkDto = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(Mark::from(dto), mark, "{json}");
            assert_eq!(serde_json::to_value(MarkDto::from(mark)).unwrap(), json);
        }
        for font in [("arial", FontName::Arial), ("calibri", FontName::Calibri), ("courierNew", FontName::CourierNew)] {
            let json = json!({ "kind": "textBox", "rect": rect_json(), "text": "a", "font": font.0, "size": 1., "bold": false, "italic": false, "color": [0, 0, 0] });
            let Mark::TextBox { font: parsed, upright, original, bake, .. } = serde_json::from_value::<MarkDto>(json).unwrap().into() else { panic!() };
            assert_eq!((parsed, upright, original, bake), (font.1, 0, None, false));
        }
        let json = json!({ "kind": "textBox", "rect": rect_json(), "text": "a", "font": "arial", "size": 12., "bold": false, "italic": false, "color": [0, 0, 0], "original": "Cambria", "bake": true });
        let mark: Mark = serde_json::from_value::<MarkDto>(json).unwrap().into();
        assert!(matches!(&mark, Mark::TextBox { original: Some(name), bake: false, .. } if name == "Cambria"));
        let json = serde_json::to_value(MarkDto::from(mark)).unwrap();
        assert_eq!(json["original"], "Cambria");
        assert_eq!(json["bake"], false);
        let Mark::TextBox { rect, text, font, original, size, bold, italic, color, upright, .. } = marks().remove(5).1 else { panic!() };
        let baked = Mark::TextBox { rect, text, font, original, size, bold, italic, color, upright, bake: true };
        assert_eq!(serde_json::to_value(MarkDto::from(baked)).unwrap()["bake"], true);
    }

    #[test]
    fn line_edit_roundtrips_in_ts_shape() {
        let json = json!({
            "line": rect_json(), "text": "Yeni", "font": "timesNewRoman", "original": "Cambria",
            "size": 12., "bold": true, "italic": false, "color": [1, 2, 3],
        });
        let dto: LineEditDto = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(serde_json::to_value(&dto).unwrap(), json);
        let edit: LineEdit = dto.into();
        assert_eq!(edit.line, rect());
        assert_eq!(edit.text, "Yeni");
        assert_eq!(edit.font, FontName::TimesNewRoman);
        assert_eq!(edit.original.as_deref(), Some("Cambria"));
        assert_eq!(edit.size, 12.);
        assert!(edit.bold && !edit.italic);
        assert_eq!(edit.color, Rgb(1, 2, 3));

        let mut json = json;
        json.as_object_mut().unwrap().remove("original");
        let edit = LineEdit::from(serde_json::from_value::<LineEditDto>(json).unwrap());
        assert_eq!(edit.original, None);
    }

    #[test]
    fn edit_lines_serializes_in_ts_shape() {
        let result = EditLines {
            lines: vec![LineInfo {
                rect: rect(), baseline: 25., text: "Eski".into(), size: 12., color: Rgb(1, 2, 3),
                bold: true, italic: false, font: "Cambria".into(), nearest: FontName::TimesNewRoman,
                original: None, font_warning: Some(FontRefusal::StyleMissing), correction_font: None, status: LineStatus::SizeOutOfRange,
            }],
            scanned: false,
        };
        assert_eq!(serde_json::to_value(EditLinesDto::from(result)).unwrap(), json!({
            "lines": [{
                "rect": rect_json(), "baseline": 25., "text": "Eski", "size": 12., "color": [1, 2, 3],
                "bold": true, "italic": false, "font": "Cambria", "nearest": "timesNewRoman",
                "fontWarning": "styleMissing", "status": "sizeOutOfRange",
            }],
            "scanned": false,
        }));
    }

    #[test]
    fn edit_refusal_serializes_reason_without_draft() {
        assert_eq!(serde_json::to_value(ErrorDto::from(CoreError::EditRefused(EditRefusal::NoRoom))).unwrap(), json!({
            "code": "edit_refused", "reason": "noRoom",
        }));
    }

    #[test]
    fn every_op_kind_parses_in_ts_shape() {
        let (mark_json, mark) = marks().remove(4);
        let op = |v: Value| MarkOp::from(serde_json::from_value::<MarkOpDto>(v).unwrap());
        assert_eq!(op(json!({ "kind": "add", "mark": mark_json })), MarkOp::Add(mark.clone()));
        assert_eq!(op(json!({ "kind": "update", "id": 4, "mark": mark_json })), MarkOp::Update(MarkId(4), mark));
        assert_eq!(op(json!({ "kind": "delete", "id": 5 })), MarkOp::Delete(MarkId(5)));
        assert_eq!(op(json!({ "kind": "raise", "id": 6 })), MarkOp::Raise(MarkId(6)));
        assert_eq!(op(json!({ "kind": "lower", "id": 7 })), MarkOp::Lower(MarkId(7)));
        assert!(serde_json::from_value::<MarkOpDto>(json!({ "kind": "erase", "id": 1 })).is_err());
    }

    #[test]
    fn replaced_font_is_sent_on_the_text_box_only_when_set() {
        let tb = Mark::TextBox { rect: pdf_core::RectPt { x: 1., y: 2., w: 3., h: 4. }, text: "t".into(), font: FontName::Arial, original: None, bake: false, size: 12., bold: false, italic: false, color: Rgb(0, 0, 0), upright: 0 };
        let json = |replaced: Option<&str>| serde_json::to_value(MarkViewDto::from(MarkView { id: MarkId(1), origin: Origin::File { obj: 4 }, mark: tb.clone(), font_replaced: replaced.map(Into::into), correction_font: None, view_rotation: 0, behind: false })).unwrap();
        assert_eq!(json(Some("Verdana"))["mark"]["fontReplaced"], "Verdana");
        assert!(json(None)["mark"].get("fontReplaced").is_none());
    }

    #[test]
    fn text_box_view_sends_source_font_availability_and_angle() {
        let view = MarkView {
            id: MarkId(1), origin: Origin::New, mark: marks().remove(5).1,
            font_replaced: None, behind: false, view_rotation: 90,
            correction_font: Some(std::sync::Arc::new(pdf_core::CorrectionFont {
                name: "Garamond".into(), nearest: FontName::TimesNewRoman,
                refusals: [None, Some(FontRefusal::StyleMissing), None, Some(FontRefusal::StyleMissing)],
            })),
        };
        let json = serde_json::to_value(MarkViewDto::from(view)).unwrap();
        assert_eq!(json["viewRotation"], 90);
        assert_eq!(json["correctionFont"], serde_json::json!({
            "name": "Garamond", "nearest": "timesNewRoman", "refusals": [null, "styleMissing", null, "styleMissing"]
        }));
    }

    #[test]
    fn page_marks_shape_has_origin_and_skipped() {
        let note = |id| MarkView { id: MarkId(id), origin: if id == 1 { Origin::File { obj: 12 } } else { Origin::New }, mark: marks().remove(4).1, font_replaced: None, correction_font: None, view_rotation: 0, behind: false };
        let result = pdf_core::MarksResult { marks: vec![note(1), note(2)], skipped: true };
        let dto = PageMarksDto { marks: result.marks.into_iter().map(Into::into).collect(), skipped: result.skipped };
        let mark = marks().remove(4).0;
        assert_eq!(serde_json::to_value(dto).unwrap(), json!({
            "marks": [
                { "id": 1, "origin": { "kind": "file", "obj": 12 }, "mark": mark, "behind": false },
                { "id": 2, "origin": { "kind": "new" }, "mark": mark, "behind": false },
            ],
            "skipped": true,
        }));
    }

    #[test]
    fn apply_mark_shape_has_info_marks_and_dropped_history() {
        let info = DocInfo { page_count: 1, pages: vec![pdf_core::SizePt { width: 10.0, height: 20.0 }], keys: vec!["k".into()], render_keys: vec!["k".into()], page_uids: vec![pdf_core::PageUid(0)], signed: false, can_undo: true, can_redo: false, has_marks: true, drafts: 0, redacted: 0, redacted_objects: 0, encrypted: false, user_password_required: false, permissions: Default::default() };
        let view = MarkView { id: MarkId(3), origin: Origin::New, mark: marks().remove(4).1, font_replaced: None, correction_font: None, view_rotation: 0, behind: false };
        let mut dto = ApplyMarkDto { info: DocInfoDto::new(7, &info, "a.pdf".into(), None), marks: vec![view.into()], dropped_history: true, behind_hidden: false, font_warning: None };
        let mut expected = json!({
            "info": {
                "docId": 7, "pageCount": 1, "pages": [{ "widthPt": 10.0, "heightPt": 20.0 }], "fileName": "a.pdf",
                "resume": null, "keys": ["k"], "renderKeys": ["k"], "pageUids": [0], "signed": false, "canUndo": true, "canRedo": false, "hasMarks": true,
                "drafts": 0, "redacted": 0, "redactedObjects": 0,
                "encrypted": false, "userPasswordRequired": false,
                "permissions": { "print": true, "copy": true, "modify": true },
            },
            "marks": [{ "id": 3, "origin": { "kind": "new" }, "mark": marks().remove(4).0, "behind": false }],
            "droppedHistory": true,
            "behindHidden": false,
        });
        assert_eq!(serde_json::to_value(&dto).unwrap(), expected);
        dto.font_warning = Some(FontRefusal::StyleMissing);
        expected["fontWarning"] = json!("styleMissing");
        let wire = serde_json::to_string(&dto).unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(&wire).unwrap(), expected);
    }

    #[test]
    fn new_core_errors_map_to_codes() {
        for (e, code) in [
            (CoreError::PageInfoInvalid, "page_info_invalid"), (CoreError::PageInfoSlotConflict, "page_info_slot_conflict"),
            (CoreError::InvalidDpi, "invalid_dpi"), (CoreError::FileTooLarge, "file_too_large"),
            (CoreError::ForeignWatermarkNotFound, "foreign_watermark_not_found"),
            (CoreError::ImageTooLarge, "image_too_large"), (CoreError::ImageInvalid, "image_invalid"),
            (CoreError::OcrUnavailable, "ocr_unavailable"),
            (CoreError::OcrBusy, "ocr_busy"),
            (CoreError::InvalidMark, "invalid_mark"), (CoreError::MarkNotFound, "mark_not_found"),
            (CoreError::MarksVerifyFailed, "marks_verify_failed"), (CoreError::MarkWriteFailed(2), "mark_write_failed"), (CoreError::Internal("marks_verify_failed".into()), "internal"),
        ] {
            assert_eq!(ErrorDto::from(e).code, code);
        }
        let w = ErrorDto::from(CoreError::MarkWriteFailed(2));
        assert_eq!(serde_json::to_value(w).unwrap(), json!({ "code": "mark_write_failed", "page": 3 }));
        assert_eq!(serde_json::to_value(ErrorDto::from(CoreError::MarksVerifyFailed)).unwrap(), json!({ "code": "marks_verify_failed" }));
    }

    #[test]
    fn every_field_value_parses_in_ts_shape() {
        for (json, value) in [
            (json!({ "text": "Çğİş" }), FieldValue::Text("Çğİş".into())),
            (json!({ "toggle": null }), FieldValue::Toggle(None)),
            (json!({ "toggle": "Yes" }), FieldValue::Toggle(Some("Yes".into()))),
            (json!({ "choice": ["a", "b"] }), FieldValue::Choice(vec!["a".into(), "b".into()])),
            (json!({ "choice": [] }), FieldValue::Choice(vec![])),
        ] {
            let dto: FieldValueDto = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(FieldValue::from(dto), value, "{json}");
            assert_eq!(serde_json::to_value(FieldValueDto::from(value)).unwrap(), json);
        }
        assert!(serde_json::from_value::<FieldValueDto>(json!({ "number": 1 })).is_err());
    }

    #[test]
    fn field_view_shape_for_every_kind() {
        let opts = || vec![ChoiceOption { export: "e".into(), label: "L".into() }];
        let opts_json = json!([{ "export": "e", "label": "L" }]);
        let cases = [
            (FieldKind::Text { multiline: true, comb: false, max_len: Some(5), password: false },
                json!({ "type": "text", "multiline": true, "comb": false, "maxLen": 5, "password": false })),
            (FieldKind::Text { multiline: false, comb: true, max_len: None, password: true },
                json!({ "type": "text", "multiline": false, "comb": true, "maxLen": null, "password": true })),
            (FieldKind::Checkbox { on: "Yes".into() }, json!({ "type": "checkbox", "on": "Yes" })),
            (FieldKind::Radio { on: "A".into(), no_toggle_off: true, in_unison: false },
                json!({ "type": "radio", "on": "A", "noToggleOff": true, "inUnison": false })),
            (FieldKind::Combo { options: opts(), editable: true }, json!({ "type": "combo", "options": opts_json, "editable": true })),
            (FieldKind::List { options: opts(), multi: true }, json!({ "type": "list", "options": opts_json, "multi": true })),
            (FieldKind::Button, json!({ "type": "button" })),
            (FieldKind::Signature, json!({ "type": "signature" })),
        ];
        for (kind, kind_json) in cases {
            let view = FieldView {
                obj: 9, name: "a.b".into(), kind, rect: rect(), value: FieldValue::Toggle(None),
                readonly: true, required: false, tab: u32::MAX, font_size: 0., align: 1,
            };
            assert_eq!(serde_json::to_value(FieldViewDto::from(view)).unwrap(), json!({
                "obj": 9, "name": "a.b", "kind": kind_json, "rect": rect_json(), "value": { "toggle": null },
                "readonly": true, "required": false, "tab": 4294967295u32, "fontSize": 0.0, "align": 1,
            }));
        }
    }

    #[test]
    fn form_results_shape() {
        assert_eq!(serde_json::to_value(FormInfoDto { has_fields: true, has_scripts: false, xfa: true }).unwrap(),
            json!({ "hasFields": true, "hasScripts": false, "xfa": true }));
        assert_eq!(serde_json::to_value(PageFieldsDto { fields: vec![], skipped: true }).unwrap(), json!({ "fields": [], "skipped": true }));
        assert_eq!(serde_json::to_value(FlattenedDto { warnings: warning_codes(vec![WriteWarning::FontFallback]) }).unwrap(), json!({ "warnings": ["font_fallback"] }));
    }

    #[test]
    fn form_errors_map_to_codes() {
        for (e, code) in [
            (CoreError::FieldNotFound, "field_not_found"), (CoreError::InvalidField, "field_invalid"),
            (CoreError::FormVerifyFailed, "form_verify_failed"), (CoreError::FlattenSameFile, "flatten_same_file"),
        ] {
            assert_eq!(serde_json::to_value(ErrorDto::from(e)).unwrap(), json!({ "code": code }));
        }
    }

    #[test]
    fn text_char_serializes_with_quad() {
        let line = TextLineDto { chars: vec![TextCharDto { c: 'ğ', quad: quad().into() }] };
        assert_eq!(serde_json::to_value(line).unwrap(), json!({ "chars": [{ "c": "ğ", "quad": quad_json() }] }));
    }

    #[test]
    fn every_draft_op_parses_in_ts_shape() {
        let op = |v: Value| DraftOp::from(serde_json::from_value::<DraftOpDto>(v).unwrap());
        let r = RectPt { x: 1., y: 2., w: 30., h: 40. };
        assert_eq!(op(json!({ "add": [{ "page": 2, "rect": rect_json(), "fill": "black" }, { "page": 0, "rect": rect_json(), "fill": "white" }] })),
            DraftOp::Add(vec![(2, r, Fill::Black), (0, r, Fill::White)]));
        assert_eq!(op(json!({ "add": [] })), DraftOp::Add(vec![]));
        assert_eq!(op(json!({ "update": { "page": 3, "id": 9, "rect": rect_json(), "fill": "white" } })), DraftOp::Update(3, DraftId(9), r, Fill::White));
        assert_eq!(op(json!({ "updateFill": "black" })), DraftOp::UpdateFill(Fill::Black));
        assert_eq!(op(json!({ "updateFill": "textOnly" })), DraftOp::UpdateFill(Fill::TextOnly));
        assert_eq!(op(json!({ "delete": [1, 2] })), DraftOp::Delete(vec![DraftId(1), DraftId(2)]));
        assert!(serde_json::from_value::<DraftOpDto>(json!({ "erase": [] })).is_err());
        assert!(serde_json::from_value::<DraftOpDto>(json!({ "add": [{ "page": 0, "rect": rect_json(), "fill": "red" }] })).is_err());
    }

    #[test]
    fn every_find_query_parses_in_ts_shape() {
        let q = |v: Value| FindQuery::from(serde_json::from_value::<FindQueryDto>(v).unwrap());
        assert_eq!(q(json!({ "text": "Çağrı" })), FindQuery::Text("Çağrı".into()));
        assert_eq!(q(json!({ "pattern": "tckn" })), FindQuery::Tckn);
        assert_eq!(q(json!({ "pattern": "iban" })), FindQuery::Iban);
        assert_eq!(q(json!({ "pattern": "phone" })), FindQuery::Phone);
        assert_eq!(q(json!({ "pattern": "email" })), FindQuery::Email);
        assert!(serde_json::from_value::<FindQueryDto>(json!({ "pattern": "ssn" })).is_err());
    }

    #[test]
    fn draft_view_and_find_result_shapes() {
        let view = DraftView { page: 1, id: DraftId(5), rect: rect(), fill: Fill::Black };
        assert_eq!(serde_json::to_value(DraftViewDto::from(view)).unwrap(), json!({ "page": 1, "id": 5, "rect": rect_json(), "fill": "black" }));
        let view = DraftView { fill: Fill::TextOnly, ..view };
        assert_eq!(serde_json::to_value(DraftViewDto::from(view)).unwrap()["fill"], "textOnly");
        let result = FindResult {
            hits: vec![FindHit { page: 2, text: "ad".into(), rects: vec![rect()] }],
            no_text_pages: vec![3], failed_pages: vec![4], truncated: true, hidden_hits: 2,
        };
        assert_eq!(serde_json::to_value(FindResultDto::from(result)).unwrap(), json!({
            "hits": [{ "page": 2, "text": "ad", "rects": [rect_json()] }],
            "noTextPages": [3], "failedPages": [4], "truncated": true, "hiddenHits": 2,
        }));
    }

    #[test]
    fn redaction_errors_map_to_codes() {
        for (e, code) in [
            (CoreError::DraftNotFound, "draft_not_found"), (CoreError::InvalidDraft, "draft_invalid"),
            (CoreError::CorrectionPending, "correction_pending"),
            (CoreError::RedactVerifyFailed, "redact_verify_failed"), (CoreError::RedactUnsupportedImage, "redact_unsupported_image"),
        ] {
            assert_eq!(serde_json::to_value(ErrorDto::from(e)).unwrap(), json!({ "code": code }));
        }
        assert_eq!(serde_json::to_value(ErrorDto::from(CoreError::RedactFailed(4))).unwrap(), json!({ "code": "redact_failed", "page": 5 }));
        assert_eq!(serde_json::to_value(ErrorDto::from(CoreError::RedactUnsupportedContent(0))).unwrap(), json!({ "code": "redact_unsupported_content", "page": 1 }));
    }

    #[test]
    fn doc_info_carries_redaction_counters() {
        let info = DocInfo { page_count: 0, pages: vec![], keys: vec![], render_keys: vec![], page_uids: vec![], signed: false, can_undo: false, can_redo: false, has_marks: false, drafts: 2, redacted: 3, redacted_objects: 4, encrypted: false, user_password_required: false, permissions: Default::default() };
        let v = serde_json::to_value(DocInfoDto::new(1, &info, "a.pdf".into(), None)).unwrap();
        assert_eq!((v["drafts"].clone(), v["redacted"].clone(), v["redactedObjects"].clone()), (json!(2), json!(3), json!(4)));
    }

    #[test]
    fn save_options_dto_checks_utf8_passwords() {
        fn options(password: &str) -> SaveOptionsDto {
            serde_json::from_value(json!({
                "compress": "strong",
                "security": {
                    "kind": "set", "userPassword": password,
                    "allowPrint": false, "allowCopy": true, "allowModify": false
                }
            })).unwrap()
        }
        let value = pdf_core::SaveOptions::try_from(options("Güçlü-Şifre-ığü")).unwrap();
        assert_eq!(value.compress, Some(pdf_core::CompressLevel::Strong));
        assert!(matches!(value.security, Some(pdf_core::Security::Set { allow_print: false, allow_copy: true, allow_modify: false, .. })));
        assert_eq!(pdf_core::SaveOptions::try_from(options("a\0b")).err(), Some(CoreError::PasswordInvalid));
        assert_eq!(pdf_core::SaveOptions::try_from(options(&"ş".repeat(64))).err(), Some(CoreError::PasswordTooLong));
    }
}

#[cfg(test)]
#[test]
fn redaction_refusal_serializes_draft_and_reason() {
    for (reason, name) in [
        (RedactRefusal::NoText, "noText"),
        (RedactRefusal::ImageText, "imageText"),
        (RedactRefusal::ClipText, "clipText"),
        (RedactRefusal::UnreachableText, "unreachableText"),
        (RedactRefusal::PartialLetter, "partialLetter"),
    ] {
        let dto = ErrorDto::from(CoreError::RedactRefused { draft: DraftId(42), reason });
        assert_eq!(serde_json::to_value(dto).unwrap(), serde_json::json!({
            "code": "redact_refused",
            "draft": 42,
            "reason": name,
        }));
    }
    assert_eq!(serde_json::to_value(ErrorDto::from(CoreError::Locked)).unwrap(), serde_json::json!({ "code": "locked" }));
}
