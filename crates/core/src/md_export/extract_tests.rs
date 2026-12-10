use super::extract::{page_model, page_model_with, ImageSink};
use super::model::{Block, PageModel};
use super::rules::{to_markdown, MdOptions};
use mupdf::pdf::PdfDocument;
use mupdf::{Buffer, Colorspace, Document, Font, Rect, SimpleFontEncoding, TextPageFlags};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("yadatas-mdx-{}-{}", std::process::id(), N.fetch_add(1, Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Sayfaya konacak resim: `data` ham bayt (süzgeç yoksa) ya da `filter` ile kodlanmış bayt.
struct Img {
    filter: Option<&'static str>,
    colorspace: &'static str,
    size: (i32, i32),
    data: Vec<u8>,
    /// Yumuşak maske: (gri 8 bit ham veri, boyut).
    smask: Option<(Vec<u8>, (i32, i32))>,
}

fn name(doc: &mut PdfDocument, value: &str) -> mupdf::pdf::PdfObject {
    doc.new_name(value).unwrap()
}

fn image_dict(doc: &mut PdfDocument, colorspace: &str, filter: Option<&str>, (w, h): (i32, i32)) -> mupdf::pdf::PdfObject {
    let mut dict = doc.new_dict().unwrap();
    for (key, value) in [("Type", "XObject"), ("Subtype", "Image"), ("ColorSpace", colorspace)] {
        let value = name(doc, value);
        dict.dict_put(key, value).unwrap();
    }
    if let Some(filter) = filter {
        let value = name(doc, filter);
        dict.dict_put("Filter", value).unwrap();
    }
    for (key, value) in [("Width", w), ("Height", h), ("BitsPerComponent", 8)] {
        let value = doc.new_int(value).unwrap();
        dict.dict_put(key, value).unwrap();
    }
    dict
}

/// Her içerik dizgisi bir sayfa; yazı tipleri F1 Helvetica, F2 Helvetica-Bold, F3 Helvetica-Oblique; resimler verilen adlarla.
fn pdf(pages: &[&str], images: &[(&str, Img)], rotate: i32) -> Document {
    let mut doc = PdfDocument::new();
    let fonts: Vec<_> = ["Helvetica", "Helvetica-Bold", "Helvetica-Oblique", "Courier"]
        .iter()
        .map(|n| doc.add_simple_font(&Font::new(n).unwrap(), SimpleFontEncoding::Latin).unwrap())
        .collect();
    let objects: Vec<_> = images
        .iter()
        .map(|(n, img)| {
            let mut dict = image_dict(&mut doc, img.colorspace, img.filter, img.size);
            if let Some((data, size)) = &img.smask {
                let mask_dict = image_dict(&mut doc, "DeviceGray", None, *size);
                let mask = doc.add_stream(&Buffer::from_bytes(data).unwrap(), Some(&mask_dict), false).unwrap();
                dict.dict_put("SMask", mask).unwrap();
            }
            ((*n).to_owned(), doc.add_stream(&Buffer::from_bytes(&img.data).unwrap(), Some(&dict), img.filter.is_some()).unwrap())
        })
        .collect();
    for content in pages {
        let page = doc.new_page((595., 842.)).unwrap();
        let mut page = page.object();
        let (mut resources, mut font_dict, mut xobjects) = (doc.new_dict().unwrap(), doc.new_dict().unwrap(), doc.new_dict().unwrap());
        for (i, font) in fonts.iter().enumerate() {
            font_dict.dict_put(format!("F{}", i + 1), font.clone()).unwrap();
        }
        for (n, object) in &objects {
            xobjects.dict_put(n.clone(), object.clone()).unwrap();
        }
        // G0: sıfır opaklık (görünmez boya).
        let (mut gs_dict, mut g0) = (doc.new_dict().unwrap(), doc.new_dict().unwrap());
        let zero = doc.new_real(0.).unwrap();
        g0.dict_put("ca", zero).unwrap();
        gs_dict.dict_put("G0", g0).unwrap();
        resources.dict_put("ExtGState", gs_dict).unwrap();
        resources.dict_put("Font", font_dict).unwrap();
        resources.dict_put("XObject", xobjects).unwrap();
        page.dict_put("Resources", resources).unwrap();
        if rotate != 0 {
            let value = doc.new_int(rotate).unwrap();
            page.dict_put("Rotate", value).unwrap();
        }
        let stream = doc.add_stream(&Buffer::from_bytes(content.as_bytes()).unwrap(), None, false).unwrap();
        page.dict_put("Contents", stream).unwrap();
    }
    let mut bytes = Vec::new();
    doc.write_to(&mut bytes).unwrap();
    Document::from_bytes(&bytes, "pdf").unwrap()
}

fn model(doc: &Document, links: &[(Rect, String)], sink: &mut ImageSink) -> PageModel {
    page_model(&doc.load_page(0).unwrap(), links, sink).unwrap()
}

fn model_of(doc: &Document, index: i32, sink: &mut ImageSink) -> PageModel {
    page_model(&doc.load_page(index).unwrap(), &[], sink).unwrap()
}

fn text_blocks(m: &PageModel) -> Vec<&Block> {
    m.blocks.iter().filter(|b| matches!(b, Block::Text { .. })).collect()
}

const TEXT_PAGE: &str = "BT /F2 24 Tf 72 770 Td (Baslik Buyuk) Tj ET
BT /F1 11 Tf 72 730 Td (Normal metin burada duruyor ve devam ediyor.) Tj ET
BT /F1 11 Tf 72 714 Td (ikinci satir ayni paragraf.) Tj ET
BT /F2 11 Tf 72 690 Td (Kalin soz) Tj /F3 11 Tf ( egik soz) Tj ET
BT /F1 11 Tf 72 660 Td (Ziyaret ) Tj (site) Tj ET
";

/// 3x3 tablo: cizgili izgara ve hucre yazilari.
fn table_content() -> String {
    let mut s = String::from("0.5 w\n");
    for x in [66, 166, 266, 366] {
        s += &format!("{x} 455 m {x} 530 l S\n");
    }
    for y in [455, 480, 505, 530] {
        s += &format!("66 {y} m 366 {y} l S\n");
    }
    let rows = [["Ad", "Yas", "Sehir"], ["Ali", "30", "Ankara"], ["Veli", "41", "Izmir"]];
    for (r, row) in rows.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            s += &format!("BT /F1 11 Tf {} {} Td ({cell}) Tj ET\n", 72 + c * 100, 512 - r * 25);
        }
    }
    s
}

