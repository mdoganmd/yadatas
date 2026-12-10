use super::build::*;
use super::detect::full_quad;
use super::load::{encode_work_jpeg, load_photo};
use super::process::{page_size_pt_for, Adjust, ColorMode, ScanSize};
use crate::CoreError;
use image::{GrayImage, Luma, Rgb, RgbImage};
use mupdf::pdf::{PdfDocument, PdfObject};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Her test kendi klasöründe çalışır: `src` fotoğraflar, `out` oluşturma çıktısı.
struct Dirs(PathBuf);
impl Dirs {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("scan_build_{}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("src")).unwrap();
        std::fs::create_dir_all(d.join("out")).unwrap();
        Dirs(d)
    }
    fn src(&self, f: &str) -> PathBuf {
        self.0.join("src").join(f)
    }
    fn out(&self) -> PathBuf {
        self.0.join("out")
    }
    fn out_files(&self) -> Vec<String> {
        std::fs::read_dir(self.out()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect()
    }
}
impl Drop for Dirs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn adj(color: ColorMode, size: ScanSize) -> Adjust {
    Adjust { rotation: 0, color, brightness: 0, contrast: 0, shadow: false, size }
}

fn gradient(w: u32, h: u32) -> RgbImage {
    RgbImage::from_fn(w, h, |x, y| Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, 90]))
}

fn page_for(path: &Path, a: Adjust) -> ScanPage {
    let p = load_photo(path, 2000).unwrap();
    ScanPage { path: path.to_owned(), quad: full_quad(p.orig_w, p.orig_h), adjust: a, stamp: p.stamp, orig: (p.orig_w, p.orig_h) }
}

fn jpeg_photo(d: &Dirs, name: &str, img: &RgbImage) -> PathBuf {
    let p = d.src(name);
    std::fs::write(&p, encode_work_jpeg(img).unwrap()).unwrap();
    p
}

fn build(pages: &[ScanPage], d: &Dirs) -> Result<PathBuf, ScanBuildError> {
    build_pdf(pages, &d.out(), "tara", &mut |_, _| {}, &AtomicBool::new(false))
}

fn page_image(doc: &PdfDocument, i: i32) -> PdfObject {
    let page = doc.find_page(i).unwrap();
    let xo = page.get_dict("Resources").unwrap().unwrap().get_dict("XObject").unwrap().unwrap();
    xo.get_dict("Im").unwrap().unwrap()
}

fn int(o: &PdfObject, k: &str) -> i32 {
    o.get_dict(k).unwrap().unwrap().as_int().unwrap()
}

fn name(o: &PdfObject, k: &str) -> String {
    String::from_utf8(o.get_dict(k).unwrap().unwrap().as_name().unwrap()).unwrap()
}

