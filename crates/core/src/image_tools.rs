use crate::document::SizePt;
use crate::error::CoreError;
use mupdf::{Colorspace, Image, ImageFormat, Pixmap};
use std::borrow::Cow;

pub(crate) const MAX_PIXELS: u64 = 100_000_000;

/// Yalnız PNG ve JPEG; çözülemeyen ya da çok büyük görsel reddedilir (SVG 2A'da yok).
fn decode(bytes: &[u8]) -> Result<Pixmap, CoreError> {
    let (pixmap, exif) = decode_raw(bytes)?;
    if exif <= 1 {
        return Ok(pixmap);
    }
    orient(&pixmap, exif)
}

/// Çözülmüş (döndürülmemiş) piksel ve dosyadaki Exif yönü (1: dik).
fn decode_raw(bytes: &[u8]) -> Result<(Pixmap, u8), CoreError> {
    let invalid = |_| CoreError::ImageInvalid;
    let image = checked_image(bytes)?;
    let pixmap = image.to_pixmap().map_err(invalid)?;
    if pixmap.width() == 0 || pixmap.height() == 0 {
        return Err(CoreError::ImageInvalid);
    }
    Ok((to_rgb(pixmap)?, image_exif_orientation(&image)))
}

fn checked_image(bytes: &[u8]) -> Result<Image, CoreError> {
    if !(bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(b"\xff\xd8\xff")) {
        return Err(CoreError::ImageInvalid);
    }
    let image = Image::from_bytes(bytes).map_err(|_| CoreError::ImageInvalid)?;
    if u64::from(image.width()) * u64::from(image.height()) > MAX_PIXELS {
        return Err(CoreError::ImageTooLarge);
    }
    if image.width() == 0 || image.height() == 0 {
        return Err(CoreError::ImageInvalid);
    }
    Ok(image)
}

/// Dosyadaki Exif yönü (1: dik); PNG ve okunamayan görsel için 1.
pub(crate) fn exif_orientation(bytes: &[u8]) -> u8 {
    Image::from_bytes(bytes).as_ref().map_or(1, image_exif_orientation)
}

pub(crate) fn image_exif_orientation(image: &Image) -> u8 {
    EXIF_OF_MUPDF[usize::from(image.orientation()).min(8)]
}

/// JPEG'i yeniden kodlamadan birincil Exif yön etiketini 1 yapar.
pub(crate) fn neutral_jpeg_orientation(bytes: &[u8]) -> Cow<'_, [u8]> {
    let mut result = Cow::Borrowed(bytes);
    let Some(mut tail) = bytes.strip_prefix(b"\xff\xd8") else { return result };
    while let Some(marker) = tail.strip_prefix(b"\xff") {
        let Some(start) = marker.iter().position(|&b| b != 0xff) else { break };
        let kind = marker[start];
        let data = &marker[start + 1..];
        if matches!(kind, 0xda | 0xd9) {
            break;
        }
        let Some(len) = data.get(..2).map(|n| u16::from_be_bytes([n[0], n[1]]) as usize) else { break };
        let Some(segment) = data.get(2..len) else { break };
        if let Some(tiff) = segment.strip_prefix(b"Exif\0\0").filter(|_| kind == 0xe1) {
            let offset = bytes.len() - data.len() + 8;
            neutralize_tiff(tiff, offset, &mut result);
        }
        tail = &data[len..];
    }
    result
}