#[test]
fn page_model_reads_sizes_bold_links_and_table() {
    let dir = TestDir::new();
    let doc = pdf(&[TEXT_PAGE, &table_content()], &[], 0);
    // "site" sözcüğü "Ziyaret " (Helvetica 11 pt ≈ 36,7 pt) sonrasında, y aşağı uzayda 842 - 660 civarındadır.
    let links = [(Rect { x0: 108.5, y0: 170., x1: 127., y1: 190. }, "https://example.com".to_owned())];
    let m = model(&doc, &links, &mut ImageSink::new(&dir.0));
    assert_eq!((m.width, m.height), (595., 842.));
    let spans: Vec<_> = m.blocks.iter().filter_map(|b| if let Block::Text { lines, .. } = b { Some(lines) } else { None }).flatten().flat_map(|l| l.spans.iter()).collect();
    let title = spans.iter().find(|s| s.text.contains("Baslik")).unwrap();
    assert!(title.bold && !title.italic && (title.size - 24.).abs() < 0.1, "{title:?}");
    let bold = spans.iter().find(|s| s.text.contains("Kalin")).unwrap();
    assert!(bold.bold && (bold.size - 11.).abs() < 0.1, "{bold:?}");
    assert!(spans.iter().any(|s| s.text.contains("egik") && s.italic && !s.bold), "{spans:?}");
    let body = spans.iter().find(|s| s.text.contains("Normal metin")).unwrap();
    assert!(!body.bold && !body.italic && body.link.is_none());
    let link = spans.iter().find(|s| s.text == "site").unwrap();
    assert_eq!(link.link.as_deref(), Some("https://example.com"));
    assert!(spans.iter().filter(|s| s.link.is_some()).count() == 1);
    assert!(!m.blocks.iter().any(|b| matches!(b, Block::Table { .. })), "metin sayfasında tablo yok: {:#?}", m.blocks);
    let m = model_of(&doc, 1, &mut ImageSink::new(&dir.0));
    let tables: Vec<_> = m.blocks.iter().filter_map(|b| if let Block::Table { rows, .. } = b { Some(rows) } else { None }).collect();
    assert_eq!(tables.len(), 1, "{:#?}", m.blocks);
    let want: Vec<Vec<String>> = [["Ad", "Yas", "Sehir"], ["Ali", "30", "Ankara"], ["Veli", "41", "Izmir"]].iter().map(|r| r.iter().map(|c| (*c).to_owned()).collect()).collect();
    assert_eq!(tables[0], &want);
}

/// Model içindeki bütün boşluk dışı karakterler (metin ve hücreler), sıralı çoklu küme.
fn glyphs_of(m: &PageModel) -> Vec<char> {
    let mut all: Vec<char> = Vec::new();
    for block in &m.blocks {
        match block {
            Block::Text { lines, .. } => all.extend(lines.iter().flat_map(|l| l.spans.iter()).flat_map(|s| s.text.chars())),
            Block::Table { rows, .. } => all.extend(rows.iter().flatten().flat_map(|c| c.chars())),
            Block::Image { .. } | Block::Rule { .. } => {}
        }
    }
    all.retain(|c| !c.is_whitespace());
    all.sort_unstable();
    all
}

fn plain_glyphs(page: &mupdf::Page) -> Vec<char> {
    let mut all: Vec<char> = page.to_text_page(TextPageFlags::empty()).unwrap().to_text().unwrap().chars().filter(|c| !c.is_whitespace()).collect();
    all.sort_unstable();
    all
}

/// C3: bayraksız stext'teki boşluk dışı her karakter (tekrarlarıyla, çoklu küme) modelde bulunur. Düzgün çizgili tablo tabloya, metinle karışık sayfa düz metne düşer.
#[test]
fn table_text_survives_into_markdown_with_strip_off() {
    let dir = TestDir::new();
    let mixed = format!("{TEXT_PAGE}{}", table_content());
    let doc = pdf(&[&table_content(), &mixed], &[], 0);
    for index in 0..2 {
        let page = doc.load_page(index).unwrap();
        let m = page_model(&page, &[], &mut ImageSink::new(&dir.0)).unwrap();
        assert_eq!(glyphs_of(&m), plain_glyphs(&page), "sayfa {index}");
        let md = to_markdown(&[m], &MdOptions { strip_headers: false, images_dir: "img".into() });
        if index == 0 {
            assert!(md.contains("| Ad | Yas | Sehir |\r\n| --- | --- | --- |\r\n| Ali | 30 | Ankara |\r\n| Veli | 41 | Izmir |"), "{md}");
        }
    }
}

/// Karar 2: TABLE_HUNT'ın düzyazıyı tabloya çevirdiği sayfa paragraflar olarak gelir; boşluk dışı karakterler aynıdır.
#[test]
fn prose_page_that_table_hunt_would_turn_into_a_table_stays_paragraphs() {
    let dir = TestDir::new();
    let gap = TEXT_PAGE.replace("(Ziyaret ) Tj (site) Tj ET", "(Ziyaret) Tj 1 0 0 1 200 660 Tm (site) Tj ET");
    let doc = pdf(&[&gap], &[], 0);
    let page = doc.load_page(0).unwrap();
    let m = page_model(&page, &[], &mut ImageSink::new(&dir.0)).unwrap();
    assert!(!m.blocks.iter().any(|b| matches!(b, Block::Table { .. })), "{:#?}", m.blocks);
    assert_eq!(glyphs_of(&m), plain_glyphs(&page));
    let md = to_markdown(&[m], &MdOptions { strip_headers: false, images_dir: "img".into() });
    assert!(md.contains("Normal metin burada duruyor ve devam ediyor. ikinci satir ayni paragraf."), "{md}");
}