/// `/ColorSpace [/ICCBased <akış>]` içindeki bileşen sayısı.
fn icc_n(im: &PdfObject) -> i32 {
    let cs = im.get_dict("ColorSpace").unwrap().unwrap();
    int(&cs.get_array(1).unwrap().unwrap(), "N")
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn build_writes_pages_in_order_with_sizes() {
    let d = Dirs::new("order");
    let a = jpeg_photo(&d, "a.jpg", &gradient(300, 200));
    let b = jpeg_photo(&d, "b.jpg", &gradient(200, 300));
    let c = jpeg_photo(&d, "c.jpg", &gradient(120, 80));
    let pages = [page_for(&a, adj(ColorMode::Color, ScanSize::Own)), page_for(&b, adj(ColorMode::Gray, ScanSize::A4)), page_for(&c, adj(ColorMode::Bw, ScanSize::Own))];
    let out = build(&pages, &d).unwrap();
    let doc = PdfDocument::open(out.to_str().unwrap()).unwrap();
    assert_eq!(doc.page_count().unwrap(), 3);
    for (i, p) in pages.iter().enumerate() {
        let b = doc.load_pdf_page(i as i32).unwrap().bounds().unwrap();
        let ((w, h), _) = page_size_pt_for(&p.quad, &p.adjust, p.orig);
        assert!(near(b.x1 - b.x0, w) && near(b.y1 - b.y0, h), "page {i}: {b:?} vs {w}x{h}");
    }
    assert_eq!(name(&page_image(&doc, 0), "Filter"), "DCTDecode");
    assert_eq!(name(&page_image(&doc, 1), "Filter"), "DCTDecode");
    assert_eq!(icc_n(&page_image(&doc, 0)), 3);
    assert_eq!(icc_n(&page_image(&doc, 1)), 1);
    // Yerleşim: sayfa kutusundan hesaplanan `cm` dizisi (A4'te ortalı, Own'da kutuyu doldurur).
    for (i, p) in pages.iter().enumerate().take(2) {
        let (_, (x, y, w, h)) = page_size_pt_for(&p.quad, &p.adjust, p.orig);
        let contents = doc.find_page(i as i32).unwrap().get_dict("Contents").unwrap().unwrap().read_stream().unwrap();
        assert_eq!(String::from_utf8(contents).unwrap(), format!("q
{w} 0 0 {h} {x} {y} cm
/Im Do
Q
"));
    }
    let (_, a4) = page_size_pt_for(&pages[1].quad, &pages[1].adjust, pages[1].orig);
    assert!(a4.0 > 0.0 || a4.1 > 0.0, "A4 görüntüsü en az bir eksende ortalı olmalı: {a4:?}");
    let (size0, own) = page_size_pt_for(&pages[0].quad, &pages[0].adjust, pages[0].orig);
    assert_eq!(own, (0.0, 0.0, size0.0, size0.1));
    assert_eq!(int(&page_image(&doc, 1), "BitsPerComponent"), 8);
    assert_eq!(int(&page_image(&doc, 2), "BitsPerComponent"), 1);
}

#[test]
fn bw_page_stream_dictionary_and_pixels() {
    let d = Dirs::new("bw");
    // Saf siyah/beyaz PNG: eşik sonucu kesin (siyah < 60, beyaz hiçbir zaman siyah olmaz).
    let black = |x: u32, y: u32| (x * 3 + y) % 5 < 2;
    let img = RgbImage::from_fn(13, 4, |x, y| if black(x, y) { Rgb([0; 3]) } else { Rgb([255; 3]) });
    let path = d.src("bw.png");
    image::DynamicImage::ImageRgb8(img).save(&path).unwrap();
    let out = build(&[page_for(&path, adj(ColorMode::Bw, ScanSize::Own))], &d).unwrap();
    let doc = PdfDocument::open(out.to_str().unwrap()).unwrap();
    let im = page_image(&doc, 0);
    assert_eq!(name(&im, "Subtype"), "Image");
    assert_eq!(name(&im, "ColorSpace"), "DeviceGray");
    assert_eq!(name(&im, "Filter"), "CCITTFaxDecode");
    let parms = im.get_dict("DecodeParms").unwrap().unwrap();
    // Kayıtta MuPDF'in yazdığıyla aynı parametreler (BlackIs1 yok = siyah 0 bit, Decode [0 1] ile tutarlı).
    assert_eq!((int(&parms, "K"), int(&parms, "Columns")), (-1, 13));
    assert!(parms.get_dict("BlackIs1").unwrap().is_none());
    assert_eq!((int(&im, "Width"), int(&im, "Height"), int(&im, "BitsPerComponent")), (13, 4, 1));
    let decode = im.get_dict("Decode").unwrap().unwrap();
    assert_eq!((decode.get_array(0).unwrap().unwrap().as_int().unwrap(), decode.get_array(1).unwrap().unwrap().as_int().unwrap()), (0, 1));
    let data = im.read_stream().unwrap();
    assert_eq!(data.len(), 2 * 4, "13 px → 2 bayt/satır");
    for y in 0..4u32 {
        for x in 0..13u32 {
            let bit = data[y as usize * 2 + x as usize / 8] >> (7 - x % 8) & 1;
            assert_eq!(bit == 0, black(x, y), "({x},{y})");
        }
    }
}

#[test]
fn build_name_collision_adds_2() {
    let d = Dirs::new("collision");
    let a = jpeg_photo(&d, "a.jpg", &gradient(60, 40));
    let pages = [page_for(&a, adj(ColorMode::Color, ScanSize::Own))];
    let first = build(&pages, &d).unwrap();
    let second = build(&pages, &d).unwrap();
    assert_eq!(first.file_name().unwrap(), "tara.pdf");
    assert_eq!(second.file_name().unwrap(), "tara (2).pdf");
    assert_eq!(d.out_files().len(), 2);
}

#[test]
fn build_cancel_leaves_no_file() {
    let d = Dirs::new("cancel");
    let paths: Vec<_> = (0..3).map(|i| jpeg_photo(&d, &format!("{i}.jpg"), &gradient(60, 40))).collect();
    let pages: Vec<_> = paths.iter().map(|p| page_for(p, adj(ColorMode::Color, ScanSize::Own))).collect();
    let cancel = AtomicBool::new(false);
    let mut seen = Vec::new();
    let r = build_pdf(&pages, &d.out(), "tara", &mut |done, _| {
        seen.push(done);
        if done == 1 {
            cancel.store(true, Relaxed);
        }
    }, &cancel);
    assert_eq!(r, Err(ScanBuildError::Cancelled));
    assert_eq!(seen, [1], "ikinci sayfa işlenmemeli");
    assert!(d.out_files().is_empty(), "{:?}", d.out_files());
    // Son sayfadan sonra, yayımlamadan önce iptal de dosya bırakmaz.
    let cancel = AtomicBool::new(false);
    let r = build_pdf(&pages, &d.out(), "tara", &mut |done, total| {
        if done == total {
            cancel.store(true, Relaxed);
        }
    }, &cancel);
    assert_eq!(r, Err(ScanBuildError::Cancelled));
    assert!(d.out_files().is_empty(), "{:?}", d.out_files());
}

#[test]
fn build_changed_photo_reports_index_and_leaves_no_file() {
    let d = Dirs::new("changed");
    let paths: Vec<_> = (0..3).map(|i| jpeg_photo(&d, &format!("{i}.jpg"), &gradient(60, 40))).collect();
    let pages: Vec<_> = paths.iter().map(|p| page_for(p, adj(ColorMode::Color, ScanSize::Own))).collect();
    std::fs::write(&paths[1], encode_work_jpeg(&gradient(80, 50)).unwrap()).unwrap();
    assert_eq!(build(&pages, &d), Err(ScanBuildError::Changed { index: 1 }));
    assert!(d.out_files().is_empty());
    std::fs::remove_file(&paths[2]).unwrap();
    std::fs::write(&paths[1], encode_work_jpeg(&gradient(60, 40)).unwrap()).unwrap();
    let pages = [pages.into_iter().next().unwrap(), page_for_missing(&paths[2])];
    assert_eq!(build(&pages, &d), Err(ScanBuildError::Changed { index: 1 }));
    assert!(d.out_files().is_empty());
}

fn page_for_missing(path: &Path) -> ScanPage {
    ScanPage {
        path: path.to_owned(),
        quad: full_quad(60, 40),
        adjust: adj(ColorMode::Color, ScanSize::Own),
        stamp: super::load::FileStamp { len: 1, modified: std::time::SystemTime::UNIX_EPOCH },
        orig: (60, 40),
    }
}

#[test]
fn build_exif_rotated_photo_matches_preview_orientation() {
    let d = Dirs::new("exif");
    let jpeg = encode_work_jpeg(&gradient(40, 20)).unwrap();
    let mut app1 = vec![0xff, 0xe1, 0x00, 0x22, b'E', b'x', b'i', b'f', 0, 0, b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1];
    app1.extend_from_slice(&[0, 6, 0, 0, 0, 0, 0, 0]);
    let path = d.src("exif6.jpg");
    std::fs::write(&path, [&jpeg[..2], &app1, &jpeg[2..]].concat()).unwrap();
    // Ön izleme yönlü (20×40) boyutta kurulur; sayfa da dikey olmalı.
    let page = page_for(&path, adj(ColorMode::Color, ScanSize::Own));
    assert_eq!(page.orig, (20, 40));
    let out = build(&[page], &d).unwrap();
    let doc = PdfDocument::open(out.to_str().unwrap()).unwrap();
    let b = doc.load_pdf_page(0).unwrap().bounds().unwrap();
    assert!(b.y1 - b.y0 > b.x1 - b.x0, "{b:?}");
    let im = page_image(&doc, 0);
    assert_eq!((int(&im, "Width"), int(&im, "Height")), (20, 40));
}

#[test]
fn build_progress_reports_each_page() {
    let d = Dirs::new("progress");
    let paths: Vec<_> = (0..3).map(|i| jpeg_photo(&d, &format!("{i}.jpg"), &gradient(60, 40))).collect();
    let pages: Vec<_> = paths.iter().map(|p| page_for(p, adj(ColorMode::Color, ScanSize::Own))).collect();
    let mut seen = Vec::new();
    build_pdf(&pages, &d.out(), "tara", &mut |a, b| seen.push((a, b)), &AtomicBool::new(false)).unwrap();
    assert_eq!(seen, [(1, 3), (2, 3), (3, 3)]);
}

#[test]
fn build_rejects_invalid_name_and_no_pages() {
    let d = Dirs::new("name");
    assert_eq!(build(&[], &d), Err(ScanBuildError::Core(CoreError::InvalidPages)));
    let a = jpeg_photo(&d, "a.jpg", &gradient(60, 40));
    let pages = [page_for(&a, adj(ColorMode::Color, ScanSize::Own))];
    let r = build_pdf(&pages, &d.out(), "  ..", &mut |_, _| {}, &AtomicBool::new(false));
    assert_eq!(r, Err(ScanBuildError::Core(CoreError::InvalidName)));
}

#[test]
fn build_a4_caps_image_at_300dpi() {
    let d = Dirs::new("a4cap");
    let a = jpeg_photo(&d, "big.jpg", &gradient(3000, 4000));
    let page = page_for(&a, adj(ColorMode::Color, ScanSize::A4));
    let (_, (_, _, bw, bh)) = page_size_pt_for(&page.quad, &page.adjust, page.orig);
    let out = build(&[page], &d).unwrap();
    let doc = PdfDocument::open(out.to_str().unwrap()).unwrap();
    let im = page_image(&doc, 0);
    let long = int(&im, "Width").max(int(&im, "Height")) as f32;
    let cap = bw.max(bh) / 72.0 * 300.0;
    assert!(long <= cap.round() && long >= cap - 2.0, "{long} vs {cap}");
    assert!(long < 4000.0);
}

#[test]
#[ignore = "yavaş; elle çalıştırılır (cargo test --release ... -- --ignored --nocapture)"]
fn build_30_pages_memory_report() {
    let d = Dirs::new("mem30");
    let a = jpeg_photo(&d, "p.jpg", &gradient(2000, 1500));
    let pages: Vec<_> = (0..30).map(|_| page_for(&a, adj(ColorMode::Color, ScanSize::A4))).collect();
    let t = std::time::Instant::now();
    build(&pages, &d).unwrap();
    // Çalışma kümesi tepe değeri okunmadı; yalnız süre yazdırılır (bellek Task 7 ölçümünde).
    println!("30 sayfa: {:?}", t.elapsed());
}

#[test]
fn build_unwritable_folder_fails_before_any_page() {
    let d = Dirs::new("unwritable");
    let a = jpeg_photo(&d, "a.jpg", &gradient(60, 40));
    let pages = [page_for(&a, adj(ColorMode::Color, ScanSize::Own))];
    let missing = d.0.join("yok");
    let mut calls = 0;
    let r = build_pdf(&pages, &missing, "tara", &mut |_, _| calls += 1, &AtomicBool::new(false));
    assert_eq!(r, Err(ScanBuildError::Core(CoreError::NotFound)));
    assert_eq!(calls, 0, "sayfa işlenmeden önce başarısız olmalı");
    assert!(d.out_files().is_empty());
}

/// Metin benzeri saf siyah/beyaz sayfa (xorshift; 4x4 bloklardan harfler, satırlar arası beyaz).
fn text_page(w: u32, h: u32, seed: u32) -> GrayImage {
    let mut img = GrayImage::from_pixel(w, h, Luma([255]));
    let mut s = seed.wrapping_mul(2654435761).wrapping_add(1);
    let mut rnd = || {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        s
    };
    let mut y = 150;
    while y + 40 < h.saturating_sub(150) {
        let mut x = 150;
        while x + 24 < w.saturating_sub(150) {
            if rnd() % 7 == 0 {
                x += 30;
                continue;
            }
            for (bx, by) in (0..5u32).flat_map(|bx| (0..7u32).map(move |by| (bx, by))) {
                if rnd() % 3 != 0 {
                    for (dx, dy) in (0..4u32).flat_map(|dx| (0..4u32).map(move |dy| (dx, dy))) {
                        img.put_pixel(x + bx * 4 + dx, y + by * 4 + dy, Luma([0]));
                    }
                }
            }
            x += 26;
        }
        y += 70;
    }
    img
}

fn save_bw_source(d: &Dirs, name: &str, g: &GrayImage) -> PathBuf {
    let p = d.src(name);
    image::DynamicImage::ImageLuma8(g.clone()).to_rgb8().save(&p).unwrap();
    p
}

/// Kaydedilmiş sayfa akışı çözülünce kaynakla birebir aynı mı (siyah = 0 bit).
fn assert_bw_pixels_exact(doc: &PdfDocument, i: i32, g: &GrayImage) {
    let im = page_image(doc, i);
    assert_eq!(name(&im, "Filter"), "CCITTFaxDecode");
    let (w, h) = g.dimensions();
    assert_eq!((int(&im, "Width") as u32, int(&im, "Height") as u32), (w, h));
    let data = im.read_stream().unwrap();
    let row = (w as usize).div_ceil(8);
    assert_eq!(data.len(), row * h as usize);
    let mut wrong = 0u32;
    for y in 0..h {
        for x in 0..w {
            let white = data[y as usize * row + x as usize / 8] >> (7 - x % 8) & 1 == 1;
            wrong += u32::from(white != (g.get_pixel(x, y).0[0] == 255));
        }
    }
    assert_eq!(wrong, 0, "{wrong} piksel farklı");
}

#[test]
fn bw_pages_round_trip_pixel_exactly_for_narrow_and_a4_300dpi() {
    let d = Dirs::new("bw_exact");
    let narrow = GrayImage::from_fn(13, 9, |x, y| Luma([if (x * 5 + y * 3) % 4 < 2 { 0 } else { 255 }]));
    let a4 = text_page(2480, 3508, 1);
    let pages = [
        page_for(&save_bw_source(&d, "narrow.png", &narrow), adj(ColorMode::Bw, ScanSize::Own)),
        page_for(&save_bw_source(&d, "a4.png", &a4), adj(ColorMode::Bw, ScanSize::Own)),
    ];
    let out = build(&pages, &d).unwrap();
    let doc = PdfDocument::open(out.to_str().unwrap()).unwrap();
    assert_bw_pixels_exact(&doc, 0, &narrow);
    assert_bw_pixels_exact(&doc, 1, &a4);
}

#[test]
fn bw_page_is_g4_sized_in_memory_and_saved_size_is_not_larger_than_before() {
    let d = Dirs::new("bw_size");
    let g = text_page(2480, 3508, 1);
    let mut doc = PdfDocument::new();
    let image = add_image(&mut doc, &super::process::PageImage::Bw(g)).unwrap();
    let in_memory = image.read_raw_stream().unwrap().len();
    let raw = 2480usize.div_ceil(8) * 3508;
    println!("in-memory stream per page: {in_memory} B (raw 1-bit would be {raw} B)");
    assert!(in_memory < raw / 4, "{in_memory} B");
    // Önce: ham 1 bit ekleyip kayıtta MuPDF'in G4'ü; aynı build() yolu ve aynı üç sayfa, eski kodla ölçüldü.
    // MuPDF yükseltilirse (kodlayıcı ya da yazıcı değişebilir) bu sayı eski kodla değil, yeni sürümle yeniden ölçülmeli.
    const BEFORE_3_PAGES: u64 = 234_233;
    let pages: Vec<ScanPage> = (1..=3)
        .map(|seed| page_for(&save_bw_source(&d, &format!("p{seed}.png"), &text_page(2480, 3508, seed)), adj(ColorMode::Bw, ScanSize::Own)))
        .collect();
    let out = build(&pages, &d).unwrap();
    let after = std::fs::metadata(&out).unwrap().len();
    println!("saved 3 B/W pages: before {BEFORE_3_PAGES} B, after {after} B");
    assert!(after <= BEFORE_3_PAGES, "{after} B");
}
