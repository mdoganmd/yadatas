pub mod batch_compress;
pub mod convert;
mod document;
mod drafts;
mod edit;
mod edit_line;
#[cfg(test)]
mod edit_line_tests;
mod error;
pub mod export_text;
mod fields;
mod fields_read;
mod fields_write;
mod fonts;
mod image_tools;
pub mod scan;
pub mod udf;
mod marks;
mod marks_read;
mod marks_write;
mod md_export;
pub mod md_pdf;
mod names;
pub mod ocr;
mod page_info;
mod page_info_draw;
#[cfg(test)]
mod page_info_json;
mod page_info_read;
mod page_info_write;
mod pool;
mod props;
mod produce;
mod redact;
mod redact_find;
mod redact_graph;
#[cfg(test)]
mod redact_save_tests;
mod redact_verify;
#[cfg(test)]
mod redact_tests;
#[cfg(test)]
mod recovery_tests;
mod render;
mod text;
mod worker;
mod workspace;

pub use document::{probe_recovery_pdf, Document, SizePt};
pub use drafts::{Draft, DraftId, DraftOp, DraftResult, DraftView, Fill};
pub use redact::EraseResult;
pub use redact_find::{FIND_MAX_HITS, FindHit, FindQuery, FindResult};
pub use edit::{identity, page_key, History, PageRef, HISTORY_LIMIT};
pub use edit_line::{CorrectionFont, EditLines, LineEdit, LineInfo, LineStatus};
pub use error::{CoreError, EditRefusal, RedactRefusal};
pub use fields::{ChoiceOption, FieldKind, FieldValue, FieldView, FieldsResult, FormInfo, SetFieldResult};
pub use fonts::{font_stats, install_font_loader, nearest_standard, normalize_pdf_name, parse_registry_name, resolve_original, take_missed, FontRefusal, FontStats, OriginalFace};
pub use image_tools::{check_image, crop_png, fit_png, preview_png, to_png, CropRect};
pub use marks::{ApplyMarkResult, FontName, ImageId, Mark, MarkId, MarkOp, MarkOpView, MarkStore, MarkView, MarkupKind, MarksResult, Origin, PlacedMark, PointPt, QuadPt, Rgb};
pub use page_info::{Anchor, HeaderFooter, Keep, NumberFormat, PageInfo, PageNumbers, PageUid, Placement, Scope, Slot, TextStyle, Watermark, WatermarkContent};
pub use names::{is_invalid_name_char, is_reserved_device, part_stem, unique_path};
pub use pool::RenderPool;
pub use props::{parse_pdf_date, DocProperties, FontInfo};
pub use produce::{same_file, CompressionEstimate, MergeEntry, OutlinePolicy, WriteReport, WriteRequest, WriteWarning};
pub use produce::io_err as file_io_error;
pub use render::{RenderedPage, MAX_PIXELS};
pub use text::{is_allowed_external, LinkTarget, PageLink, RectPt, SearchHit};
mod save_options;
pub use save_options::{validate_password, CompressLevel, DocPermissions, SaveOptions, Security};
pub use worker::{DocInfo, DocWorker};
pub use workspace::{FileStatus, OriginStamp, RecoveryOutcome, SaveOutcome, SavedDocument, SaveTarget, SourceInfo, SplitReport, BACKUP_LIMIT_BYTES};

// shortcut: mupdf-sys, FZ_VERSION'u bindgen çıktısından çıkarıyor; mupdf paketi yükseltilince bu değeri version.h'ten güncelle.
const MUPDF_VERSION: &str = "1.28.7";

pub fn mupdf_version() -> &'static str {
    MUPDF_VERSION
}

#[cfg(test)]
mod version_tests {
    /// Bağlantı FZ_VERSION'ı dışa vermiyor: sabit, derlemeye giren başlık dosyasıyla metin olarak karşılaştırılır.
    #[test]
    fn mupdf_version_matches_header() {
        let header = concat!(env!("CARGO_MANIFEST_DIR"), "/../mupdf-sys-patched/mupdf/include/mupdf/fitz/version.h");
        let header = std::fs::read_to_string(header).unwrap();
        let line = format!("#define FZ_VERSION \"{}\"", crate::mupdf_version());
        assert!(header.lines().any(|l| l.trim() == line), "version.h: {line} yok");
    }
}