#[test]
fn invisible_text_is_dropped_unless_kept() {
    let dir = TestDir::new();
    let doc = pdf(&["BT /F1 11 Tf 72 700 Td (gorunur) Tj 3 Tr 0 -20 Td (gizli) Tj ET\n"], &[], 0);
    let page = doc.load_page(0).unwrap();
    let texts = |m: &PageModel| -> String { text_blocks(m).iter().map(|b| if let Block::Text { lines, .. } = b { lines.iter().flat_map(|l| l.spans.iter().map(|s| s.text.clone())).collect::<String>() } else { String::new() }).collect() };
    let m = page_model(&page, &[], &mut ImageSink::new(&dir.0)).unwrap();
    assert_eq!(texts(&m), "gorunur");
    let m = page_model_with(&page, &[], &mut ImageSink::new(&dir.0), true).unwrap();
    assert!(texts(&m).contains("gizli"));
}

/// 6x4 görüntü: köşeler kırmızı (sol üst), yeşil (sağ üst), mavi (sol alt), beyaz (sağ alt); gerisi gri. Maske tamamen opak, yalnız (3,2) saydam: PNG çıkar, kayıpsız okunur.
fn rect_image() -> Img {
    let (w, h) = (6usize, 4usize);
    let mut data = Vec::new();
    for y in 0..h {
        for x in 0..w {
            data.extend_from_slice(&match (x, y) {
                (0, 0) => [255, 0, 0],
                (5, 0) => [0, 255, 0],
                (0, 3) => [0, 0, 255],
                (5, 3) => [255, 255, 255],
                _ => [128, 128, 128],
            });
        }
    }
    let mut mask = vec![255u8; w * h];
    mask[2 * w + 3] = 0;
    Img { filter: None, colorspace: "DeviceRGB", size: (w as i32, h as i32), data, smask: Some((mask, (w as i32, h as i32))) }
}

fn quadrant_image() -> Img {
    let mut img = rect_image();
    img.smask = None;
    img
}

/// PNG'yi `image` kutusuyla düz (önceden çarpılmamış) RGBA olarak okur: (genişlik, yükseklik, örnekler).
fn read_png(path: &Path) -> (usize, usize, Vec<u8>) {
    let bytes = std::fs::read(path).unwrap();
    assert!(bytes.starts_with(b"\x89PNG"), "PNG değil");
    let rgba = image::load_from_memory(&bytes).unwrap().to_rgba8();
    (rgba.width() as usize, rgba.height() as usize, rgba.into_raw())
}

fn only_image(m: &PageModel, dir: &TestDir) -> PathBuf {
    let names: Vec<&String> = m.blocks.iter().filter_map(|b| if let Block::Image { name, .. } = b { Some(name) } else { None }).collect();
    assert_eq!(names.len(), 1, "{:?}", m.blocks);
    dir.0.join(names[0])
}

fn corners(px: &[u8], (w, h): (usize, usize)) -> [[u8; 4]; 4] {
    let at = |x: usize, y: usize| <[u8; 4]>::try_from(&px[(y * w + x) * 4..][..4]).unwrap();
    [at(0, 0), at(w - 1, 0), at(0, h - 1), at(w - 1, h - 1)]
}

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255; 4];

#[test]
fn soft_masked_logo_becomes_png_with_exact_straight_alpha() {
    let dir = TestDir::new();
    // Karar 4/7: yarı saydam piksel düz (önceden çarpılmamış) RGB ve alfa ile yazılır.
    let img = Img { filter: None, colorspace: "DeviceRGB", size: (2, 2), data: vec![255, 0, 0, 200, 100, 50, 0, 0, 255, 255, 255, 255], smask: Some((vec![0, 128, 255, 255], (2, 2))) };
    let doc = pdf(&["q 100 0 0 100 100 600 cm /Im Do Q\n"], &[("Im", img)], 0);
    let mut sink = ImageSink::new(&dir.0);
    let m = model(&doc, &[], &mut sink);
    let path = only_image(&m, &dir);
    assert_eq!(path.file_name().unwrap(), "resim-001.png");
    assert_eq!(sink.count(), 1);
    let (w, h, px) = read_png(&path);
    assert_eq!((w, h), (2, 2));
    assert_eq!(px[3], 0, "tam saydam piksel");
    let half = &px[4..8];
    assert_eq!(half[3], 128);
    for (got, want) in half[..3].iter().zip([200u8, 100, 50]) {
        assert!(got.abs_diff(want) <= 2, "{half:?}");
    }
    assert_eq!(&px[8..], [0, 0, 255, 255, 255, 255, 255, 255]);
}

/// Karar 7: kare olmayan, köşeleri ayırt edilen resim sayfa 90° döndürülünce 4x6 olur ve köşeleri ekran yönündedir.
#[test]
fn image_on_rotated_page_follows_ctm() {
    let dir = TestDir::new();
    let doc = pdf(&["q 150 0 0 100 100 600 cm /Im Do Q\n"], &[("Im", rect_image())], 90);
    let m = model(&doc, &[], &mut ImageSink::new(&dir.0));
    let (w, h, px) = read_png(&only_image(&m, &dir));
    assert_eq!((w, h), (4, 6));
    // Saat yönünde 90°: sol üst = kaynağın sol altı, sağ üst = sol üstü, sol alt = sağ altı, sağ alt = sağ üstü.
    assert_eq!(corners(&px, (w, h)), [BLUE, RED, WHITE, GREEN]);
}

