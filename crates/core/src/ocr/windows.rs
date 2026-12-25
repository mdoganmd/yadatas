use super::{OcrBackend, OcrLang, OcrLangs, OcrLine, OcrPage, OcrWord};
use crate::CoreError;
use ::windows::core::{Error, Interface, HSTRING};
use ::windows::Globalization::Language;
use ::windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapBufferAccessMode, BitmapPixelFormat, SoftwareBitmap,
};
use ::windows::Media::Ocr::OcrEngine;
use ::windows::Win32::System::Com::CoIncrementMTAUsage;
use ::windows::Win32::System::WinRT::IMemoryBufferByteAccess;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

fn winrt_error(err: Error) -> CoreError {
    CoreError::Internal(format!("Windows OCR: 0x{:08X}", err.code().0 as u32))
}

fn ensure_process_mta() -> Result<(), CoreError> {
    // Önbellekteki fabrikalar için MTA açık kalır, çağıranın STA kipi korunur.
    static PROCESS_MTA: Mutex<bool> = Mutex::new(false);
    let mut initialized = PROCESS_MTA.lock().unwrap();
    if !*initialized {
        unsafe { CoIncrementMTAUsage() }.map_err(winrt_error)?;
        *initialized = true;
    }
    Ok(())
}

fn installed_languages() -> ::windows::core::Result<[Option<HSTRING>; 2]> {
    let languages = OcrEngine::AvailableRecognizerLanguages()?;
    let mut selected = [None, None];
    for index in 0..languages.Size()? {
        let tag = languages.GetAt(index)?.LanguageTag()?;
        let text = tag.to_string_lossy();
        let primary = text.split('-').next().unwrap_or_default();
        let slot = if primary.eq_ignore_ascii_case("tr") {
            &mut selected[0]
        } else if primary.eq_ignore_ascii_case("en") {
            &mut selected[1]
        } else {
            continue;
        };
        slot.get_or_insert(tag);
    }
    Ok(selected)
}

pub fn ocr_languages() -> Result<OcrLangs, CoreError> {
    ensure_process_mta()?;
    let [tr, en] = installed_languages().map_err(winrt_error)?;
    Ok(OcrLangs {
        tr: tr.is_some(),
        en: en.is_some(),
    })
}

pub fn windows_backend(lang: OcrLang) -> Result<Box<dyn OcrBackend>, CoreError> {
    ensure_process_mta()?;
    let [tr, en] = installed_languages().map_err(winrt_error)?;
    let tag = match lang {
        OcrLang::Tr => tr,
        OcrLang::En => en,
    }
    .ok_or(CoreError::OcrUnavailable)?;
    backend_for_language_tag(&tag)
}

pub(super) fn backend_for_language_tag(tag: &HSTRING) -> Result<Box<dyn OcrBackend>, CoreError> {
    ensure_process_mta()?;
    let language = Language::CreateLanguage(tag).map_err(winrt_error)?;
    let engine = OcrEngine::TryCreateFromLanguage(&language).map_err(|err| {
        // windows-core boş WinRT nesnesini boş bir hataya çevirir.
        if err.code() == Error::empty().code() {
            CoreError::OcrUnavailable
        } else {
            winrt_error(err)
        }
    })?;
    let max_dimension = OcrEngine::MaxImageDimension().map_err(winrt_error)?;
    Ok(Box::new(WindowsBackend {
        engine,
        max_dimension,
    }))
}

struct WindowsBackend {
    engine: OcrEngine,
    max_dimension: u32,
}

