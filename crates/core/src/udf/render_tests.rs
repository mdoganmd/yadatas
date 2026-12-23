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

/// İlk sayfanın satırları: her biri (karakter, x, y) listesi; x sol kenar boşluğundan ölçülür.
fn chars(c: &UdfContent) -> Vec<(char, f32, f32)> {
    let (_d, out, _) = render(c);
    let doc = Document::open(out.to_str().unwrap()).unwrap();
    let mut all = Vec::new();
    for p in 0..doc.page_count().unwrap() {
        let tp = doc.load_page(p).unwrap().to_text_page(TextPageFlags::empty()).unwrap();
        for block in tp.blocks() {
            for line in block.lines() {
                all.extend(line.chars().filter_map(|ch| Some((ch.char()?, ch.origin().x - c.page.left, ch.origin().y))));
            }
        }
    }
    all
}

fn one(p: Paragraph) -> UdfContent {
    let mut c = content("duz-dilekce.udf");
    c.body = vec![Block::Paragraph(p)];
    c
}

fn para(text: &str, tab_stops: &[(f32, Align)]) -> Paragraph {
    let Block::Paragraph(mut p) = paragraph(text) else { unreachable!() };
    p.tab_stops = tab_stops.to_vec();
    p
}

fn find(all: &[(char, f32, f32)], c: char) -> (f32, f32) {
    let f = all.iter().find(|x| x.0 == c).unwrap_or_else(|| panic!("{c} yok: {all:?}"));
    (f.1, f.2)
}

/// 12 pt genişlik; yerleşik Times-Roman, Times New Roman ile aynı ölçülüdür.
fn width(text: &str) -> f32 {
    super::html::Measure::new(&[]).width(text, 12., false, false, false)
}

fn near(got: f32, want: f32) {
    assert!((got - want).abs() <= 1., "{got} != {want}");
}

#[test]
fn centre_and_right_stops() {
    let all = chars(&one(para("\tQRS TUV", &[(83., Align::Center)])));
    near(find(&all, 'Q').0, 83. - width("QRS TUV") / 2.);
    let all = chars(&one(para("A\tQRS TUV\tZ", &[(300., Align::Right)])));
    near(find(&all, 'Q').0, 300. - width("QRS TUV"));
    // Sağ kenardaki sağ durak satırı kırmaz.
    let c = one(para("A\tQRS TUV", &[(5000., Align::Right)]));
    let all = chars(&c);
    near(find(&all, 'Q').0, c.page.width_pt - c.page.left - c.page.right - width("QRS TUV"));
    assert_eq!(find(&all, 'Q').1, find(&all, 'A').1);
}

#[test]
fn five_points_past_the_last_stop_and_72_without_tabset() {
    let all = chars(&one(para("No\t\t\t:", &[(63., Align::Left)])));
    near(find(&all, ':').0, 73.);
    let all = chars(&one(para("Borc\t:", &[])));
    near(find(&all, ':').0, 72.);
}

#[test]
fn forty_two_tabs_stay_on_the_line() {
    let text = format!("\tQRS{}XYZ", "\t".repeat(42));
    let all = chars(&one(para(&text, &[(83., Align::Center)])));
    let (x, y) = find(&all, 'X');
    near(x, 83. + width("QRS") / 2. + 5. * 42.);
    assert_eq!(y, find(&all, 'Q').1);
}

#[test]
fn thousands_of_tabs_keep_text_on_the_page() {
    for stops in [&[][..], &[(83., Align::Center)], &[(5000., Align::Left)], &[(5000., Align::Right)]] {
        let text = format!("QRS{}XYZ{}\tJKW", "\t".repeat(3000), " uzun metin".repeat(50));
        let mut c = one(para(&text, stops));
        let inner = c.page.width_pt - c.page.left - c.page.right;
        let cell = vec![Block::Paragraph(para(&format!("M{}N", "\t".repeat(3000)), stops))];
        c.body.push(Block::Table(Table { rows: vec![vec![cell]], border: false }));
        let started = std::time::Instant::now();
        let all = chars(&c);
        assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
        for ch in ['X', 'Y', 'Z', 'J', 'W', 'M', 'N'] {
            let (x, y) = find(&all, ch);
            assert!(x >= -1. && x <= inner && y > 0. && y < c.page.height_pt, "{ch} {x},{y} {stops:?}");
        }
    }
}

#[test]
fn justified_paragraph_with_tab_keeps_label_unstretched() {
    let text = format!("AA BB\t:{}", " uzun kelime".repeat(30));
    let mut p = para(&text, &[(100., Align::Left)]);
    p.align = Align::Justify;
    let c = one(p);
    let inner = c.page.width_pt - c.page.left - c.page.right;
    let all = chars(&c);
    near(find(&all, 'B').0, width("AA "));
    near(find(&all, ':').0, 100.);
    let first = find(&all, ':').1;
    let end = all.iter().filter(|x| x.2 == first && x.0 != ' ').map(|x| x.1 + width(&x.0.to_string())).fold(0f32, f32::max);
    near(end, inner);
}

fn item(text: &str, marker: &str, indent: f32) -> Paragraph {
    Paragraph { marker: Some(marker.into()), left_indent: indent, ..para(text, &[]) }
}

