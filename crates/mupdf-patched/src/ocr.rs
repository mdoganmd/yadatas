/// Tesseract ile tek sayfa okuma (yamalı MuPDF'teki `ocr_yadatas_page`)
use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::atomic::{AtomicBool, Ordering};

use mupdf_sys::mupdf_ocr_yadatas;

use crate::{context, Error};

struct Job<'a> {
    cancel: &'a AtomicBool,
    word: &'a mut dyn FnMut(bool, [i32; 4], &CStr),
}

unsafe extern "C" fn cancelled(arg: *mut c_void) -> c_int {
    let job = unsafe { &*arg.cast::<Job>() };
    c_int::from(job.cancel.load(Ordering::Relaxed))
}

unsafe extern "C" fn word(arg: *mut c_void, new_line: c_int, bbox: *const c_int, text: *const c_char) {
    let job = unsafe { &mut *arg.cast::<Job>() };
    let bbox = unsafe { *bbox.cast::<[i32; 4]>() };
    (job.word)(new_line != 0, bbox, unsafe { CStr::from_ptr(text) });
}

/// `pixels` 8 bit gri, Leptonica sözcük sırasında (soldaki piksel en anlamlı bayt), satır `width / 4` sözcük.
/// Aynı anda tek çağrı yapılabilir: Leptonica'nın bellek yöneticisi süreç genelinde.
/// `word` satır başı işaretini, piksel kutusunu ve UTF-8 metni okuma sırasında alır; panik etmemeli.
#[allow(clippy::too_many_arguments)]
pub fn recognize_page(
    traineddata: &[u8],
    language: &CStr,
    page_seg_mode: i32,
    pixels: &mut [u32],
    width: u32,
    height: u32,
    cancel: &AtomicBool,
    mut on_word: impl FnMut(bool, [i32; 4], &CStr),
) -> Result<(), Error> {
    if width == 0 || width % 4 != 0 || pixels.len() as u64 != u64::from(width / 4) * u64::from(height) {
        return Err(Error::InvalidArgument("image size does not match width and height".into()));
    }
    let (width, height) = (i32::try_from(width)?, i32::try_from(height)?);
    i32::try_from(traineddata.len())?;
    let mut job = Job { cancel, word: &mut on_word };
    unsafe {
        ffi_try!(mupdf_ocr_yadatas(
            context(),
            traineddata.as_ptr(),
            traineddata.len(),
            language.as_ptr(),
            page_seg_mode,
            pixels.as_mut_ptr(),
            width,
            height,
            Some(cancelled),
            Some(word),
            (&mut job as *mut Job).cast()
        ))
    }
}