/// `cm` ile saat yönü tersine 90°: sol üst = kaynağın sağ üstü, sağ üst = sağ altı, sol alt = sol üstü, sağ alt = sol altı.
#[test]
fn image_rotated_by_cm_follows_ctm() {
    let dir = TestDir::new();
    let doc = pdf(&["q 0 150 -100 0 300 600 cm /Im Do Q\n"], &[("Im", rect_image())], 0);
    let m = model(&doc, &[], &mut ImageSink::new(&dir.0));
    let (w, h, px) = read_png(&only_image(&m, &dir));
    assert_eq!((w, h), (4, 6));
    assert_eq!(corners(&px, (w, h)), [GREEN, WHITE, RED, BLUE]);
}

/// Normal yönlü resim aynen kalır; saydam pikseli (3,2) saydam çıkar.
#[test]
fn upright_image_keeps_orientation_and_transparent_pixel() {
    let dir = TestDir::new();
    let doc = pdf(&["q 150 0 0 100 100 600 cm /Im Do Q\n"], &[("Im", rect_image())], 0);
    let m = model(&doc, &[], &mut ImageSink::new(&dir.0));
    let (w, h, px) = read_png(&only_image(&m, &dir));
    assert_eq!((w, h), (6, 4));
    assert_eq!(corners(&px, (w, h)), [RED, GREEN, BLUE, WHITE]);
    assert_eq!(px[(2 * w + 3) * 4 + 3], 0);
}

/// Kaynak JPEG q50: yeniden yazım (q90) aynı baytları üretmez.
fn jpeg_of(colorspace: &Colorspace, w: i32, h: i32, fill: impl Fn(i32, i32) -> Vec<u8>) -> Vec<u8> {
    let mut pixmap = mupdf::Pixmap::new_with_w_h(colorspace, w, h, false).unwrap();
    for y in 0..h {
        for x in 0..w {
            pixmap.set_pixel(x, y, mupdf::pixmap::Pixel::new(fill(x, y))).unwrap();
        }
    }
    let mut jpeg = Vec::new();
    pixmap.write_jpeg(&mut jpeg, 50).unwrap();
    jpeg
}

fn rgb_at(path: &Path, x: u32, y: u32) -> [u8; 3] {
    // JPEG'i MuPDF çözer (`image` kutusunda yalnız PNG özelliği var).
    let pixmap = mupdf::Image::from_bytes(&std::fs::read(path).unwrap()).unwrap().to_pixmap().unwrap();
    assert_eq!(pixmap.n(), 3);
    let i = y as usize * pixmap.stride() as usize + x as usize * 3;
    <[u8; 3]>::try_from(&pixmap.samples()[i..i + 3]).unwrap()
}

/// Karar 4/7: CMYK JPEG MuPDF'in renk dönüşümüyle RGB'ye gelir; bilinen yamalar: siyah, beyaz, camgöbeği.
#[test]
fn cmyk_jpeg_patches_convert_to_known_rgb_and_are_not_passed_through() {
    let dir = TestDir::new();
    // 24x8: sol 8 sütun K=255 (siyah), orta beyaz, sağ saf camgöbeği.
    let source = jpeg_of(&Colorspace::device_cmyk(), 24, 8, |x, _| match x / 8 {
        0 => vec![0, 0, 0, 255],
        1 => vec![0, 0, 0, 0],
        _ => vec![255, 0, 0, 0],
    });
    let img = Img { filter: Some("DCTDecode"), colorspace: "DeviceCMYK", size: (24, 8), data: source.clone(), smask: None };
    let doc = pdf(&["q 240 0 0 80 100 600 cm /Im Do Q\n"], &[("Im", img)], 0);
    let m = model(&doc, &[], &mut ImageSink::new(&dir.0));
    let path = only_image(&m, &dir);
    assert_eq!(path.extension().unwrap(), "jpg");
    let bytes = std::fs::read(&path).unwrap();
    assert_ne!(bytes, source, "bayt aktarımı yok");
    let near = |got: [u8; 3], want: [u8; 3]| got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 16);
    // MuPDF'in DeviceCMYK siyahı saf siyah değil, koyu gridir (~35,31,32).
    assert!(near(rgb_at(&path, 3, 4), [35, 31, 32]), "siyah {:?}", rgb_at(&path, 3, 4));
    assert!(near(rgb_at(&path, 12, 4), [255, 255, 255]), "beyaz {:?}", rgb_at(&path, 12, 4));
    let cyan = rgb_at(&path, 20, 4);
    assert!(cyan[0] < 60 && cyan[1] > 120 && cyan[2] > 150, "camgöbeği {cyan:?}");
}

/// RGB JPEG de pikselden yeniden yazılır (bayt aktarımı yok).
#[test]
fn rgb_jpeg_is_rewritten_not_copied() {
    let dir = TestDir::new();
    let source = jpeg_of(&Colorspace::device_rgb(), 16, 16, |x, _| if x < 8 { vec![200, 0, 0] } else { vec![0, 0, 200] });
    let img = Img { filter: Some("DCTDecode"), colorspace: "DeviceRGB", size: (16, 16), data: source.clone(), smask: None };
    let doc = pdf(&["q 100 0 0 100 100 600 cm /Im Do Q\n"], &[("Im", img)], 0);
    let m = model(&doc, &[], &mut ImageSink::new(&dir.0));
    let path = only_image(&m, &dir);
    assert_eq!(path.extension().unwrap(), "jpg");
    assert_ne!(std::fs::read(&path).unwrap(), source);
    let left = rgb_at(&path, 2, 8);
    assert!(left[0] > 150 && left[2] < 60, "{left:?}");
}

/// Karar 5: boyut sınırı çözmeden önce denetlenir (20 000 x 20 000 görüntü atlanır, çökmez, metin gelir).
#[test]
fn oversize_image_is_skipped_before_decoding() {
    let dir = TestDir::new();
    let img = Img { filter: None, colorspace: "DeviceGray", size: (20_000, 20_000), data: vec![0; 16], smask: None };
    let doc = pdf(&["BT /F1 11 Tf 72 700 Td (metin) Tj ET q 100 0 0 100 100 400 cm /Im Do Q\n"], &[("Im", img)], 0);
    let mut sink = ImageSink::new(&dir.0);
    let m = model(&doc, &[], &mut sink);
    assert!(!m.blocks.iter().any(|b| matches!(b, Block::Image { .. })));
    assert_eq!(sink.count(), 0);
    assert!(m.blocks.iter().any(|b| matches!(b, Block::Text { .. })));
}

