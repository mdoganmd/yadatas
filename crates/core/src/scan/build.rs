//! Tara: düzeltilmiş sayfalardan tek PDF (JPEG ya da 1 bit CCITT G4, doğrudan geçici dosyaya yazılır).
use super::detect::Quad;
use super::load::{load_full_with, FileStamp};
use super::process::{page_size_pt_for, render_page, Adjust, PageImage, ScanSize};
use crate::convert::{publish, safe_stem};
use crate::names::unique_path_with_extension;
use crate::produce::{create_temp_file, io_err, save_pdf};
use crate::CoreError;
use mupdf::pdf::{PdfDocument, PdfWriteOptions};
use mupdf::{Buffer, Colorspace, Image, ImageFormat, Pixmap, Size};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Sayfa görüntüsünün uzun kenarı en çok bu kadar piksel.
pub const MAX_PAGE_EDGE: u32 = 6000;
const JPEG_QUALITY: u8 = 85;

/// Yalnız Rust içinde (IPC'ye Deserialize ile girmez); arayüz `id` gönderir.
pub struct ScanPage {
    pub path: PathBuf,
    pub quad: Quad,
    pub adjust: Adjust,
    pub stamp: FileStamp,
    /// Yönlü tam boyut (piksel).
    pub orig: (u32, u32),
}

#[derive(Debug, PartialEq)]
pub enum ScanBuildError {
    /// O sıradaki fotoğraf artık okunamıyor ya da eklendiğinden farklı.
    Changed { index: usize },
    Cancelled,
    Core(CoreError),
}

impl From<CoreError> for ScanBuildError {
    fn from(e: CoreError) -> Self {
        if e == CoreError::Cancelled { Self::Cancelled } else { Self::Core(e) }
    }
}

fn pdf_err(_: mupdf::Error) -> ScanBuildError {
    CoreError::Internal("pdf build failed".into()).into()
}

/// Ham 1 (gri) ya da 3 (RGB) bileşenli baytlardan Pixmap; adım genişliği gözetilir.
fn raw_pixmap(raw: &[u8], w: u32, h: u32, comps: usize) -> Result<Pixmap, mupdf::Error> {
    let cs = if comps == 1 { Colorspace::device_gray() } else { Colorspace::device_rgb() };
    let mut pixmap = Pixmap::new_with_w_h(&cs, w as i32, h as i32, false)?;
    let stride = pixmap.stride() as usize;
    let dst = pixmap.samples_mut();
    for (y, row) in raw.chunks_exact(w as usize * comps).enumerate() {
        dst[y * stride..][..row.len()].copy_from_slice(row);
    }
    Ok(pixmap)
}

/// JPEG (kalite 85) baytları; `comps` 1 (gri) ya da 3 (RGB).
fn jpeg(raw: &[u8], w: u32, h: u32, comps: usize) -> Result<Vec<u8>, mupdf::Error> {
    let mut out = Vec::new();
    raw_pixmap(raw, w, h, comps)?.write_jpeg(&mut out, JPEG_QUALITY)?;
    Ok(out)
}

/// Önizleme ve küçük resim baytları: renkli ve gri JPEG, siyah-beyaz PNG (JPEG eşiği bulanıklaştırırdı).
pub fn encode_preview(img: &PageImage) -> Result<Vec<u8>, CoreError> {
    let fail = |_: mupdf::Error| CoreError::Internal("preview encode failed".into());
    match img {
        PageImage::Rgb(i) => jpeg(i.as_raw(), i.width(), i.height(), 3),
        PageImage::Gray(i) => jpeg(i.as_raw(), i.width(), i.height(), 1),
        PageImage::Bw(i) => {
            let mut out = Vec::new();
            raw_pixmap(i.as_raw(), i.width(), i.height(), 1).and_then(|p| p.write_to(&mut out, ImageFormat::PNG)).map(|_| out)
        }
    }
    .map_err(fail)
}

