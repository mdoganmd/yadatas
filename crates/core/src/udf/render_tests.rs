use super::render::{render_udf_with, UdfFonts};
use super::*;
use crate::md_pdf::RenderStats;
use mupdf::{Document, MetadataName, TextPageFlags};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("yadatas-udf-{}-{}", std::process::id(), COUNTER.fetch_add(1, Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn pdf(&self) -> PathBuf {
        self.0.join("out.pdf")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fx(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/udf-sentetik").join(name)
}

fn content(name: &str) -> UdfContent {
    read_package(&fx(name)).unwrap_or_else(|e| panic!("{name}: {e}")).content
}

fn render(c: &UdfContent) -> (Dir, PathBuf, RenderStats) {
    let dir = Dir::new();
    let out = dir.pdf();
    let stats = render_udf(c, &UdfMeta::default(), &out, "t", &AtomicBool::new(false), None).unwrap();
    (dir, out, stats)
}

fn page_text(path: &PathBuf, page: i32) -> String {
    let doc = Document::open(path.to_str().unwrap()).unwrap();
    doc.load_page(page).unwrap().to_text_page(TextPageFlags::empty()).unwrap().to_text().unwrap()
}

fn all_text(path: &PathBuf) -> String {
    let n = Document::open(path.to_str().unwrap()).unwrap().page_count().unwrap();
    (0..n).map(|p| page_text(path, p)).collect()
}

fn paragraph(text: &str) -> Block {
    let run = Run { kind: RunKind::Text, text: text.into(), bold: false, italic: false, underline: false, size: None, family: None, color: None };
    Block::Paragraph(Paragraph { runs: vec![run], ..Default::default() })
}

#[test]
fn plain_petition_one_page() {
    let (_d, out, stats) = render(&content("duz-dilekce.udf"));
    assert_eq!(stats.pages, 1);
    let doc = Document::open(out.to_str().unwrap()).unwrap();
    let b = doc.load_page(0).unwrap().bounds().unwrap();
    assert_eq!((b.x1 - b.x0, b.y1 - b.y0), (595., 842.));
    assert!(all_text(&out).contains("MAHKEMES"));
}

#[test]
fn turkish_glyphs_survive() {
    let (_d, out, _) = render(&content("turkce.udf"));
    assert!(all_text(&out).contains("ğüşıöçİĞÜŞÖÇ"));
}

#[test]
fn tab_columns_align() {
    let (_d, out, _) = render(&content("sekmeli.udf"));
    let doc = Document::open(out.to_str().unwrap()).unwrap();
    let tp = doc.load_page(0).unwrap().to_text_page(TextPageFlags::empty()).unwrap();
    let mut xs = Vec::new();
    for block in tp.blocks() {
        for line in block.lines() {
            if let Some(c) = line.chars().find(|c| c.char() == Some(':')) {
                xs.push(c.origin().x);
            }
        }
    }
    assert_eq!(xs.len(), 3, "{xs:?}");
    let (min, max) = xs.iter().fold((f32::MAX, f32::MIN), |(lo, hi), x| (lo.min(*x), hi.max(*x)));
    assert!(max - min <= 4., "{xs:?}");
    // İlk durak 70 pt: iki durak değil, bir durak ilerler.
    let c = content("sekmeli.udf");
    assert!((xs[0] - (c.page.left + 70.)).abs() <= 4., "{xs:?}");
}

#[test]
fn header_from_start_page_and_numbers() {
    let (_d, out, stats) = render(&content("ust-alt-bilgi.udf"));
    assert_eq!(stats.pages, 3);
    assert!(!page_text(&out, 0).contains("Esas No"));
    assert!(page_text(&out, 1).contains("Esas No"));
    assert!(page_text(&out, 2).contains("Esas No"));
    for p in 0..3 {
        let t = page_text(&out, p);
        assert!(t.contains(&format!("{} / 3", p + 1)), "page {p}: {t}");
    }
}

#[test]
fn tables_and_image_render() {
    let (_d, out, _) = render(&content("tablolu.udf"));
    let t = all_text(&out);
    assert!(t.contains("Sağ alt") && t.contains("Etiket"), "{t}");
    let (_d, _out, stats) = render(&content("resimli.udf"));
    assert_eq!(stats.pages, 1);
}

#[test]
fn long_document_and_big_image() {
    let mut c = content("duz-dilekce.udf");
    c.body = (0..6000).map(|i| paragraph(&format!("Satır {i}: uydurma metin ğüşıöç."))).collect();
    // Gürültülü resim: PNG ~5 MB, sayfadan büyük.
    let (w, h) = (1600u32, 1100u32);
    let mut state = 12345u32;
    let img = image::RgbImage::from_fn(w, h, |_, _| {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        image::Rgb([(state >> 8) as u8, (state >> 16) as u8, (state >> 24) as u8])
    });
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    assert!(png.len() > 4_000_000, "{}", png.len());
    c.body.insert(10, Block::Image(ImageBlock { png, align: Align::Left }));
    let started = std::time::Instant::now();
    let (_d, _out, stats) = render(&c);
    let took = started.elapsed();
    eprintln!("long: {} pages in {took:?}", stats.pages);
    assert!(stats.pages >= 100, "{}", stats.pages);
    assert!(took.as_secs() < 20, "{took:?}");
}

fn corrupt(blocks: &mut [Block]) {
    for b in blocks {
        match b {
            Block::Image(i) => i.png = b"\x89PNG not really".to_vec(),
            Block::Table(t) => t.rows.iter_mut().flatten().for_each(|cell| corrupt(cell)),
            Block::Paragraph(_) => {}
        }
    }
}

#[test]
fn broken_image_is_skipped() {
    let mut c = content("resimli.udf");
    corrupt(&mut c.body);
    let (_d, out, _) = render(&c);
    assert!(!all_text(&out).trim().is_empty());
}

#[test]
fn metadata_written() {
    let dir = Dir::new();
    let out = dir.pdf();
    let meta = UdfMeta {
        subject: Some("E-imzalı UDF'den çevrildi; imza PDF'te geçerli değildir".into()),
        keywords: Some("Mehmet Demir 07.05.2026 14:32; Doğrulama kodu: AB12CD34".into()),
    };
    render_udf(&content("duz-dilekce.udf"), &meta, &out, "Başlık", &AtomicBool::new(false), None).unwrap();
    let doc = Document::open(out.to_str().unwrap()).unwrap();
    assert_eq!(doc.metadata(MetadataName::Subject).unwrap(), meta.subject.unwrap());
    assert_eq!(doc.metadata(MetadataName::Keywords).unwrap(), meta.keywords.unwrap());
    assert_eq!(doc.metadata(MetadataName::Title).unwrap(), "Başlık");
}

#[test]
fn missing_times_falls_back() {
    let empty = Dir::new();
    let dir = Dir::new();
    let out = dir.pdf();
    render_udf_with(&content("turkce.udf"), &UdfMeta::default(), &out, "t", &AtomicBool::new(false), None, &UdfFonts::load(&empty.0)).unwrap();
    assert!(all_text(&out).contains("ğüşıöçİĞÜŞÖÇ"));
    // Alt bilgili belge de yedek Arial ile çizilir.
    let out2 = dir.0.join("two.pdf");
    render_udf_with(&content("ust-alt-bilgi.udf"), &UdfMeta::default(), &out2, "t", &AtomicBool::new(false), None, &UdfFonts::load(&empty.0)).unwrap();
    assert!(page_text(&out2, 0).contains("1 / "));
}

#[test]
fn cancel_leaves_no_file() {
    let dir = Dir::new();
    let out = dir.pdf();
    let r = render_udf(&content("duz-dilekce.udf"), &UdfMeta::default(), &out, "t", &AtomicBool::new(true), None);
    assert_eq!(r.unwrap_err(), CoreError::Cancelled);
    assert!(!out.exists());
}

#[test]
fn existing_target_is_refused() {
    let dir = Dir::new();
    let out = dir.pdf();
    std::fs::write(&out, b"x").unwrap();
    let r = render_udf(&content("duz-dilekce.udf"), &UdfMeta::default(), &out, "t", &AtomicBool::new(false), None);
    assert_eq!(r.unwrap_err(), CoreError::TargetExists);
}

#[test]
fn footer_blocks_on_every_page() {
    let mut c = content("ust-alt-bilgi.udf");
    c.footer.as_mut().unwrap().blocks = vec![paragraph("Alt bilgi metni")];
    let (_d, out, stats) = render(&c);
    assert!(stats.pages >= 3);
    for p in 0..stats.pages as i32 {
        let t = page_text(&out, p);
        assert!(t.contains("Alt bilgi metni") && t.contains(&format!("{} / {}", p + 1, stats.pages)), "page {p}: {t}");
    }
}

#[test]
fn no_room_page_is_open_failed() {
    let mut c = content("duz-dilekce.udf");
    c.page.left = 400.0;
    c.page.right = 400.0;
    let dir = Dir::new();
    let e = render_udf(&c, &UdfMeta::default(), &dir.pdf(), "t", &AtomicBool::new(false), None).unwrap_err();
    assert_eq!(e, CoreError::UdfOpenFailed);
}
