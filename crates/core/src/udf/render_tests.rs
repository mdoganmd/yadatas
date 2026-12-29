use super::render::{render_udf_with, UdfFonts, CHECK_HOOK, DROP_WORD};
use super::*;
use crate::md_pdf::RenderStats;
use crate::CoreError;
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
    // Testlerdeki her belge tam çıkar; eksik beklenenler `incomplete` ile dizilir.
    assert!(!stats.incomplete);
    (dir, out, stats)
}

fn incomplete(c: &UdfContent) -> bool {
    let dir = Dir::new();
    render_udf(c, &UdfMeta::default(), &dir.pdf(), "t", &AtomicBool::new(false), None).unwrap().incomplete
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
    // Örnekte bir emoji var: `render`'ın "tam" beklentisi bu belgeye uymaz.
    let dir = Dir::new();
    let out = dir.pdf();
    render_udf(&content("turkce.udf"), &UdfMeta::default(), &out, "t", &AtomicBool::new(false), None).unwrap();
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
    assert!(max - min <= 0.2, "{xs:?}");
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
            Block::Table(t) => t.rows.iter_mut().flat_map(|r| &mut r.cells).for_each(|cell| corrupt(cell)),
            Block::Paragraph(_) => {}
        }
    }
}

#[test]
fn broken_image_is_skipped() {
    let mut c = content("resimli.udf");
    corrupt(&mut c.body);
    let dir = Dir::new();
    let out = dir.pdf();
    let stats = render_udf(&c, &UdfMeta::default(), &out, "t", &AtomicBool::new(false), None).unwrap();
    assert!(stats.incomplete && !all_text(&out).trim().is_empty());
}

#[test]
fn broken_image_in_header_or_footer_is_missing() {
    let broken = || Block::Image(ImageBlock { png: b"\x89PNG not really".to_vec(), align: Align::Left });
    let mut c = content("ust-alt-bilgi.udf");
    c.header.as_mut().unwrap().blocks.push(broken());
    assert!(incomplete(&c));
    let mut c = content("ust-alt-bilgi.udf");
    c.footer.as_mut().unwrap().blocks = vec![broken()];
    assert!(incomplete(&c));
}

/// Beklenen ile bulunan harf sayısı birebir: pay olsaydı tek harfin kaybı fark edilmezdi.
#[test]
fn one_lost_letter_is_noticed() {
    let mut c = content("ust-alt-bilgi.udf");
    let mut s = Src::default();
    let (a, b) = (s.par("sol"), s.par("sag"));
    let cells = xml_doc(&s.0, &table("border=\"borderCell\"", &[row("", &[cell(&a), cell(&b)])]));
    c.body = (0..120).map(|i| paragraph(&format!("Satir {i} uydurma metin"))).collect();
    c.body.push(Block::Paragraph(item("madde", "1-", 25.)));
    c.body.extend(cells.body);
    c.body.push(paragraph("\u{3a9}"));
    c.footer.as_mut().unwrap().blocks = vec![paragraph("Alt bilgi metni")];
    let (_d, _, stats) = render(&c);
    assert!(stats.pages >= 3, "{}", stats.pages);
    DROP_WORD.with(|w| *w.borrow_mut() = Some("\u{3a9}".into()));
    let got = incomplete(&c);
    DROP_WORD.with(|w| *w.borrow_mut() = None);
    assert!(got);
}