fn neutralize_tiff(tiff: &[u8], offset: usize, jpeg: &mut Cow<'_, [u8]>) {
    let little = match tiff.get(..4) {
        Some(b"II\x2a\0") => true,
        Some(b"MM\0\x2a") => false,
        _ => return,
    };
    let short = |b: [u8; 2]| if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) };
    let long = |b: [u8; 4]| if little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) };
    let Some(header) = tiff.get(4..8) else { return };
    let dir = long(header.try_into().unwrap()) as usize;
    let Some(ifd) = tiff.get(dir..).filter(|b| dir >= 8 && b.len() >= 2) else { return };
    let (entries, _) = ifd[2..].as_chunks::<12>();
    let count = short([ifd[0], ifd[1]]) as usize;
    for (i, entry) in entries.iter().take(count).enumerate() {
        if short([entry[0], entry[1]]) == 0x112 && short([entry[2], entry[3]]) == 3
            && long(entry[4..8].try_into().unwrap()) == 1 && short([entry[8], entry[9]]) != 1
        {
            let value = offset + dir + 2 + i * 12 + 8;
            jpeg.to_mut()[value..value + 2].copy_from_slice(if little { &[1, 0] } else { &[0, 1] });
        }
    }
}

/// Ham (döndürülmemiş) `w` x `h` kutudaki görseli dik kutuya taşıyan PDF matrisi (y yukarı; Exif 5-8'de dik kutu `h` x `w`).
pub(crate) fn orient_matrix(exif: u8, w: f32, h: f32) -> [f32; 6] {
    // y aşağı koordinatlarda dx = A sx + C sy + E, dy = B sx + D sy + F
    let (a, b, c, d, e, f) = match exif {
        2 => (-1., 0., 0., 1., w, 0.),
        3 => (-1., 0., 0., -1., w, h),
        4 => (1., 0., 0., -1., 0., h),
        5 => (0., 1., 1., 0., 0., 0.),
        6 => (0., 1., -1., 0., h, 0.),
        7 => (0., -1., -1., 0., h, w),
        8 => (0., -1., 1., 0., 0., w),
        _ => return [1., 0., 0., 1., 0., 0.],
    };
    let up_h = if exif >= 5 { w } else { h };
    [a, -b, -c, d, c * h + e, up_h - d * h - f]
}

/// MuPDF yön numarası → Exif yön numarası (`fz_image_orientation`; 0 ve 1: dik).
const EXIF_OF_MUPDF: [u8; 9] = [1, 1, 8, 3, 6, 2, 5, 4, 7];

/// Exif yönüne göre piksel kopyası: 2 yatay ayna, 3 yarım tur, 4 dikey ayna, 5 köşegen aynası, 6 saat yönünde çeyrek tur,
/// 7 ters köşegen aynası, 8 saat yönü tersine çeyrek tur.
pub(crate) fn orient(src: &Pixmap, exif: u8) -> Result<Pixmap, CoreError> {
    let invalid = |_| CoreError::ImageInvalid;
    let (sw, sh) = (src.width() as usize, src.height() as usize);
    let (dw, dh) = if exif >= 5 { (sh, sw) } else { (sw, sh) };
    let cs = src.color_space().ok_or(CoreError::ImageInvalid)?;
    let mut dst = Pixmap::new_with_w_h(&cs, dw as i32, dh as i32, src.alpha()).map_err(invalid)?;
    let n = src.n() as usize;
    let (sstride, dstride) = (src.stride() as usize, dst.stride() as usize);
    let (s, d) = (src.samples(), dst.samples_mut());
    for y in 0..dh {
        for x in 0..dw {
            let (sx, sy) = match exif {
                2 => (sw - 1 - x, y),
                3 => (sw - 1 - x, sh - 1 - y),
                4 => (x, sh - 1 - y),
                5 => (y, x),
                6 => (y, sh - 1 - x),
                7 => (sw - 1 - y, sh - 1 - x),
                _ => (sw - 1 - y, x),
            };
            d[y * dstride + x * n..][..n].copy_from_slice(&s[sy * sstride + sx * n..][..n]);
        }
    }
    Ok(dst)
}

