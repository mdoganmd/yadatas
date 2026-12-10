use crate::image_tools::{image_exif_orientation, orient};
use image::RgbImage;
use mupdf::{Colorspace, Image, Pixmap};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Mutex;
use std::time::SystemTime;

pub const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
pub const MAX_PIXELS: u64 = 100_000_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FileStamp {
    pub len: u64,
    pub modified: SystemTime,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PhotoError {
    Unreadable,
    Unsupported,
    HeicMissing,
    HevcMissing,
    FileTooLarge,
    TooManyPixels,
}

pub struct Photo {
    /// Yönü uygulanmış, uzun kenarı en çok `work_edge` px.
    pub work: RgbImage,
    /// Yönü uygulanmış tam boyut.
    pub orig_w: u32,
    pub orig_h: u32,
    pub stamp: FileStamp,
}

impl Photo {
    /// Çalışma kopyası pikseli / tam boyut pikseli, eksen başına.
    pub fn scale(&self) -> (f32, f32) {
        (self.work.width() as f32 / self.orig_w as f32, self.work.height() as f32 / self.orig_h as f32)
    }
}

/// Aynı anda en çok bir tam boyutlu çözme (bellek bütçesi).
static FULL_DECODE: Mutex<()> = Mutex::new(());

enum Format {
    Jpeg,
    Png,
    Heic,
}

pub(super) fn pixels_ok(w: u32, h: u32) -> Result<(), PhotoError> {
    if w == 0 || h == 0 {
        return Err(PhotoError::Unreadable);
    }
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(PhotoError::TooManyPixels);
    }
    Ok(())
}

fn format_of(b: &[u8], path: &Path) -> Result<Format, PhotoError> {
    if b.starts_with(b"\xff\xd8") {
        return Ok(Format::Jpeg);
    }
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok(Format::Png);
    }
    if b.len() >= 12 && &b[4..8] == b"ftyp" {
        const HEIC: [&[u8; 4]; 9] = [b"heic", b"heix", b"hevc", b"heim", b"heis", b"hevm", b"hevs", b"mif1", b"msf1"];
        return if HEIC.iter().any(|brand| &b[8..12] == *brand) { Ok(Format::Heic) } else { Err(PhotoError::Unsupported) };
    }
    let other = b.starts_with(b"GIF8")
        || b.starts_with(b"BM")
        || b.starts_with(b"II*\0")
        || b.starts_with(b"MM\0*")
        || (b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP");
    // İmzası bilinmeyen dosya: görüntü uzantısı taşıyorsa bozuk (okunamadı), değilse desteklenmeyen tür.
    let image_ext = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["jpg", "jpeg", "png", "heic", "heif"].iter().any(|x| e.eq_ignore_ascii_case(x))
    });
    if other || !image_ext { Err(PhotoError::Unsupported) } else { Err(PhotoError::Unreadable) }
}

/// Açık tutamaktan damga + baytlar; boyut sınırı okumadan önce.
fn read_file(path: &Path) -> Result<(Vec<u8>, FileStamp), PhotoError> {
    let mut file = File::open(path).map_err(|_| PhotoError::Unreadable)?;
    let meta = file.metadata().map_err(|_| PhotoError::Unreadable)?;
    // Boru/aygıt gibi düz olmayan yollar okumada sonsuza kadar beklip tam çözme kilidini tutabilir.
    if !meta.is_file() {
        return Err(PhotoError::Unreadable);
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(PhotoError::FileTooLarge);
    }
    let stamp = FileStamp { len: meta.len(), modified: meta.modified().map_err(|_| PhotoError::Unreadable)? };
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    // Dosya metadata'dan sonra büyüse bile sınır aşılmaz.
    (&mut file).take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).map_err(|_| PhotoError::Unreadable)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(PhotoError::FileTooLarge);
    }
    if bytes.len() as u64 != meta.len() {
        return Err(PhotoError::Unreadable);
    }
    Ok((bytes, stamp))
}

/// Adım genişliğini gözeten dönüştürme: gri, RGB ve CMYK; alfa beyaz zemine bindirilir (MuPDF alfası çarpılmıştır).
pub(super) fn pixmap_to_rgb(p: &Pixmap) -> Option<RgbImage> {
    let (w, h, n, stride) = (p.width() as usize, p.height() as usize, p.n() as usize, p.stride() as usize);
    let alpha = p.alpha();
    let comps = n - usize::from(alpha);
    if !matches!(comps, 1 | 3 | 4) || w == 0 || h == 0 || stride < w * n {
        return None;
    }
    let src = p.samples();
    let mut out = RgbImage::new(w as u32, h as u32);
    for (y, row) in out.rows_mut().enumerate() {
        for (x, px) in row.enumerate() {
            let s = &src[y * stride + x * n..][..n];
            let rgb = match comps {
                1 => [s[0]; 3],
                3 => [s[0], s[1], s[2]],
                // image_tools::to_rgb ile aynı basit CMYK formülü.
                _ => {
                    let k = 255 - u32::from(s[3]);
                    [0, 1, 2].map(|i| ((255 - u32::from(s[i])) * k / 255) as u8)
                }
            };
            let white = if alpha { 255 - s[n - 1] } else { 0 };
            px.0 = rgb.map(|c| c.saturating_add(white));
        }
    }
    Some(out)
}

