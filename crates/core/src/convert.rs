use crate::image_tools::{image_exif_orientation, jpeg_passthrough_safe, orient_matrix, to_png, MAX_PIXELS};
use crate::names::{
    conversion_paths, is_invalid_name_char, is_reserved_device, unique_path_with_extension,
};
use crate::produce::{create_temp_file, io_err, TempFile};
use crate::{validate_password, CoreError, Document};
use mupdf::pdf::{PdfDocument, PdfWriteOptions};
use mupdf::{Buffer, Image, ImageFormat, Pixmap, Size};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use tiff::encoder::{colortype, Compression, DeflateLevel, Rational, TiffEncoder};
use tiff::tags::{ResolutionUnit, Tag};

const MAX_INPUT_BYTES: u64 = 500 * 1024 * 1024;
const MAX_JPEG_MARKERS: usize = 4096;
const MAX_JPEG_MARKER_SCAN_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageKind {
    Jpeg,
    Png,
    Gif,
    Bmp,
    Tiff,
}

impl ImageKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Jpeg => "jpeg",
            Self::Png => "png",
            Self::Gif => "gif",
            Self::Bmp => "bmp",
            Self::Tiff => "tiff",
        }
    }
}

#[derive(Debug)]
pub struct ImageInfo {
    pub kind: ImageKind,
    pub width: u32,
    pub height: Option<u32>,
    pub frames: usize,
    pub bytes: u64,
}

#[derive(Debug)]
pub struct ImageProbeError {
    pub code: CoreError,
    pub format: Option<&'static str>,
}

impl ImageProbeError {
    fn unsupported(format: &'static str) -> Self {
        Self { code: CoreError::ImageUnsupported, format: Some(format) }
    }
}

impl From<CoreError> for ImageProbeError {
    fn from(code: CoreError) -> Self {
        Self { code, format: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageSize {
    A4,
    Letter,
    Native,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat3a {
    Png,
    Jpeg,
    Tiff { single_file: bool },
}

impl ImageFormat3a {
    fn extension(self) -> &'static str {
        match self {
            Self::Png => ".png",
            Self::Jpeg => ".jpg",
            Self::Tiff { .. } => ".tif",
        }
    }
}

pub struct PdfInput {
    pub path: PathBuf,
    pub password: Option<String>,
    pub pages: Vec<u32>,
}

#[derive(Debug, PartialEq)]
pub enum InputOutcome {
    Done { files: usize },
    Failed { error: CoreError, page: Option<u32> },
    Skipped,
}

#[derive(Debug, PartialEq)]
pub struct InputProgress {
    pub file: usize,
    pub done: usize,
    pub total: usize,
    pub outcome: Option<InputOutcome>,
}

impl InputProgress {
    fn step(file: usize, done: usize, total: usize) -> Self {
        Self {
            file,
            done,
            total,
            outcome: None,
        }
    }

    fn finish(
        file: usize,
        total: usize,
        result: &ConvertResult,
        cancel: &AtomicBool,
        emit: &mut dyn FnMut(Self),
    ) {
        if result.cancelled || cancel.load(Relaxed) {
            return;
        }
        let outcome = if let Some((_, page, error)) = result.failed.first() {
            InputOutcome::Failed {
                error: error.clone(),
                page: *page,
            }
        } else if result.skipped.is_empty() {
            InputOutcome::Done {
                files: result.files.len(),
            }
        } else {
            InputOutcome::Skipped
        };
        emit(Self {
            file,
            done: total,
            total,
            outcome: Some(outcome),
        });
    }
}

#[derive(Debug, Default)]
pub struct ConvertResult {
    pub files: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, Option<u32>, CoreError)>,
    pub skipped: Vec<PathBuf>,
    pub cancelled: bool,
}

impl ConvertResult {
    fn failure(&mut self, path: &Path, page: Option<u32>, error: CoreError) {
        match error {
            CoreError::ImageUnsupported => self.skipped.push(path.to_owned()),
            CoreError::Cancelled => self.cancelled = true,
            _ => self.failed.push((path.to_owned(), page, error)),
        }
    }

    fn append(&mut self, other: Self) {
        self.files.extend(other.files);
        self.failed.extend(other.failed);
        self.skipped.extend(other.skipped);
        self.cancelled |= other.cancelled;
    }
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), CoreError> {
    if cancel.load(Relaxed) {
        Err(CoreError::Cancelled)
    } else {
        Ok(())
    }
}

pub(crate) fn safe_stem(stem: &str) -> Result<String, CoreError> {
    let cleaned: String = stem.chars().filter(|&c| !is_invalid_name_char(c)).collect();
    let mut cleaned = cleaned.trim().trim_end_matches(['.', ' ']);
    while is_reserved_device(&cleaned.replace(['¹', '²', '³'], "1")) {
        cleaned = cleaned
            .split_once('.')
            .map_or("", |(_, rest)| rest)
            .trim_start_matches(['.', ' ']);
    }
    if cleaned.is_empty() {
        return Err(CoreError::InvalidName);
    }
    Ok(cleaned.to_owned())
}

pub(crate) fn path_stem(path: &Path) -> Result<String, CoreError> {
    safe_stem(
        &path
            .file_stem()
            .ok_or(CoreError::InvalidName)?
            .to_string_lossy(),
    )
}

fn conversion_io(error: &io::Error) -> CoreError {
    if error
        .get_ref()
        .and_then(|cause| cause.downcast_ref::<CoreError>())
        == Some(&CoreError::Cancelled)
    {
        CoreError::Cancelled
    } else {
        io_err(error)
    }
}

fn mu_io(error: mupdf::Error, message: &'static str) -> CoreError {
    match error {
        mupdf::Error::Io(e) => conversion_io(&e),
        _ => CoreError::Internal(message.into()),
    }
}

fn tiff_io(error: tiff::TiffError) -> CoreError {
    match error {
        tiff::TiffError::IoError(e) => conversion_io(&e),
        tiff::TiffError::IntSizeError => CoreError::FileTooLarge,
        _ => CoreError::Internal("TIFF write failed".into()),
    }
}

/// Yol çözümlemeden sonra, taşımadan hemen önceki son iptal denetimi (`Interrupted` = iptal).
fn cancel_before_move(cancel: Option<&AtomicBool>) -> io::Result<()> {
    if cancel.is_some_and(|flag| flag.load(Relaxed)) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn rename_new(source: &Path, target: &Path, cancel: Option<&AtomicBool>) -> io::Result<bool> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileW(existing: *const u16, new: *const u16) -> i32;
    }

    // Mutlak uzun yol biçimi, Win32'nin adları yeniden yorumlamasını engeller.
    let wide = |path: &Path| -> io::Result<Vec<u16>> {
        let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new(".")).canonicalize()?;
        Ok(dir.join(path.file_name().expect("conversion file name"))
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect())
    };
    let source = wide(source)?;
    let target = wide(target)?;
    cancel_before_move(cancel)?;
    // MoveFileW var olan hedefi değiştirmez ve iki dizge çağrı boyunca geçerlidir.
    if unsafe { MoveFileW(source.as_ptr(), target.as_ptr()) } != 0 {
        Ok(true)
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(windows))]
pub(crate) fn rename_new(source: &Path, target: &Path, cancel: Option<&AtomicBool>) -> io::Result<bool> {
    cancel_before_move(cancel)?;
    // std::fs::rename Unix'te hedefi ezer. TempFile geçici bağı kaldırır.
    fs::hard_link(source, target).map(|()| false)
}