#[test]
fn metadata_written() {
    let dir = Dir::new();
    let out = dir.pdf();
    let meta = UdfMeta {
        subject: Some("E-imzalı UDF'den çevrildi; imza PDF'te geçerli değildir".into()),
        keywords: Some("Mehmet Demir 07.05.2026 14:32; Doğrulama kodu: AB12CD34".into()),
        ..Default::default()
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
fn labels_align_after_tab() {
    let labels = ["Davacı", "Vekili", "DAVACI", "AVUKAT", "YAZIM TARİHİ"];
    let mut c = content("duz-dilekce.udf");
    c.body = labels.iter().map(|l| Block::Paragraph(para(&format!("{l}\t:"), &[(150., Align::Left)]))).collect();
    let xs: Vec<f32> = chars(&c).iter().filter(|x| x.0 == ':').map(|x| x.1).collect();
    assert_eq!(xs.len(), labels.len(), "{xs:?}");
    let (min, max) = xs.iter().fold((f32::MAX, f32::MIN), |(lo, hi), x| (lo.min(*x), hi.max(*x)));
    assert!(max - min <= 0.2, "{xs:?}");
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
        c.body.push(Block::Table(Table { rows: vec![Row { cells: vec![cell], spans: Vec::new(), min_height: 0. }], border: false }));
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
    c.body = vec![Block::Table(Table { rows: vec![Row { cells: vec![vec![Block::Paragraph(para(&want.join("\t"), &[]))]], spans: Vec::new(), min_height: 0. }], border: false })];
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

// --- Tablolar (1.0.9 Görev 1) ---

/// `words`'ü art arda metne yazar; dönen paragraflar her birinin aralığını gösterir.
#[derive(Default)]
struct Src(String);

impl Src {
    fn par(&mut self, words: &str) -> String {
        let at = self.0.encode_utf16().count();
        self.0.push_str(words);
        format!("<paragraph><content startOffset=\"{at}\" length=\"{}\"/></paragraph>", words.encode_utf16().count())
    }
}

fn cell(inner: &str) -> String {
    format!("<cell>{inner}</cell>")
}

fn row(attrs: &str, cells: &[String]) -> String {
    format!("<row {attrs}>{}</row>", cells.concat())
}

fn table(attrs: &str, rows: &[String]) -> String {
    format!("<table {attrs}>{}</table>", rows.concat())
}

/// Sayfa sınırının içinde kalan metin, sözcük sözcük.
fn visible(c: &UdfContent) -> (Vec<String>, u32) {
    let (_d, out, stats) = render(c);
    let doc = Document::open(out.to_str().unwrap()).unwrap();
    let mut words = Vec::new();
    for p in 0..doc.page_count().unwrap() {
        let page = doc.load_page(p).unwrap();
        let b = page.bounds().unwrap();
        for block in page.to_text_page(TextPageFlags::empty()).unwrap().blocks() {
            for line in block.lines() {
                let inside = line.chars().filter(|ch| {
                    let o = ch.origin();
                    o.x >= b.x0 && o.x < b.x1 && o.y >= b.y0 && o.y <= b.y1
                });
                let text: String = inside.filter_map(|ch| ch.char()).collect();
                words.extend(text.split_whitespace().map(str::to_string));
            }
        }
    }
    (words, stats.pages)
}

fn missing(c: &UdfContent, want: &[String]) -> (Vec<String>, u32) {
    let (got, pages) = visible(c);
    let got: std::collections::HashSet<_> = got.into_iter().collect();
    (want.iter().filter(|w| !got.contains(*w)).cloned().collect(), pages)
}

fn numbered_words(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}{i}")).collect()
}

#[test]
fn nested_table_keeps_every_word() {
    let mut s = Src::default();
    let (left, right) = (numbered_words("l", 30), numbered_words("r", 30));
    let a = s.par(&left.join(" "));
    let b = s.par("1");
    let c = s.par(&format!("X {}", right.join(" ")));
    let inner = table("columnSpans=\"1,30\"", &[row("", &[cell(&b), cell(&c)])]);
    let doc = xml_doc(&s.0, &table("columnSpans=\"91,109\"", &[row("", &[cell(&a), cell(&inner)])]));
    let mut want = [left, right].concat();
    want.push("1".into());
    assert_eq!(missing(&doc, &want).0, Vec::<String>::new());
    let width = doc.page.width_pt - doc.page.left - doc.page.right;
    let x = find(&chars(&doc), 'X').0;
    let at = width * 91. / 200. + width * 109. / 200. / 31.;
    assert!((x - at).abs() <= 3., "{x} != {at}");
}

fn second_cell_x(table_attrs: &str, row_attrs: &str) -> (f32, f32) {
    let mut s = Src::default();
    let (a, b) = (s.par("AA"), s.par("Q"));
    let c = xml_doc(&s.0, &table(table_attrs, &[row(row_attrs, &[cell(&a), cell(&b)])]));
    let width = c.page.width_pt - c.page.left - c.page.right;
    (find(&chars(&c), 'Q').0, width)
}

#[test]
fn spans_fall_back_to_equal() {
    for spans in ["", "columnSpans=\"0,5\"", "columnSpans=\"-1,2\"", "columnSpans=\"a,b\"", "columnSpans=\"1,2,3\""] {
        for (t, r) in [(spans, ""), ("", spans)] {
            let (x, width) = second_cell_x(t, r);
            near(x, width / 2.);
        }
    }
}

#[test]
fn row_spans_win_over_table_spans() {
    let (x, width) = second_cell_x("columnSpans=\"3,1\"", "columnSpans=\"1,3\"");
    near(x, width / 4.);
    // Geçersiz satır oranı tablonunkine düşer.
    let (x, width) = second_cell_x("columnSpans=\"3,1\"", "columnSpans=\"0,1\"");
    near(x, width * 3. / 4.);
}

#[test]
fn row_height_is_a_minimum() {
    let gap = |attrs: &str, first: &str| {
        let mut s = Src::default();
        let a = s.par(first);
        let b = s.par("Q");
        let c = xml_doc(&s.0, &format!("{}{b}", table("", &[row(attrs, &[cell(&a)])])));
        let all = chars(&c);
        find(&all, 'Q').1 - find(&all, 'A').1
    };
    assert!(gap("height=\"100\"", "A") >= 100.);
    let long = format!("A{}", " uzun kelime".repeat(100));
    near(gap("height=\"20\"", &long), gap("", &long));
}

#[test]
fn row_taller_than_a_page_is_stacked() {
    let words = numbered_words("w", 900);
    for (nested, per) in [(false, 900), (false, 30), (true, 900), (true, 30)] {
        let mut s = Src::default();
        let before = s.par("ONCE");
        let long: String = words.chunks(per).map(|c| s.par(&c.join(" "))).collect();
        let (side, other) = (s.par("yan"), s.par("dis"));
        let after = s.par("SONRA");
        let inner = table("", &[row("", &[cell(&long), cell(&side)])]);
        let body = if nested { table("", &[row("", &[cell(&other), cell(&inner)])]) } else { inner };
        let c = xml_doc(&s.0, &format!("{before}{body}{after}"));
        let mut want = words.clone();
        want.extend(["ONCE", "SONRA", "yan"].map(String::from));
        if nested {
            want.push("dis".into());
        }
        let (lost, pages) = missing(&c, &want);
        assert!(lost.is_empty() && pages >= 2, "nested={nested} per={per} pages={pages} lost={}", lost.len());
        let got = visible(&c).0;
        assert_eq!((got.first().map(String::as_str), got.last().map(String::as_str)), (Some("ONCE"), Some("SONRA")), "nested={nested} per={per}");
    }
}

#[test]
fn long_word_breaks_inside_cell() {
    let mut s = Src::default();
    let a = s.par(&"m".repeat(120));
    let b = s.par("Q");
    let mut c = xml_doc(&s.0, &table("columnSpans=\"1,1\"", &[row("", &[cell(&a), cell(&b)])]));
    c.page.left = (c.page.width_pt - 200.) / 2.;
    c.page.right = c.page.left;
    let all = chars(&c);
    assert_eq!(all.iter().filter(|x| x.0 == 'm').count(), 120);
    assert!(all.iter().filter(|x| x.0 == 'm').all(|x| x.1 >= -0.1 && x.1 + width("m") <= 100.5), "{all:?}");
}

#[test]
fn bordered_rows_share_one_line() {
    let mut s = Src::default();
    let rows: Vec<String> = ["A", "B"].iter().map(|w| row("", &[cell(&s.par(w)), cell(&s.par(w))])).collect();
    let c = xml_doc(&s.0, &table("border=\"borderCell\"", &rows));
    let (_d, out, _) = render(&c);
    let doc = Document::open(out.to_str().unwrap()).unwrap();
    let scale = 300. / 72.;
    let pix = doc.load_page(0).unwrap().to_pixmap(&mupdf::Matrix::new_scale(scale, scale), &mupdf::Colorspace::device_gray(), false, false).unwrap();
    // Sol hücrenin ortasından dikey bir tarama: yazının sağında kalan sütun yalnız yatay çizgileri keser.
    let x = ((c.page.left + 100.) * scale) as usize;
    let (stride, samples) = (pix.stride() as usize, pix.samples());
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for y in 0..pix.height() as usize {
        if samples[y * stride + x] < 160 {
            match runs.last_mut() {
                Some(r) if r.1 + 1 == y => r.1 = y,
                _ => runs.push((y, y)),
            }
        }
    }
    // Üst çizgi, satır sınırı, alt çizgi; hiçbiri çift değil.
    assert_eq!(runs.len(), 3, "{runs:?}");
    // Satır sınırı dış çizgiden kalın değil: üst üste iki çizgi iki katı kalın çıkar.
    assert!(runs.iter().all(|r| r.1 - r.0 < 4) && runs[1].1 - runs[1].0 <= runs[0].1 - runs[0].0, "{runs:?}");
}

#[test]
fn hostile_tables_stop() {
    let started = std::time::Instant::now();
    let nest = |mut inner: String, attrs: &str| {
        for _ in 0..80 {
            inner = table(attrs, &[row("", &[cell(&inner)])]);
        }
        inner
    };
    let none = Vec::<String>::new();

    let mut s = Src::default();
    let short = s.par("derin");
    let c = xml_doc(&s.0, &nest(short, "border=\"borderCell\""));
    assert_eq!(missing(&c, &["derin".into()]).0, none);

    // Sayfa sonuna denk gelen iç içe tablo; sayfadan uzun paragraf.
    let mut s = Src::default();
    let lead: String = (0..60).map(|_| s.par("dolgu")).collect();
    let words = numbered_words("w", 900);
    let long = s.par(&words.join(" "));
    let c = xml_doc(&s.0, &format!("{lead}{}", nest(long, "")));
    assert_eq!(missing(&c, &words).0, none);

    let mut s = Src::default();
    let rows: Vec<String> = (0..300).map(|i| row("", &[cell(&s.par(&format!("s{i} {}", "uzun ".repeat(900))))])).collect();
    let c = xml_doc(&s.0, &table("", &rows));
    let got = visible(&c).0;
    let found: std::collections::HashSet<&str> = got.iter().map(String::as_str).collect();
    assert!((0..300).all(|i| found.contains(format!("s{i}").as_str())));
    assert_eq!(got.iter().filter(|w| *w == "uzun").count(), 300 * 900);
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());

    // XML derinlik sınırı.
    let deep = "<table><row><cell>".repeat(300) + &"</cell></row></table>".repeat(300);
    let xml = format!("<template><content><![CDATA[]]></content><elements>{deep}</elements></template>");
    assert_eq!(super::parse::parse_content(&xml).unwrap_err(), CoreError::UdfOpenFailed);
}

/// Art arda, aralarında boşluk olmayan parçalardan tek paragraf.
fn joined(s: &mut Src, pieces: &[String]) -> String {
    let mut out = String::from("<paragraph>");
    for p in pieces {
        let at = s.0.encode_utf16().count();
        s.0.push_str(p);
        out.push_str(&format!("<field size=\"9\" startOffset=\"{at}\" length=\"{}\"/>", p.len()));
    }
    out + "</paragraph>"
}

#[test]
fn joined_word_breaks_between_runs() {
    let check = |pieces: &[String]| {
        let mut s = Src::default();
        let (a, one, word) = (s.par("A"), s.par("1"), joined(&mut s, pieces));
        let inner = table("columnSpans=\"1,30\"", &[row("", &[cell(&one), cell(&word)])]);
        let c = xml_doc(&s.0, &table("columnSpans=\"91,109\"", &[row("", &[cell(&a), cell(&inner)])]));
        let width = c.page.width_pt - c.page.left - c.page.right;
        let all = chars(&c);
        let letters: Vec<_> = all.iter().filter(|x| ('a'..='e').contains(&x.0) || x.0 == 'm').collect();
        assert_eq!(letters.iter().map(|x| x.0).collect::<String>(), pieces.concat());
        assert!(letters.iter().all(|x| x.1 < width - 2.), "{letters:?}");
    };
    check(&["a", "b", "c", "d", "e"].map(|l| l.repeat(18)));
    // Her parça satırı tam doldurur: parça sınırında tek harflik yer bile kalmaz.
    let page = xml_doc("", "").page;
    let cell_width = (page.width_pt - page.left - page.right) * 109. / 200. * 30. / 31.;
    let fill = (cell_width / (width("m") * 9. / 12.)) as usize;
    check(&["m".repeat(fill), "m".repeat(fill), "m".repeat(fill)]);

    // Sığan birleşik sözcük bölünmez.
    let mut s = Src::default();
    let word = joined(&mut s, &["ab".into(), "cd".into(), "ef".into()]);
    let all = chars(&xml_doc(&s.0, &word));
    assert_eq!(all.iter().map(|x| x.0).collect::<String>(), "abcdef");
    assert!(all.iter().all(|x| x.2 == all[0].2), "{all:?}");
}

#[test]
fn over_long_word_breaks_outside_tables() {
    let long = "m".repeat(120);
    let check = |c: &UdfContent| {
        let width = c.page.width_pt - c.page.left - c.page.right;
        let all = chars(c);
        let ms: Vec<_> = all.iter().filter(|x| x.0 == 'm').collect();
        assert_eq!(ms.len(), 120);
        assert!(ms.iter().all(|x| x.1 >= -0.1 && x.1 + self::width("m") <= width + 0.5), "{ms:?}");
    };
    check(&one(para(&long, &[])));
    // Sayfadan uzun satır düz yazılır.
    let mut s = Src::default();
    let (a, b) = (s.par(&long), s.par(&"uzun ".repeat(900)));
    check(&xml_doc(&s.0, &table("", &[row("", &[cell(&format!("{a}{b}"))])])));
}

#[test]
fn row_with_too_many_cells_is_stacked() {
    let mut s = Src::default();
    let words = numbered_words("h", 100);
    let cells: Vec<String> = words.iter().map(|w| cell(&s.par(w))).collect();
    let c = xml_doc(&s.0, &table("border=\"borderCell\"", &[row("", &cells)]));
    assert_eq!(missing(&c, &words).0, Vec::<String>::new());
}

#[test]
fn flat_outer_row_renumbers_the_tables() {
    let mut s = Src::default();
    let inner = table("", &[row("", &[cell(&s.par("ic"))])]);
    let c = xml_doc(&s.0, &table("", &[row("", &[cell(&inner)])]));
    let mut measure = super::html::Measure::new(&[]);
    let mut images = crate::md_pdf::StoryImages::new();
    let mut builder = super::html::HtmlBuilder::new(&mut measure, &mut images, 400.);
    builder.blocks(&c.body);
    // Numara hücre içeriğinden önce verilir: dış satır 0, iç satır 1.
    assert_eq!(builder.table_rows, [0, 1]);
    let mut builder = super::html::HtmlBuilder::new(&mut measure, &mut images, 400.);
    builder.flat.insert(0);
    builder.blocks(&c.body);
    assert_eq!(builder.table_rows, [1]);
}

// --- Eksik metin denetimi (1.0.9 Görev 2) ---

#[test]
fn synthetic_samples_are_complete() {
    let mut checked = 0;
    for entry in std::fs::read_dir(fx("")).unwrap() {
        let path = entry.unwrap().path();
        if let Ok(package) = read_package(&path) {
            // Doğrulama kodu da verilir: damgalı yerleşim de sınanır.
            let meta = UdfMeta { verify_code: package.verify_code, ..Default::default() };
            let dir = Dir::new();
            let stats = render_udf(&package.content, &meta, &dir.pdf(), "t", &AtomicBool::new(false), None).unwrap();
            // turkce.udf'de hiçbir yazı tipimizin çizemediği bir emoji var: eksik sayılması doğru.
            assert_eq!(stats.incomplete, path.ends_with("turkce.udf"), "{}", path.display());
            checked += 1;
        }
    }
    assert!(checked >= 13, "{checked}");
    for name in ["ic-ice-tablo.udf", "karar.udf"] {
        assert!(fx(name).exists(), "{name}");
    }
}

#[test]
fn look_alike_letters_are_not_missing() {
    let c = one(para("g\u{306} µ Ω · \u{2010} - ﬁ a\u{ad}b c\u{200b}d fiil afla \u{202a}e\u{202c} \u{2066}f\u{2069} \u{61c}\u{2062}\u{fe0f}\u{fffc}", &[]));
    assert!(!incomplete(&c));
}

#[test]
fn glyphless_character_is_missing() {
    assert!(incomplete(&one(para("Merhaba \u{1F600}", &[]))));
}

#[test]
fn undrawn_word_is_missing() {
    let c = one(para("bir iki uc", &[]));
    DROP_WORD.with(|w| *w.borrow_mut() = Some("iki".into()));
    let got = incomplete(&c);
    DROP_WORD.with(|w| *w.borrow_mut() = None);
    assert!(got);
}

#[test]
fn header_that_does_not_fit_is_missing() {
    let mut c = content("ust-alt-bilgi.udf");
    c.header.as_mut().unwrap().blocks = (0..80).map(|i| paragraph(&format!("ust{i}"))).collect();
    assert!(incomplete(&c));
}

#[test]
fn header_with_table_and_marker_is_complete() {
    let mut s = Src::default();
    let (a, b) = (s.par("Mahkeme"), s.par("Dosya"));
    let head = table("border=\"borderCell\"", &[row("", &[cell(&a), cell(&b)])]);
    let body = numbered(("MahkemeDosya".len(), 5), "");
    s.0.push_str("GOVDE");
    let c = xml_doc(&s.0, &format!("<header startPage=\"1\">{head}</header>{body}"));
    assert!(words(&c).contains("Mahkeme Dosya"));
}

#[test]
fn cancel_during_check_leaves_no_file() {
    let dir = Dir::new();
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    CHECK_HOOK.with(|h| *h.borrow_mut() = Some(Box::new(move || flag.store(true, Relaxed))));
    let r = render_udf(&content("duz-dilekce.udf"), &UdfMeta::default(), &dir.pdf(), "t", &cancel, None);
    CHECK_HOOK.with(|h| *h.borrow_mut() = None);
    assert_eq!(r.unwrap_err(), CoreError::Cancelled);
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
}

// --- Ortalı ve sağa yaslı paragrafta sekme (1.0.9 Görev 4) ---

#[test]
fn centred_line_with_tabs() {
    let mut p = para("\t\t\tQRS", &[]);
    p.align = Align::Center;
    let c = one(p);
    let inner = c.page.width_pt - c.page.left - c.page.right;
    near(find(&chars(&c), 'Q').0, (inner - (216. + width("QRS"))) / 2. + 216.);
}

#[test]
fn right_aligned_signature_wraps() {
    let mut p = para("\t\t\t\t\tDavalı Vekili\t    Abdurrahman Hayalioğlu", &[]);
    p.align = Align::Right;
    let c = one(p);
    let inner = c.page.width_pt - c.page.left - c.page.right;
    let all = chars(&c);
    let (first, second) = (find(&all, 'D').1, find(&all, 'A').1);
    assert!(second > first + 1., "{all:?}");
    let end = |y: f32| all.iter().filter(|x| x.2 == y && !x.0.is_whitespace()).map(|x| x.1 + width(&x.0.to_string())).fold(0f32, f32::max);
    near(end(second), inner);
    assert!((10. ..=25.).contains(&(inner - end(first))), "{} {all:?}", inner - end(first));
    assert_eq!(find(&all, 'H').1, second);
}

#[test]
fn centred_paragraph_with_tab_keeps_long_and_split_words() {
    let long = "m".repeat(120);
    let mut p = para(&format!("\t{long} son{}", " uzun kelime".repeat(30)), &[]);
    p.align = Align::Center;
    let c = one(p);
    let inner = c.page.width_pt - c.page.left - c.page.right;
    let all = chars(&c);
    // 120 + "kelime"deki 30 'm' ve 30 'k'.
    assert_eq!(all.iter().filter(|x| x.0 == 'm' || x.0 == 'k').count(), 180);
    assert!(all.iter().filter(|x| !x.0.is_whitespace()).all(|x| x.1 >= -0.1 && x.1 + width(&x.0.to_string()) <= inner + 0.5), "{all:?}");

    // Parçalara bölünmüş sözcük satır sonunda ortasından kesilmez.
    let mut p = para("\taaaaaaaaaa ", &[]);
    p.align = Align::Right;
    let fill = ((inner - 72. - width("aaaaaaaaaa ")) / width("m")) as usize - 2;
    for piece in ["m".repeat(fill), "qqqqqqqq".into()] {
        let Block::Paragraph(mut q) = paragraph(&piece) else { unreachable!() };
        p.runs.append(&mut q.runs);
    }
    let all = chars(&one(p));
    assert_eq!(find(&all, 'm').1, find(&all, 'q').1, "{all:?}");
    assert!(find(&all, 'm').1 > find(&all, 'a').1, "{all:?}");
}

#[test]
fn letters_past_the_page_edge_are_not_counted() {
    let mut pdf = mupdf::pdf::PdfDocument::new();
    let mut page = pdf.new_page((300., 200.)).unwrap().object();
    let mut font = pdf.new_dict().unwrap();
    for (key, name) in [("Type", "Font"), ("Subtype", "Type1"), ("BaseFont", "Helvetica")] {
        font.dict_put(key, pdf.new_name(name).unwrap()).unwrap();
    }
    let mut fonts = pdf.new_dict().unwrap();
    fonts.dict_put("F1", font).unwrap();
    let mut resources = pdf.new_dict().unwrap();
    resources.dict_put("Font", fonts).unwrap();
    page.dict_put("Resources", resources).unwrap();
    // "abc" içeride; "def" sağ kenarın ötesinde, "ghi" sayfanın altında.
    let stream = mupdf::Buffer::from_bytes(b"BT /F1 12 Tf 60 80 Td (abc) Tj ET BT /F1 12 Tf 320 80 Td (def) Tj ET BT /F1 12 Tf 60 -40 Td (ghi) Tj ET").unwrap();
    page.dict_put("Contents", pdf.add_stream(&stream, None, false).unwrap()).unwrap();
    assert_eq!(super::render::drawn_letters(&pdf, 1, &AtomicBool::new(false)).unwrap(), 3);
    assert_eq!(super::render::drawn_letters(&pdf, 1, &AtomicBool::new(true)).unwrap(), 0);
}

#[test]
fn hostile_runs_in_centred_line_stop() {
    let started = std::time::Instant::now();
    let mut p = para("\t", &[]);
    p.align = Align::Center;
    let Block::Paragraph(q) = paragraph("a") else { unreachable!() };
    p.runs.extend(std::iter::repeat_n(q.runs[0].clone(), 30_000));
    let (_d, out, _) = render(&one(p.clone()));
    assert_eq!(all_text(&out).matches('a').count(), 30_000);
    // Dev girintide satıra 1 pt kalır; metin sayfaya sığmaz, yalnız süre sınanır.
    (p.left_indent, p.right_indent) = (5000., 5000.);
    incomplete(&one(p));
    // Dev girintide sürenin neredeyse tamamı MuPDF dizgisidir (hizadan bağımsız ~13 sn); karesel tarama dakikalar sürerdi.
    assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
}

#[test]
fn centred_second_line_measures_tabs_from_hanging() {
    let mut p = para(&format!("{} bbbbb\tZ", "m".repeat(43)), &[]);
    (p.align, p.left_indent, p.hanging) = (Align::Center, 36., 18.);
    let c = one(p);
    let inner = c.page.width_pt - c.page.left - c.page.right;
    let all = chars(&c);
    assert!(find(&all, 'b').1 > find(&all, 'm').1 + 1., "{all:?}");
    assert_eq!(find(&all, 'Z').1, find(&all, 'b').1);
    // İkinci satır 54'te başlar, "bbbbb" 84'te biter: durak 144 (36'dan ölçülseydi 72 olurdu).
    near(find(&all, 'Z').0, 144. + (inner - 144. - width("Z")) / 2.);
}

#[test]
fn centred_paragraph_with_negative_text_indent() {
    let mut p = para(&format!("QRS\tZ\n{}", "uzun kelime ".repeat(30)), &[]);
    (p.align, p.hanging) = (Align::Center, 36.);
    let c = one(p);
    let inner = c.page.width_pt - c.page.left - c.page.right;
    let all = chars(&c);
    assert_eq!(all.iter().filter(|x| x.0 == 'k').count(), 30);
    assert!(all.iter().filter(|x| !x.0.is_whitespace()).all(|x| x.1 >= -0.1 && x.1 + width(&x.0.to_string()) <= inner + 0.5), "{all:?}");
    near(find(&all, 'Q').0, (inner - 72. - width("Z")) / 2.);
}

#[test]
fn centred_tab_in_a_cell_stays_left() {
    let mut p = para("\tQ", &[]);
    p.align = Align::Center;
    let mut c = content("duz-dilekce.udf");
    c.body = vec![Block::Table(Table { rows: vec![Row { cells: vec![vec![Block::Paragraph(p)]], spans: Vec::new(), min_height: 0. }], border: false })];
    near(find(&chars(&c), 'Q').0, 72.);
}

#[test]
fn centred_breaks_start_at_hanging() {
    // Açık satır sonundan ve satırı kıran sekmeden sonra: başlangıç `left_indent + hanging` (54), ilk satırınki (36) değil.
    for first in ["a\nb".to_string(), "m".repeat(40)] {
        let mut p = para(&format!("{first}\tZZZZZZZZZZ"), &[]);
        (p.align, p.left_indent, p.hanging) = (Align::Center, 36., 18.);
        let c = one(p);
        let inner = c.page.width_pt - c.page.left - c.page.right;
        let all = chars(&c);
        assert!(find(&all, 'Z').1 > all[0].2 + 1., "{all:?}");
        // Durak 72, boşluk 18; satır 54 ile sağ kenar arasında ortalanır.
        near(find(&all, 'Z').0, 54. + (inner - 54. - 18. - width("ZZZZZZZZZZ")) / 2. + 18.);
    }
}

#[test]
fn centred_word_in_three_runs_moves_whole() {
    let mut p = para("\taaaaaaaaaa ", &[]);
    p.align = Align::Right;
    let c = one(p.clone());
    let inner = c.page.width_pt - c.page.left - c.page.right;
    let fill = ((inner - 72. - width("aaaaaaaaaa ")) / width("m")) as usize - 2;
    for piece in ["m".repeat(fill), "qq".into(), "zzzzzz".into()] {
        let Block::Paragraph(mut q) = paragraph(&piece) else { unreachable!() };
        p.runs.append(&mut q.runs);
    }
    let all = chars(&one(p));
    let y = find(&all, 'm').1;
    assert!(y > find(&all, 'a').1 && find(&all, 'q').1 == y && find(&all, 'z').1 == y, "{all:?}");
}

// --- Gri üst bilgi, QR ve UYAP satırı (1.0.9 Görev 5) ---

const CODE: &str = "aB3dE5fG7hJ9kL2";
const WEB_ID: &str = "aB1cD2e - fG3hI4j - kL5mN6o - pQ7rS8=";
const URL: &str = "https://evrakdogrula.uyap.gov.tr/aB3dE5fG7hJ9kL2";

fn stamped(c: &UdfContent, code: Option<&str>) -> (Dir, PathBuf, RenderStats) {
    let dir = Dir::new();
    let out = dir.pdf();
    let meta = UdfMeta { verify_code: code.map(str::to_string), ..Default::default() };
    let stats = render_udf(c, &meta, &out, "t", &AtomicBool::new(false), None).unwrap();
    assert!(!stats.incomplete);
    (dir, out, stats)
}

/// Üç sayfalık karar: üst ve alt bilgi, sayfa numarası, alt boşluk 14 pt.
fn ruling(web_id: bool) -> UdfContent {
    let mut c = content("ust-alt-bilgi.udf");
    c.body = (0..120).map(|i| paragraph(&format!("Satir {i} uydurma metin gjpqy"))).collect();
    c.header.as_mut().unwrap().start_page = 1;
    c.footer.as_mut().unwrap().blocks = vec![paragraph("Alt bilgi metni gjpqy")];
    c.page.bottom = 14.;
    c.web_id = web_id.then(|| WEB_ID.into());
    c
}

/// Sayfadaki kodlar: (içerik, [sol, sağ, üst, alt] pt, sayfanın sol üstünden).
fn qr_grids(path: &std::path::Path, page: i32) -> Vec<(String, [f32; 4])> {
    let doc = Document::open(path.to_str().unwrap()).unwrap();
    let scale = 300. / 72.;
    let pix = doc.load_page(page).unwrap().to_pixmap(&mupdf::Matrix::new_scale(scale, scale), &mupdf::Colorspace::device_gray(), false, false).unwrap();
    let (stride, samples) = (pix.stride() as usize, pix.samples());
    // Yalnız sağ alt köşe: rqrr geniş (yatay) sayfa görüntüsünün tamamında 300 dpi'da kodu bulamıyor.
    let (pw, ph) = (pix.width() as usize, pix.height() as usize);
    let (w, h) = ((300. * scale) as usize, (100. * scale) as usize);
    let mut img = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| samples[(y + ph - h) * stride + x + pw - w]);
    img.detect_grids()
        .iter()
        .map(|g| {
            let xs = g.bounds.map(|p| (p.x + (pw - w) as i32) as f32 / scale);
            let ys = g.bounds.map(|p| (p.y + (ph - h) as i32) as f32 / scale);
            let (lo, hi) = (|v: [f32; 4]| v.into_iter().fold(f32::MAX, f32::min), |v: [f32; 4]| v.into_iter().fold(f32::MIN, f32::max));
            (g.decode().unwrap().1, [lo(xs), hi(xs), lo(ys), hi(ys)])
        })
        .collect()
}

