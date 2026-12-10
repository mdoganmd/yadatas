//! Ana süreç ile Office yardımcısı arasındaki satır satır JSON protokolü.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfficeKind {
    Word,
    Excel,
    PowerPoint,
}

pub fn kind_of(path: &Path) -> Option<OfficeKind> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    match ext.as_str() {
        "docx" | "doc" | "rtf" | "odt" | "docm" => Some(OfficeKind::Word),
        "xlsx" | "xls" | "xlsm" => Some(OfficeKind::Excel),
        "pptx" | "ppt" | "pptm" => Some(OfficeKind::PowerPoint),
        _ => None,
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub id: u32,
    pub src: PathBuf,
    pub dst: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Encrypted,
    OpenFailed,
    WordMissing,
    ExcelMissing,
    PowerpointMissing,
    Empty,
    Unresponsive,
    /// Yardımcının kendi başlattığı PowerPoint takıldı (kullanıcınınki değil): yardımcı yenilenir, kalan sunular denenir.
    OwnUnresponsive,
}

/// Arayüze giden hata kodu dizesi (`dto.rs`'deki kodlarla aynı türden).
pub type ErrorCode = &'static str;

impl Reason {
    pub fn code(self) -> ErrorCode {
        match self {
            Reason::Encrypted => "office_encrypted",
            Reason::OpenFailed => "office_open_failed",
            Reason::WordMissing => "office_word_missing",
            Reason::ExcelMissing => "office_excel_missing",
            Reason::PowerpointMissing => "office_powerpoint_missing",
            Reason::Empty => "office_empty",
            Reason::Unresponsive | Reason::OwnUnresponsive => "office_unresponsive",
        }
    }
}

pub const TIMEOUT_CODE: ErrorCode = "office_timeout";

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Reply {
    Pid { pid: u32 },
    Done { id: u32 },
    /// Kapanırken: kullanıcı gizli Office kopyasında belge açtı, kopya açık bırakıldı (öldürülmemeli).
    LeftOpen,
    Failed { id: u32, reason: Reason },
}