pub(crate) fn publish(
    mut tmp: TempFile,
    mut target: PathBuf,
    dir: &Path,
    stem: &str,
    ending: &str,
    ext: &str,
    cancel: &AtomicBool,
) -> Result<PathBuf, CoreError> {
    loop {
        check_cancel(cancel)?;
        match rename_new(&tmp.path, &target, Some(cancel)) {
            Ok(moved) => {
                if moved {
                    tmp.disarm();
                }
                return Ok(target);
            }
            Err(e)
                if e.kind() == io::ErrorKind::AlreadyExists
                    || (e.kind() == io::ErrorKind::PermissionDenied
                        && target.symlink_metadata().is_ok()) =>
            {
                target = unique_path_with_extension(dir, stem, ending, ext);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(CoreError::Cancelled),
            Err(e) => return Err(io_err(&e)),
        }
    }
}

/// Office çıktısı için `dir` içinde boş, kısa bir geçici dosya (`.yd-<16 hex>.pdf`); kısa ad Excel'in yol sınırı içindir.
pub fn office_temp_path(dir: &Path) -> Result<PathBuf, CoreError> {
    use std::hash::{BuildHasher, Hasher};
    for _ in 0..32 {
        let id = std::collections::hash_map::RandomState::new().build_hasher().finish();
        let path = dir.join(format!(".yd-{id:016x}.pdf"));
        match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_err(&e)),
        }
    }
    Err(CoreError::Internal("could not create temp file".into()))
}

/// Geçici dosyayı `dir/stem<ext>` olarak yayımlar; üzerine yazmaz, çakışmada " (2)" ekler. Hata olursa geçici dosya silinir.
pub fn publish_new(tmp: &Path, dir: &Path, stem: &str, ext: &str, cancel: &AtomicBool) -> Result<PathBuf, CoreError> {
    let target = unique_path_with_extension(dir, stem, "", ext);
    publish(TempFile { path: tmp.to_path_buf(), armed: true }, target, dir, stem, "", ext, cancel)
}

/// Dönüştürme çıktılarının ad kökü (Office çalıştırıcısı da aynı kuralı kullanır).
pub fn conversion_stem(src: &Path) -> String {
    path_stem(src).unwrap_or_else(|_| "belge".into())
}

fn subfolder(dir: &Path, stem: &str) -> Result<PathBuf, CoreError> {
    for path in conversion_paths(dir, stem, "", "") {
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_err(&e)),
        }
    }
    unreachable!()
}

struct ConversionWriter<'a> {
    file: BufWriter<File>,
    cancel: &'a AtomicBool,
}

impl ConversionWriter<'_> {
    fn ready(&self) -> io::Result<()> {
        check_cancel(self.cancel).map_err(io::Error::other)
    }
}

impl Write for ConversionWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.ready()?;
        self.file.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.ready()?;
        self.file.flush()
    }
}

impl Seek for ConversionWriter<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.ready()?;
        self.file.seek(pos)
    }
}

