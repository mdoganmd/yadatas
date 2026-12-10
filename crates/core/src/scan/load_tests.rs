use super::load::*;
use image::RgbImage;
use mupdf::{Colorspace, Pixmap};
use std::path::{Path, PathBuf};

struct Tmp(PathBuf);
impl Tmp {
    fn new(name: &str) -> Self {
        Tmp(std::env::temp_dir().join(format!("scan_load_{}_{name}", std::process::id())))
    }
    fn write(&self, bytes: &[u8]) -> &Path {
        std::fs::write(&self.0, bytes).unwrap();
        &self.0
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(RgbImage::from_pixel(w, h, image::Rgb([200, 100, 50])))
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

/// SOI'den hemen sonra yalnız Exif yön etiketi taşıyan APP1 bölümü ekler (image_tools testindeki gibi).
fn with_exif_orientation(jpeg: &[u8], value: u8) -> Vec<u8> {
    let mut app1 = vec![0xff, 0xe1, 0x00, 0x22, b'E', b'x', b'i', b'f', 0, 0, b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1];
    app1.extend_from_slice(&[0, value, 0, 0, 0, 0, 0, 0]);
    [&jpeg[..2], &app1, &jpeg[2..]].concat()
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let body = [&kind[..], data].concat();
    [&(data.len() as u32).to_be_bytes()[..], &body, &crc32(&body).to_be_bytes()].concat()
}

/// 40x20 yeşil, sol üstte 8x8 kırmızı blok.
fn exif_source() -> RgbImage {
    RgbImage::from_fn(40, 20, |x, y| if x < 8 && y < 8 { image::Rgb([255, 0, 0]) } else { image::Rgb([0, 200, 0]) })
}

fn is_red(p: &image::Rgb<u8>) -> bool {
    p.0[0] > 200 && p.0[1] < 90
}

#[test]
fn load_photo_applies_exif_orientation_6() {
    let jpeg = encode_work_jpeg(&exif_source()).unwrap();
    let t = Tmp::new("exif6.jpg");
    let p = load_photo(t.write(&with_exif_orientation(&jpeg, 6)), 2000).unwrap();
    assert_eq!((p.orig_w, p.orig_h), (20, 40));
    assert_eq!(p.work.dimensions(), (20, 40));
    // Yön 6 (saat yönü çeyrek tur): sol üst blok sağ üste gider.
    assert!(is_red(p.work.get_pixel(16, 3)), "{:?}", p.work.get_pixel(16, 3));
    assert!(!is_red(p.work.get_pixel(3, 3)) && !is_red(p.work.get_pixel(3, 36)) && !is_red(p.work.get_pixel(16, 36)));
    let stamp = p.stamp;
    load_full_with(&t.0, stamp, |img| {
        assert_eq!(img.dimensions(), (20, 40));
        assert!(is_red(img.get_pixel(16, 3)));
        assert!(!is_red(img.get_pixel(3, 3)) && !is_red(img.get_pixel(3, 36)));
    })
    .unwrap();
}

#[test]
fn load_photo_downscales_long_edge_to_work_edge() {
    let t = Tmp::new("big.png");
    let p = load_photo(t.write(&png(3000, 1500)), 2000).unwrap();
    assert_eq!(p.work.dimensions(), (2000, 1000));
    assert_eq!((p.orig_w, p.orig_h), (3000, 1500));
    let (sx, sy) = p.scale();
    assert!((sx - 2.0 / 3.0).abs() < 1e-4 && (sy - 2.0 / 3.0).abs() < 1e-4);
}

#[test]
fn load_photo_rejects_webp_as_unsupported() {
    let t = Tmp::new("a.webp");
    let webp = [b"RIFF".as_slice(), &[0x10, 0, 0, 0], b"WEBPVP8 ", &[0; 16]].concat();
    assert_eq!(load_photo(t.write(&webp), 2000).err(), Some(PhotoError::Unsupported));
}

#[test]
fn load_photo_rejects_random_bytes_as_unreadable() {
    let t = Tmp::new("rnd.jpg");
    let mut x = 0x1234_5678u32;
    let bytes: Vec<u8> = (0..4096)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            // İlk baytlar hiçbir görüntü imzasına denk gelmesin.
            (x >> 24) as u8 | 0x01
        })
        .collect();
    assert_eq!(load_photo(t.write(&bytes), 2000).err(), Some(PhotoError::Unreadable));
}

