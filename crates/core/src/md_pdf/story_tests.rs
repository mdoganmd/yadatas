use super::story::{FORCE_STUCK, PAGE_HOOK};
use super::{render_html, render_html_in, FontSize, Margin, Paper, PageSetup, RenderStats, StoryImages};
use crate::CoreError;
use mupdf::{Document, Rect, TextPageFlags};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::Arc;

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("yadatas-mdpdf-{}-{}", std::process::id(), COUNTER.fetch_add(1, Relaxed)));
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

fn render_full(html: &str, setup: PageSetup, images: &StoryImages, title: &str) -> (Dir, PathBuf, RenderStats) {
    let dir = Dir::new();
    let out = dir.pdf();
    let stats = render_html(html, setup, images, &out, title, &AtomicBool::new(false)).unwrap();
    (dir, out, stats)
}

fn render(html: &str, setup: PageSetup, images: &StoryImages, title: &str) -> (Dir, PathBuf, u32) {
    let (dir, out, stats) = render_full(html, setup, images, title);
    (dir, out, stats.pages)
}

fn simple(html: &str) -> (Dir, PathBuf, u32) {
    render(html, PageSetup::default(), &StoryImages::new(), "t")
}

fn simple_full(html: &str) -> (Dir, PathBuf, RenderStats) {
    render_full(html, PageSetup::default(), &StoryImages::new(), "t")
}

fn windows_fonts() -> PathBuf {
    PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("Fonts")
}