pub(super) fn qr_codes(path: &std::path::Path, page: i32) -> Vec<String> {
    qr_grids(path, page).into_iter().map(|g| g.0).collect()
}

/// Sayfanın satırları: (metin, sol x, sağ x, taban y, en alt y, renk).
fn lines(path: &std::path::Path, page: i32) -> Vec<(String, f32, f32, f32, f32, u32)> {
    let doc = Document::open(path.to_str().unwrap()).unwrap();
    let tp = doc.load_page(page).unwrap().to_text_page(TextPageFlags::empty()).unwrap();
    let mut out = Vec::new();
    for block in tp.blocks() {
        for line in block.lines() {
            let chars: Vec<_> = line.chars().filter(|c| c.char().is_some_and(|c| !c.is_whitespace())).collect();
            let Some(first) = chars.first() else { continue };
            let text = line.chars().filter_map(|c| c.char()).collect();
            let right = chars.iter().map(|c| c.quad().ur.x).fold(0f32, f32::max);
            let low = chars.iter().map(|c| c.quad().ll.y).fold(0f32, f32::max);
            out.push((text, first.origin().x, right, first.origin().y, low, first.argb() & 0xff_ffff));
        }
    }
    out
}

fn line<'a>(all: &'a [(String, f32, f32, f32, f32, u32)], part: &str) -> &'a (String, f32, f32, f32, f32, u32) {
    all.iter().find(|l| l.0.contains(part)).unwrap_or_else(|| panic!("{part} yok: {all:?}"))
}