fn with_temp<T>(
    dir: &Path,
    cancel: &AtomicBool,
    write: impl FnOnce(&mut ConversionWriter<'_>) -> Result<T, CoreError>,
) -> Result<(TempFile, T), CoreError> {
    check_cancel(cancel)?;
    let (tmp, file) = create_temp_file(&dir.join("convert.tmp"))?;
    let mut out = ConversionWriter {
        file: BufWriter::new(file),
        cancel,
    };
    let result = write(&mut out);
    check_cancel(cancel)?;
    let value = result?;
    out.flush().map_err(|e| conversion_io(&e))?;
    out.file.get_ref().sync_all().map_err(|e| io_err(&e))?;
    Ok((tmp, value))
}

fn image_path_error(path: &Path, error: CoreError) -> CoreError {
    if path.is_dir() {
        CoreError::ImageInvalid
    } else {
        error
    }
}

fn image_read_error(error: io::Error) -> CoreError {
    match error.kind() {
        io::ErrorKind::UnexpectedEof | io::ErrorKind::IsADirectory => CoreError::ImageInvalid,
        _ => io_err(&error),
    }
}

pub(crate) fn open_image_header(path: &Path) -> Result<(File, Vec<u8>, ImageKind, u64), ImageProbeError> {
    let mut file = File::open(path).map_err(|e| image_path_error(path, io_err(&e)))?;
    let metadata = file.metadata().map_err(|e| io_err(&e))?;
    if metadata.is_dir() {
        return Err(CoreError::ImageInvalid.into());
    }
    let len = metadata.len();
    let header_len = len.min(64) as usize;
    let mut bytes = vec![0; header_len];
    file.read_exact(&mut bytes).map_err(image_read_error)?;
    let kind = if bytes.starts_with(b"II\x2a\0") || bytes.starts_with(b"MM\0\x2a") {
        ImageKind::Tiff
    } else if bytes.starts_with(b"\xff\xd8") {
        ImageKind::Jpeg
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        ImageKind::Png
    } else if is_gif(&bytes) {
        ImageKind::Gif
    } else if bytes.starts_with(b"BM") || bytes.starts_with(b"BA") {
        ImageKind::Bmp
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Err(ImageProbeError::unsupported("WebP"));
    } else {
        return Err(CoreError::ImageUnsupported.into());
    };
    if len > MAX_INPUT_BYTES {
        return Err(CoreError::FileTooLarge.into());
    }
    Ok((file, bytes, kind, len))
}

fn read_image_bytes(mut file: File, mut bytes: Vec<u8>, len: u64) -> Result<Vec<u8>, CoreError> {
    // Dosya okuma sırasında büyüse bile ölçülen boyuttan fazlasını ayırma.
    let header_len = bytes.len();
    bytes.resize(len as usize, 0);
    file.read_exact(&mut bytes[header_len..])
        .map_err(image_read_error)?;
    Ok(bytes)
}

pub(crate) fn read_image_input(path: &Path) -> Result<(Vec<u8>, bool, usize), CoreError> {
    let (file, header, kind, len) = open_image_header(path).map_err(|error| error.code)?;
    let bytes = read_image_bytes(file, header, len)?;
    let tiff = kind == ImageKind::Tiff;
    let count = if tiff {
        Image::tiff_subimage_count(&bytes).map_err(|_| CoreError::ImageInvalid)?
    } else {
        1
    };
    if count == 0 {
        return Err(CoreError::ImageInvalid);
    }
    Ok((bytes, tiff, count))
}

fn jpeg_dimensions(file: File, len: u64) -> Result<(u32, u32), ImageProbeError> {
    let mut file = BufReader::new(file);
    let invalid = || CoreError::ImageInvalid.into();
    let mut position = 2;
    let mut scan_remaining = MAX_JPEG_MARKER_SCAN_BYTES;
    file.seek(SeekFrom::Start(position))
        .map_err(image_read_error)?;
    for _ in 0..MAX_JPEG_MARKERS {
        // Dolgu ve araya karışmış baytları libjpeg gibi atla; yeniden eşleme de sınırlı olsun.
        let mut prefix = false;
        let marker = loop {
            if position >= len || scan_remaining == 0 {
                return Err(invalid());
            }
            let mut byte = [0];
            file.read_exact(&mut byte).map_err(image_read_error)?;
            position += 1;
            scan_remaining -= 1;
            match byte[0] {
                0xff => prefix = true,
                0 => prefix = false,
                marker if prefix => break marker,
                _ => {}
            }
        };
        if matches!(marker, 0xd8..=0xda) {
            return Err(invalid());
        }
        if matches!(marker, 0x01 | 0xd0..=0xd7) {
            continue;
        }
        if marker == 0xf7 {
            return Err(ImageProbeError::unsupported("JPEG-LS"));
        }
        if position + 2 > len {
            return Err(invalid());
        }
        let mut size = [0; 2];
        file.read_exact(&mut size).map_err(image_read_error)?;
        let size = u64::from(u16::from_be_bytes(size));
        let end = position + size;
        if size < 2 || end > len {
            return Err(invalid());
        }
        if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            if size < 8 {
                return Err(invalid());
            }
            let mut frame = [0; 5];
            file.read_exact(&mut frame).map_err(image_read_error)?;
            return Ok((
                u16::from_be_bytes([frame[3], frame[4]]).into(),
                u16::from_be_bytes([frame[1], frame[2]]).into(),
            ));
        }
        file.seek_relative((size - 2) as i64)
            .map_err(image_read_error)?;
        position = end;
    }
    Err(invalid())
}

