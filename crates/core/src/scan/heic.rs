use super::load::{pixels_ok, PhotoError};
use ::windows::core::{Error, Interface};
use ::windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapBufferAccessMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
    ExifOrientationMode,
};
use ::windows::Storage::Streams::{DataWriter, IRandomAccessStream, InMemoryRandomAccessStream};
use ::windows::Win32::System::Com::CoIncrementMTAUsage;
use ::windows::Win32::System::WinRT::IMemoryBufferByteAccess;
use image::RgbImage;
use std::sync::Once;

/// HEIF çözücüsü kurulu mu (hata kodlarını tahmin etmek yerine kurulu çözücülere bakılır).
pub fn heif_installed() -> bool {
    ensure_mta();
    let found = || -> ::windows::core::Result<bool> {
        let heif = BitmapDecoder::HeifDecoderId()?;
        let list = BitmapDecoder::GetDecoderInformationEnumerator()?;
        for info in &list {
            if info.CodecId()? == heif {
                return Ok(true);
            }
        }
        Ok(false)
    };
    found().unwrap_or(true) // sorgu kendisi düşerse "eksik" demeyiz
}

/// Hatanın oluştuğu adım: kapsayıcı açılırken mi, piksel çözülürken mi.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum HeicStep {
    Container,
    Pixel,
}

/// WINCODEC_ERR_COMPONENTNOTFOUND, WINCODEC_ERR_COMPONENTINITIALIZEFAILURE, MF_E_TOPO_CODEC_NOT_FOUND:
/// kapsayıcı açıldıktan sonra bunlar HEVC çözücüsünün bulunamadığını/başlatılamadığını gösterir.
const CODEC_MISSING: [u32; 3] = [0x8898_2F50, 0x8898_2F8B, 0xC00D_5212];

/// Saf sınıflandırma: HEIF çözücüsü yoksa kapsayıcı adımı `HeicMissing`; kapsayıcı açılıp piksel çözülemezken
/// codec-yok sınıfı HRESULT `HevcMissing`; gerisi `Unreadable`.
pub(super) fn classify_heic_error(step: HeicStep, hresult: i32, heif_installed: bool) -> PhotoError {
    match step {
        HeicStep::Container if !heif_installed => PhotoError::HeicMissing,
        // WIC bazen eksik HEVC codec'ini kapsayıcı açılırken (CreateAsync) bildirir.
        HeicStep::Container if hresult as u32 == 0xC00D_5212 => PhotoError::HevcMissing,
        HeicStep::Pixel if CODEC_MISSING.contains(&(hresult as u32)) => PhotoError::HevcMissing,
        _ => PhotoError::Unreadable,
    }
}

fn map_step(step: HeicStep, e: Error) -> PhotoError {
    // HEIF kurulu mu sorgusu yalnız kapsayıcı adımında gerekir.
    let installed = step == HeicStep::Pixel || heif_installed();
    classify_heic_error(step, e.code().0, installed)
}

fn map(e: Error) -> PhotoError {
    map_step(HeicStep::Container, e)
}

fn map_pixel(e: Error) -> PhotoError {
    map_step(HeicStep::Pixel, e)
}

fn ensure_mta() {
    static ONCE: Once = Once::new();
    // OCR modülündeki gibi: önbellekli fabrikalar için süreç MTA'sı açık kalır.
    ONCE.call_once(|| {
        let _ = unsafe { CoIncrementMTAUsage() };
    });
}

/// Dosya baytlarından (açık tutamaktan okunmuş) yönlü RGB; piksel sınırı çözmeden önce denetlenir.
pub fn decode(bytes: &[u8]) -> Result<RgbImage, PhotoError> {
    ensure_mta();
    let stream = InMemoryRandomAccessStream::new().map_err(map)?;
    let writer = DataWriter::CreateDataWriter(&stream.cast::<::windows::Storage::Streams::IOutputStream>().map_err(map)?)
        .map_err(map)?;
    writer.WriteBytes(bytes).map_err(map)?;
    writer.StoreAsync().map_err(map)?.join().map_err(map)?;
    writer.DetachStream().map_err(map)?;
    let stream: IRandomAccessStream = stream.cast().map_err(map)?;
    stream.Seek(0).map_err(map)?;

    let decoder = BitmapDecoder::CreateAsync(&stream).map_err(map)?.join().map_err(map)?;
    pixels_ok(decoder.PixelWidth().map_err(map)?, decoder.PixelHeight().map_err(map)?)?;
    let bitmap = decoder
        .GetSoftwareBitmapTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &BitmapTransform::new().map_err(map)?,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )
        .map_err(map_pixel)?
        .join()
        .map_err(map_pixel)?;
    let (w, h) = (bitmap.PixelWidth().map_err(map)? as usize, bitmap.PixelHeight().map_err(map)? as usize);
    if w == 0 || h == 0 {
        return Err(PhotoError::Unreadable);
    }
    let buffer = bitmap.LockBuffer(BitmapBufferAccessMode::Read).map_err(map)?;
    let plane = buffer.GetPlaneDescription(0).map_err(map)?;
    let (start, stride) = (
        usize::try_from(plane.StartIndex).map_err(|_| PhotoError::Unreadable)?,
        usize::try_from(plane.Stride).map_err(|_| PhotoError::Unreadable)?,
    );
    let reference = buffer.CreateReference().map_err(map)?;
    let access = reference.cast::<IMemoryBufferByteAccess>().map_err(map)?;
    let (mut data, mut capacity) = (std::ptr::null_mut(), 0);
    unsafe { access.GetBuffer(&mut data, &mut capacity) }.map_err(map)?;
    let needed = (h - 1).checked_mul(stride).and_then(|n| n.checked_add(start + w * 4));
    if data.is_null() || needed.is_none_or(|n| n > capacity as usize) {
        return Err(PhotoError::Unreadable);
    }
    // Kilit ve referans canlıyken bellek `capacity` bayt okunabilir; yukarıda sınır denetlendi.
    let src = unsafe { std::slice::from_raw_parts(data, capacity as usize) };
    let mut out = RgbImage::new(w as u32, h as u32);
    for (y, row) in out.rows_mut().enumerate() {
        for (x, px) in row.enumerate() {
            let s = &src[start + y * stride + x * 4..][..4];
            // Çarpılmış alfa: beyaz zemine bindirme = renk + (255 - alfa).
            let white = 255 - s[3];
            px.0 = [s[2].saturating_add(white), s[1].saturating_add(white), s[0].saturating_add(white)];
        }
    }
    drop(access);
    let _ = reference.Close();
    let _ = buffer.Close();
    Ok(out)
}