/// JPEG/PNG: başlıkta piksel denetimi, çözme, yön tek kez.
fn decode_mupdf(bytes: &[u8]) -> Result<RgbImage, PhotoError> {
    let image = Image::from_bytes(bytes).map_err(|_| PhotoError::Unreadable)?;
    pixels_ok(image.width(), image.height())?;
    let pixmap = image.to_pixmap().map_err(|_| PhotoError::Unreadable)?;
    let exif = image_exif_orientation(&image);
    let pixmap = if exif > 1 {
        let rotated = orient(&pixmap, exif).map_err(|_| PhotoError::Unreadable)?;
        drop(pixmap); // ham ve dönmüş kopya aynı anda bellekte kalmasın
        rotated
    } else {
        pixmap
    };
    pixmap_to_rgb(&pixmap).ok_or(PhotoError::Unreadable)
}

fn decode_full(bytes: &[u8], path: &Path) -> Result<RgbImage, PhotoError> {
    match format_of(bytes, path)? {
        Format::Jpeg | Format::Png => decode_mupdf(bytes),
        #[cfg(windows)]
        Format::Heic => super::heic::decode(bytes),
        #[cfg(not(windows))]
        Format::Heic => Err(PhotoError::HeicMissing),
    }
}

fn lock_full() -> std::sync::MutexGuard<'static, ()> {
    FULL_DECODE.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn load_photo(path: &Path, work_edge: u32) -> Result<Photo, PhotoError> {
    let _guard = lock_full();
    let (bytes, stamp) = read_file(path)?;
    let full = decode_full(&bytes, path)?;
    drop(bytes);
    let (orig_w, orig_h) = full.dimensions();
    let long = orig_w.max(orig_h);
    let work = if work_edge > 0 && long > work_edge {
        let scaled = |v: u32| (u64::from(v) * u64::from(work_edge) / u64::from(long)).max(1) as u32;
        image::imageops::resize(&full, scaled(orig_w), scaled(orig_h), image::imageops::FilterType::Triangle)
    } else {
        full
    };
    Ok(Photo { work, orig_w, orig_h, stamp })
}

/// Tam boyutlu, yönlü RGB üzerinde `f` çalıştırır; kilit `f` bitene kadar tutulur (aynı anda en çok bir tam boyutlu görüntü).
/// Damga değiştiyse ya da dosya yoksa `Unreadable`.
pub fn load_full_with<R>(path: &Path, expect: FileStamp, f: impl FnOnce(&RgbImage) -> R) -> Result<R, PhotoError> {
    let _guard = lock_full();
    let (bytes, stamp) = read_file(path)?;
    if stamp != expect {
        return Err(PhotoError::Unreadable);
    }
    let full = decode_full(&bytes, path)?;
    drop(bytes);
    Ok(f(&full))
}

/// Çalışma kopyasını JPEG (kalite 90) baytına çevirir; önbellek bunu tutar.
pub fn encode_work_jpeg(img: &RgbImage) -> Result<Vec<u8>, PhotoError> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err(PhotoError::Unreadable);
    }
    let mut pixmap =
        Pixmap::new_with_w_h(&Colorspace::device_rgb(), w as i32, h as i32, false).map_err(|_| PhotoError::Unreadable)?;
    let stride = pixmap.stride() as usize;
    let dst = pixmap.samples_mut();
    for (y, row) in img.as_raw().chunks_exact(w as usize * 3).enumerate() {
        dst[y * stride..][..row.len()].copy_from_slice(row);
    }
    let mut out = Vec::new();
    pixmap.write_jpeg(&mut out, 90).map_err(|_| PhotoError::Unreadable)?;
    Ok(out)
}

pub fn decode_work_jpeg(bytes: &[u8]) -> Result<RgbImage, PhotoError> {
    let pixmap = Image::from_bytes(bytes).and_then(|i| i.to_pixmap()).map_err(|_| PhotoError::Unreadable)?;
    pixmap_to_rgb(&pixmap).ok_or(PhotoError::Unreadable)
}