/// 1 bit, satırlar bayta tamamlanmış, MSB önce, 1 = beyaz (`/Decode [0 1]`).
fn pack_bw(w: u32, h: u32, raw: &[u8]) -> Vec<u8> {
    let row = (w as usize).div_ceil(8);
    let mut out = vec![0u8; row * h as usize];
    for (y, line) in raw.chunks_exact(w as usize).enumerate() {
        for (x, &v) in line.iter().enumerate() {
            if v >= 128 {
                out[y * row + x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    out
}

/// Görüntü nesnesini ekler; Bw'de akış MuPDF'in G4 kodlayıcısıyla (K=-1; MuPDF'in kayıtta ürettiğiyle aynı parametreler, çıktı boyutu değişmez) önceden sıkıştırılır.
pub(super) fn add_image(doc: &mut PdfDocument, page: &PageImage) -> Result<mupdf::pdf::PdfObject, ScanBuildError> {
    match page {
        PageImage::Rgb(i) => {
            let img = Image::from_bytes(&jpeg(i.as_raw(), i.width(), i.height(), 3).map_err(pdf_err)?).map_err(pdf_err)?;
            doc.add_image(&img).map_err(pdf_err)
        }
        PageImage::Gray(i) => {
            let img = Image::from_bytes(&jpeg(i.as_raw(), i.width(), i.height(), 1).map_err(pdf_err)?).map_err(pdf_err)?;
            doc.add_image(&img).map_err(pdf_err)
        }
        PageImage::Bw(i) => (|| {
            let mut dict = doc.new_dict()?;
            dict.dict_put("Type", doc.new_name("XObject")?)?;
            dict.dict_put("Subtype", doc.new_name("Image")?)?;
            dict.dict_put("Width", doc.new_int(i.width() as i32)?)?;
            dict.dict_put("Height", doc.new_int(i.height() as i32)?)?;
            dict.dict_put("ColorSpace", doc.new_name("DeviceGray")?)?;
            dict.dict_put("BitsPerComponent", doc.new_int(1)?)?;
            let mut decode = doc.new_array()?;
            decode.array_push(doc.new_int(0)?)?;
            decode.array_push(doc.new_int(1)?)?;
            dict.dict_put("Decode", decode)?;
            // Akış baştan G4 sıkıştırılmış eklenir (bellekte ham 1 bit tutulmaz); /Filter olduğu için kayıt yeniden kodlamaz.
            dict.dict_put("Filter", doc.new_name("CCITTFaxDecode")?)?;
            let mut parms = doc.new_dict()?;
            parms.dict_put("K", doc.new_int(-1)?)?;
            parms.dict_put("Columns", doc.new_int(i.width() as i32)?)?;
            dict.dict_put("DecodeParms", parms)?;
            let data = Buffer::compress_ccitt_g4(&pack_bw(i.width(), i.height(), i.as_raw()), i.width(), i.height())?;
            doc.add_stream(&data, Some(&dict), true)
        })()
        .map_err(pdf_err),
    }
}

fn add_page(doc: &mut PdfDocument, img: &PageImage, size: (f32, f32), rect: (f32, f32, f32, f32)) -> Result<(), ScanBuildError> {
    let image = add_image(doc, img)?;
    (|| {
        let (x, y, w, h) = rect;
        let contents = Buffer::try_from(format!("q\n{w} 0 0 {h} {x} {y} cm\n/Im Do\nQ\n"))?;
        let stream = doc.add_stream(&contents, None, false)?;
        let mut xobjects = doc.new_dict()?;
        xobjects.dict_put("Im", image)?;
        let mut resources = doc.new_dict()?;
        resources.dict_put("XObject", xobjects)?;
        let index = doc.page_count()?;
        doc.new_page(Size::new(size.0, size.1))?;
        let mut page = doc.find_page(index)?;
        page.dict_put("Resources", resources)?;
        page.dict_put("Contents", stream)
    })()
    .map_err(pdf_err)
}

/// Sayfalar sırayla işlenir; aynı anda en çok bir tam boyutlu görüntü. İptal ya da hatada klasörde dosya kalmaz.
pub fn build_pdf(
    pages: &[ScanPage],
    out_dir: &Path,
    stem: &str,
    progress: &mut dyn FnMut(usize, usize),
    cancel: &AtomicBool,
) -> Result<PathBuf, ScanBuildError> {
    let stem = safe_stem(stem)?;
    if pages.is_empty() {
        return Err(CoreError::InvalidPages.into());
    }
    // Klasör yazılamıyorsa sayfalar işlenmeden önce anlaşılsın.
    drop(create_temp_file(&out_dir.join("scan.tmp"))?);
    let mut doc = PdfDocument::new();
    for (index, p) in pages.iter().enumerate() {
        if cancel.load(Relaxed) {
            return Err(ScanBuildError::Cancelled);
        }
        let (size, rect) = page_size_pt_for(&p.quad, &p.adjust, p.orig);
        let max_edge = match p.adjust.size {
            ScanSize::Own => MAX_PAGE_EDGE,
            // A4'te görüntü kutusunun uzun kenarı 300 dpi'ı aşmaz.
            ScanSize::A4 => ((rect.2.max(rect.3) / 72.0 * 300.0).round() as u32).clamp(1, MAX_PAGE_EDGE),
        };
        let img = load_full_with(&p.path, p.stamp, |full| render_page(full, (1.0, 1.0), &p.quad, &p.adjust, max_edge))
            .map_err(|_| ScanBuildError::Changed { index })?;
        add_page(&mut doc, &img, size, rect)?;
        drop(img);
        progress(index + 1, pages.len());
    }
    if cancel.load(Relaxed) {
        return Err(ScanBuildError::Cancelled);
    }
    let (tmp, file) = create_temp_file(&out_dir.join("scan.tmp"))?;
    drop(file);
    let mut options = PdfWriteOptions::default();
    options.set_compress(true).set_garbage_level(1);
    save_pdf(&doc, options, &tmp.path)?;
    drop(doc);
    // Yeniden adlandırmadan önce içerik diske inmeli.
    std::fs::OpenOptions::new().write(true).open(&tmp.path).and_then(|f| f.sync_all()).map_err(|e| io_err(&e))?;
    let target = unique_path_with_extension(out_dir, &stem, "", ".pdf");
    Ok(publish(tmp, target, out_dir, &stem, "", ".pdf", cancel)?)
}