/// Sayfadaki resim bloklarının sınırları.
fn image_bounds(path: &Path, page: i32) -> Vec<Rect> {
    let doc = Document::open(path.to_str().unwrap()).unwrap();
    let tp = doc.load_page(page).unwrap().to_text_page(TextPageFlags::PRESERVE_IMAGES).unwrap();
    tp.blocks().filter(|b| b.r#type() == mupdf::text_page::TextBlockType::Image).map(|b| b.bounds()).collect()
}

/// Belgedeki yazı tiplerinin `BaseFont` adları.
fn base_fonts(path: &Path) -> Vec<String> {
    let doc = mupdf::pdf::PdfDocument::open(path.to_str().unwrap()).unwrap();
    let mut names = Vec::new();
    for xref in 1..doc.xref_len().unwrap() as i32 {
        if let Some(obj) = doc.xref_object(xref).unwrap() {
            if obj.is_dict().unwrap() {
                if let Some(name) = obj.get_dict("BaseFont").unwrap() {
                    names.push(String::from_utf8_lossy(&name.as_name().unwrap()).into_owned());
                }
            }
        }
    }
    names
}

fn page_links(path: &Path, page: i32) -> Vec<mupdf::Link> {
    Document::open(path.to_str().unwrap()).unwrap().load_page(page).unwrap().links().unwrap().collect()
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    image::RgbImage::from_pixel(width, height, image::Rgb([200, 30, 30]))
        .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    bytes
}

/// Sayfadaki satırlar: (metin, sınır).
fn lines(path: &Path, page: i32) -> Vec<(String, Rect)> {
    let doc = Document::open(path.to_str().unwrap()).unwrap();
    let text_page = doc.load_page(page).unwrap().to_text_page(TextPageFlags::empty()).unwrap();
    let mut out = Vec::new();
    for block in text_page.blocks() {
        for line in block.lines() {
            let text: String = line.chars().filter_map(|c| c.char()).collect();
            out.push((text, line.bounds()));
        }
    }
    out
}

fn all_text(path: &Path) -> String {
    let doc = Document::open(path.to_str().unwrap()).unwrap();
    (0..doc.page_count().unwrap()).flat_map(|p| lines(path, p)).map(|l| l.0).collect::<Vec<_>>().join("\n")
}

fn words(count: usize) -> String {
    (0..count).map(|i| format!("kelime{i}")).collect::<Vec<_>>().join(" ")
}

#[test]
fn render_writes_pages_with_requested_size() {
    for (paper, w, h) in [(Paper::A4, 595., 842.), (Paper::Letter, 612., 792.)] {
        let setup = PageSetup { paper, ..PageSetup::default() };
        let (_dir, out, pages) = render("<p>Merhaba</p>", setup, &StoryImages::new(), "t");
        assert_eq!(pages, 1);
        let doc = Document::open(out.to_str().unwrap()).unwrap();
        let b = doc.load_page(0).unwrap().bounds().unwrap();
        assert!((b.x1 - b.x0 - w).abs() <= 0.5 && (b.y1 - b.y0 - h).abs() <= 0.5, "{b:?}");
    }
}

#[test]
fn render_margin_and_font_size_change_text_box() {
    let first_x = |margin| {
        let setup = PageSetup { margin, ..PageSetup::default() };
        let (_dir, out, _) = render("<p>Merhaba dünya</p>", setup, &StoryImages::new(), "t");
        lines(&out, 0)[0].1.x0
    };
    assert!(first_x(Margin::Narrow) < first_x(Margin::Wide));
    let pages = |size| {
        let setup = PageSetup { size, ..PageSetup::default() };
        render(&format!("<p>{}</p>", words(2500)), setup, &StoryImages::new(), "t").2
    };
    assert!(pages(FontSize::Large) > pages(FontSize::Small));
}

#[test]
fn render_turkish_text_searchable_and_copyable() {
    let (_dir, out, _) = simple("<p>Çağrı İğne ışık şöyle</p>");
    assert!(all_text(&out).contains("Çağrı İğne ışık şöyle"), "{}", all_text(&out));
    let doc = Document::open(out.to_str().unwrap()).unwrap();
    assert!(!doc.load_page(0).unwrap().search("İğne", 4).unwrap().is_empty());
}

// UDF'e özel harf aralığı ayarı Markdown'a sızmaz: genişlik MuPDF yamasından önceki ölçüm.
#[test]
fn render_keeps_kerning() {
    let (_d, out, _) = simple("<p>AVUKAT</p>");
    let (_, r) = lines(&out, 0).remove(0);
    assert!((r.x1 - r.x0 - 35.739).abs() <= 0.05, "{}", r.x1 - r.x0);
}

#[test]
fn render_headings_become_outline() {
    let html = format!(
        "<h1>Giriş Şöyle</h1><p>{}</p><h2>Alt bölüm</h2><p>{}</p><h3>Derin</h3><p>x</p><h1>İkinci</h1><p>y</p>",
        words(900),
        words(900)
    );
    let (_dir, out, pages) = simple(&html);
    assert!(pages >= 2);
    let doc = Document::open(out.to_str().unwrap()).unwrap();
    let outline = doc.outlines().unwrap();
    assert_eq!(outline.len(), 2, "{outline:?}");
    assert_eq!(outline[0].title, "Giriş Şöyle");
    assert_eq!(outline[1].title, "İkinci");
    let h2 = &outline[0].down;
    assert_eq!(h2.len(), 1);
    assert_eq!(h2[0].title, "Alt bölüm");
    assert_eq!(h2[0].down.len(), 1);
    assert_eq!(h2[0].down[0].title, "Derin");
    let page_of = |o: &mupdf::Outline| o.dest.unwrap().loc.page_number as i32;
    // Başlık metni, yer iminin gittiği sayfada durur.
    for o in [&outline[0], &h2[0], &h2[0].down[0], &outline[1]] {
        assert!(lines(&out, page_of(o)).iter().any(|l| l.0.contains(o.title.as_str())), "{}", o.title);
    }
    assert!(page_of(&h2[0]) >= page_of(&outline[0]) && page_of(&outline[1]) >= page_of(&h2[0].down[0]));
}

#[test]
fn render_internal_and_external_links() {
    let html = format!(
        "<p><a href=\"#bolum-2\">ileri git</a> ve <a href=\"https://example.com\">site adresi</a> ve <a href=\"#giri%C5%9F\">giriş bağı</a></p>\
         <p>{}</p><h2 id=\"bolum-2\">Bölüm iki</h2><p>x</p><h2 id=\"giriş\">Giriş</h2>",
        words(1200)
    );
    let (_dir, out, pages) = simple(&html);
    assert!(pages >= 2);
    let doc = Document::open(out.to_str().unwrap()).unwrap();
    let links: Vec<_> = doc.load_page(0).unwrap().links().unwrap().collect();
    let external: Vec<_> = links.iter().filter(|l| l.uri.starts_with("https://")).collect();
    assert_eq!(external.len(), 1, "boşluklu çok sözcüklü bağlantı tek dikdörtgen olmalı: {links:?}");
    assert_eq!(external[0].uri, "https://example.com");
    let internal: Vec<_> = links.iter().filter(|l| l.dest.is_some()).collect();
    assert_eq!(internal.len(), 2, "{links:?}");
    let heading_page = lines(&out, 0).iter().position(|l| l.0.contains("Bölüm iki")).is_some();
    let target_page = internal[0].dest.unwrap().loc.page_number;
    assert_eq!(heading_page, target_page == 0);
    assert!(lines(&out, target_page as i32).iter().any(|l| l.0.contains("Bölüm iki")));
}

#[test]
fn render_page_numbers_centered() {
    let (_dir, out, pages) = simple(&format!("<p>{}</p>", words(2500)));
    assert!(pages >= 2);
    for page in 0..pages as i32 {
        let bottom = lines(&out, page).into_iter().filter(|l| l.1.y0 > 780.).collect::<Vec<_>>();
        assert_eq!(bottom.len(), 1, "sayfa {page}: {bottom:?}");
        assert_eq!(bottom[0].0.trim(), (page + 1).to_string());
        let centre = (bottom[0].1.x0 + bottom[0].1.x1) / 2.;
        assert!((centre - 595. / 2.).abs() <= 2., "sayfa {page}: {centre}");
    }
}

#[test]
fn render_embeds_archive_image_only() {
    let mut images = StoryImages::new();
    images.add("img/0", png(200, 100));
    let image_count = |out: &Path| {
        let doc = Document::open(out.to_str().unwrap()).unwrap();
        let tp = doc.load_page(0).unwrap().to_text_page(TextPageFlags::PRESERVE_IMAGES).unwrap();
        tp.blocks().filter(|b| b.r#type() == mupdf::text_page::TextBlockType::Image).count()
    };
    let (_dir, out, _) = render("<p>önce</p><p><img src=\"img/0\"></p>", PageSetup::default(), &images, "t");
    assert_eq!(image_count(&out), 1);
    // Arşivde olmayan ad (diskteki bir dosya dahil) resim getirmez; hata da vermez. MuPDF yerine "[image]" yazabilir (M5).
    let secret = Dir::new();
    let file = secret.0.join("gizli.png");
    std::fs::write(&file, png(50, 50)).unwrap();
    let html = format!("<p><img src=\"img/9\"></p><p><img src=\"{}\"></p><p><img src=\"../../gizli.png\"></p>", file.to_str().unwrap().replace('\\', "/"));
    let (_dir2, out2, _) = render(&html, PageSetup::default(), &images, "t");
    assert_eq!(image_count(&out2), 0);
}

#[test]
fn render_cancel_leaves_no_file() {
    let dir = Dir::new();
    let out = dir.pdf();
    let cancel = AtomicBool::new(true);
    let err = render_html("<p>x</p>", PageSetup::default(), &StoryImages::new(), &out, "t", &cancel).unwrap_err();
    assert_eq!(err, CoreError::Cancelled);
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
}

#[test]
fn render_existing_target_is_refused_and_left_alone() {
    let dir = Dir::new();
    let out = dir.pdf();
    std::fs::write(&out, b"var").unwrap();
    let err = render_html("<p>x</p>", PageSetup::default(), &StoryImages::new(), &out, "t", &AtomicBool::new(false)).unwrap_err();
    assert_eq!(err, CoreError::TargetExists);
    assert_eq!(std::fs::read(&out).unwrap(), b"var");
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
}

#[test]
fn render_long_line_and_wide_table_stay_inside_page() {
    let long = "a".repeat(400);
    // 14 sütun x 10 karakter: sözcükler satır ortasında bölünerek sayfaya sığmalı (I1).
    let cells: String = (0..14).map(|i| format!("<td>sütun{i:05}</td>")).collect();
    let html = format!("<p>{long}</p><table><tr>{cells}</tr><tr>{cells}</tr></table><pre><code>{}</code></pre>", "x".repeat(500));
    let (_dir, out, stats) = simple_full(&html);
    assert_eq!(stats.overflowed_tables, 0);
    for page in 0..stats.pages as i32 {
        for (text, b) in lines(&out, page) {
            assert!(b.x0 >= 63. && b.x1 <= 595. - 63. && b.y0 >= 0. && b.y1 <= 842., "sayfa {page}: {text:?} {b:?}");
        }
    }
}

#[test]
fn render_table_that_cannot_fit_is_reported() {
    let cells: String = (0..40).map(|i| format!("<td>sütun{i:05}</td>")).collect();
    let (_dir, _out, stats) = simple_full(&format!("<p>önce</p><table><tr>{cells}</tr></table><p>sonra</p>"));
    assert_eq!(stats.overflowed_tables, 1);
}

#[test]
fn render_row_taller_than_page_is_reported() {
    // Tek hücreli satır sayfadan uzun: MuPDF satırı bölemez; taşma sayılır, işlem sonsuza gitmez.
    let (_dir, _out, stats) = simple_full(&format!("<table><tr><td>{}</td></tr></table><p>sonra</p>", words(3000)));
    assert_eq!(stats.overflowed_tables, 1);
}

#[test]
fn render_long_table_across_pages_is_not_overflow() {
    let rows: String = (0..150).map(|i| format!("<tr><td>satır {i}</td><td>değer</td></tr>")).collect();
    let (_dir, _out, stats) = simple_full(&format!("<table>{rows}</table>"));
    assert!(stats.pages >= 2);
    assert_eq!(stats.overflowed_tables, 0);
}

#[test]
fn render_table_header_short_word_is_not_broken() {
    // ornek.md'deki tablo: eskiden başlıktaki "Sayfa" dar sütunda "S/ayfa" diye bölünüyordu.
    let right = " style=\"text-align: right\"";
    let rows = [("Toplantı notu", "2", "18 ms", "Hazır"), ("Teknik şartname", "24", "112 ms", "Hazır"), ("Görselli kılavuz", "48", "240 ms", "İnceleniyor"), ("Büyük arşiv", "100", "490 ms", "Hedef altı")];
    let body: String = rows.iter().map(|(a, b, c, d)| format!("<tr><td>{a}</td><td{right}>{b}</td><td{right}>{c}</td><td>{d}</td></tr>")).collect();
    let html = format!("<table><thead><tr><th>Belge Türü</th><th{right}>Sayfa</th><th{right}>Süre</th><th>Durum</th></tr></thead><tbody>{body}</tbody></table>");
    let (_dir, out, stats) = simple_full(&html);
    assert_eq!(stats.overflowed_tables, 0);
    let header = lines(&out, 0).into_iter().filter(|l| l.0.contains("Belge")).count();
    assert!(lines(&out, 0).iter().any(|l| l.0.contains("Sayfa")) && header == 1, "{:?}", lines(&out, 0));
}

#[test]
fn render_long_code_line_wraps_inside_margins() {
    let html = format!("<pre><code>{}</code></pre>", "0123456789".repeat(40));
    let (_dir, out, pages) = simple(&html);
    let code: Vec<_> = (0..pages as i32).flat_map(|p| lines(&out, p)).filter(|l| l.0.contains("0123456789")).collect();
    assert!(code.len() >= 2, "uzun kod satırı bölünmeli: {code:?}");
    assert!(code.iter().all(|l| l.1.x1 <= 595. - 63.), "{code:?}");
    assert_eq!(all_text(&out).replace(['\n', ' '], "").matches("0123456789").count() >= 40, true);
}

#[test]
fn render_tall_image_inside_containers_terminates_and_fits() {
    let mut images = StoryImages::new();
    images.add("img/0", png(100, 4000));
    // Bölünemez uzun resim li/blockquote/td içinde sayfaya sığmayıp her sayfada yeniden başlamamalı (I2).
    for wrapper in ["<ul><li>{}</li></ul>", "<blockquote>{}</blockquote>", "<table><tr><td>{}</td></tr></table>", "<ol><li><blockquote>{}</blockquote></li></ol>"] {
        let html = wrapper.replace("{}", "<img src=\"img/0\">");
        let (_dir, out, stats) = render_full(&format!("<p>üst</p>{html}<p>alt</p>"), PageSetup::default(), &images, "t");
        assert!(stats.pages <= 4, "{wrapper}: {} sayfa", stats.pages);
        assert_eq!(stats.overflowed_tables, 0, "{wrapper}");
        let mut found = 0;
        for page in 0..stats.pages as i32 {
            for r in image_bounds(&out, page) {
                found += 1;
                assert!(r.y0 >= 63. && r.y1 <= 842. - 63. + 1., "{wrapper}: {r:?}");
                // Açık boyut: yükseklik içerik yüksekliğinin %80'ini aşmaz (MuPDF'nin kendi sığdırması %100'e kadar izin verir).
                assert!(r.y1 - r.y0 <= 0.8 * (842. - 128.) + 1., "{wrapper}: {r:?}");
            }
        }
        assert_eq!(found, 1, "{wrapper}");
    }
}

#[test]
fn render_image_with_own_style_is_overridden_by_the_cap() {
    // Etiketin kendi style'ı (300x900 pt) bizim doğal-boyutlu sığdırmamızı (75x75 pt) bozamaz.
    let mut images = StoryImages::new();
    images.add("img/0", png(100, 100));
    let (_dir, out, _) = render("<p><img style=\"width:300pt;height:900pt\" src=\"img/0\"></p>", PageSetup::default(), &images, "t");
    let r = image_bounds(&out, 0).pop().unwrap();
    assert!((r.x1 - r.x0 - 75.).abs() <= 1. && (r.y1 - r.y0 - 75.).abs() <= 1., "{r:?}");
}

#[test]
fn render_image_taller_than_page_terminates_and_fits() {
    let mut images = StoryImages::new();
    images.add("img/0", png(100, 4000));
    let (_dir, out, pages) = render("<p>üst</p><p><img src=\"img/0\"></p><p>alt</p>", PageSetup::default(), &images, "t");
    assert!(pages <= 3);
    let doc = Document::open(out.to_str().unwrap()).unwrap();
    for page in 0..pages as i32 {
        let tp = doc.load_page(page).unwrap().to_text_page(TextPageFlags::PRESERVE_IMAGES).unwrap();
        for b in tp.blocks().filter(|b| b.r#type() == mupdf::text_page::TextBlockType::Image) {
            let r = b.bounds();
            assert!(r.y0 >= 63. && r.y1 <= 842. - 63. + 1., "{r:?}");
        }
    }
}

#[test]
fn render_image_wider_than_page_fits_width() {
    let mut images = StoryImages::new();
    images.add("img/0", png(3000, 600));
    let (_dir, out, _) = render("<p><img src=\"img/0\"></p>", PageSetup::default(), &images, "t");
    let doc = Document::open(out.to_str().unwrap()).unwrap();
    let tp = doc.load_page(0).unwrap().to_text_page(TextPageFlags::PRESERVE_IMAGES).unwrap();
    let r = tp.blocks().find(|b| b.r#type() == mupdf::text_page::TextBlockType::Image).unwrap().bounds();
    assert!(r.x0 >= 63. && r.x1 <= 595. - 63. + 1., "{r:?}");
}

#[test]
fn render_empty_story_writes_one_page_with_title() {
    let (_dir, out, pages) = render("", PageSetup::default(), &StoryImages::new(), "Başlık Çalışma");
    assert_eq!(pages, 1);
    let doc = Document::open(out.to_str().unwrap()).unwrap();
    assert_eq!(doc.page_count().unwrap(), 1);
    assert_eq!(doc.metadata(mupdf::MetadataName::Title).unwrap(), "Başlık Çalışma");
}

#[test]
fn render_small_document_is_small_with_subset_fonts() {
    let (_dir, out, _) = simple("<h1>Rapor</h1><p>Kısa bir <b>kalın</b> ve <i>eğik</i> metin. <code>kod</code></p><ul><li>bir</li><li>iki</li></ul>");
    let size = std::fs::metadata(&out).unwrap().len();
    assert!(size < 300 * 1024, "{size} bayt");
}

#[test]
fn render_embeds_calibri_and_consolas_when_installed() {
    let fonts = windows_fonts();
    if !fonts.join("calibri.ttf").exists() || !fonts.join("consola.ttf").exists() {
        return;
    }
    let (_dir, out, _) = simple("<p>Normal <b>kalın</b> <i>eğik</i> <code>kod</code></p>");
    let names = base_fonts(&out);
    assert!(names.iter().any(|n| n.contains("Calibri")), "{names:?}");
    assert!(names.iter().any(|n| n.contains("Consolas")), "{names:?}");
}

#[test]
fn render_text_copies_back_exactly_without_ligatures_or_special_hyphen() {
    // Calibri'nin "ti" ligatürü ve '-' glifinin U+2010 ile paylaşılması kopyalanan metni bozuyordu.
    let text = "örnektir Toplantı attı e-mail pulldown-cmark official afflict";
    let (_dir, out, _) = simple(&format!("<p>{text}</p>"));
    assert_eq!(all_text(&out).lines().next().unwrap().trim(), text);
}

#[test]
fn render_symbol_class_uses_segoe_ui_symbol_when_installed() {
    let fonts = windows_fonts();
    if !fonts.join("seguisym.ttf").exists() {
        return;
    }
    let (_dir, out, _) = simple("<p><span class=\"sym\">\u{2611} \u{2610} \u{2713}</span></p>");
    assert_eq!(all_text(&out).lines().next().unwrap().trim(), "\u{2611} \u{2610} \u{2713}");
}

#[test]
fn render_dropped_link_schemes_make_no_annotation() {
    let (_dir, out, _) = simple("<p><a href=\"file:///C:/gizli.txt\">dosya</a> <a href=\"javascript:alert(1)\">betik</a> <a href=\"gorece.html\">göreli</a> <a href=\"#yok\">kayıp</a></p>");
    assert!(page_links(&out, 0).is_empty(), "{:?}", page_links(&out, 0));
}

#[test]
fn render_link_wrapped_over_two_lines_gives_two_rects() {
    let text: String = (0..14).map(|i| format!("kelime{i}")).collect::<Vec<_>>().join(" ");
    let (_dir, out, _) = simple(&format!("<p><a href=\"https://example.com\">{text}</a></p>"));
    let links = page_links(&out, 0);
    assert_eq!(links.len(), 2, "{links:?}");
    assert!(links[0].bounds.y1 <= links[1].bounds.y0 + 1. || links[1].bounds.y1 <= links[0].bounds.y0 + 1., "{links:?}");
    assert!(links.iter().all(|l| l.uri == "https://example.com" && l.bounds.y1 - l.bounds.y0 < 30.));
}

#[test]
fn render_same_href_links_separated_by_text_stay_separate() {
    let (_dir, out, _) = simple("<p><a href=\"https://example.com\">birinci</a> arada başka metin <a href=\"https://example.com\">ikinci</a></p>");
    let links = page_links(&out, 0);
    assert_eq!(links.len(), 2, "{links:?}");
}

#[test]
fn render_link_around_image_covers_image_bounds() {
    let mut images = StoryImages::new();
    images.add("img/0", png(200, 100));
    let (_dir, out, _) = render("<p>metin <a href=\"https://example.com\"><img src=\"img/0\"></a> metin</p>", PageSetup::default(), &images, "t");
    let image = image_bounds(&out, 0).pop().unwrap();
    let links = page_links(&out, 0);
    assert_eq!(links.len(), 1, "{links:?}");
    let l = links[0].bounds;
    assert!(l.x0 <= image.x0 + 1. && l.x1 >= image.x1 - 1. && l.y0 <= image.y0 + 1. && l.y1 >= image.y1 - 1., "{l:?} {image:?}");
}

#[test]
fn render_outline_level_jump_nests_under_previous() {
    let (_dir, out, _) = simple("<h1>Bir</h1><h3>Üç</h3><h2>İki</h2><h1>Dört</h1>");
    let doc = Document::open(out.to_str().unwrap()).unwrap();
    let outline = doc.outlines().unwrap();
    assert_eq!(outline.len(), 2, "{outline:?}");
    let titles: Vec<_> = outline[0].down.iter().map(|o| o.title.as_str()).collect();
    assert_eq!(titles, ["Üç", "İki"]);
}

#[test]
fn render_cancel_in_the_middle_leaves_no_file() {
    let dir = Dir::new();
    let out = dir.pdf();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    PAGE_HOOK.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |pages| {
            if pages == 1 {
                flag.store(true, Relaxed);
            }
        }))
    });
    let err = render_html(&format!("<p>{}</p>", words(2500)), PageSetup::default(), &StoryImages::new(), &out, "t", &cancel).unwrap_err();
    assert_eq!(err, CoreError::Cancelled);
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
}

