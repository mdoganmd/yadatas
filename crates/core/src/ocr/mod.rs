use crate::CoreError;

mod detect;
pub use detect::{classify_page, PageScan};
pub(crate) use detect::scan_like;
pub mod batch;
pub(crate) mod job;
pub use job::{OcrOutcome, OcrProgress};
mod layer;
pub(crate) use layer::{has_ocr_font, own_ocr_text_bounds};
#[cfg(test)]
pub(crate) mod job_tests;
pub use layer::{finish_ocr_font, write_ocr_layer, OcrFontHandle, OcrPageImage};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use self::windows::{ocr_languages, windows_backend};

#[cfg(test)]
pub(crate) mod fake;
#[cfg(test)]
mod tests;
#[cfg(all(test, windows))]
mod layer_tests;

#[derive(Clone, Debug, PartialEq)]
pub struct OcrWord {
    pub text: String,
    /// Piksel cinsinden x0, y0, x1, y1; eğiklik varsa düzeltilmiş görüntü çerçevesinde.
    pub rect: [f32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct OcrLine {
    pub words: Vec<OcrWord>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OcrPage {
    pub lines: Vec<OcrLine>,
    /// Windows OCR'ın derece cinsinden satır açısı. Pozitif açı, aşağı doğru artan y
    /// ekseninde sağa doğru inen satırı gösterir. Açı yoksa dikdörtgenler doğrudan
    /// görüntü koordinatındadır.
    ///
    /// Ekseni `cx = genişlik / 2`, `cy = yükseklik / 2` olan dönüşümü, `a` radyan
    /// cinsinden açıyla dikdörtgenin her köşesine uygula:
    /// `x' = cx + cos(a) * (x - cx) - sin(a) * (y - cy)`
    /// `y' = cy + sin(a) * (x - cx) + cos(a) * (y - cy)`
    pub text_angle: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OcrLang {
    Tr,
    En,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OcrLangs {
    pub tr: bool,
    pub en: bool,
}

impl OcrLangs {
    pub fn preferred(self) -> Option<OcrLang> {
        if self.tr {
            Some(OcrLang::Tr)
        } else {
            self.en.then_some(OcrLang::En)
        }
    }
}

pub trait OcrBackend: Send {
    fn recognize(&self, bgra: &[u8], width: u32, height: u32) -> Result<OcrPage, CoreError>;
    fn max_dimension(&self) -> u32;
}

#[cfg(not(windows))]
pub fn ocr_languages() -> Result<OcrLangs, CoreError> {
    Ok(OcrLangs::default())
}

#[cfg(not(windows))]
pub fn windows_backend(_: OcrLang) -> Result<Box<dyn OcrBackend>, CoreError> {
    Err(CoreError::OcrUnavailable)
}