/// CMYK görseli cihaz RGB'ye çevirir (PNG yazıcı CMYK kabul etmez); diğer renk uzayları olduğu gibi kalır.
/// shortcut: basit CMYK→RGB formülü, ICC profili yok; renk doğruluğu gerekirse MuPDF dönüşümüne geçilir.
fn to_rgb(pixmap: Pixmap) -> Result<Pixmap, CoreError> {
    let invalid = |_| CoreError::ImageInvalid;
    if !pixmap.color_space().is_some_and(|cs| cs.is_cmyk()) {
        return Ok(pixmap);
    }
    let (w, h, alpha) = (pixmap.width() as usize, pixmap.height() as usize, pixmap.alpha());
    let mut rgb = Pixmap::new_with_w_h(&Colorspace::device_rgb(), w as i32, h as i32, alpha).map_err(invalid)?;
    let (src_n, dst_n) = (pixmap.n() as usize, rgb.n() as usize);
    let (src_stride, dst_stride) = (pixmap.stride() as usize, rgb.stride() as usize);
    let src = pixmap.samples();
    let dst = rgb.samples_mut();
    for y in 0..h {
        for x in 0..w {
            let s = &src[y * src_stride + x * src_n..][..src_n];
            let d = &mut dst[y * dst_stride + x * dst_n..][..dst_n];
            let k = 255 - u32::from(s[3]);
            for i in 0..3 {
                d[i] = ((255 - u32::from(s[i])) * k / 255) as u8;
            }
            if alpha {
                d[3] = s[4];
            }
        }
    }
    Ok(rgb)
}

fn encode(pixmap: &Pixmap) -> Result<Vec<u8>, CoreError> {
    let mut out = Vec::new();
    pixmap.write_to(&mut out, ImageFormat::PNG).map_err(|_| CoreError::ImageInvalid)?;
    Ok(out)
}

/// Tek görsel denetimi (`Workspace::add_image` ve imza deposu): çözülebiliyor mu; dönüş görselin piksel boyutu.
pub fn check_image(bytes: &[u8]) -> Result<SizePt, CoreError> {
    let (pixmap, exif) = decode_raw(bytes)?;
    Ok(oriented_size(pixmap.width(), pixmap.height(), exif))
}

fn oriented_size(w: u32, h: u32, exif: u8) -> SizePt {
    // Exif yönüne göre dik boyut; baytlar ham kalır, yön yerleşim matrisinde uygulanır.
    let (w, h) = (w as f32, h as f32);
    if exif >= 5 { SizePt { width: h, height: w } } else { SizePt { width: w, height: h } }
}

fn huffman_jpeg_header(bytes: &[u8]) -> bool {
    let Some(mut tail) = bytes.strip_prefix(b"\xff\xd8") else { return false };
    while let Some(marker) = tail.strip_prefix(b"\xff") {
        let Some(start) = marker.iter().position(|&b| b != 0xff) else { break };
        let kind = marker[start];
        if matches!(kind, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
            return matches!(kind, 0xc0..=0xc2);
        }
        if matches!(kind, 0 | 0xd8..=0xda) {
            break;
        }
        let data = &marker[start + 1..];
        let Some(&[hi, lo]) = data.first_chunk::<2>() else { break };
        let len = usize::from(u16::from_be_bytes([hi, lo]));
        let Some(rest) = data.get(len..).filter(|_| len >= 2) else { break };
        tail = rest;
    }
    false
}

pub(crate) fn jpeg_passthrough_safe(bytes: &[u8]) -> bool {
    huffman_jpeg_header(bytes) && Image::jpeg_decodes_cleanly(bytes)
}

pub(crate) fn check_image_embedding(bytes: &[u8]) -> Result<(SizePt, bool), CoreError> {
    let jpeg = bytes.starts_with(b"\xff\xd8\xff");
    if jpeg {
        let image = checked_image(bytes)?;
        if jpeg_passthrough_safe(bytes) {
            return Ok((oriented_size(image.width(), image.height(), image_exif_orientation(&image)), false));
        }
    }
    // Hoşgörülü çözücü görseli açsa bile JPEG akışı PDF'ye olduğu gibi taşınmaz.
    Ok((check_image(bytes)?, jpeg))
}