#[test]
fn qr_reads_back() {
    for landscape in [false, true] {
        let mut c = ruling(true);
        if landscape {
            std::mem::swap(&mut c.page.width_pt, &mut c.page.height_pt);
        }
        let (_d, out, stats) = stamped(&c, Some(CODE));
        assert!(stats.pages >= 3);
        for p in 0..stats.pages as i32 {
            assert_eq!(qr_codes(&out, p), [URL], "landscape={landscape} page={p}");
            let (w, h) = (c.page.width_pt, c.page.height_pt);
            let got = qr_grids(&out, p)[0].1;
            for (got, want) in got.into_iter().zip([w - 59., w - 29., h - 52., h - 22.]) {
                near(got, want);
            }
            // Yatay sayfada da satır sayfanın içinde, çizginin sağını geçmeden.
            let all = lines(&out, p);
            let uyap = line(&all, "UYAP Bili");
            assert!(uyap.0.contains(WEB_ID) && uyap.0.contains("ile erişebilirsiniz"), "{uyap:?}");
            assert!((uyap.1 - 53.).abs() <= 1. && uyap.2 <= c.page.width_pt - 66., "{uyap:?}");
            assert!((uyap.3 - (c.page.height_pt - 24.)).abs() <= 0.5, "{uyap:?}");
        }
    }
}