fn bmp_dimensions(header: &[u8]) -> Option<(u32, u32)> {
    let bitmap = if header.starts_with(b"BA") {
        header.get(14..)?
    } else {
        header
    };
    if !bitmap.starts_with(b"BM") {
        return None;
    }
    let dib = bitmap.get(14..)?;
    match u32::from_le_bytes(dib.get(..4)?.try_into().ok()?) {
        12 => Some((
            u16::from_le_bytes(dib.get(4..6)?.try_into().ok()?).into(),
            u16::from_le_bytes(dib.get(6..8)?.try_into().ok()?).into(),
        )),
        16..=124 => {
            let width = i32::from_le_bytes(dib.get(4..8)?.try_into().ok()?);
            let height = i32::from_le_bytes(dib.get(8..12)?.try_into().ok()?);
            Some((u32::try_from(width).ok()?, height.unsigned_abs()))
        }
        _ => None,
    }
}

pub fn probe_image(path: &Path) -> Result<ImageInfo, ImageProbeError> {
    let (file, header, kind, bytes) = open_image_header(path)?;
    let invalid = CoreError::ImageInvalid;
    let (width, height, frames) = match kind {
        ImageKind::Jpeg => {
            let (width, height) = jpeg_dimensions(file, bytes)?;
            (width, height, 1)
        }
        ImageKind::Png => match header.get(8..24) {
            Some([0, 0, 0, 13, b'I', b'H', b'D', b'R', w0, w1, w2, w3, h0, h1, h2, h3]) => (
                u32::from_be_bytes([*w0, *w1, *w2, *w3]),
                u32::from_be_bytes([*h0, *h1, *h2, *h3]),
                1,
            ),
            _ => return Err(invalid.into()),
        },
        ImageKind::Gif => match header.get(6..10) {
            Some([w0, w1, h0, h1]) => (
                u16::from_le_bytes([*w0, *w1]).into(),
                u16::from_le_bytes([*h0, *h1]).into(),
                1,
            ),
            _ => return Err(invalid.into()),
        },
        ImageKind::Bmp => {
            let (width, height) = bmp_dimensions(&header).ok_or(CoreError::ImageInvalid)?;
            (width, height, 1)
        }
        ImageKind::Tiff => {
            let data = read_image_bytes(file, header, bytes)?;
            let frames = Image::tiff_subimage_count(&data).map_err(|_| CoreError::ImageInvalid)?;
            let (width, height) =
                Image::tiff_subimage_size(&data, 0).map_err(|_| CoreError::ImageInvalid)?;
            (width, height, frames)
        }
    };
    if width == 0 || (height == 0 && kind != ImageKind::Jpeg) || frames == 0 {
        return Err(invalid.into());
    }
    Ok(ImageInfo {
        kind,
        width,
        height: (height != 0).then_some(height),
        frames,
        bytes,
    })
}

fn is_gif(bytes: &[u8]) -> bool {
    bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")
}

fn after_gif_blocks(mut bytes: &[u8]) -> Result<&[u8], CoreError> {
    loop {
        match bytes.split_first() {
            Some((&0, rest)) => return Ok(rest),
            Some((&len, rest)) => {
                bytes = rest
                    .get(usize::from(len)..)
                    .ok_or(CoreError::ImageInvalid)?
            }
            None => return Err(CoreError::ImageInvalid),
        }
    }
}

fn keep_first_gif_frame(bytes: &mut Vec<u8>) -> Result<(), CoreError> {
    if !is_gif(bytes) {
        return Ok(());
    }
    let header = bytes.get(..13).ok_or(CoreError::ImageInvalid)?;
    let dimension = |b: &[u8], i| u32::from(u16::from_le_bytes([b[i], b[i + 1]]));
    let palette_len = |packed: u8| {
        if packed & 0x80 != 0 {
            3 << ((packed & 7) + 1)
        } else {
            0
        }
    };
    check_image_pixels(dimension(header, 6), dimension(header, 8), 0)?;
    let mut tail = bytes
        .get(13 + palette_len(header[10])..)
        .ok_or(CoreError::ImageInvalid)?;
    while let [0x21, _, blocks @ ..] = tail {
        tail = after_gif_blocks(blocks)?;
    }
    let descriptor = tail
        .get(..10)
        .filter(|header| header[0] == 0x2c)
        .ok_or(CoreError::ImageInvalid)?;
    check_image_pixels(dimension(descriptor, 5), dimension(descriptor, 7), 0)?;
    let blocks = tail
        .get(11 + palette_len(descriptor[9])..)
        .ok_or(CoreError::ImageInvalid)?;
    let rest = after_gif_blocks(blocks)?;
    let len = bytes.len() - rest.len();
    // MuPDF bütün kareleri aynı tuvale çizer; ilk görsel bloğundan sonra bitir.
    bytes.truncate(len);
    bytes.push(0x3b);
    Ok(())
}

fn check_image_pixels(w: u32, h: u32, page: u32) -> Result<(), CoreError> {
    if w == 0 || h == 0 {
        Err(CoreError::ImageInvalid)
    } else if u64::from(w) * u64::from(h) > MAX_PIXELS {
        Err(CoreError::PageTooLarge { page })
    } else {
        Ok(())
    }
}