/// PNG ya da JPEG baytlarını PNG'ye çevirir (çözülemezse `ImageInvalid`).
pub fn to_png(bytes: &[u8]) -> Result<Vec<u8>, CoreError> {
    encode(&decode(bytes)?)
}

/// En uzun kenarı `max_px`'i aşmayan PNG önizleme (ikiye bölerek küçültür; küçük görsel olduğu gibi kalır).
pub fn preview_png(bytes: &[u8], max_px: u32) -> Result<Vec<u8>, CoreError> {
    let mut pixmap = decode(bytes)?;
    let mut level = 0;
    // `shrink` her düzeyde yukarı yuvarlar: 1025 → 513.
    let shrunk = |v: u32, level: i32| (v + (1 << level) - 1) >> level;
    while shrunk(pixmap.width(), level).max(shrunk(pixmap.height(), level)) > max_px {
        level += 1;
    }
    if level > 0 {
        pixmap.shrink(level).map_err(|_| CoreError::ImageInvalid)?;
    }
    encode(&pixmap)
}

/// Yönlendirilmiş (Exif uygulanmış) görselin genişlik ve yüksekliğine ORANLI kırpma dikdörtgeni (0–1; sınırlara sıkıştırılır).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Görseli tam çözünürlükte kırpar, en uzun kenarı `max_px`'e sığdırır ve PNG verir. Dikdörtgen görsel sınırlarına sıkıştırılır;
/// en az 1x1 piksel kalır. Sayı olmayan/sonsuz değerler `ImageInvalid`.
/// shortcut: JPEG kaynak da PNG olur (MuPDF JPEG yazamaz); `max_px` baytları sınırlar, JPEG yazıcı gerekirse eklenir.
pub fn crop_png(bytes: &[u8], crop: CropRect, max_px: u32) -> Result<Vec<u8>, CoreError> {
    if ![crop.x, crop.y, crop.w, crop.h].iter().all(|v| v.is_finite()) {
        return Err(CoreError::ImageInvalid);
    }
    let src = decode(bytes)?;
    let (sw, sh) = (src.width() as usize, src.height() as usize);
    let edge = |frac: f32, size: usize| ((frac.clamp(0., 1.) * size as f32).round() as usize).min(size);
    let (x0, y0) = (edge(crop.x, sw).min(sw - 1), edge(crop.y, sh).min(sh - 1));
    let (x1, y1) = (edge(crop.x + crop.w, sw).max(x0 + 1), edge(crop.y + crop.h, sh).max(y0 + 1));
    let invalid = |_| CoreError::ImageInvalid;
    let cs = src.color_space().ok_or(CoreError::ImageInvalid)?;
    let mut dst = Pixmap::new_with_w_h(&cs, (x1 - x0) as i32, (y1 - y0) as i32, src.alpha()).map_err(invalid)?;
    let n = src.n() as usize;
    let (sstride, dstride) = (src.stride() as usize, dst.stride() as usize);
    let (s, d) = (src.samples(), dst.samples_mut());
    for y in 0..y1 - y0 {
        d[y * dstride..][..(x1 - x0) * n].copy_from_slice(&s[(y0 + y) * sstride + x0 * n..][..(x1 - x0) * n]);
    }
    encode(&fit(dst, max_px)?)
}

/// En uzun kenarı tam `max_px` olacak biçimde tek adımda küçültülmüş PNG (alan ortalaması); sığan görsel olduğu gibi kalır.
pub fn fit_png(bytes: &[u8], max_px: u32) -> Result<Vec<u8>, CoreError> {
    encode(&fit(decode(bytes)?, max_px)?)
}