impl OcrBackend for WindowsBackend {
    fn recognize(
        &self,
        bgra: &[u8],
        width: u32,
        height: u32,
        _: &AtomicBool,
    ) -> Result<OcrPage, CoreError> {
        if width > self.max_dimension || height > self.max_dimension {
            return Err(CoreError::ImageTooLarge);
        }
        let row_bytes = (width as usize)
            .checked_mul(4)
            .ok_or(CoreError::ImageTooLarge)?;
        if width == 0 || height == 0 || row_bytes.checked_mul(height as usize) != Some(bgra.len()) {
            return Err(CoreError::ImageInvalid);
        }

        ensure_process_mta()?;
        let bitmap = SoftwareBitmap::CreateWithAlpha(
            BitmapPixelFormat::Bgra8,
            width as i32,
            height as i32,
            BitmapAlphaMode::Ignore,
        )
        .map_err(winrt_error)?;
        copy_pixels(&bitmap, bgra, row_bytes, height as usize)?;
        self.read_page(&bitmap).map_err(winrt_error)
    }

    fn max_dimension(&self) -> u32 {
        self.max_dimension
    }
}

fn copy_pixels(
    bitmap: &SoftwareBitmap,
    bgra: &[u8],
    row_bytes: usize,
    height: usize,
) -> Result<(), CoreError> {
    let buffer = bitmap
        .LockBuffer(BitmapBufferAccessMode::Write)
        .map_err(winrt_error)?;
    let plane = buffer.GetPlaneDescription(0).map_err(winrt_error)?;
    let start = usize::try_from(plane.StartIndex).map_err(|_| CoreError::ImageInvalid)?;
    let stride = usize::try_from(plane.Stride).map_err(|_| CoreError::ImageInvalid)?;
    let reference = buffer.CreateReference().map_err(winrt_error)?;
    let access = reference
        .cast::<IMemoryBufferByteAccess>()
        .map_err(winrt_error)?;
    let mut pixels = std::ptr::null_mut();
    let mut capacity = 0;
    // Kilit ve referans canlıyken pikseller doğrudan bit eşleme alanına yazılır.
    unsafe { access.GetBuffer(&mut pixels, &mut capacity) }.map_err(winrt_error)?;
    let end = (height - 1)
        .checked_mul(stride)
        .and_then(|offset| start.checked_add(offset))
        .and_then(|offset| offset.checked_add(row_bytes));
    if pixels.is_null()
        || stride < row_bytes
        || !end.is_some_and(|end| end <= capacity as usize && end <= isize::MAX as usize)
    {
        return Err(CoreError::ImageInvalid);
    }
    for (index, row) in bgra.chunks_exact(row_bytes).enumerate() {
        // Sınır yukarıda denetlendi ve kaynak ayrı bir dilimdir.
        unsafe {
            std::ptr::copy_nonoverlapping(
                row.as_ptr(),
                pixels.add(start + index * stride),
                row_bytes,
            )
        };
    }
    drop(access);
    let reference_closed = reference.Close();
    let buffer_closed = buffer.Close();
    reference_closed.and(buffer_closed).map_err(winrt_error)
}

impl WindowsBackend {
    fn read_page(&self, bitmap: &SoftwareBitmap) -> ::windows::core::Result<OcrPage> {
        let result = self.engine.RecognizeAsync(bitmap)?.join()?;
        let text_angle = match result.TextAngle() {
            Ok(angle) => Some(angle.Value()? as f32),
            Err(err) if err.code() == Error::empty().code() => None,
            Err(err) => return Err(err),
        };
        let lines = result.Lines()?;
        let lines = (0..lines.Size()?)
            .map(|index| {
                let words = lines.GetAt(index)?.Words()?;
                let words = (0..words.Size()?)
                    .map(|index| {
                        let word = words.GetAt(index)?;
                        let rect = word.BoundingRect()?;
                        Ok(OcrWord {
                            text: word.Text()?.to_string_lossy(),
                            rect: [rect.X, rect.Y, rect.X + rect.Width, rect.Y + rect.Height],
                        })
                    })
                    .collect::<::windows::core::Result<_>>()?;
                Ok(OcrLine { words })
            })
            .collect::<::windows::core::Result<_>>()?;
        Ok(OcrPage { lines, text_angle })
    }
}