#[test]
fn load_photo_rejects_file_over_50mb_without_decoding() {
    let t = Tmp::new("huge.jpg");
    let f = std::fs::File::create(&t.0).unwrap();
    f.set_len(MAX_FILE_BYTES + 1).unwrap(); // seyrek dosya, içi sıfır: çözülseydi Unreadable olurdu
    drop(f);
    assert_eq!(load_photo(&t.0, 2000).err(), Some(PhotoError::FileTooLarge));
}

#[test]
fn load_photo_rejects_over_100_megapixels_from_header() {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&12000u32.to_be_bytes());
    ihdr.extend_from_slice(&9000u32.to_be_bytes());
    ihdr.extend_from_slice(&[1, 0, 0, 0, 0]); // 1 bit gri
    let bytes = [
        b"\x89PNG\r\n\x1a\n".as_slice(),
        &chunk(b"IHDR", &ihdr),
        &chunk(b"IDAT", &[0x78, 0x9c, 0x03, 0x00, 0, 0, 0, 1]),
        &chunk(b"IEND", &[]),
    ]
    .concat();
    let t = Tmp::new("wide.png");
    assert_eq!(load_photo(t.write(&bytes), 2000).err(), Some(PhotoError::TooManyPixels));
}

#[test]
fn load_full_fails_when_file_changed() {
    let t = Tmp::new("chg.png");
    let p = load_photo(t.write(&png(30, 20)), 2000).unwrap();
    assert_eq!(load_full_with(&t.0, p.stamp, |i| i.dimensions()), Ok((30, 20)));
    let other = FileStamp { len: p.stamp.len + 1, ..p.stamp };
    assert_eq!(load_full_with(&t.0, other, |_| ()), Err(PhotoError::Unreadable));
    // Aynı uzunluk, yalnız değişme zamanı farklı.
    let later = FileStamp { modified: p.stamp.modified + std::time::Duration::from_secs(1), ..p.stamp };
    assert_eq!(load_full_with(&t.0, later, |_| ()), Err(PhotoError::Unreadable));
    // Gerçek yeniden yazım: içerik değişti.
    std::fs::write(&t.0, png(31, 20)).unwrap();
    assert_eq!(load_full_with(&t.0, p.stamp, |_| ()), Err(PhotoError::Unreadable));
    // Aynı uzunlukta yeniden yazım, zaman damgası ileri alınmış.
    let same = png(30, 20);
    std::fs::write(&t.0, &same).unwrap();
    let f = std::fs::OpenOptions::new().write(true).open(&t.0).unwrap();
    f.set_modified(p.stamp.modified + std::time::Duration::from_secs(5)).unwrap();
    drop(f);
    assert_eq!(load_full_with(&t.0, p.stamp, |_| ()), Err(PhotoError::Unreadable));
    let gone = Tmp::new("gone.png");
    assert_eq!(load_full_with(&gone.0, p.stamp, |_| ()), Err(PhotoError::Unreadable));
}

#[test]
fn non_image_extension_is_unsupported_and_image_extension_is_unreadable() {
    for (name, expect) in [("a.pdf", PhotoError::Unsupported), ("a.txt", PhotoError::Unsupported), ("a.svg", PhotoError::Unsupported), ("a.JPG", PhotoError::Unreadable), ("a.heif", PhotoError::Unreadable)] {
        let t = Tmp::new(name);
        assert_eq!(load_photo(t.write(b"%PDF-1.7 hello hello"), 2000).err(), Some(expect), "{name}");
    }
    let avif = [&[0, 0, 0, 24][..], b"ftypavif", &[0; 16]].concat();
    let t = Tmp::new("a.avif");
    assert_eq!(load_photo(t.write(&avif), 2000).err(), Some(PhotoError::Unsupported));
}

