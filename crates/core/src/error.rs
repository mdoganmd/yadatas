use crate::drafts::DraftId;
use serde::Serialize;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RedactRefusal {
    NoText,
    ImageText,
    ClipText,
    UnreachableText,
    /// Alan bir harfin yalnız bir kısmını kaplıyor: harf silinir ama denetim onu yerinde kalmalı sayar.
    PartialLetter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EditRefusal {
    NoText,
    Skewed,
    Unreadable,
    SizeOutOfRange,
    ComplexScript,
    ClipText,
    InField,
    NeighbourGlyphs,
    RedactedArea,
    RedactedString,
    AnnotsChanged,
    MissingGlyph,
    NoRoom,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CoreError {
    NotFound,
    NeedsPassword,
    WrongPassword,
    PasswordTooLong,
    PasswordInvalid,
    Corrupt,
    PageOutOfRange,
    Cancelled,
    InvalidPages,
    InvalidDpi,
    InvalidName,
    TargetExists,
    Locked,
    DiskFull,
    ReadOnly,
    SourceChanged,
    VerifyFailed,
    EncryptionKeepFailed,
    ImageTooLarge,
    ImageInvalid,
    OcrUnavailable,
    OcrBusy,
    ImageUnsupported,
    FileTooLarge,
    PageTooLarge { page: u32 },
    PageInfoInvalid,
    PageInfoSlotConflict,
    ForeignWatermarkNotFound,
    /// Ekleme verisi geçersiz (sınır dışı, sonlu olmayan, boş ya da tür değiştiren).
    InvalidMark,
    MarkNotFound,
    /// Dosya yazıldı ama çalışma alanı yeni dosyayı yeniden açamadı.
    SavedReopenFailed,
    /// UDF dosyası açılamadı: ZIP değil, `content.xml` yok ya da XML bozuk.
    UdfOpenFailed,
    /// Kaydedilen dosyada eklemeler doğrulanamadı.
    MarksVerifyFailed,
    /// Bir ekleme çıktı sayfasına (0 tabanlı çıktı sırası) çizilemedi; kayıt güvenle iptal edilir.
    MarkWriteFailed(u32),
    /// Form alanı bulunamadı (sayfada böyle bir alan yok).
    FieldNotFound,
    /// Alan değeri geçersiz (tür uyumsuz, salt okunur, sınır aşımı, seçenek dışı).
    InvalidField,
    /// Kaydedilen dosyada form değerleri doğrulanamadı.
    FormVerifyFailed,
    /// Sabitlenmiş kayıt açık dosyanın üzerine yazılamaz.
    FlattenSameFile,
    /// Silme taslağı bulunamadı.
    DraftNotFound,
    /// Silme taslağı geçersiz (sonsuz, 1 pt'ten küçük, sayfa dışı ya da fazla sayıda).
    InvalidDraft,
    /// Sil bir sayfada (liste sırası, 0 tabanlı) uygulanamadı; hiçbir şey değişmez.
    RedactFailed(u32),
    RedactRefused { draft: DraftId, reason: RedactRefusal },
    CorrectionPending,
    /// Silinecek alan, MuPDF'in süzmediği içeriğe (desen içindeki görsel, yumuşak maske) dokunabilir; sayfa (liste sırası, 0 tabanlı). Hiçbir şey değişmez.
    RedactUnsupportedContent(u32),
    /// Kaydedilen dosyada silinen içerik doğrulanamadı.
    RedactVerifyFailed,
    /// Kaydedilen dosyada MuPDF'in çözmeden ham kopyaladığı bir görsel akışı (JPX + başka süzgeç) var; silinen içerik doğrulanamaz.
    RedactUnsupportedImage,
    /// Birleştirilecek belgenin dosyaya yazılmamış silmesi var; birleştirme başlamaz.
    RedactPending,
    EditPending,
    EditRefused(EditRefusal),
    /// Metin dosya adı/yolu içermez.
    Internal(String),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("file not found"),
            Self::NeedsPassword => f.write_str("password required"),
            Self::WrongPassword => f.write_str("wrong password"),
            Self::PasswordTooLong => f.write_str("password exceeds 127 UTF-8 bytes"),
            Self::PasswordInvalid => f.write_str("password contains NUL"),
            Self::Corrupt => f.write_str("document is corrupt"),
            Self::PageOutOfRange => f.write_str("page index out of range"),
            Self::Cancelled => f.write_str("cancelled"),
            Self::InvalidPages => f.write_str("invalid page list"),
            Self::InvalidDpi => f.write_str("invalid dpi"),
            Self::InvalidName => f.write_str("invalid file name"),
            Self::TargetExists => f.write_str("target already exists"),
            Self::Locked => f.write_str("file is in use"),
            Self::DiskFull => f.write_str("disk is full"),
            Self::ReadOnly => f.write_str("target is read-only"),
            Self::SourceChanged => f.write_str("source file changed"),
            Self::VerifyFailed => f.write_str("written file failed verification"),
            Self::EncryptionKeepFailed => f.write_str("could not keep encryption"),
            Self::ImageTooLarge => f.write_str("image exceeds size limit"),
            Self::PageInfoInvalid => f.write_str("invalid page information"),
            Self::ForeignWatermarkNotFound => f.write_str("foreign watermark not found"),
            Self::PageInfoSlotConflict => f.write_str("page information slot conflict"),
            Self::ImageInvalid => f.write_str("image could not be decoded"),
            Self::OcrUnavailable => f.write_str("OCR language or engine unavailable"),
            Self::OcrBusy => f.write_str("OCR in progress"),
            Self::ImageUnsupported => f.write_str("unsupported image format"),
            Self::FileTooLarge => f.write_str("file exceeds size limit"),
            Self::PageTooLarge { page } => write!(f, "page {} exceeds pixel limit", u64::from(*page) + 1),
            Self::InvalidMark => f.write_str("invalid mark"),
            Self::MarkNotFound => f.write_str("mark not found on page"),
            Self::SavedReopenFailed => f.write_str("saved, but could not reopen the file"),
            Self::UdfOpenFailed => f.write_str("UDF file could not be opened"),
            Self::MarksVerifyFailed => f.write_str("saved marks failed verification"),
            Self::MarkWriteFailed(page) => write!(f, "a mark could not be drawn on output page {}", page + 1),
            Self::FieldNotFound => f.write_str("form field not found"),
            Self::InvalidField => f.write_str("invalid form field value"),
            Self::FormVerifyFailed => f.write_str("saved form values failed verification"),
            Self::FlattenSameFile => f.write_str("flattened form cannot replace the open file"),
            Self::DraftNotFound => f.write_str("redaction draft not found"),
            Self::InvalidDraft => f.write_str("invalid redaction draft"),
            Self::RedactFailed(page) => write!(f, "redaction failed on page {}", u64::from(*page) + 1),
            Self::RedactRefused { .. } => f.write_str("redaction refused"),
            Self::CorrectionPending => f.write_str("redaction would erase a pending correction"),
            Self::RedactUnsupportedContent(page) => write!(f, "page {} has content that cannot be redacted safely", u64::from(*page) + 1),
            Self::RedactVerifyFailed => f.write_str("redaction verification failed"),
            Self::RedactPending => f.write_str("unsaved redactions block merge"),
            Self::EditPending => f.write_str("unsaved line edits block merge"),
            Self::EditRefused(_) => f.write_str("line edit refused"),
            Self::RedactUnsupportedImage => f.write_str("redaction cannot be verified: unsupported image encoding"),
            Self::Internal(m) => write!(f, "internal error: {m}"),
        }
    }
}

impl std::error::Error for CoreError {}
