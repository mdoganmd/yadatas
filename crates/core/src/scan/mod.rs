//! Tara: fotoğraftan PDF sayfası (okuma, köşe bulma, düzeltme, yazma).
#[cfg(windows)]
mod heic;
pub mod build;
pub mod detect;
pub mod load;
pub mod process;
#[cfg(test)]
mod build_tests;
#[cfg(test)]
mod detect_tests;
#[cfg(test)]
mod load_tests;
#[cfg(test)]
mod process_tests;

/// Tauri katmanı görüntü türü ve işlemleri için aynı sürümü kullanır.
pub use image;

pub use build::{build_pdf, encode_preview, ScanBuildError, ScanPage, MAX_PAGE_EDGE};
pub use detect::{detect_quad, full_quad, quad_valid, Quad};
pub use load::{
    decode_work_jpeg, encode_work_jpeg, load_full_with, load_photo, FileStamp, Photo, PhotoError, MAX_FILE_BYTES, MAX_PIXELS,
};
pub use process::{effective_quad, page_size_pt, page_size_pt_for, render_page, warp_size, Adjust, ColorMode, PageImage, ScanSize};