#[cfg(windows)]
#[test]
fn heic_header_with_garbage_is_unreadable_when_decoder_present() {
    let bytes = [&[0, 0, 0, 24][..], b"ftypheic", &[0; 4], b"mif1heic", &(0..64u8).map(|i| i.wrapping_mul(37) ^ 0x5a).collect::<Vec<_>>()].concat();
    let t = Tmp::new("bad.heic");
    let want = if super::heic::heif_installed() { PhotoError::Unreadable } else { PhotoError::HeicMissing };
    assert_eq!(load_photo(t.write(&bytes), 2000).err(), Some(want));
}

#[cfg(windows)]
#[test]
fn classify_heic_error_by_step() {
    use super::heic::{classify_heic_error as c, HeicStep::*};
    // HEIF çözücüsü yok: kapsayıcı adımı HeicMissing; HRESULT önemsiz.
    assert_eq!(c(Container, 0x8898_2F50u32 as i32, false), PhotoError::HeicMissing);
    // Kapsayıcı açılmadı ama HEIF kurulu: bozuk dosya, HEVC değil.
    assert_eq!(c(Container, 0x8898_2F50u32 as i32, true), PhotoError::Unreadable);
    // Kapsayıcı açıldı, piksel çözülürken codec-yok sınıfı: HEVC eksik.
    for h in [0x8898_2F50u32, 0x8898_2F8B, 0xC00D_5212] {
        assert_eq!(c(Pixel, h as i32, true), PhotoError::HevcMissing, "{h:#x}");
    }
    // HEVC eksikliği WIC'te kapsayıcı adımında da bildirilebilir (yalnız MF codec-yok kodu); öteki kodlar Unreadable kalır.
    assert_eq!(c(Container, 0xC00D_5212u32 as i32, true), PhotoError::HevcMissing);
    assert_eq!(c(Container, 0x8898_2F8Bu32 as i32, true), PhotoError::Unreadable);
    assert_eq!(c(Container, 0xC00D_5212u32 as i32, false), PhotoError::HeicMissing);
    // Başka piksel hatası bozuk dosyadır.
    assert_eq!(c(Pixel, 0x8898_2F60u32 as i32, true), PhotoError::Unreadable);
    assert_eq!(c(Pixel, 0x8007_000E_u32 as i32, true), PhotoError::Unreadable);
}

/// Dizin ve aygıt yolları okunamaz sayılır. Not: Windows'ta bunlar `is_file` denetimine varmadan düşer (dizin açılamaz, NUL aygıtında
/// `metadata()` hata verir), yani bu test `is_file` satırını kanıtlamaz; o satır boru/aygıt gibi yollar için ek güvencedir.
#[test]
fn directory_and_device_paths_are_unreadable() {
    assert_eq!(load_photo(&std::env::temp_dir(), 2000).err(), Some(PhotoError::Unreadable));
    #[cfg(windows)]
    assert_eq!(load_photo(Path::new(r"\\.\NUL"), 2000).err(), Some(PhotoError::Unreadable));
}

#[test]
fn heic_fixture_loads() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/scan/ornek.heic");
    assert!(path.exists(), "HEIC fixture is missing");
    match load_photo(&path, 2000) {
        Ok(p) => {
            assert_eq!((p.orig_w, p.orig_h), (320, 240));
            assert!(p.work.width() > 0 && p.work.height() > 0);
            // Kahverengi zemin 0x5a4a3a, beyaz kutu x 60..240, y 40..190; R/B değişirse zemin tutmaz.
            let near = |px: &image::Rgb<u8>, want: [u8; 3]| (0..3).all(|i| px.0[i].abs_diff(want[i]) <= 20);
            assert!(near(p.work.get_pixel(10, 10), [0x5a, 0x4a, 0x3a]), "{:?}", p.work.get_pixel(10, 10));
            assert!(near(p.work.get_pixel(150, 110), [255, 255, 255]), "{:?}", p.work.get_pixel(150, 110));
        }
        Err(PhotoError::HeicMissing) => println!("HEIC decoder is missing on this machine: HeicMissing"),
        Err(e) => panic!("unexpected HEIC error: {e:?}"),
    }
}