#[test]
fn long_web_id_shrinks_the_line() {
    let mut c = content("duz-dilekce.udf");
    c.web_id = Some("W".repeat(128));
    let (_d, out, _) = stamped(&c, Some(CODE));
    let all = lines(&out, 0);
    let uyap = line(&all, "UYAP Bili");
    assert!(uyap.0.contains(&"W".repeat(128)) && uyap.2 <= c.page.width_pt - 66., "{uyap:?}");
    assert_eq!(qr_codes(&out, 0), [URL]);
}

#[test]
fn stamp_parts_are_independent() {
    let mut c = content("duz-dilekce.udf");
    let (_d, plain, _) = stamped(&c, None);
    assert!(qr_codes(&plain, 0).is_empty() && !all_text(&plain).contains("UYAP Bili"));

    let (_d2, only_code, _) = stamped(&c, Some(CODE));
    assert_eq!(qr_codes(&only_code, 0), [URL]);
    assert_eq!(all_text(&only_code), all_text(&plain));

    c.web_id = Some(WEB_ID.into());
    let (_d3, only_line, _) = stamped(&c, None);
    assert!(qr_codes(&only_line, 0).is_empty() && all_text(&only_line).contains(WEB_ID));
}

#[test]
fn bad_codes_draw_nothing() {
    use super::stamp::Stamp;
    for code in ["", "AB CD", "a/b", "ağ", &"a".repeat(65)] {
        assert!(Stamp::new(Some(code), None).is_none(), "{code:?}");
    }
    // Resmi görünüşlü cümleye adres ya da başka yazı giremez.
    for web_id in ["", &"a".repeat(129), "ab\ncd", "http://kotu.example", "a.b", "a:b", "abв"] {
        assert!(Stamp::new(None, Some(web_id)).is_none(), "{web_id:?}");
    }
    assert!(Stamp::new(Some(&"a".repeat(64)), None).is_some());
    assert!(Stamp::new(None, Some("aZ9 -+/=_")).is_some());
    let mut c = content("duz-dilekce.udf");
    let (_d, out, _) = stamped(&c, Some("a/b"));
    assert!(qr_codes(&out, 0).is_empty());
    c.web_id = Some("a".repeat(129));
    let (_d, out, _) = stamped(&c, None);
    assert!(!all_text(&out).contains("UYAP Bili"));
}