/// Karar 5: klasör/dosya yazma hatası atlanmaz, `Err` olarak döner.
#[test]
fn image_write_failure_is_an_error_not_a_skip() {
    let dir = TestDir::new();
    let blocker = dir.0.join("dosya");
    std::fs::write(&blocker, b"x").unwrap();
    let doc = pdf(&["q 100 0 0 100 100 600 cm /Im Do Q\n"], &[("Im", quadrant_image())], 0);
    // Klasör yolu var olan bir dosya: `create_dir_all` başarısız olur.
    let result = page_model(&doc.load_page(0).unwrap(), &[], &mut ImageSink::new(&blocker));
    assert!(result.is_err());
}

/// Karar 6: sıfır opaklıklı boya görünmez sayılır; sekme sözcükleri yapıştırmaz.
#[test]
fn zero_opacity_text_is_dropped_and_tab_becomes_space() {
    let dir = TestDir::new();
    let doc = pdf(&["BT /F1 11 Tf 72 700 Td (gorunur) Tj ET /G0 gs BT /F1 11 Tf 72 680 Td (saydam) Tj ET\n", "BT /F1 11 Tf 72 700 Td (ab\\011cd) Tj ET\n"], &[], 0);
    let m = model(&doc, &[], &mut ImageSink::new(&dir.0));
    let text: String = glyphs_of(&m).into_iter().collect();
    let mut want: Vec<char> = "gorunur".chars().collect();
    want.sort_unstable();
    assert_eq!(text, want.into_iter().collect::<String>(), "sıfır opaklıklı yazı atılmalı");
    let m = model_of(&doc, 1, &mut ImageSink::new(&dir.0));
    let Block::Text { lines, .. } = &m.blocks[0] else { panic!() };
    let joined: String = lines.iter().flat_map(|l| l.spans.iter()).map(|s| s.text.as_str()).collect();
    assert!(!joined.contains("abcd"), "{joined:?}");
}

#[test]
fn tiny_decorative_images_are_skipped() {
    let dir = TestDir::new();
    let doc = pdf(&["q 20 0 0 20 100 600 cm /Im Do Q\nq 30 0 0 10 100 500 cm /Im Do Q\n"], &[("Im", quadrant_image())], 0);
    let mut sink = ImageSink::new(&dir.0);
    let m = model(&doc, &[], &mut sink);
    // 20x20 ve 30x10: ikisinin de her iki kenarı birden 24 pt'den küçük değil yalnız ilki küçük; ikincisi bir kenarı 30 pt olduğu için kalır.
    assert_eq!(m.blocks.iter().filter(|b| matches!(b, Block::Image { .. })).count(), 1, "{:?}", m.blocks);
    assert_eq!(sink.count(), 1);
}


// ---- Task 7b: düzen çözümlemesi ----

fn md_of(doc: &Document, strip: bool) -> String {
    let dir = TestDir::new();
    let mut sink = ImageSink::new(&dir.0);
    let pages: Vec<PageModel> = (0..doc.page_count().unwrap()).map(|i| model_of(doc, i, &mut sink)).collect();
    to_markdown(&pages, &MdOptions { strip_headers: strip, images_dir: "img".into() })
}

/// Çizgili tablo (`vertical`: dikey çizgiler de var) + üstünde başlık ve paragraf, altında paragraf.
fn report_page(vertical: bool) -> String {
    let mut s = String::from("BT /F2 22 Tf 50 760 Td (1. Bolum: Olcum) Tj ET\nBT /F2 15 Tf 50 735 Td (Genel bakis) Tj ET\nBT /F1 11 Tf 50 712 Td (Bu paragraf duz metni korumasini sinamak icin yazilmistir.) Tj ET\nBT /F1 11 Tf 50 697 Td (Ikinci satir ayni paragrafin devamidir.) Tj ET\nBT /F2 15 Tf 50 660 Td (Karsilastirma tablosu) Tj ET\n0.6 w\n");
    let top = 640;
    for i in 0..5 {
        s += &format!("50 {y} m 380 {y} l S\n", y = top - i * 22);
    }
    if vertical {
        for j in 0..4 {
            s += &format!("{x} {top} m {x} {bottom} l S\n", x = 50 + j * 110, bottom = top - 4 * 22);
        }
    }
    let rows = [["Ad", "Sayfa", "Sure"], ["Rapor", "6", "120 ms"], ["Kilavuz", "24", "310 ms"], ["Arsiv", "100", "900 ms"]];
    for (i, row) in rows.iter().enumerate() {
        for (j, cell) in row.iter().enumerate() {
            s += &format!("BT /{} 11 Tf {} {} Td ({cell}) Tj ET\n", if i == 0 { "F2" } else { "F1" }, 56 + j * 110, top - 15 - i as i32 * 22);
        }
    }
    s += "BT /F1 11 Tf 50 520 Td (Metin devam eder; tablo sonrasi paragraf burada baslar.) Tj ET\n";
    s
}

const REPORT_TABLE: &str = "| Ad | Sayfa | Sure |\r\n| --- | --- | --- |\r\n| Rapor | 6 | 120 ms |\r\n| Kilavuz | 24 | 310 ms |\r\n| Arsiv | 100 | 900 ms |";

