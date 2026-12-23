//! Markdown → PDF (uygulamanın md_pdf'i) → Markdown (md_export): yapı işaretleri geri gelir.
use super::{page_model, to_markdown, ImageSink, MdOptions, PageModel};
use crate::md_pdf::{convert_markdown, MdFileOutcome, PageSetup};
use mupdf::text_page::TextBlockType;
use mupdf::{Document, TextPageFlags};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

const ORNEK: &str = include_str!("../../../../mockups/3c1/ornek.md");

fn round_trip(markdown: &str) -> String {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!("yadatas-roundtrip-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("gorsel")).unwrap();
    // Örnekteki resim: küçük düz renkli PNG.
    let mut pix = mupdf::Pixmap::new_with_w_h(&mupdf::Colorspace::device_rgb(), 120, 60, false).unwrap();
    pix.clear_with(180).unwrap();
    pix.save_as(dir.join("gorsel/akis-semasi.png").to_str().unwrap(), mupdf::ImageFormat::PNG).unwrap();
    std::fs::write(dir.join("ornek.md"), markdown).unwrap();
    let result = convert_markdown(vec![dir.join("ornek.md")], PageSetup::default(), None, &Arc::new(AtomicBool::new(false)), |_| {});
    let MdFileOutcome::Written { path, .. } = &result.outcomes[0] else { panic!("{:?}", result.outcomes) };
    let doc = Document::open(path.to_str().unwrap()).unwrap();
    let mut sink = ImageSink::new(&dir.join("img"));
    let pages: Vec<PageModel> = (0..doc.page_count().unwrap())
        .map(|i| {
            let page = doc.load_page(i).unwrap();
            let links: Vec<_> = page.links().unwrap().filter(|l| l.dest.is_none()).map(|l| (l.bounds, l.uri)).collect();
            page_model(&page, &links, &mut sink).unwrap()
        })
        .collect();
    let out = to_markdown(&pages, &MdOptions { strip_headers: true, images_dir: "ornek_gorseller".into() });
    let _ = std::fs::remove_dir_all(&dir);
    out
}

/// Yalnız harf ve rakamlar (Markdown işaretleri ve boşluklar yok sayılır).
fn letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Çizgi (`S`) ve dolgu (`re f`) ile çizilen ince çizgiler gerçek kalınlıklarıyla bildirilir (MuPDF 1.28 çizgileri iki kez
/// genişletiyordu; yama geri aldı): üstü çizili yazı ve çizgili tablo bulunur.
#[test]
fn stroked_and_filled_rules_keep_their_thickness() {
    for w in [0.5_f32, 1., 2.] {
        // Üstte çizgiyle, altında dolguyla çizilmiş üstü çizili yazı; en altta 3x2'lik çizgili tablo.
        // Çizgi kutusu uçlarda da yarım kalınlık taşar (1.27.2 de böyleydi); çizgi yazıdan 1 pt içeride başlar.
        let mut content = format!("BT /F1 18 Tf 50 260 Td (MMMM) Tj 0 -40 Td (WWWW) Tj ET {w} w 51 266.5 m 109 266.5 l S 50 {} 68 {w} re f ", 226.5 - w / 2.);
        for y in [40, 60, 80, 100] {
            content.push_str(&format!("50 {y} m 250 {y} l S "));
        }
        for x in [50, 150, 250] {
            content.push_str(&format!("{x} 40 m {x} 100 l S "));
        }
        for (row, y) in [86, 66, 46].into_iter().enumerate() {
            content.push_str(&format!("BT /F1 10 Tf 60 {y} Td (ad{row}) Tj 100 0 Td (deger{row}) Tj ET "));
        }
        let pdf = format!(
            "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >> endobj\n4 0 obj << /Length {} >>\nstream\n{content}\nendstream endobj\n5 0 obj << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> endobj\ntrailer << /Root 1 0 R >>\n",
            content.len()
        );
        let doc = Document::from_bytes(pdf.as_bytes(), "pdf").unwrap();
        let page = doc.load_page(0).unwrap();
        let text = page.to_text_page(TextPageFlags::COLLECT_VECTORS).unwrap();
        let thin: Vec<f32> = text.blocks().filter(|b| b.r#type() == TextBlockType::Vector).map(|b| {
            let r = b.bounds();
            (r.x1 - r.x0).min(r.y1 - r.y0)
        }).collect();
        eprintln!("w={w}: {thin:?}");
        assert!(thin.len() >= 9 && thin.iter().all(|t| (t - w).abs() < 0.01), "w={w}: {thin:?}");
        let mut sink = ImageSink::new(&std::env::temp_dir());
        let model = page_model(&page, &[], &mut sink).unwrap();
        let out = to_markdown(&[model], &MdOptions { strip_headers: false, images_dir: "g".into() });
        assert!(out.contains("~~MMMM~~") && out.contains("~~WWWW~~"), "w={w}\n{out}");
        assert!(out.contains("| ad1 | deger1 |"), "w={w}\n{out}");
    }
}

/// Eğri olarak çizilen düz çizginin kutusu sıfır yüksekliklidir; o da çizgi kalınlığıyla bildirilir. Ayrı sayfada:
/// tablonun üstünde başka bir çizgi onu örterdi.
#[test]
fn straight_rule_drawn_as_a_curve_keeps_its_box() {
    let content = "1 w 50 100 m 100 100 200 100 250 100 c S";
    let pdf = format!(
        "%PDF-1.7\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [3 0 R] /Count 1 >> endobj\n3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /Contents 4 0 R >> endobj\n4 0 obj << /Length {} >>\nstream\n{content}\nendstream endobj\ntrailer << /Root 1 0 R >>\n",
        content.len()
    );
    let doc = Document::from_bytes(pdf.as_bytes(), "pdf").unwrap();
    let text = doc.load_page(0).unwrap().to_text_page(TextPageFlags::COLLECT_VECTORS).unwrap();
    let thick: Vec<f32> = text.blocks().filter(|b| b.r#type() == TextBlockType::Vector).map(|b| b.bounds().height()).collect();
    assert!(thick.len() == 1 && (thick[0] - 1.).abs() < 0.01, "{thick:?}");
}

#[test]
fn ornek_md_round_trip_keeps_structure() {
    let out = round_trip(ORNEK);
    // Başlıklar ve düzeyleri.
    assert!(out.starts_with("# Yadataş Yerel Belge İşleme Raporu\r\n\r\n"), "{out}");
    for heading in ["## 1. Mimari İlkeler ve Kapsam", "### 1.1 Uygulama Adımları", "## 2. Başarım Ölçümleri ve Örnek Yapılandırma"] {
        assert!(out.contains(&format!("\r\n\r\n{heading}\r\n\r\n")), "{heading}\n{out}");
    }
    // Satır içi biçimler: kalın, italik, üstü çizili, kod, bağlantı.
    for inline in ["**Yadataş**", "*tamamen yerel*", "~~çevrimiçi bulut aktarımı~~", "`pulldown-cmark`", "[3C-1 Markdown Tasarım Belgesi](https://ornek.yerel/tasarim)"] {
        assert!(out.contains(inline), "{inline}\n{out}");
    }
    // Madde işaretli, sıralı ve onay kutulu listeler.
    assert!(out.contains("\r\n\r\n- **Gizlilik:** Belge içeriği ve geçici görseller uygulama dışına çıkmaz.\r\n- **Türkçe Desteği:** UTF-8 ve Türkçe Windows (`Windows-1254`) kodlamaları `ğ, ş, ı, İ, ö, ü, ç` harflerini bozmadan işler.\r\n- **Tek Biçim:**"), "{out}");
    assert!(out.contains("\r\n\r\n1. Kaynak `.md` dosyası `pulldown-cmark` ile çözümlenir ve güvenli HTML'e dönüştürülür.\r\n2. Başlıklar PDF yer imi ağacına eklenir; ilk başlık belge adı olarak atanır.\r\n3. MuPDF `fz_story`"), "{out}");
    assert!(out.contains("\r\n\r\n- [x] Yerel dosya ve göreli resim yolu çözümleme\r\n- [x] HTML betiklerini düz metin olarak kaçırma\r\n- [ ] Gidiş-dönüş (Markdown → PDF → Markdown) doğrulama testleri\r\n\r\n"), "{out}");
    // Alıntı, yatay çizgi.
    assert!(out.contains("\r\n\r\n> **Önemli Not:** İnternet adresli resimler indirilmez;"), "{out}");
    assert!(out.contains("korunur.\r\n\r\n---\r\n\r\n## 2."), "{out}");
    // Tablo.
    assert!(
        out.contains("\r\n\r\n| Belge Türü | Sayfa | Süre | Durum |\r\n| --- | --- | --- | --- |\r\n| Toplantı notu | 2 | 18 ms | Hazır |\r\n| Teknik şartname | 24 | 112 ms | Hazır |\r\n| Görselli kılavuz | 48 | 240 ms | İnceleniyor |\r\n| Büyük arşiv | 100 | 490 ms | Hedef altı |\r\n\r\n"),
        "{out}"
    );
    // Kod bloğu.
    assert!(out.contains("\r\n\r\n```\r\n[markdown_pdf]\r\nkagit = \"A4\"\r\nkenar_boslugu = \"Normal\"\r\nyazi_boyutu = \"Normal\"\r\nsayfa_numarasi = \"alt_orta\"\r\n```\r\n\r\n"), "{out}");
    // Resim.
    assert!(out.ends_with("![](ornek_gorseller/resim-001.jpg)\r\n"), "{out}");
    // Metin eşitliği: Markdown işaretleri ve boşluklar dışında kaynakla aynı (görsel satırı hariç; tablo hizalama satırı yalnız `-`/`:`).
    // Çit dil adı (```toml) PDF'e geçmez.
    let source: String = ORNEK.replace("```toml", "```").lines().filter(|l| !l.starts_with("![")).collect::<Vec<_>>().join("\n");
    let result: String = out.lines().filter(|l| !l.starts_with("![")).collect::<Vec<_>>().join("\n");
    let (l, r) = (letters(&result), letters(&source));
    let at = l.chars().zip(r.chars()).position(|(a, b)| a != b).unwrap_or(l.chars().count().min(r.chars().count()));
    let ctx = |t: &str| t.chars().skip(at.saturating_sub(30)).take(80).collect::<String>();
    assert_eq!(l, r, "ilk fark {at}: çıktı ...{}... kaynak ...{}...", ctx(&l), ctx(&r));
}

/// GFM tablosunun hücre metinleri (satır satır) ve çitli kod bloklarının içeriği, pulldown-cmark ile ayrıştırılır.
fn parsed(markdown: &str) -> (Vec<Vec<String>>, Vec<String>) {
    use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
    let (mut rows, mut codes) = (Vec::<Vec<String>>::new(), Vec::<String>::new());
    let (mut in_cell, mut in_code) = (false, false);
    for event in Parser::new_ext(markdown, Options::ENABLE_TABLES) {
        match event {
            Event::Start(Tag::TableHead | Tag::TableRow) => rows.push(Vec::new()),
            Event::Start(Tag::TableCell) => {
                in_cell = true;
                rows.last_mut().unwrap().push(String::new());
            }
            Event::End(TagEnd::TableCell) => in_cell = false,
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))) => {
                in_code = true;
                codes.push(String::new());
            }
            Event::End(TagEnd::CodeBlock) => in_code = false,
            Event::Text(t) | Event::Code(t) if in_cell => rows.last_mut().unwrap().last_mut().unwrap().push_str(&t),
            Event::Text(t) if in_code => codes.last_mut().unwrap().push_str(&t),
            _ => {}
        }
    }
    (rows, codes)
}

/// Karar 7: hücrelerdeki `\|`, kodun girintisi ve çizgili (tireli) sözcükler gidiş-dönüşte aynen kalır (noktalama dahil).
#[test]
fn round_trip_keeps_cell_escapes_code_content_and_hyphenated_words() {
    let source = r#"# Ayrıntılar

E-posta ve ön-ek gibi çizgili sözcükler paragrafta aynen kalmalıdır.

| Ad | Not |
| --- | --- |
| a\|b | x |
| c | d\|e |

```
fn main() {
    let x = 1;
}
```
"#;
    let out = round_trip(source);
    let (cells, codes) = parsed(&out);
    let (source_cells, source_codes) = parsed(source);
    assert_eq!(cells, source_cells, "{out}");
    assert_eq!(cells[1][0], "a|b");
    assert_eq!(codes, source_codes, "{out}");
    assert!(out.contains("E-posta ve ön-ek gibi"), "{out}");
}