#[test]
fn list_marker_is_centred_before_the_text() {
    for align in [Align::Left, Align::Justify] {
        for marker in ["1-", "10-"] {
            let p = Paragraph { align, ..item(&format!("QRS{}", " uzun kelime".repeat(30)), marker, 25.) };
            let all = chars(&one(p));
            near(all[0].1 + width(marker) / 2., 12.5);
            assert_eq!(all[0].0, '1');
            near(find(&all, 'Q').0, 25.);
            assert_eq!(find(&all, 'Q').1, all[0].2);
            let second = all.iter().find(|x| x.2 > all[0].2 + 1.).unwrap();
            near(second.1, 25.);
        }
    }
    // Geniş im: kenardan taşmaz, metinle arada boşluk kalır.
    let all = chars(&one(item("QRS", "888-", 25.)));
    assert!(all[0].1 >= -0.1 && all[0].1 + width("888-") <= 23.5, "{all:?}");
    near(find(&all, 'Q').0, 25.);
    // Dar girinti: im ve boşluk metnin önünde.
    let all = chars(&one(item("QRS", "1-", 10.)));
    near(all[0].1, 10.);
    near(find(&all, 'Q').0, 10. + width("1- "));
    // İlk satır girintisi metnin yerini korur, im yerinde kalır.
    let all = chars(&one(Paragraph { first_line: 20., ..item("QRS", "1-", 25.) }));
    near(all[0].1 + width("1-") / 2., 12.5);
    near(find(&all, 'Q').0, 45.);
    // Boş numaralı paragraf imini gösterir.
    assert_eq!(chars(&one(item("\n", "7-", 25.))).iter().map(|x| x.0).collect::<String>().trim(), "7-");
}

/// Belgenin metni, boşluklar (nbsp dahil) teke indirilmiş.
fn words(c: &UdfContent) -> String {
    let (_d, out, _) = render(c);
    all_text(&out).split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn tabs_that_cannot_advance_still_separate_words() {
    assert_eq!(words(&one(para("etiket\t1.250,00", &[(10., Align::Right)]))), "etiket 1.250,00");
    let want: Vec<String> = (0..41).map(|i| format!("k{i}")).collect();
    let mut c = content("duz-dilekce.udf");
    c.body = vec![Block::Table(Table { rows: vec![vec![vec![Block::Paragraph(para(&want.join("\t"), &[]))]]], border: false })];
    assert_eq!(words(&c), want.join(" "));
}

fn xml_doc(text: &str, elements: &str) -> UdfContent {
    super::parse::parse_content(&format!("<template><content><![CDATA[{text}]]></content><elements>{elements}</elements></template>")).unwrap()
}

/// Numaralı paragraf; `at` metindeki (UTF-16) aralıktır.
fn numbered(at: (usize, usize), extra: &str) -> String {
    format!("<paragraph Numbered=\"true\" ListId=\"1\" ListLevel=\"1\" NumberType=\"NUMBER_TYPE_NUMBER_TRE\" LeftIndent=\"25.0\" {extra}><content startOffset=\"{}\" length=\"{}\"/></paragraph>", at.0, at.1)
}

#[test]
fn header_tabs_and_lists_and_marker_in_cell() {
    // "UST\tSAG" üst bilgide, "HUCRE" tablo hücresinde, "GOVDE" gövdede.
    let elements = format!(
        "<header>{}</header><table><row><cell>{}</cell><cell><paragraph/></cell></row></table>{}",
        numbered((0, 7), "TabSet=\"200:0:0\""),
        numbered((7, 5), ""),
        numbered((12, 5), "")
    );
    let c = xml_doc("UST\tSAGHUCREGOVDE", &elements);
    let all = chars(&c);
    near(find(&all, 'A').0, 200. + width("S"));
    let (_d, out, _) = render(&c);
    let text = all_text(&out).split_whitespace().collect::<Vec<_>>().join(" ");
    for want in ["1- UST SAG", "1- HUCRE", "2- GOVDE"] {
        assert!(text.contains(want), "{want}: {text}");
    }
    let (h, one) = (find(&all, 'H'), all.iter().filter(|x| x.0 == '1').find(|x| (x.2 - find(&all, 'H').1).abs() < 1.));
    assert!(one.is_some_and(|m| m.1 < h.0), "{all:?}");
}

#[test]
fn search_and_markdown_export_of_numbered_tabbed_document() {
    let text = "AA BB\t: Metin\nIkinci satir\n";
    let elements = format!("{}{}", numbered((0, 14), "TabSet=\"120:0:0\" Alignment=\"3\""), numbered((14, 13), "SpaceAbove=\"12\""));
    let (_d, out, _) = render(&xml_doc(text, &elements));
    let doc = crate::Document::open(&out, None).unwrap();
    for needle in ["AA BB", "1- AA", "Metin"] {
        assert_eq!(doc.search_page(0, needle, 10).unwrap().len(), 1, "{needle}");
    }
    drop(doc);
    let input = crate::batch_compress::PdfInput { path: out.clone(), password: None };
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    crate::export_text::export_pdfs(vec![input], crate::export_text::TextExport::Markdown { strip_headers: false }, None, None, &cancel, |_| {});
    let md = std::fs::read_to_string(out.with_extension("md")).unwrap();
    // Dışa aktarma, arasında boşluk olmayan satırları düz paragraflarda da birleştirir: ikinciye SpaceAbove verildi.
    let lines: Vec<String> = md.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect();
    assert_eq!(lines, ["1- AA BB : Metin", "2- Ikinci satir"], "{md:?}");
}