fn read_page_image(bytes: &[u8], tiff: bool, index: u32) -> Result<(Image, Option<Image>), CoreError> {
    let invalid = |_| CoreError::ImageInvalid;
    if tiff {
        let (w, h) = Image::tiff_subimage_size(bytes, index as usize).map_err(invalid)?;
        check_image_pixels(w, h, index)?;
        Image::from_tiff_subimage(bytes, index as usize).map(|image| (image, None)).map_err(invalid)
    } else {
        let image = Image::from_bytes(bytes).map_err(invalid)?;
        check_image_pixels(image.width(), image.height(), index)?;
        let fallback = if bytes.starts_with(b"\xff\xd8\xff") && !jpeg_passthrough_safe(bytes) {
            Some(Image::from_bytes(&to_png(bytes)?).map_err(invalid)?)
        } else {
            None
        };
        Ok((image, fallback))
    }
}

fn image_page(doc: &mut PdfDocument, image: &Image, fallback: Option<&Image>, size: PageSize) -> Result<(), mupdf::Error> {
    let orientation = image_exif_orientation(image);
    let (w, h) = (image.width() as f32, image.height() as f32);
    let (dx, dy) = image.resolution();
    let dpi = |dpi| if dpi > 0 { dpi as f32 } else { 96. };
    let (natural_w, natural_h) = (w * 72. / dpi(dx), h * 72. / dpi(dy));
    let oriented = |a, b| if orientation >= 5 { (b, a) } else { (a, b) };
    let (oriented_w, oriented_h) = oriented(w, h);
    let (size, image_w, image_h, x, y) = match size {
        PageSize::Native => {
            const MAX_SIDE: f32 = 14_400.;
            let scale = (MAX_SIDE / natural_w.max(natural_h)).min(1.);
            let (image_w, image_h) = (
                (natural_w * scale).min(MAX_SIDE),
                (natural_h * scale).min(MAX_SIDE),
            );
            let (width, height) = oriented(image_w, image_h);
            (Size::new(width, height), image_w, image_h, 0., 0.)
        }
        PageSize::A4 | PageSize::Letter => {
            let mut paper = if size == PageSize::A4 {
                Size::A4
            } else {
                Size::LETTER
            };
            if oriented_w > oriented_h {
                std::mem::swap(&mut paper.width, &mut paper.height);
            }
            const MARGIN: f32 = 12. * 72. / 25.4;
            let scale = ((paper.width - 2. * MARGIN) / oriented_w)
                .min((paper.height - 2. * MARGIN) / oriented_h);
            (
                paper,
                w * scale,
                h * scale,
                (paper.width - oriented_w * scale) / 2.,
                (paper.height - oriented_h * scale) / 2.,
            )
        }
    };
    // PNG'ye geçen görsel zaten dik; sayfa boyutunu yine özgün DPI belirler.
    let (image_w, image_h, orientation) = if fallback.is_some() {
        let (width, height) = oriented(image_w, image_h);
        (width, height, 1)
    } else {
        (image_w, image_h, orientation)
    };
    let [a, b, c, d, e, f] = orient_matrix(orientation, image_w, image_h);
    let contents = Buffer::try_from(format!("q\n1 0 0 1 {x} {y} cm\n{a} {b} {c} {d} {e} {f} cm\n{image_w} 0 0 {image_h} 0 0 cm\n/Im Do\nQ\n"))?;
    let reference = doc.add_image(fallback.unwrap_or(image))?;
    let stream = doc.add_stream(&contents, None, false)?;
    let mut xobjects = doc.new_dict()?;
    xobjects.dict_put("Im", reference)?;
    let mut resources = doc.new_dict()?;
    resources.dict_put("XObject", xobjects)?;
    let index = doc.page_count()?;
    doc.new_page(size)?;
    let update = (|| {
        let mut page = doc.find_page(index)?;
        page.dict_put("Resources", resources)?;
        page.dict_put("Contents", stream)
    })();
    if update.is_err() {
        doc.delete_page(index)?;
    }
    update
}

/// Tek PDF, bütün girdiler işlendikten sonra yazılır.
pub fn images_to_pdf(
    inputs: &[PathBuf],
    size: PageSize,
    out: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(InputProgress),
) -> Result<ConvertResult, CoreError> {
    let mut result = ConvertResult::default();
    if cancel.load(Relaxed) {
        result.cancelled = true;
        return Ok(result);
    }
    let dir = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let stem = path_stem(out)?;
    let mut doc = PdfDocument::new();
    let mut written = 0;
    let mut completed = Vec::new();
    for (file, input) in inputs.iter().enumerate() {
        if cancel.load(Relaxed) {
            break;
        }
        progress(InputProgress::step(file, 0, 1));
        let mut input_result = ConvertResult::default();
        let mut total = 1;
        match read_image_input(input) {
            Ok((mut bytes, tiff, count)) => {
                total = count;
                if let Err(e) = keep_first_gif_frame(&mut bytes) {
                    input_result.failure(input, Some(0), e);
                } else {
                    for index in 0..count as u32 {
                        if cancel.load(Relaxed) {
                            break;
                        }
                        let page = read_page_image(&bytes, tiff, index).and_then(|(image, fallback)| {
                            image_page(&mut doc, &image, fallback.as_ref(), size).map_err(|_| CoreError::ImageInvalid)
                        });
                        match page {
                            Ok(()) => written += 1,
                            Err(e) => input_result.failure(input, Some(index), e),
                        }
                        progress(InputProgress::step(file, index as usize + 1, count));
                    }
                }
            }
            Err(e) => input_result.failure(input, None, e),
        }
        InputProgress::finish(file, total, &input_result, cancel, &mut |event| {
            if matches!(event.outcome, Some(InputOutcome::Done { .. })) {
                completed.push(event);
            } else {
                progress(event);
            }
        });
        result.append(input_result);
    }
    result.cancelled = cancel.load(Relaxed);
    if written > 0 && !result.cancelled {
        let target = unique_path_with_extension(dir, &stem, "", ".pdf");
        let saved = with_temp(dir, cancel, |file| {
            let mut options = PdfWriteOptions::default();
            options.set_compress(true).set_garbage_level(1);
            doc.write_to_with_options(file, options)
                .map_err(|e| mu_io(e, "PDF write failed"))
        })
        .and_then(|(tmp, _)| publish(tmp, target, dir, &stem, "", ".pdf", cancel));
        match saved {
            Ok(path) => {
                result.files.push(path);
                for event in completed {
                    if cancel.load(Relaxed) {
                        break;
                    }
                    progress(event);
                }
            }
            Err(e) => result.failure(out, None, e),
        }
    }
    Ok(result)
}