/// Madde 1: başlık ve paragrafla aynı sayfadaki çizgili tablo GFM olur; üstteki/alttaki yazı tabloya karışmaz.
#[test]
fn ruled_table_on_a_page_with_text_is_gfm_and_text_stays_outside() {
    for vertical in [true, false] {
        let doc = pdf(&[&report_page(vertical)], &[], 0);
        let page = doc.load_page(0).unwrap();
        let dir = TestDir::new();
        let m = page_model(&page, &[], &mut ImageSink::new(&dir.0)).unwrap();
        assert_eq!(m.blocks.iter().filter(|b| matches!(b, Block::Table { .. })).count(), 1, "vertical={vertical}: {:#?}", m.blocks);
        assert_eq!(glyphs_of(&m), plain_glyphs(&page));
        let md = to_markdown(&[m], &MdOptions { strip_headers: false, images_dir: "img".into() });
        assert!(md.starts_with("# 1. Bolum: Olcum\r\n\r\n## Genel bakis\r\n\r\nBu paragraf duz metni korumasini sinamak icin yazilmistir. Ikinci satir ayni paragrafin devamidir.\r\n\r\n## Karsilastirma tablosu\r\n\r\n"), "{md}");
        assert!(md.contains(&format!("\r\n\r\n{REPORT_TABLE}\r\n\r\nMetin devam eder; tablo sonrasi paragraf burada baslar.\r\n")), "{md}");
    }
}

/// Gerçek deneme dosyası varsa (depoda izlenmez) aynı beklenti.
#[test]
fn rapor_pdf_trial_file_table_page_if_present() {
    let path = std::path::Path::new("../../tests/fixtures/deneme/3c1/rapor.pdf");
    let Ok(bytes) = std::fs::read(path) else { return };
    let doc = Document::from_bytes(&bytes, "pdf").unwrap();
    let dir = TestDir::new();
    let m = model_of(&doc, 0, &mut ImageSink::new(&dir.0));
    let md = to_markdown(&[m], &MdOptions { strip_headers: false, images_dir: "img".into() });
    assert!(md.contains("| Ad | Sayfa | Süre |\r\n| --- | --- | --- |\r\n| Rapor | 6 | 120 ms |\r\n| Kılavuz | 24 | 310 ms |\r\n| Arşiv | 100 | 900 ms |"), "{md}");
    assert!(md.contains("## Karşılaştırma tablosu\r\n\r\n| Ad"), "{md}");
    assert!(md.contains("\r\n\r\nMetin devam eder; tablo sonrası paragraf burada başlar.\r\n"), "{md}");
    assert!(md.contains("1. Dosyayı aç\r\n2. Dönüştürücüyü seç\r\n3. Çıktıyı kontrol et"), "{md}");
    assert!(md.contains("- Gizlilik belgeyi yerelde tutar\r\n- Hız ilk sayfayı hemen gösterir"), "{md}");
}

/// Çizgisiz, yalnız sütun hizalı kısa hücreler de tablo olur; paragraflar dışarıda kalır. Uzun iki sütunlu düzyazı olmaz.
#[test]
fn aligned_table_without_lines_is_a_table_but_two_column_prose_is_not() {
    let mut s = String::from("BT /F1 11 Tf 50 760 Td (Asagidaki liste urunleri ozetler ve uzun bir cumleden olusur.) Tj ET\n");
    let rows = [["Urun", "Adet", "Fiyat"], ["Elma", "3", "12 TL"], ["Armut", "10", "7 TL"], ["Muz", "25", "30 TL"]];
    for (i, row) in rows.iter().enumerate() {
        for (j, cell) in row.iter().enumerate() {
            s += &format!("BT /F1 11 Tf {} {} Td ({cell}) Tj ET\n", 50 + j * 120, 730 - i as i32 * 16);
        }
    }
    s += "BT /F1 11 Tf 50 640 Td (Tablodan sonra normal bir paragraf gelir.) Tj ET\n";
    let doc = pdf(&[&s], &[], 0);
    let md = md_of(&doc, false);
    assert!(md.contains("\r\n\r\n| Urun | Adet | Fiyat |\r\n| --- | --- | --- |\r\n| Elma | 3 | 12 TL |\r\n| Armut | 10 | 7 TL |\r\n| Muz | 25 | 30 TL |\r\n\r\nTablodan sonra"), "{md}");
    assert!(md.starts_with("Asagidaki liste"), "{md}");
    // Uzun cümleli iki sütunlu düzyazı tablo olmaz.
    let long = "Bu sol sutundaki satir oldukca uzun bir cumleden olusur ve tablo degildir";
    let mut p = String::new();
    for i in 0..4 {
        p += &format!("BT /F1 11 Tf 50 {y} Td ({long} {i}) Tj ET\nBT /F1 11 Tf 330 {y} Td ({long} {i}) Tj ET\n", y = 700 - i * 14);
    }
    let md = md_of(&pdf(&[&p], &[], 0), false);
    assert!(!md.contains('|'), "{md}");
}

/// Madde 2: numara ve metin ayrı parçalar halinde aynı taban çizgisindeyse sıralı liste olur.
#[test]
fn numbered_list_with_separate_number_spans_is_an_ordered_list() {
    let mut s = String::from("BT /F1 11 Tf 50 760 Td (Adimlar su sekildedir ve burada bir paragraf vardir.) Tj ET\n");
    for (i, t) in ["Dosyayi ac", "Donusturucuyu sec", "Ciktiyi kontrol et"].iter().enumerate() {
        let y = 730 - i * 16;
        s += &format!("BT /F1 11 Tf 60 {y} Td ({}.) Tj ET\nBT /F1 11 Tf 78 {y} Td ({t}) Tj ET\n", i + 1);
    }
    let md = md_of(&pdf(&[&s], &[], 0), false);
    assert!(md.ends_with("\r\n\r\n1. Dosyayi ac\r\n2. Donusturucuyu sec\r\n3. Ciktiyi kontrol et\r\n"), "{md}");
    // Madde işaretli liste aynı kuruluşta da çalışır.
    let mut b = String::from("BT /F1 11 Tf 50 760 Td (Maddeler su sekildedir ve burada bir paragraf vardir.) Tj ET\n");
    for (i, t) in ["Gizlilik", "Hiz"].iter().enumerate() {
        let y = 730 - i * 16;
        b += &format!("BT /F1 11 Tf 60 {y} Td (-) Tj ET\nBT /F1 11 Tf 75 {y} Td ({t}) Tj ET\n");
    }
    assert!(md_of(&pdf(&[&b], &[], 0), false).ends_with("\r\n\r\n- Gizlilik\r\n- Hiz\r\n"));
}