#[test]
fn body_never_enters_the_stamp() {
    let c = ruling(false);
    let (_d, out, stats) = stamped(&c, Some(CODE));
    assert!(stats.pages >= 3);
    for p in 0..stats.pages as i32 {
        let all = lines(&out, p);
        assert!(all.iter().all(|l| l.4 <= c.page.height_pt - 52.), "page {p}: {all:?}");
        // Numara 60 pt yukarıda, alt bilgi onun üstünde.
        let number = line(&all, &format!("{} / {}", p + 1, stats.pages));
        assert!((number.3 - (c.page.height_pt - 60.)).abs() <= 0.5, "{number:?}");
        assert!(line(&all, "Alt bilgi").4 < number.3 - 8., "{all:?}");
    }
    // Damgasız çıktıda numara yerinde kalır.
    let (_d, out, _) = stamped(&c, None);
    let number = line(&lines(&out, 0), "1 / ").3;
    assert!((number - (c.page.height_pt - c.page.footer_offset)).abs() <= 0.5, "{number}");
}

#[test]
fn body_stays_above_the_stamp_without_a_footer() {
    let mut c = ruling(false);
    c.footer = None;
    let (_d, out, stats) = stamped(&c, Some(CODE));
    assert!(stats.pages >= 3);
    for p in 0..stats.pages as i32 {
        let all = lines(&out, p);
        assert!(all.iter().all(|l| l.4 <= c.page.height_pt - 52.), "page {p}: {all:?}");
    }
}

