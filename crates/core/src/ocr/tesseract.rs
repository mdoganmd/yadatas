use super::{OcrBackend, OcrLang, OcrLine, OcrPage, OcrWord};
use crate::CoreError;
use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, TryLockError};
use std::time::Duration;

const PAGE_SEG_MODE: i32 = 3; // Tam otomatik düzen: ölçümde sütunları ve çizgili tabloyu yalnız bu kip korudu (4 ve 6 karıştırdı).
const MAX_DIMENSION: u32 = 10_000;
const TUR: &[u8] = include_bytes!("../../tessdata/tur.traineddata");
const ENG: &[u8] = include_bytes!("../../tessdata/eng.traineddata");

// Leptonica süreçte tek bellek bağlamı tutar: aynı anda yalnız bir sayfa okunur.
static ENGINE: Mutex<()> = Mutex::new(());

// Her motor hatası yarım kalan motoru (10-200 MB) bilerek bırakır: süreç boyunca en çok bu kadarına izin verilir.
const MAX_ENGINE_ERRORS: u32 = 5;
// Arka plan okuması bu sayıda durur: kalıcı tanımaya 3 hata payı kalır.
const BACKGROUND_ENGINE_ERRORS: u32 = 2;
static ENGINE_ERRORS: AtomicU32 = AtomicU32::new(0);

fn worn_out(limit: u32) -> bool {
    ENGINE_ERRORS.load(Ordering::Relaxed) >= limit
}

fn engine_error() -> CoreError {
    // Motorun iletisi taşınmaz: okunan metin hata iletisine giremez.
    CoreError::Internal("Tesseract OCR failed".into())
}

pub fn tesseract_backend(lang: OcrLang) -> Result<Box<dyn OcrBackend>, CoreError> {
    backend(lang, MAX_ENGINE_ERRORS)
}

/// Arka plan okuyucusununki: hata payı dolunca `OcrUnavailable` döner.
pub(super) fn background_tesseract(lang: OcrLang) -> Result<Box<dyn OcrBackend>, CoreError> {
    backend(lang, BACKGROUND_ENGINE_ERRORS)
}

fn backend(lang: OcrLang, max_errors: u32) -> Result<Box<dyn OcrBackend>, CoreError> {
    if worn_out(max_errors) {
        return Err(CoreError::OcrUnavailable);
    }
    let (data, language) = match lang {
        OcrLang::Tr => (TUR, c"tur"),
        OcrLang::En => (ENG, c"eng"),
    };
    Ok(Box::new(TesseractBackend { data, language, max_errors }))
}

pub(super) struct TesseractBackend {
    pub(super) data: &'static [u8],
    pub(super) language: &'static CStr,
    pub(super) max_errors: u32,
}

impl OcrBackend for TesseractBackend {
    fn recognize(
        &self,
        bgra: &[u8],
        width: u32,
        height: u32,
        cancel: &AtomicBool,
    ) -> Result<OcrPage, CoreError> {
        if width > MAX_DIMENSION || height > MAX_DIMENSION {
            return Err(CoreError::ImageTooLarge);
        }
        if width == 0 || height == 0 || width as usize * height as usize * 4 != bgra.len() {
            return Err(CoreError::ImageInvalid);
        }
        let _engine = loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(CoreError::Cancelled);
            }
            match ENGINE.try_lock() {
                Ok(guard) => break guard,
                Err(TryLockError::Poisoned(poisoned)) => break poisoned.into_inner(),
                Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        if worn_out(self.max_errors) {
            return Err(CoreError::OcrUnavailable);
        }
        let (mut pixels, stride) = grey_words(bgra, width, height);
        let mut lines: Vec<OcrLine> = Vec::new();
        let mut new_line = true;
        let result = mupdf::ocr::recognize_page(
            self.data,
            self.language,
            PAGE_SEG_MODE,
            &mut pixels,
            stride,
            height,
            cancel,
            |starts_line, bbox, text| {
                new_line |= starts_line;
                let text = text.to_string_lossy();
                if text.trim().is_empty() {
                    return;
                }
                if std::mem::take(&mut new_line) {
                    lines.push(OcrLine { words: Vec::new() });
                }
                if let Some(line) = lines.last_mut() {
                    line.words.push(OcrWord {
                        text: text.into_owned(),
                        rect: bbox.map(|edge| edge as f32),
                    });
                }
            },
        );
        if cancel.load(Ordering::Relaxed) {
            return Err(CoreError::Cancelled);
        }
        result.map_err(|_| {
            ENGINE_ERRORS.fetch_add(1, Ordering::Relaxed);
            engine_error()
        })?;
        Ok(OcrPage {
            lines,
            text_angle: None,
        })
    }

    fn max_dimension(&self) -> u32 {
        MAX_DIMENSION
    }
}

/// BGRA'yı gri Leptonica sözcüklerine çevirir; genişlik beyazla 4'ün katına tamamlanır.
fn grey_words(bgra: &[u8], width: u32, height: u32) -> (Vec<u32>, u32) {
    let stride = width.next_multiple_of(4);
    let mut words = Vec::with_capacity((stride / 4) as usize * height as usize);
    for row in bgra.chunks_exact(width as usize * 4) {
        for four in row.chunks(16) {
            let mut grey = [255; 4];
            for (out, p) in grey.iter_mut().zip(four.as_chunks::<4>().0) {
                *out = ((u32::from(p[0]) * 114 + u32::from(p[1]) * 587 + u32::from(p[2]) * 299)
                    / 1000) as u8;
            }
            words.push(u32::from_be_bytes(grey));
        }
    }
    (words, stride)
}