#[test]
fn rgb_helper_composites_alpha_over_white() {
    // Çarpılmış alfa: yarı saydam kırmızı (128,0,0,a=128) beyaz üstünde ≈ (255,127,127).
    let mut rgba = Pixmap::new_with_w_h(&Colorspace::device_rgb(), 2, 1, true).unwrap();
    rgba.samples_mut()[..8].copy_from_slice(&[128, 0, 0, 128, 0, 0, 0, 0]);
    let out = pixmap_to_rgb_for_test(&rgba);
    assert_eq!(out.get_pixel(0, 0).0, [255, 127, 127]);
    assert_eq!(out.get_pixel(1, 0).0, [255, 255, 255]); // tam saydam
    let mut gray = Pixmap::new_with_w_h(&Colorspace::device_gray(), 1, 1, true).unwrap();
    gray.samples_mut()[..2].copy_from_slice(&[0, 128]);
    assert_eq!(pixmap_to_rgb_for_test(&gray).get_pixel(0, 0).0, [127, 127, 127]);
    // CMYK: C=255 -> cyan (0,255,255); K=255 -> siyah; opak gri olduğu gibi.
    let mut cmyk = Pixmap::new_with_w_h(&Colorspace::device_cmyk(), 2, 1, false).unwrap();
    cmyk.samples_mut()[..8].copy_from_slice(&[255, 0, 0, 0, 0, 0, 0, 255]);
    let out = pixmap_to_rgb_for_test(&cmyk);
    assert_eq!((out.get_pixel(0, 0).0, out.get_pixel(1, 0).0), ([0, 255, 255], [0, 0, 0]));
    let mut opaque = Pixmap::new_with_w_h(&Colorspace::device_gray(), 1, 1, false).unwrap();
    opaque.samples_mut()[0] = 77;
    assert_eq!(pixmap_to_rgb_for_test(&opaque).get_pixel(0, 0).0, [77, 77, 77]);
    // Gerçek PNG yolu da aynı sonucu vermeli.
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 128])))
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    let t = Tmp::new("alpha.png");
    let p = load_photo(t.write(&out.into_inner()), 2000).unwrap();
    let px = p.work.get_pixel(0, 0).0;
    assert!(px[0] >= 254 && (126..=128).contains(&px[1]) && (126..=128).contains(&px[2]), "{px:?}");
}

fn pixmap_to_rgb_for_test(p: &Pixmap) -> RgbImage {
    super::load::pixmap_to_rgb(p).unwrap()
}

#[test]
fn work_jpeg_round_trip_keeps_size() {
    let img = RgbImage::from_fn(37, 21, |x, y| image::Rgb([(x * 6) as u8, (y * 10) as u8, 90]));
    let bytes = encode_work_jpeg(&img).unwrap();
    assert!(bytes.starts_with(b"\xff\xd8"));
    let back = decode_work_jpeg(&bytes).unwrap();
    assert_eq!(back.dimensions(), (37, 21));
    let (a, b) = (img.get_pixel(20, 10).0, back.get_pixel(20, 10).0);
    assert!((0..3).all(|i| a[i].abs_diff(b[i]) < 16), "{a:?} {b:?}");
    assert_eq!(decode_work_jpeg(b"nope").err(), Some(PhotoError::Unreadable));
    assert_eq!(encode_work_jpeg(&RgbImage::new(0, 5)).err(), Some(PhotoError::Unreadable));
}