#[test]
fn stamp_without_body_room_is_dropped() {
    let mut c = content("duz-dilekce.udf");
    (c.page.top, c.page.bottom) = (c.page.height_pt - 90., 14.);
    c.web_id = Some(WEB_ID.into());
    let (_d, out, _) = stamped(&c, Some(CODE));
    assert!(qr_codes(&out, 0).is_empty() && !all_text(&out).contains("UYAP Bili"));
}

#[test]
fn header_is_grey_footer_dark() {
    let mut c = ruling(false);
    let mut red = para("kirmizi", &[]);
    red.runs[0].color = Some(0xff0000);
    let mut listed = item("liste", "7-", 25.);
    listed.runs[0].text = "liste".into();
    let mut black = para("siyah", &[]);
    black.runs[0].color = Some(0);
    let mut s = Src::default();
    let cell_par = s.par("hucre");
    let table = xml_doc(&s.0, &table("", &[row("", &[cell(&cell_par)])])).body;
    let header = &mut c.header.as_mut().unwrap().blocks;
    *header = vec![paragraph("ustmetin"), Block::Paragraph(red), Block::Paragraph(listed), Block::Paragraph(black)];
    header.extend(table);
    let (_d, out, _) = stamped(&c, None);
    let all = lines(&out, 0);
    for (part, color) in [("ustmetin", 0x595959), ("kirmizi", 0xff0000), ("siyah", 0), ("7-", 0x595959), ("hucre", 0x595959), ("Alt bilgi", 0x313131), ("Satir 0", 0), ("1 / ", 0)] {
        assert_eq!(line(&all, part).5, color, "{part}: {all:?}");
    }
}