/// Madde 3: ardışık Courier satırları çitli kod bloğu (girinti ve boş satırla), satır içi Courier parçası `kod` olur.
#[test]
fn courier_lines_become_a_fenced_block_and_inline_courier_a_code_span() {
    let mut s = String::from("BT /F1 11 Tf 50 760 Td (Calistirmak icin ) Tj /F4 11 Tf (cargo build) Tj /F1 11 Tf ( komutunu kullanin ve sonucu bekleyin.) Tj ET\n");
    for (i, t) in ["fn main() {", "    let x = 1;", "}", "", "// son"].iter().enumerate() {
        if !t.is_empty() {
            s += &format!("BT /F4 10 Tf 60 {} Td ({t}) Tj ET\n", 720 - i as i32 * 12);
        }
    }
    s += "BT /F1 11 Tf 50 640 Td (Kod blogundan sonra normal metin gelir ve belge boyle surer.) Tj ET\n";
    let md = md_of(&pdf(&[&s], &[], 0), false);
    assert!(md.starts_with("Calistirmak icin `cargo build` komutunu kullanin ve sonucu bekleyin.\r\n\r\n```\r\nfn main() {\r\n    let x = 1;\r\n}\r\n\r\n// son\r\n```\r\n\r\nKod blogundan"), "{md}");
}

/// Madde 4: solundaki dikey çizgiyle alıntı, metinsiz tam genişlik çizgi ayraç, ortasından çizgi geçen yazı üstü çizili olur.
#[test]
fn quote_rule_and_strikethrough_come_from_page_graphics() {
    let mut s = String::from("BT /F1 11 Tf 50 760 Td (Bu normal bir paragraf olarak metnin basinda durur ve devam eder.) Tj ET\n");
    s += "0.3 0.5 0.8 rg 60 700 2 36 re f\n0 g\n";
    s += "BT /F1 11 Tf 72 722 Td (Alinti satiri bir burada baslar ve) Tj ET\nBT /F1 11 Tf 72 708 Td (ikinci satira devam eder.) Tj ET\n";
    s += "0.7 G 1 w 50 660 m 545 660 l S\n0 G\n";
    s += "BT /F1 11 Tf 50 630 Td (Bu ) Tj (eski) Tj ( yeni sozcuk ve altini cizdigimiz ) Tj (metin) Tj ( burada.) Tj ET\n";
    // "Bu " ≈ 17 pt: "eski" x 67..86; cam ortasından geçen çizgi. "metin" altı çizili (tabana yakın): üstü çizili değil.
    s += "0.5 w 67 633 m 86 633 l S\n";
    let md = md_of(&pdf(&[&s], &[], 0), false);
    assert!(md.contains("\r\n\r\n> Alinti satiri bir burada baslar ve ikinci satira devam eder.\r\n\r\n---\r\n\r\nBu ~~eski~~ yeni sozcuk"), "{md}");
    assert!(!md.contains("~~metin~~"), "{md}");
}

/// Madde 5: aynı resim bir kez yazılır, aynı dosyaya bağlanır; her sayfanın üstünde tekrar eden resim ayıklanır.
#[test]
fn identical_images_are_written_once_and_repeated_header_logo_is_dropped() {
    let dir = TestDir::new();
    let logo = |data: Vec<u8>| Img { filter: None, colorspace: "DeviceRGB", size: (2, 2), data, smask: None };
    let same = vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];
    let other = vec![10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120];
    let body = |n: usize| format!("BT /F1 11 Tf 72 500 Td (Sayfa govdesi {n} metni burada yer alir.) Tj ET\n");
    let header = "q 60 0 0 30 50 800 cm /Logo Do Q\n";
    let doc = pdf(&[&format!("{header}{}", body(1)), &format!("{header}{}", body(2)), &format!("{header}{}q 80 0 0 80 100 300 cm /Foto Do Q\n", body(3))], &[("Logo", logo(same.clone())), ("Foto", logo(other))], 0);
    let mut sink = ImageSink::new(&dir.0);
    let pages: Vec<PageModel> = (0..3).map(|i| model_of(&doc, i, &mut sink)).collect();
    assert_eq!(sink.count(), 2, "aynı logo üç sayfada bir dosya");
    let names: Vec<String> = pages.iter().flat_map(|p| p.blocks.iter()).filter_map(|b| if let Block::Image { name, .. } = b { Some(name.clone()) } else { None }).collect();
    assert_eq!(names.len(), 4);
    assert_eq!(names[0], names[1]);
    assert_eq!(names[0], names[2]);
    assert_ne!(names[0], names[3]);
    let on = to_markdown(&pages, &MdOptions { strip_headers: true, images_dir: "img".into() });
    assert!(!on.contains(&names[0]) && on.contains(&names[3]), "{on}");
    let off = to_markdown(&pages, &MdOptions { strip_headers: false, images_dir: "img".into() });
    assert_eq!(off.matches(&names[0]).count(), 3, "{off}");
    assert_eq!(super::rules::kept_images(&pages, true), [names[3].clone()]);
}


// ---- Task 7b düzeltme turu ----