pub fn image_pdf_target(dir: &Path, stem: &str) -> Result<PathBuf, CoreError> {
    Ok(conversion_paths(dir, &safe_stem(stem)?, "", ".pdf")
        .next()
        .unwrap())
}

pub fn images_to_pdfs(
    inputs: &[PathBuf],
    size: PageSize,
    dir: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(InputProgress),
) -> ConvertResult {
    let mut result = ConvertResult::default();
    for (index, input) in inputs.iter().enumerate() {
        if cancel.load(Relaxed) {
            break;
        }
        let mut total = 1;
        let converted = path_stem(input)
            .map_err(|e| image_path_error(input, e))
            .and_then(|stem| image_pdf_target(dir, &stem))
            .and_then(|out| {
                images_to_pdf(
                    std::slice::from_ref(input),
                    size,
                    &out,
                    cancel,
                    &mut |event| {
                        if event.outcome.is_none() {
                            total = event.total;
                            progress(InputProgress {
                                file: index,
                                ..event
                            });
                        }
                    },
                )
            });
        let converted = match converted {
            Ok(mut converted) => {
                for (path, page, _) in &mut converted.failed {
                    if page.is_none() {
                        *path = input.clone();
                    }
                }
                converted
            }
            Err(e) => {
                let mut converted = ConvertResult::default();
                converted.failure(input, None, e);
                converted
            }
        };
        InputProgress::finish(index, total, &converted, cancel, progress);
        result.append(converted);
    }
    result.cancelled |= cancel.load(Relaxed);
    result
}

fn write_tiff_page<W: Write + Seek>(
    encoder: &mut TiffEncoder<W>,
    pix: &Pixmap,
    dpi: u16,
) -> Result<(), CoreError> {
    let mut image = encoder
        .new_image::<colortype::RGB8>(pix.width(), pix.height())
        .map_err(tiff_io)?;
    let resolution = Rational {
        n: u32::from(dpi),
        d: 1,
    };
    let tags = image.encoder();
    tags.write_tag(Tag::ResolutionUnit, ResolutionUnit::Inch.to_u16())
        .map_err(tiff_io)?;
    tags.write_tag(Tag::XResolution, resolution.clone())
        .map_err(tiff_io)?;
    tags.write_tag(Tag::YResolution, resolution)
        .map_err(tiff_io)?;
    #[cfg(test)]
    if tests::FAIL_TIFF_OFFSET.with(|flag| flag.replace(false)) {
        return Err(tiff_io(tiff::TiffError::IntSizeError));
    }
    image.write_data(pix.samples()).map_err(tiff_io)
}

fn tiff_encoder<W: Write + Seek>(file: W) -> Result<TiffEncoder<W>, CoreError> {
    Ok(TiffEncoder::new(file)
        .map_err(tiff_io)?
        .with_compression(Compression::Deflate(DeflateLevel::Balanced)))
}

fn write_page(
    pix: &Pixmap,
    dpi: u16,
    format: ImageFormat3a,
    file: &mut ConversionWriter<'_>,
) -> Result<(), CoreError> {
    let encode_err = |e| mu_io(e, "image write failed");
    match format {
        ImageFormat3a::Png => pix
            .write_to(file, ImageFormat::PNG)
            .map(|_| ())
            .map_err(encode_err),
        ImageFormat3a::Jpeg => pix.write_jpeg(file, 90).map_err(encode_err),
        ImageFormat3a::Tiff { .. } => write_tiff_page(&mut tiff_encoder(file)?, pix, dpi),
    }
}

pub fn validate_dpi(dpi: u16) -> Result<(), CoreError> {
    if (72..=600).contains(&dpi) {
        Ok(())
    } else {
        Err(CoreError::InvalidDpi)
    }
}