/// UYAP satırının harfleri de sayılır: sayılmasaydı satır, gövdede kaybolan harfi örterdi.
#[test]
fn lost_letter_is_noticed_under_the_stamp() {
    let mut c = content("duz-dilekce.udf");
    c.body.push(paragraph("\u{3a9}"));
    c.web_id = Some(WEB_ID.into());
    stamped(&c, Some(CODE));
    DROP_WORD.with(|w| *w.borrow_mut() = Some("\u{3a9}".into()));
    let got = incomplete(&c);
    DROP_WORD.with(|w| *w.borrow_mut() = None);
    assert!(got);
}

#[test]
fn line_break_at_the_end_of_a_run_is_ignored() {
    // İlk parçanın sonundaki `\n` satır açmaz.
    let mut p = para("aaa\n", &[]);
    p.runs.extend(para("bbb", &[]).runs);
    p.align = Align::Justify;
    let all = chars(&one(p));
    assert_eq!(find(&all, 'b').1, find(&all, 'a').1, "{all:?}");
    // Parça ortasındaki açar.
    let all = chars(&one(para("aaa\nbbb", &[])));
    near(find(&all, 'b').1 - find(&all, 'a').1, 12. * 1.15);
    // Paragraf sonundakiler satır eklemez.
    let mut c = content("duz-dilekce.udf");
    c.body = vec![Block::Paragraph(para("a\n\n", &[])), paragraph("b")];
    let all = chars(&c);
    near(find(&all, 'b').1 - find(&all, 'a').1, 12. * 1.15);
}

// --- Aşama sonu denetimi ---

#[test]
fn missing_empty_and_broken_images_are_missing() {
    assert!(mupdf::Image::from_bytes(&[]).is_err());
    for image in ["<image/>", "<image imageData=\"\"/>", "<image imageData=\"AAAA\"/>"] {
        assert!(incomplete(&xml_doc("a", &format!("<paragraph><content startOffset=\"0\" length=\"1\"/>{image}</paragraph>"))), "{image}");
        assert!(incomplete(&xml_doc("", image)), "{image}");
    }
}

#[test]
fn tall_header_pushes_the_body_down() {
    let mut c = content("ust-alt-bilgi.udf");
    (c.page.top, c.page.header_offset) = (42.5, 20.);
    c.body = (0..120).map(|i| paragraph(&format!("Satir {i} gjpqy"))).collect();
    c.header.as_mut().unwrap().start_page = 2;
    c.header.as_mut().unwrap().blocks = (1..=3).map(|i| paragraph(&format!("ust{i} gjpqy"))).collect();
    let (_d, out, _) = render(&c);
    let (first, second) = (lines(&out, 0), lines(&out, 1));
    // 12 pt Times'ta büyük harfin tepesi taban çizgisinin 8 pt üstündedir.
    let header_low = line(&second, "ust3").4;
    let body = second.iter().find(|l| l.0.starts_with("Satir")).unwrap();
    assert!(header_low <= body.3 - 8., "{second:?}");
    // Üst bilginin henüz başlamadığı sayfada da gövde aynı yerden başlar.
    near(line(&first, "Satir 0 ").3, body.3);

    // Kenar boşluğuna sığan üst bilgi sayfayı değiştirmez.
    let first_body = |c: &UdfContent| line(&lines(&render(c).1, 0), "Satir 0 ").3;
    c.header.as_mut().unwrap().blocks.truncate(1);
    c.header.as_mut().unwrap().start_page = 1;
    let fits = first_body(&c);
    c.header = None;
    assert_eq!(fits, first_body(&c));
}

#[test]
fn trailing_empty_header_line_does_not_push_the_body() {
    let mut c = content("ust-alt-bilgi.udf");
    (c.page.top, c.page.header_offset) = (42.5, 20.);
    c.body = vec![paragraph("govde")];
    c.header.as_mut().unwrap().start_page = 1;
    let first_body = |c: &UdfContent| line(&lines(&render(c).1, 0), "govde").3;
    c.header.as_mut().unwrap().blocks = vec![paragraph("ust")];
    let one_line = first_body(&c);
    c.header.as_mut().unwrap().blocks.extend([paragraph(""), paragraph(" ")]);
    assert_eq!(first_body(&c), one_line);
}

#[test]
fn huge_header_leaves_the_body_room() {
    let mut c = content("ust-alt-bilgi.udf");
    c.header.as_mut().unwrap().blocks = (0..80).map(|i| paragraph(&format!("ust{i}"))).collect();
    c.footer.as_mut().unwrap().blocks = (0..80).map(|i| paragraph(&format!("alt{i}"))).collect();
    c.body = vec![paragraph("govde")];
    assert!(incomplete(&c));
}

#[test]
fn ligatures_count_as_their_letters() {
    use super::html::letters;
    assert_eq!((letters("\u{fb03}\u{fb04}"), letters("\u{fb00}\u{fb01}\u{fb02}\u{fb05}\u{fb06}"), letters("\u{fef5}\u{fefc}")), (6, 10, 4));
    let dir = Dir::new();
    let fonts = UdfFonts::load(&dir.0.join("yok"));
    for text in ["fiil afla", "office waffle ﬁ ﬂ ﬃ"] {
        let stats = render_udf_with(&one(para(text, &[])), &UdfMeta::default(), &dir.0.join(format!("{}.pdf", text.len())), "t", &AtomicBool::new(false), None, &fonts).unwrap();
        assert!(!stats.incomplete, "{text}");
    }
}

#[test]
fn soft_hyphens_draw_nothing() {
    let c = one(para(&"abcd\u{ad}".repeat(60), &[]));
    let text = words(&c);
    assert!(!text.contains('-') && !text.contains('\u{ad}') && text.contains(' '), "{text}");
}