/// Karar 4/7: gerçekten çizilmiş alt çizgi ve yazıdan uzun, ortadan geçen çizgi üstü çizili sayılmaz; yalnız yazı genişliğindeki orta çizgi sayılır.
#[test]
fn underline_and_long_crossing_line_are_not_strikethrough() {
    let mut s = String::new();
    s += "BT /F1 11 Tf 72 700 Td (altini cizili) Tj ET\n0.5 w 72 698.2 m 130 698.2 l S\n";
    s += "BT /F1 11 Tf 72 660 Td (uzun cizgi gecer) Tj ET\n0.5 w 50 663.2 m 545 663.2 l S\n";
    s += "BT /F1 11 Tf 72 620 Td (eski) Tj ET\n0.5 w 72 623.2 m 90 623.2 l S\n";
    let md = md_of(&pdf(&[&s], &[], 0), false);
    assert_eq!(md.matches("~~").count(), 2, "{md}");
    assert!(md.contains("~~eski~~") && md.contains("altini cizili") && md.contains("uzun cizgi gecer"), "{md}");
    assert!(!md.contains("---"), "yazıdan geçen çizgi ayraç değil: {md}");
}

/// Karar 2: kodda sondaki ve içteki boşluklar çıkarılan metinle aynen kalır.
#[test]
fn courier_code_keeps_trailing_and_repeated_spaces() {
    let mut s = String::from("BT /F1 11 Tf 50 760 Td (Kod blogu asagidadir ve bir cumle ile baslar.) Tj ET\n");
    for (i, t) in ["    a  =  1  ", "    b = 2", "    c"].iter().enumerate() {
        s += &format!("BT /F4 10 Tf 60 {} Td ({t}) Tj ET\n", 730 - i as i32 * 12);
    }
    let md = md_of(&pdf(&[&s], &[], 0), false);
    assert!(md.ends_with("```\r\n    a  =  1  \r\n    b = 2\r\n    c\r\n```\r\n"), "{md:?}");
}

/// Karar 3: `re S` ile çizilmiş iki satırlık ızgara tablo olur.
#[test]
fn stroked_rectangle_grid_is_a_table() {
    let mut s = String::from("BT /F1 11 Tf 50 700 Td (Izgara oncesi normal bir paragraf cumlesi yer alir.) Tj ET\n0.6 w\n50 600 330 22 re S\n50 578 330 22 re S\n");
    for (i, row) in [["Ad", "Not"], ["Ali", "30"]].iter().enumerate() {
        for (j, cell) in row.iter().enumerate() {
            s += &format!("BT /F1 11 Tf {} {} Td ({cell}) Tj ET\n", 56 + j * 160, 606 - i as i32 * 22);
        }
    }
    s += "BT /F1 11 Tf 50 520 Td (Izgara sonrasi baska bir paragraf gelir.) Tj ET\n";
    let md = md_of(&pdf(&[&s], &[], 0), false);
    assert!(md.contains("\r\n\r\n| Ad | Not |\r\n| --- | --- |\r\n| Ali | 30 |\r\n\r\nIzgara sonrasi"), "{md}");
}

/// Karar 3: çizgili tablonun hemen üstünde, üst çizgiyi aşan başlık tabloya karışmaz.
#[test]
fn heading_overlapping_a_ruled_table_stays_outside_it() {
    let mut s = String::from("BT /F2 15 Tf 50 641 Td (Tablo basligi) Tj ET\n0.6 w\n");
    for i in 0..4 {
        s += &format!("50 {y} m 380 {y} l S\n", y = 640 - i * 22);
    }
    for (i, row) in [["Ad", "Sayfa"], ["Rapor", "6"], ["Kilavuz", "24"]].iter().enumerate() {
        for (j, cell) in row.iter().enumerate() {
            s += &format!("BT /F1 11 Tf {} {} Td ({cell}) Tj ET\n", 56 + j * 160, 625 - i as i32 * 22);
        }
    }
    let md = md_of(&pdf(&[&s], &[], 0), false);
    assert!(md.starts_with("# Tablo basligi\r\n\r\n| Ad | Sayfa |\r\n| --- | --- |\r\n| Rapor | 6 |\r\n| Kilavuz | 24 |\r\n"), "{md}");
}

/// Karar 4: çerçeve (dört çizgi) içindeki yazı alıntı olmaz, çerçeve kenarları ayraç olmaz.
#[test]
fn frame_drawn_with_four_strokes_is_not_quote_or_rules() {
    let mut s = String::from("BT /F1 11 Tf 50 760 Td (Cerceveden once normal bir paragraf cumlesi var.) Tj ET\n0.6 w\n");
    s += "60 700 m 420 700 l S\n60 660 m 420 660 l S\n60 660 m 60 700 l S\n420 660 m 420 700 l S\n";
    s += "BT /F1 11 Tf 70 680 Td (Cerceve icindeki yazi burada durur.) Tj ET\nBT /F1 11 Tf 50 620 Td (Cerceveden sonra normal bir paragraf cumlesi var.) Tj ET\n";
    let md = md_of(&pdf(&[&s], &[], 0), false);
    assert!(!md.contains("---") && !md.contains("> "), "{md}");
}

/// Karar 6: binlerce ince çizgi + metin olan sayfa hızlı işlenir (hata ayıklama derlemesinde 2 sn altında).
#[test]
fn page_with_thousands_of_short_lines_is_fast() {
    let mut s = String::from("0.3 w\n");
    for i in 0..5000 {
        s += &format!("{} {} m {} {} l S\n", 50 + (i % 10) * 50, 20. + (i / 10) as f32 * 1.4, 110 + (i % 10) * 50, 20. + (i / 10) as f32 * 1.4);
    }
    for i in 0..120 {
        s += &format!("BT /F1 8 Tf 60 {} Td (satir numarasi {i} icin kisa bir metin) Tj ET\n", 780 - i * 6);
    }
    let doc = pdf(&[&s], &[], 0);
    let dir = TestDir::new();
    let start = std::time::Instant::now();
    let m = model_of(&doc, 0, &mut ImageSink::new(&dir.0));
    let md = to_markdown(&[m], &MdOptions { strip_headers: true, images_dir: "img".into() });
    let elapsed = start.elapsed();
    assert!(md.contains("satir numarasi 0 icin"), "{md}");
    assert!(elapsed.as_secs_f32() < 2., "{elapsed:?}");
}