/// Sayfa dizinleri sıfır tabanlıdır; boş liste tüm sayfaları seçer.
#[allow(clippy::too_many_arguments)]
pub fn pdf_to_images(
    input: &Path,
    password: Option<&str>,
    pages: &[u32],
    dpi: u16,
    format: ImageFormat3a,
    out_dir: &Path,
    stem: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<ConvertResult, CoreError> {
    pdf_to_images_named(input, password, pages, dpi, format, out_dir, stem, false, cancel, progress)
}

#[allow(clippy::too_many_arguments)]
fn pdf_to_images_named(
    input: &Path,
    password: Option<&str>,
    pages: &[u32],
    dpi: u16,
    format: ImageFormat3a,
    out_dir: &Path,
    stem: &str,
    english_names: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<ConvertResult, CoreError> {
    validate_dpi(dpi)?;
    let mut result = ConvertResult::default();
    if cancel.load(Relaxed) {
        result.cancelled = true;
        return Ok(result);
    }
    if let Some(password) = password {
        validate_password(password)?;
    }
    let doc = Document::open(input, password)?;
    if !doc.inner.is_pdf() || doc.page_count() == 0 {
        return Err(CoreError::Corrupt);
    }
    let stem = safe_stem(stem)?;
    let all;
    let pages = if pages.is_empty() {
        all = (0..doc.page_count()).collect::<Vec<_>>();
        &all
    } else {
        pages
    };
    let ext = format.extension();
    if format == (ImageFormat3a::Tiff { single_file: true }) {
        let target = unique_path_with_extension(out_dir, &stem, "", ext);
        let mut failed_page = None;
        let converted = with_temp(out_dir, cancel, |file| {
            let mut encoder = tiff_encoder(file)?;
            for (done, &page) in pages.iter().enumerate() {
                check_cancel(cancel)?;
                let written = doc
                    .conversion_pixmap(page, dpi)
                    .and_then(|pix| write_tiff_page(&mut encoder, &pix, dpi));
                if let Err(e) = written {
                    check_cancel(cancel)?;
                    failed_page = (e != CoreError::FileTooLarge).then_some(page);
                    return Err(e);
                }
                progress(done + 1, pages.len());
            }
            Ok(())
        });
        match converted.and_then(|(tmp, ())| publish(tmp, target, out_dir, &stem, "", ext, cancel))
        {
            Ok(path) => result.files.push(path),
            Err(e) => result.failure(input, failed_page, e),
        }
    } else {
        let width = doc.page_count().to_string().len().max(2);
        let label = if english_names { "page" } else { "sayfa" };
        for (done, &page) in pages.iter().enumerate() {
            if cancel.load(Relaxed) {
                break;
            }
            let ending = format!("-{label}-{:0width$}", u64::from(page) + 1);
            let target = unique_path_with_extension(out_dir, &stem, &ending, ext);
            let converted = with_temp(out_dir, cancel, |file| {
                let pix = doc.conversion_pixmap(page, dpi)?;
                write_page(&pix, dpi, format, file)
            });
            progress(done + 1, pages.len());
            match converted
                .and_then(|(tmp, ())| publish(tmp, target, out_dir, &stem, &ending, ext, cancel))
            {
                Ok(path) => result.files.push(path),
                Err(e) => result.failure(input, Some(page), e),
            }
        }
    }
    result.cancelled |= cancel.load(Relaxed);
    Ok(result)
}

pub fn pdfs_to_images(
    inputs: &[PdfInput],
    dpi: u16,
    format: ImageFormat3a,
    dir: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(InputProgress),
) -> ConvertResult {
    pdfs_to_images_named(inputs, dpi, format, dir, false, cancel, progress)
}

pub fn pdfs_to_images_named(
    inputs: &[PdfInput],
    dpi: u16,
    format: ImageFormat3a,
    dir: &Path,
    english_names: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(InputProgress),
) -> ConvertResult {
    let is_pdf = |input: &PdfInput| {
        input
            .path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
    };
    let multiple_pdfs = inputs.iter().filter(|input| is_pdf(input)).take(2).count() > 1;
    let mut result = ConvertResult::default();
    for (file, input) in inputs.iter().enumerate() {
        if cancel.load(Relaxed) {
            break;
        }
        let mut input_result = ConvertResult::default();
        if !is_pdf(input) {
            input_result.skipped.push(input.path.clone());
            InputProgress::finish(file, 1, &input_result, cancel, progress);
            result.append(input_result);
            continue;
        }
        progress(InputProgress::step(file, 0, 1));
        let mut page_total = 1;
        let converted = (|| {
            let stem = path_stem(&input.path)?;
            let folder = if multiple_pdfs {
                subfolder(dir, &stem)?
            } else {
                dir.to_owned()
            };
            let converted = pdf_to_images_named(
                &input.path,
                input.password.as_deref(),
                &input.pages,
                dpi,
                format,
                &folder,
                &stem,
                english_names,
                cancel,
                &mut |done, total| {
                    page_total = total;
                    progress(InputProgress::step(file, done, total));
                },
            );
            if multiple_pdfs
                && converted
                    .as_ref()
                    .map_or(true, |value| value.files.is_empty())
            {
                let _ = fs::remove_dir(folder);
            }
            converted
        })();
        match converted {
            Ok(converted) => input_result = converted,
            Err(e) => input_result.failure(&input.path, None, e),
        }
        InputProgress::finish(file, page_total, &input_result, cancel, progress);
        result.append(input_result);
    }
    result.cancelled |= cancel.load(Relaxed);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converter_normalizes_truncated_jpeg_with_same_page_size() {
        let mut pixmap = Pixmap::new_with_w_h(&mupdf::Colorspace::device_rgb(), 8, 4, false).unwrap();
        pixmap.clear_with(128).unwrap();
        pixmap.set_resolution(150, 150);
        let mut jpeg = Vec::new();
        pixmap.write_jpeg(&mut jpeg, 90).unwrap();
        let convert = |bytes: &[u8]| {
            let (image, fallback) = read_page_image(bytes, false, 0).unwrap();
            let mut doc = PdfDocument::new();
            image_page(&mut doc, &image, fallback.as_ref(), PageSize::Native).unwrap();
            let page = doc.find_page(0).unwrap();
            let stream = page.get_dict("Resources").unwrap().unwrap()
                .get_dict("XObject").unwrap().unwrap().get_dict("Im").unwrap().unwrap();
            let filter = stream.get_dict("Filter").unwrap().map(|object| object.as_name().unwrap());
            let size = doc.load_pdf_page(0).unwrap().bounds().unwrap();
            (filter, size)
        };
        let (valid_filter, valid_size) = convert(&jpeg);
        assert_eq!(valid_filter.as_deref(), Some(b"DCTDecode".as_slice()));
        let (fallback_filter, fallback_size) = convert(&jpeg[..jpeg.len() - 2]);
        assert_ne!(fallback_filter.as_deref(), Some(b"DCTDecode".as_slice()));
        assert_eq!(fallback_size, valid_size);
    }

    #[test]
    fn rename_new_uses_target_directory_without_overwrite() {
        let dir = std::env::temp_dir().join(format!("yadatas-rename-new-{}", std::process::id()));
        let target_dir = dir.join("target");
        fs::create_dir_all(&target_dir).unwrap();
        let source = dir.join("temp.tmp");
        let target = target_dir.join("out.pdf");
        fs::write(&source, b"new").unwrap();
        fs::write(&target, b"existing").unwrap();
        assert_eq!(rename_new(&source, &target, None).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&target).unwrap(), b"existing");
        fs::remove_file(&target).unwrap();
        rename_new(&source, &target, None).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert!(!dir.join("out.pdf").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rename_new_cancelled_just_before_move_places_nothing() {
        let dir = std::env::temp_dir().join(format!("yadatas-rename-cancel-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (source, target) = (dir.join("temp.tmp"), dir.join("out.pdf"));
        fs::write(&source, b"new").unwrap();
        let cancel = AtomicBool::new(true);
        assert_eq!(rename_new(&source, &target, Some(&cancel)).unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert!(source.exists() && !target.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn english_converter_page_name() {
        let dir = std::env::temp_dir().join(format!("yadatas-english-converter-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/small.pdf");
        let inputs = [PdfInput { path, password: None, pages: vec![0] }];
        let result = pdfs_to_images_named(&inputs, 96, ImageFormat3a::Png, &dir, true, &AtomicBool::new(false), &mut |_| {});
        assert_eq!(result.files, [dir.join("small-page-01.png")]);
        fs::remove_dir_all(dir).unwrap();
    }

    thread_local! {
        pub(super) static FAIL_TIFF_OFFSET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    #[test]
    fn single_tiff_offset_overflow_cleans_up_and_continues() {
        let dir = std::env::temp_dir().join(format!("yadatas-tiff-offset-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let input = |name| PdfInput {
            path: dir.join(name),
            password: None,
            pages: vec![0, 0],
        };
        let inputs = [input("first.pdf"), input("next.pdf")];
        for input in &inputs {
            fs::write(
                &input.path,
                include_bytes!("../../../tests/fixtures/small.pdf"),
            )
            .unwrap();
        }
        let mut steps = Vec::new();
        let result = pdfs_to_images(
            &inputs,
            96,
            ImageFormat3a::Tiff { single_file: true },
            &dir,
            &AtomicBool::new(false),
            &mut |event| {
                if event.outcome.is_none() && event.done > 0 {
                    steps.push((event.file, event.done, event.total));
                }
                if (event.file, event.done) == (0, 1) && event.outcome.is_none() {
                    FAIL_TIFF_OFFSET.with(|flag| flag.set(true));
                }
            },
        );
        let next = dir.join("next/next.tif");
        let mut remaining: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        remaining.sort();
        let next_entries = fs::read_dir(dir.join("next")).unwrap().count();
        let next_tiff = fs::read(&next);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            result.failed,
            [(inputs[0].path.clone(), None, CoreError::FileTooLarge)]
        );
        assert_eq!(result.files, [next]);
        assert_eq!(steps, [(0, 1, 2), (1, 1, 2), (1, 2, 2)]);
        assert_eq!(
            remaining,
            [
                inputs[0].path.clone(),
                dir.join("next"),
                inputs[1].path.clone()
            ]
        );
        assert_eq!(next_entries, 1);
        let bytes = next_tiff.unwrap();
        assert!(bytes.starts_with(b"II\x2a\0") || bytes.starts_with(b"MM\0\x2a"));
    }

    #[test]
    fn cancellation_error_from_flush_stays_cancelled() {
        let error = io::Error::other(CoreError::Cancelled);
        assert_eq!(conversion_io(&error), CoreError::Cancelled);
    }

    #[test]
    fn short_image_read_is_invalid() {
        let mut bytes = [0; 2];
        let error = io::Cursor::new([1]).read_exact(&mut bytes).unwrap_err();
        assert_eq!(image_read_error(error), CoreError::ImageInvalid);
    }
}