#[test]
fn render_stuck_story_fails_instead_of_looping() {
    // Dizgi ilerlemiyor gibi gösterilir (kanca): ikinci sayfada aynı başlangıç görülünce hata gelir.
    FORCE_STUCK.with(|stuck| stuck.set(true));
    let dir = Dir::new();
    let err = render_html(&format!("<p>{}</p>", words(2500)), PageSetup::default(), &StoryImages::new(), &dir.pdf(), "t", &AtomicBool::new(false)).unwrap_err();
    assert!(matches!(err, CoreError::Internal(_)), "{err:?}");
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
}

#[test]
fn render_without_calibri_falls_back_to_segoe_ui() {
    let fonts = Dir::new();
    let mut found = 0;
    for name in ["segoeui.ttf", "segoeuib.ttf", "segoeuii.ttf", "segoeuiz.ttf"] {
        if std::fs::copy(windows_fonts().join(name), fonts.0.join(name)).is_ok() {
            found += 1;
        }
    }
    if found == 0 {
        return;
    }
    let dir = Dir::new();
    let out = dir.pdf();
    let html = "<p>Normal <b>kalın</b> <i>eğik</i> <b><i>ikisi</i></b> çğış</p>";
    render_html_in(html, PageSetup::default(), &StoryImages::new(), &out, "t", &AtomicBool::new(false), &fonts.0).unwrap();
    let names = base_fonts(&out);
    assert!(names.iter().any(|n| n.contains("Segoe")), "{names:?}");
    assert!(!names.iter().any(|n| n.contains("Calibri")), "{names:?}");
    assert_eq!(all_text(&out).lines().next().unwrap().trim(), "Normal kalın eğik ikisi çğış");
}

#[test]
fn render_existing_target_fails_before_any_work() {
    let dir = Dir::new();
    let out = dir.pdf();
    std::fs::write(&out, b"var").unwrap();
    // Sayfa kancası hiç çağrılmamalı: erken `TargetExists` (M6).
    PAGE_HOOK.with(|hook| *hook.borrow_mut() = Some(Box::new(|_| panic!("render started"))));
    let err = render_html("<p>x</p>", PageSetup::default(), &StoryImages::new(), &out, "t", &AtomicBool::new(false)).unwrap_err();
    assert_eq!(err, CoreError::TargetExists);
}

#[test]
fn render_decomposed_cedilla_is_searchable_and_copies_back() {
    // NFD girdi: "s" + U+0327. HarfBuzz birleşik "ş" glifini seçer; kopyalamada NFC "ş" (U+015F) döner, aranabilir.
    let (_dir, out, _) = simple("<p>s\u{327}eker</p>");
    assert_eq!(all_text(&out).lines().next().unwrap().trim(), "\u{15f}eker");
    let doc = Document::open(out.to_str().unwrap()).unwrap();
    assert!(!doc.load_page(0).unwrap().search("\u{15f}eker", 4).unwrap().is_empty());
}