pub(crate) fn fit(src: Pixmap, max_px: u32) -> Result<Pixmap, CoreError> {
    let (sw, sh) = (src.width() as usize, src.height() as usize);
    let longest = sw.max(sh);
    if longest <= max_px as usize {
        return Ok(src);
    }
    let invalid = |_| CoreError::ImageInvalid;
    let (dw, dh) = ((sw * max_px as usize / longest).max(1), (sh * max_px as usize / longest).max(1));
    let cs = src.color_space().ok_or(CoreError::ImageInvalid)?;
    let mut dst = Pixmap::new_with_w_h(&cs, dw as i32, dh as i32, src.alpha()).map_err(invalid)?;
    let n = src.n() as usize;
    let (sstride, dstride) = (src.stride() as usize, dst.stride() as usize);
    let (s, d) = (src.samples(), dst.samples_mut());
    for y in 0..dh {
        let (y0, y1) = (y * sh / dh, ((y + 1) * sh).div_ceil(dh).min(sh));
        for x in 0..dw {
            let (x0, x1) = (x * sw / dw, ((x + 1) * sw).div_ceil(dw).min(sw));
            let mut sum = [0u64; 5];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let px = &s[sy * sstride + sx * n..][..n];
                    // MuPDF PNG pikselleri alfayla önceden çarpılmıştır: her kanal (alfa dahil) düz ortalanır
                    for c in 0..n {
                        sum[c] += u64::from(px[c]);
                    }
                }
            }
            let cnt = ((y1 - y0) * (x1 - x0)) as u64;
            let out = &mut d[y * dstride + x * n..][..n];
            for c in 0..n {
                out[c] = (sum[c] / cnt) as u8;
            }
        }
    }
    Ok(dst)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::new(w, h)).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn size(bytes: &[u8]) -> (u32, u32) {
        let p = decode(bytes).unwrap();
        (p.width(), p.height())
    }

    #[test]
    fn check_and_convert() {
        assert!(check_image(&png(4, 4)).is_ok());
        assert_eq!(check_image(b"not an image").unwrap_err(), CoreError::ImageInvalid);
        assert_eq!(check_image(b"\x89PNG\r\n\x1a\ntruncated").unwrap_err(), CoreError::ImageInvalid);
        assert_eq!(size(&to_png(&png(4, 3)).unwrap()), (4, 3));
    }

    #[test]
    fn preview_is_at_most_512() {
        assert_eq!(size(&preview_png(&png(1200, 300), 512).unwrap()), (300, 75));
        assert_eq!(size(&preview_png(&png(500, 20), 512).unwrap()), (500, 20));
        assert!(preview_png(b"x", 512).is_err());
    }

    #[test]
    fn fit_scales_once_to_exactly_the_limit() {
        assert_eq!(size(&fit_png(&png(2049, 1000), 1024).unwrap()), (1024, 499));
        assert_eq!(size(&fit_png(&png(300, 2049), 1024).unwrap()), (149, 1024));
        assert_eq!(size(&fit_png(&png(800, 20), 1024).unwrap()), (800, 20));
        assert!(fit_png(b"x", 1024).is_err());
        // saydam piksel rengi kirletmez: yarısı opak kırmızı, yarısı saydam siyah
        let mut img = image::RgbaImage::new(4, 2);
        for y in 0..2 { for x in 0..2 { img.put_pixel(x, y, image::Rgba([255, 0, 0, 255])); } }
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img).write_to(&mut out, image::ImageFormat::Png).unwrap();
        let small = decode(&fit_png(&out.into_inner(), 2).unwrap()).unwrap();
        assert_eq!((small.width(), small.height()), (2, 1));
        let px = small.samples();
        assert_eq!(&px[..4], &[255, 0, 0, 255]);
        assert_eq!(px[7], 0);
    }

    #[test]
    fn half_transparent_edge_keeps_its_colour() {
        let mut img = image::RgbaImage::new(2, 1);
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img).write_to(&mut out, image::ImageFormat::Png).unwrap();
        let small = image::load_from_memory(&fit_png(&out.into_inner(), 1).unwrap()).unwrap().to_rgba8();
        let p = small.get_pixel(0, 0).0;
        assert!(p[0] >= 250 && p[1] <= 2 && p[2] <= 2 && (126..=129).contains(&p[3]), "{p:?}");
    }

    #[test]
    fn preview_rounds_up_so_it_never_overflows() {
        assert_eq!(size(&preview_png(&png(1025, 10), 512).unwrap()), (257, 3));
        assert_eq!(size(&preview_png(&png(1024, 10), 512).unwrap()), (512, 5));
    }

    /// 16x8 CMYK JPEG (Exif yönü yok).
    fn cmyk_jpeg() -> Vec<u8> {
        let hex = "ffd8ffee000e41646f626500640000000000ffdb0043000302020302020303030304030304050805050404050a070706080c0a0c0c0b0a0b0b0d0e12100d0e110e0b0b1016101113141515150c0f171816141812141514ffc000140800080010044311004d11005911004b1100ffc4001f0000010501010101010100000000000000000102030405060708090a0bffc400b5100002010303020403050504040000017d01020300041105122131410613516107227114328191a1082342b1c11552d1f02433627282090a161718191a25262728292a3435363738393a434445464748494a535455565758595a636465666768696a737475767778797a838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1f2f3f4f5f6f7f8f9faffda000e0443004d0059004b00003f00fcaaafd53afd53afd53a28a28affd9";
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn truncated_jpeg_requires_png_fallback_at_load() {
        let mut jpeg = cmyk_jpeg();
        assert!(!check_image_embedding(&jpeg).unwrap().1);
        jpeg.truncate(jpeg.len() - 2);
        assert!(huffman_jpeg_header(&jpeg));
        let mut marks = crate::marks::MarkStore::default();
        let (id, _) = marks.add_image(jpeg, None).unwrap();
        let image = &marks.images[&id];
        assert!(image.reencode_for_pdf);
        assert!(to_png(&image.bytes).unwrap().starts_with(b"\x89PNG"));
    }

    #[test]
    fn jpeg_with_warning_and_eoi_requires_png_fallback() {
        let original = cmyk_jpeg();
        let app2 = b"\xff\xe2\x00\x10ICC_PROFILE\0\x01\x00";
        let jpeg = [&original[..2], app2, &original[2..]].concat();
        assert!(jpeg.ends_with(b"\xff\xd9") && huffman_jpeg_header(&jpeg));
        assert!(check_image_embedding(&jpeg).unwrap().1);
        assert!(!check_image_embedding(&original).unwrap().1);
    }

    #[test]
    fn arithmetic_jpeg_requires_png_fallback() {
        let jpeg = b"\xff\xd8\xff\xe0\x00\x10\x4a\x46\x49\x46\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00\xff\xdb\x00\x43\
            \x00\x08\x06\x06\x07\x06\x05\x08\x07\x07\x07\x09\x09\x08\x0a\x0c\x14\x0d\x0c\x0b\x0b\x0c\x19\x12\
            \x13\x0f\x14\x1d\x1a\x1f\x1e\x1d\x1a\x1c\x1c\x20\x24\x2e\x27\x20\x22\x2c\x23\x1c\x1c\x28\x37\x29\
            \x2c\x30\x31\x34\x34\x34\x1f\x27\x39\x3d\x38\x32\x3c\x2e\x33\x34\x32\xff\xc9\x00\x0b\x08\x00\x01\
            \x00\x01\x01\x01\x11\x00\xff\xcc\x00\x06\x00\x10\x10\x05\xff\xda\x00\x08\x01\x01\x00\x00\x3f\x00\
            \xff\xd9";
        assert!(Image::jpeg_decodes_cleanly(jpeg));
        assert!(!huffman_jpeg_header(jpeg));
        assert!(check_image_embedding(jpeg).unwrap().1);
        assert!(to_png(jpeg).unwrap().starts_with(b"\x89PNG"));
    }

    /// SOI'den hemen sonra yalnız Exif yön etiketi taşıyan APP1 bölümü ekler.
    fn with_exif_orientation(jpeg: &[u8], value: u8) -> Vec<u8> {
        let mut app1 = vec![0xff, 0xe1, 0x00, 0x22, b'E', b'x', b'i', b'f', 0, 0, b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1];
        app1.extend_from_slice(&[0, value, 0, 0, 0, 0, 0, 0]);
        [&jpeg[..2], &app1, &jpeg[2..]].concat()
    }

    #[test]
    fn exif_orientation_gives_upright_size_and_keeps_bytes() {
        let plain = cmyk_jpeg();
        assert_eq!(size(&plain), (16, 8));
        let dims = |jpeg: &[u8]| { let s = check_image(jpeg).unwrap(); (s.width as u32, s.height as u32) };
        assert_eq!(dims(&with_exif_orientation(&plain, 1)), (16, 8));
        for (exif, expected) in [(2, (16, 8)), (3, (16, 8)), (4, (16, 8)), (5, (8, 16)), (6, (8, 16)), (7, (8, 16)), (8, (8, 16))] {
            let jpeg = with_exif_orientation(&plain, exif);
            assert_eq!(size(&jpeg), expected, "exif {exif}");
            assert_eq!(dims(&jpeg), expected, "exif {exif}");
            assert_eq!(exif_orientation(&jpeg), exif);
        }
    }

    #[test]
    fn little_endian_exif_orientation_is_neutralized_without_changing_other_bytes() {
        let jpeg = cmyk_jpeg();
        let with_orientation = |value| {
            let app1 = [
                0xff, 0xe1, 0, 0x22, b'E', b'x', b'i', b'f', 0, 0,
                b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0,
                value, 0, 0, 0, 0, 0, 0, 0,
            ];
            [&jpeg[..2], &app1, &jpeg[2..]].concat()
        };
        let upright = with_orientation(1);
        for orientation in [6, 3] {
            let input = with_orientation(orientation);
            assert_eq!(exif_orientation(&input), orientation);
            let output = neutral_jpeg_orientation(&input);
            assert_eq!(output.as_ref(), upright);
            assert_eq!(exif_orientation(&output), 1);
        }
        assert!(matches!(neutral_jpeg_orientation(&upright), Cow::Borrowed(_)));
    }

    #[test]
    fn orient_matrix_maps_raw_box_onto_upright_box() {
        for exif in 1..=8u8 {
            let (w, h) = (6., 2.);
            let (uw, uh) = if exif >= 5 { (h, w) } else { (w, h) };
            let [a, b, c, d, e, f] = orient_matrix(exif, w, h);
            let map = |x: f32, y: f32| (a * x + c * y + e, b * x + d * y + f);
            for (x, y) in [(0., 0.), (w, 0.), (0., h), (w, h)] {
                let (ux, uy) = map(x, y);
                assert!((ux == 0. || ux == uw) && (uy == 0. || uy == uh), "exif {exif}: ({x},{y}) -> ({ux},{uy})");
            }
        }
    }

    #[test]
    fn orient_moves_pixels_like_exif() {
        let mut src = Pixmap::new_with_w_h(&Colorspace::device_rgb(), 3, 2, false).unwrap();
        let stride = src.stride() as usize;
        for y in 0..2 { for x in 0..3 { src.samples_mut()[y * stride + x * 3] = (y * 3 + x) as u8; } }
        let grid = |p: &Pixmap| -> Vec<Vec<u8>> {
            (0..p.height() as usize).map(|y| (0..p.width() as usize).map(|x| p.samples()[y * p.stride() as usize + x * 3]).collect()).collect()
        };
        let cases: [(u8, Vec<Vec<u8>>); 7] = [
            (2, vec![vec![2, 1, 0], vec![5, 4, 3]]),
            (3, vec![vec![5, 4, 3], vec![2, 1, 0]]),
            (4, vec![vec![3, 4, 5], vec![0, 1, 2]]),
            (5, vec![vec![0, 3], vec![1, 4], vec![2, 5]]),
            (6, vec![vec![3, 0], vec![4, 1], vec![5, 2]]),
            (7, vec![vec![5, 2], vec![4, 1], vec![3, 0]]),
            (8, vec![vec![2, 5], vec![1, 4], vec![0, 3]]),
        ];
        for (exif, want) in cases {
            assert_eq!(grid(&orient(&src, exif).unwrap()), want, "exif {exif}");
        }
    }

    #[test]
    fn cmyk_jpeg_becomes_rgb_png() {
        let jpeg = cmyk_jpeg();
        let p = decode(&jpeg).unwrap();
        assert!(p.color_space().unwrap().is_rgb());
        // Saf camgöbeği: kırmızı düşük, yeşil ve mavi yüksek.
        let px = p.samples();
        assert!(px[0] < 60 && px[1] > 200 && px[2] > 200, "{:?}", &px[..3]);
        assert!(to_png(&jpeg).unwrap().starts_with(b"\x89PNG"));
    }

    /// Her pikseli (x, y) ile bilinen 6x4 PNG: kırmızı = x, yeşil = y.
    fn grid_png() -> Vec<u8> {
        let mut img = image::RgbaImage::new(6, 4);
        for y in 0..4 { for x in 0..6 { img.put_pixel(x, y, image::Rgba([x as u8 * 10, y as u8 * 10, 0, 255])); } }
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn crop_returns_the_expected_sub_image_and_clamps() {
        let c = |x, y, w, h| CropRect { x, y, w, h };
        let rgba = |b: &[u8]| image::load_from_memory(b).unwrap().to_rgba8();
        // 6x4 görselin (2,1)-(5,3) bölgesi: 3x2
        let part = rgba(&crop_png(&grid_png(), c(2. / 6., 1. / 4., 3. / 6., 2. / 4.), 1024).unwrap());
        assert_eq!(part.dimensions(), (3, 2));
        assert_eq!(part.get_pixel(0, 0).0, [20, 10, 0, 255]);
        assert_eq!(part.get_pixel(2, 1).0, [40, 20, 0, 255]);
        // sınır dışı: tüm görsele sıkışır; dejenere dikdörtgen 1x1 kalır
        assert_eq!(rgba(&crop_png(&grid_png(), c(-1., -1., 9., 9.), 1024).unwrap()).dimensions(), (6, 4));
        let tiny = rgba(&crop_png(&grid_png(), c(5., 5., 0., 0.), 1024).unwrap());
        assert_eq!(tiny.dimensions(), (1, 1));
        assert_eq!(tiny.get_pixel(0, 0).0, [50, 30, 0, 255]);
        // en uzun kenar sınırı
        assert_eq!(size(&crop_png(&grid_png(), c(0., 0., 1., 1.), 3).unwrap()), (3, 2));
        assert_eq!(crop_png(&grid_png(), c(f32::NAN, 0., 1., 1.), 1024).unwrap_err(), CoreError::ImageInvalid);
    }

    #[test]
    fn crop_applies_exif_orientation_first() {
        let jpeg = with_exif_orientation(&cmyk_jpeg(), 6); // ham 16x8; dik hali 8x16
        let upright = decode(&jpeg).unwrap();
        assert_eq!((upright.width(), upright.height()), (8, 16));
        let top = image::load_from_memory(&crop_png(&jpeg, CropRect { x: 0., y: 0., w: 1., h: 0.5 }, 1024).unwrap()).unwrap().to_rgb8();
        assert_eq!(top.dimensions(), (8, 8));
        let (n, stride) = (upright.n() as usize, upright.stride() as usize);
        for (x, y) in [(0usize, 0usize), (7, 7), (3, 4)] {
            assert_eq!(top.get_pixel(x as u32, y as u32).0[..], upright.samples()[y * stride + x * n..][..3], "({x},{y})");
        }
    }
}
