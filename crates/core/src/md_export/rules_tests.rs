use super::model::{Block, Line, PageModel, Span};
use super::rules::{kept_images, to_markdown, MdOptions};

const BODY: f32 = 11.;

fn span(text: &str, size: f32, bold: bool, italic: bool) -> Span {
    Span { text: text.into(), size, bold, italic, link: None, mono: false, strike: false }
}

fn plain(text: &str) -> Span {
    span(text, BODY, false, false)
}

fn bold(text: &str, size: f32) -> Span {
    span(text, size, true, false)
}

/// Satır kutusu: genişlik karakter sayısından kabaca türetilir.
fn line_at(x0: f32, y0: f32, spans: Vec<Span>) -> Line {
    let size = spans.first().map_or(BODY, |s| s.size);
    let chars: usize = spans.iter().map(|s| s.text.chars().count()).sum();
    Line { spans, bbox: [x0, y0, x0 + chars as f32 * size * 0.5, y0 + size], block_break: false }
}

fn text_block(lines: Vec<Line>) -> Block {
    let bbox = lines.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, l| {
        [b[0].min(l.bbox[0]), b[1].min(l.bbox[1]), b[2].max(l.bbox[2]), b[3].max(l.bbox[3])]
    });
    Block::Text { lines, bbox, quote: false }
}

/// Tek satırlık metin bloğu (x = 72).
fn para(y: f32, spans: Vec<Span>) -> Block {
    text_block(vec![line_at(72., y, spans)])
}

fn text(y: f32, s: &str) -> Block {
    para(y, vec![plain(s)])
}

fn page(blocks: Vec<Block>) -> PageModel {
    PageModel { width: 595., height: 842., blocks }
}

fn opts(strip: bool) -> MdOptions {
    MdOptions { strip_headers: strip, images_dir: "img".into() }
}

fn md(pages: &[PageModel]) -> String {
    to_markdown(pages, &opts(false))
}

/// Gövde yazısını baskın yapan uzun paragraf (11 pt).
fn body(y: f32) -> Block {
    text(y, "Bu, belgenin gövde yazısını oluşturan oldukça uzun bir paragraftır ve en sık boyutu belirler.")
}

const BODY_TEXT: &str = "Bu, belgenin gövde yazısını oluşturan oldukça uzun bir paragraftır ve en sık boyutu belirler.";

#[test]
fn headings_three_levels_from_sizes() {
    let blocks = vec![
        para(100., vec![span("Başlık", 24., false, false)]),
        para(140., vec![span("Alt başlık", 18., false, false)]),
        para(170., vec![span("Üçüncü", 14., false, false)]),
        para(200., vec![span("Dördüncü", 13., false, false)]),
        body(230.),
    ];
    assert_eq!(md(&[page(blocks)]), format!("# Başlık\r\n\r\n## Alt başlık\r\n\r\n### Üçüncü\r\n\r\n### Dördüncü\r\n\r\n{BODY_TEXT}\r\n"));
}

#[test]
fn bold_short_line_is_heading_but_sentence_is_not() {
    let long = "Bu çok uzun kalın satır yüz yirmi karakteri aşıyor ve bu yüzden başlık sayılmamalı çünkü gerçekte bir paragraf gibi duruyor yani";
    assert!(long.chars().count() > 120);
    let blocks = vec![
        para(100., vec![bold("Giriş", BODY)]),
        body(130.),
        para(160., vec![bold("Bu cümle kalındır.", BODY)]),
        para(190., vec![bold(long, BODY)]),
        text_block(vec![line_at(72., 220., vec![bold("İki satırlık", BODY)]), line_at(72., 234., vec![bold("kalın blok", BODY)])]),
    ];
    let out = md(&[page(blocks)]);
    assert!(out.starts_with("# Giriş\r\n\r\n"), "{out}");
    assert!(out.contains("\r\n\r\n**Bu cümle kalındır.**\r\n\r\n"), "{out}");
    assert!(out.contains(&format!("**{long}**")), "{out}");
    assert!(out.contains("**İki satırlık kalın blok**"), "{out}");
    assert_eq!(out.matches("\r\n# ").count() + usize::from(out.starts_with("# ")), 1, "{out}");
}

#[test]
fn bullets_numbers_and_nested_lists() {
    let l = |x, y, t: &str| line_at(x, y, vec![plain(t)]);
    let items = text_block(vec![
        l(72., 100., "• elma"),
        l(72., 114., "– armut"),
        l(90., 128., "◦ iç madde"),
        l(72., 142., "1. bir"),
        l(72., 156., "2) iki"),
        l(72., 170., "a) harf"),
    ]);
    assert_eq!(md(&[page(vec![body(60.), items])]), format!("{BODY_TEXT}\r\n\r\n- elma\r\n- armut\r\n    - iç madde\r\n1. bir\r\n2. iki\r\n1. harf\r\n"));
}

#[test]
fn list_item_continuation_line_joins_the_item() {
    let items = text_block(vec![
        line_at(72., 100., vec![plain("• birinci madde uzun")]),
        line_at(84., 114., vec![plain("devam eder")]),
        line_at(72., 128., vec![plain("• ikinci")]),
    ]);
    assert_eq!(md(&[page(vec![body(60.), items])]), format!("{BODY_TEXT}\r\n\r\n- birinci madde uzun devam eder\r\n- ikinci\r\n"));
}

#[test]
fn table_to_gfm_and_ragged_table_falls_back() {
    let row = |cells: &[&str]| cells.iter().map(|c| (*c).to_owned()).collect::<Vec<_>>();
    let good = Block::Table { rows: vec![row(&["Ad", "Not"]), row(&["Ali", "a|b\nc"]), row(&["Veli", ""])], bbox: [72., 100., 300., 160.] };
    assert_eq!(md(&[page(vec![good])]), "| Ad | Not |\r\n| --- | --- |\r\n| Ali | a\\|b c |\r\n| Veli |  |\r\n");
    let ragged = Block::Table { rows: vec![row(&["a", "b"]), row(&["c"])], bbox: [72., 100., 300., 160.] };
    assert_eq!(md(&[page(vec![ragged])]), "a b\r\n\r\nc\r\n");
}

#[test]
fn bold_italic_marks_at_word_boundaries() {
    let spans = vec![
        plain("Merhaba "),
        span("kalın ", BODY, true, false),
        span("italik", BODY, false, true),
        plain(" ve "),
        span("ikisi", BODY, true, true),
        plain(" bitti."),
    ];
    assert_eq!(md(&[page(vec![body(60.), para(100., spans)])]), format!("{BODY_TEXT}\r\n\r\nMerhaba **kalın** *italik* ve ***ikisi*** bitti.\r\n"));
}

#[test]
fn link_span_becomes_markdown_link() {
    let link = Span { link: Some("https://example.com/a_b (x)".into()), ..plain("örnek [site]") };
    let blocks = vec![body(60.), para(100., vec![plain("Bkz. "), link, plain(".")])];
    assert_eq!(md(&[page(blocks)]), format!("{BODY_TEXT}\r\n\r\nBkz. [örnek \\[site\\]](https://example.com/a_b%20%28x%29).\r\n"));
}

#[test]
fn hyphenated_line_joins() {
    let two = |a: &str, b: &str| text_block(vec![line_at(72., 100., vec![plain(a)]), line_at(72., 114., vec![plain(b)])]);
    assert_eq!(md(&[page(vec![body(60.), two("bu bel-", "geler çok önemli")])]), format!("{BODY_TEXT}\r\n\r\nbu belgeler çok önemli\r\n"));
    // Sonraki satır büyük harfle başlıyorsa tire kalır.
    assert_eq!(md(&[page(vec![body(60.), two("e-", "Posta adresi")])]), format!("{BODY_TEXT}\r\n\r\ne- Posta adresi\r\n"));
}

#[test]
fn paragraph_continues_across_page_break() {
    let p1 = page(vec![body(60.), text(700., "Bu cümle sayfa")]);
    let p2 = page(vec![text(80., "sonunda biter."), text(100., "Yeni paragraf başlar.")]);
    assert_eq!(md(&[p1, p2]), format!("{BODY_TEXT}\r\n\r\nBu cümle sayfa sonunda biter.\r\n\r\nYeni paragraf başlar.\r\n"));
    // Önceki sayfa noktayla (ya da : ? !) bitiyorsa birleşmez.
    for end in [".", ":", "?", "!"] {
        let p1 = page(vec![body(60.), text(700., &format!("Cümle biter{end}"))]);
        let p2 = page(vec![text(80., "ikinci sayfa")]);
        assert_eq!(md(&[p1, p2]), format!("{BODY_TEXT}\r\n\r\nCümle biter{end}\r\n\r\nikinci sayfa\r\n"));
    }
}

fn footer(y_text: f32, s: &str) -> Block {
    para(y_text, vec![plain(s)])
}

#[test]
fn strip_headers_removes_repeating_and_page_numbers() {
    let pages: Vec<PageModel> = (1..=3)
        .map(|n| {
            page(vec![
                para(20., vec![plain("Yıllık Rapor 2026")]),
                text(300., &format!("Sayfa {n} gövde metni bulunur.")),
                para(800., vec![plain(&format!("Belge No 1{n}"))]),
                footer(815., &n.to_string()),
            ])
        })
        .collect();
    let out = to_markdown(&pages, &opts(true));
    assert_eq!(out, "Sayfa 1 gövde metni bulunur.\r\n\r\nSayfa 2 gövde metni bulunur.\r\n\r\nSayfa 3 gövde metni bulunur.\r\n");
    // Kapalıyken hepsi yazılır.
    let all = to_markdown(&pages, &opts(false));
    assert!(all.contains("Yıllık Rapor 2026") && all.contains("Belge No 12"), "{all}");
}

#[test]
fn strip_headers_page_number_patterns_case_insensitive() {
    let footers = ["Sayfa 1 / 3", "PAGE 2 OF 3", "- 3 -"];
    let pages: Vec<PageModel> = footers.iter().enumerate().map(|(i, f)| page(vec![text(300., &format!("Metin {}.", i + 1)), footer(810., f)])).collect();
    assert_eq!(to_markdown(&pages, &opts(true)), "Metin 1.\r\n\r\nMetin 2.\r\n\r\nMetin 3.\r\n");
}

/// M8: tek başına sayı ancak sayfalar boyunca artan bir dizi oluşturuyorsa atılır.
#[test]
fn strip_headers_lone_number_needs_increasing_sequence() {
    let mk = |nums: &[Option<&str>]| -> Vec<PageModel> {
        nums.iter().enumerate().map(|(i, n)| page([vec![text(300., &format!("Metin {}.", i + 1))], n.iter().map(|n| footer(810., n)).collect()].concat())).collect()
    };
    // Artmayan sayılar (2024, 7) yazılır.
    let out = to_markdown(&mk(&[Some("2024"), Some("7")]), &opts(true));
    assert!(out.contains("2024") && out.contains("7\r\n"), "{out}");
    // Yalnız bir sayfada tek sayı: dizi yok, yazılır.
    let out = to_markdown(&mk(&[Some("42"), None]), &opts(true));
    assert!(out.contains("42"), "{out}");
    // Artan dizi atılır.
    let out = to_markdown(&mk(&[Some("4"), Some("5"), Some("6")]), &opts(true));
    assert_eq!(out, "Metin 1.\r\n\r\nMetin 2.\r\n\r\nMetin 3.\r\n");
}

/// Review Focus 3: tablo hücreleri ve tek sayfalık belge asla ayıklanmaz.
#[test]
fn strip_headers_keeps_table_rows_and_single_page() {
    let table = || Block::Table { rows: vec![vec!["Ürün".into(), "Adet".into()], vec!["Elma".into(), "3".into()]], bbox: [72., 10., 300., 60.] };
    let pages: Vec<PageModel> = (0..2).map(|_| page(vec![table(), text(300., "Gövde.")])).collect();
    let out = to_markdown(&pages, &opts(true));
    assert_eq!(out.matches("| Ürün | Adet |").count(), 2, "{out}");
    // Tek sayfa: üst bilgi, alt bilgi ve sayfa numarası olduğu gibi kalır.
    let single = page(vec![para(20., vec![plain("Yıllık Rapor 2026")]), text(300., "Gövde."), footer(815., "Sayfa 1 / 1")]);
    let out = to_markdown(&[single], &opts(true));
    assert!(out.contains("Yıllık Rapor 2026") && out.contains("Sayfa 1 / 1"), "{out}");
}

#[test]
fn strip_headers_off_keeps_everything() {
    let pages: Vec<PageModel> = (1..=2).map(|n| page(vec![para(20., vec![plain("Üst bilgi")]), text(300., "Gövde."), footer(815., &format!("No {n}."))])).collect();
    let out = to_markdown(&pages, &opts(false));
    assert_eq!(out.matches("Üst bilgi").count(), 2, "{out}");
    assert!(out.contains("No 1.") && out.contains("No 2."), "{out}");
}

#[test]
fn markdown_special_chars_escaped() {
    let cases = [
        ("# başlık değil", "\\# başlık değil"),
        ("> alıntı değil", "\\> alıntı değil"),
        ("+ artı", "\\+ artı"),
        ("-5 derece", "\\-5 derece"),
        ("= eşit", "\\= eşit"),
        ("`kod", "\\`kod"),
        ("2024. yıl başı", "2024\\. yıl başı"),
        ("12345) madde", "12345\\) madde"),
        ("a*b_c [d] e\\f", "a\\*b\\_c \\[d\\] e\\\\f"),
    ];
    for (input, want) in cases {
        // Tek kelimelik ikinci satır liste/başlık sayılmasın diye bloğun ilk satırı.
        let out = md(&[page(vec![body(60.), text(100., input)])]);
        assert_eq!(out, format!("{BODY_TEXT}\r\n\r\n{want}\r\n"), "{input}");
    }
}

#[test]
fn turkish_text_and_crlf_output() {
    let blocks = vec![text(100., "Çağrı ığüşö ÇĞİÖŞÜ İstanbul'da."), text(130., "İkinci paragraf.")];
    let out = md(&[page(blocks)]);
    assert_eq!(out, "Çağrı ığüşö ÇĞİÖŞÜ İstanbul'da.\r\n\r\nİkinci paragraf.\r\n");
    assert!(!out.starts_with('\u{feff}'));
    assert_eq!(out.matches('\n').count(), out.matches("\r\n").count());
    assert_eq!(md(&[page(vec![])]), "");
}

#[test]
fn image_link_path_is_percent_encoded() {
    let img = || Block::Image { name: "resim-001.png".into(), bbox: [72., 200., 172., 300.] };
    let mut o = opts(false);
    assert_eq!(to_markdown(&[page(vec![body(60.), img()])], &o), format!("{BODY_TEXT}\r\n\r\n![](img/resim-001.png)\r\n"));
    o.images_dir = "rapor (2)_gorseller".into();
    assert_eq!(to_markdown(&[page(vec![img()])], &o), "![](rapor%20%282%29_gorseller/resim-001.png)\r\n");
}

/// Markdown'ı pulldown-cmark ile çizip görünen metni (boşluksuz) toplar.
fn rendered_text(markdown: &str) -> String {
    use pulldown_cmark::{Event, Options, Parser};
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    Parser::new_ext(markdown, opts)
        .filter_map(|e| match e {
            Event::Text(t) | Event::Code(t) => Some(t.to_string()),
            _ => None,
        })
        .collect::<String>()
        .split_whitespace()
        .collect()
}

fn visible(text: &str) -> String {
    text.split_whitespace().collect()
}

/// Karar 1: düz yazı ve düz satırlara düşen tablo satırları Markdown çizildiğinde aynı metni verir (yorum, çizgi, etiket, varlık yok olmaz).
#[test]
fn literal_text_renders_back_to_the_same_visible_text() {
    let samples = [
        "<!-- gizli yorum -->",
        "---",
        "===",
        "***",
        "<b>kalın</b> <https://x.org> <br/>",
        "Tom & Jerry &amp; &#35; &copy;",
        "`kod` ``çift`` ~~üstü~~ ~~~",
        "a < b ve 5 > 3",
        "2024. yıl başı 12345) x 1. y",
        "[bağ](http://x) ![r](y) _a_ *b* \\c",
        "> alıntı # başlık + artı - eksi = eşit",
    ];
    for sample in samples {
        let out = md(&[page(vec![body(60.), text(100., sample)])]);
        assert_eq!(rendered_text(&out), visible(&format!("{BODY_TEXT} {sample}")), "{sample}\n{out}");
    }
    // Düz satırlara düşen (düzensiz) tablo satırları da aynı kaçırıcıyı kullanır.
    let row = |cells: &[&str]| cells.iter().map(|c| (*c).to_owned()).collect::<Vec<_>>();
    let ragged = Block::Table { rows: vec![row(&["---", "<!-- x -->"]), row(&["===", "a"]), row(&["<i>"])], bbox: [0.; 4] };
    let out = md(&[page(vec![ragged])]);
    assert_eq!(rendered_text(&out), visible("--- <!-- x --> === a <i>"), "{out}");
    // GFM hücresi: dikey çizgi ve etiket görünen metin olarak kalır.
    let table = Block::Table { rows: vec![row(&["a|b", "<!-- c -->"]), row(&["---", "d"])], bbox: [0.; 4] };
    let out = md(&[page(vec![table])]);
    assert_eq!(rendered_text(&out), visible("a|b <!-- c --> --- d"), "{out}");
}

/// Karar 3: bant ve konum anahtarın parçasıdır; ardışık numara sayfa farkıyla artar.
#[test]
fn strip_headers_needs_same_band_position_and_page_gap_increments() {
    let strip = |pages: Vec<PageModel>| to_markdown(&pages, &opts(true));
    let one = |n: usize, extra: Vec<Block>| page([vec![text(300., &format!("Metin {n}."))], extra].concat());
    // Üstteki "Invoice 12" ile alttaki "Invoice 34" farklı bantta: ikisi de kalır.
    let out = strip(vec![one(1, vec![para(20., vec![plain("Invoice 12")])]), one(2, vec![footer(815., "Invoice 34")])]);
    assert!(out.contains("Invoice 12") && out.contains("Invoice 34"), "{out}");
    // Aynı bantta ama 6 pt'den uzak konum: tekrar sayılmaz.
    let out = strip(vec![one(1, vec![para(20., vec![plain("Rapor No 5")])]), one(2, vec![para(50., vec![plain("Rapor No 5")])])]);
    assert!(out.contains("Rapor No 5"), "{out}");
    // 2024 ve 2026: artış sayfa farkına (1) eşit değil.
    let out = strip(vec![one(1, vec![footer(815., "2024")]), one(2, vec![footer(815., "2026")])]);
    assert!(out.contains("2024") && out.contains("2026"), "{out}");
    // Aynı sayfadaki iki aynı satır tekrar sayılmaz.
    let out = strip(vec![one(1, vec![para(20., vec![plain("Üst bilgi")]), para(24., vec![plain("Üst bilgi")])]), one(2, vec![])]);
    assert_eq!(out.matches("Üst bilgi").count(), 2, "{out}");
    // Boş sayfa arada: 1 ve 3 numarası sayfa farkı 2 ile artıyor, atılır.
    let out = strip(vec![one(1, vec![footer(815., "1")]), page(vec![]), one(3, vec![footer(815., "3")])]);
    assert_eq!(out, "Metin 1.\r\n\r\nMetin 3.\r\n");
    // Gerçek tekrar konumu 6 pt içinde oynasa da düşer.
    let out = strip(vec![one(1, vec![para(20., vec![plain("Gizli")])]), one(2, vec![para(23., vec![plain("Gizli")])])]);
    assert!(!out.contains("Gizli"), "{out}");
}

/// Karar 6: boş sayfa paragraf sürekliliğini keser.
#[test]
fn paragraph_does_not_continue_across_an_empty_page() {
    let out = md(&[page(vec![body(60.), text(700., "Yarım kalan")]), page(vec![]), page(vec![text(80., "sonraki sayfa")])]);
    assert!(out.ends_with("Yarım kalan\r\n\r\nsonraki sayfa\r\n"), "{out}");
}

fn mono(text: &str) -> Span {
    Span { mono: true, ..plain(text) }
}

fn quote_of(block: Block) -> Block {
    match block {
        Block::Text { lines, bbox, .. } => Block::Text { lines, bbox, quote: true },
        other => other,
    }
}

/// Aynı satırda ayrı parçalar halinde duran liste işareti ve metin (stext iki satır verir).
#[test]
fn marker_as_separate_line_makes_ordered_and_bulleted_items() {
    let l = |x, y, t: &str| line_at(x, y, vec![plain(t)]);
    let items = text_block(vec![
        l(60., 100., "1."),
        l(78., 100., "Dosyayı aç"),
        l(60., 116., "2."),
        l(78., 116., "Dönüştürücüyü seç"),
        l(60., 132., "•"),
        l(75., 132., "madde"),
    ]);
    assert_eq!(md(&[page(vec![body(60.), items])]), format!("{BODY_TEXT}\r\n\r\n1. Dosyayı aç\r\n2. Dönüştürücüyü seç\r\n- madde\r\n"));
}

#[test]
fn checkbox_items_become_task_list_items() {
    let l = |y, t: &str| line_at(72., y, vec![plain(t)]);
    let items = text_block(vec![l(100., "• ☑ yapıldı"), l(114., "☐ yapılacak"), l(128., "[x] bitti"), l(142., "- [ ] bekliyor"), l(156., "✓ tamam"), l(170., "☒ iptal")]);
    assert_eq!(
        md(&[page(vec![body(60.), items])]),
        format!("{BODY_TEXT}\r\n\r\n- [x] yapıldı\r\n- [ ] yapılacak\r\n- [x] bitti\r\n- [ ] bekliyor\r\n- [x] tamam\r\n- [x] iptal\r\n")
    );
}

/// Başlık metninin sonundaki `#` dizisi kapanış işareti sayılıp yutulmaz ("Fiyat #" başlıkta kalır).
#[test]
fn trailing_hashes_in_heading_text_survive_render_back() {
    for text in ["Fiyat #", "Fiyat ##", "Madde #1 #", "#", "##"] {
        let blocks = vec![para(100., vec![span(text, 20., true, false)]), body(140.)];
        let out = md(&[page(blocks)]);
        let heading = out.lines().next().unwrap();
        assert!(rendered_text(heading).starts_with(&visible(text)), "{text}: {heading}");
    }
}

/// Başlıkta numaranın noktası kaçırılmaz (`## 1\.` değil `## 1.`).
#[test]
fn numbered_heading_keeps_its_dot() {
    let blocks = vec![para(100., vec![span("1. Mimari İlkeler", 20., true, false)]), body(140.)];
    assert!(md(&[page(blocks)]).starts_with("# 1. Mimari İlkeler\r\n"));
}

#[test]
fn monospace_lines_become_a_fenced_block_with_indent_and_blank_lines() {
    let size = 11.;
    let mline = |x: f32, y: f32, t: &str| line_at(x, y, vec![mono(t)]);
    // Genişlik karakter başına 5,5 pt: 2 boşluk girinti = 11 pt.
    let code = text_block(vec![mline(74., 200., "fn main() {"), mline(85., 214., "println!(\"a\");"), mline(74., 228., "}"), mline(74., 256., "// son")]);
    let out = md(&[page(vec![body(60.), code, body(300.)])]);
    assert_eq!(out, format!("{BODY_TEXT}\r\n\r\n```\r\nfn main() {{\r\n  println!(\"a\");\r\n}}\r\n\r\n// son\r\n```\r\n\r\n{BODY_TEXT}\r\n"));
    let _ = size;
    // Kodda üç ters tırnak varsa çit uzar; satır başındaki Markdown işaretleri kaçırılmaz.
    let code = text_block(vec![mline(74., 200., "# not heading"), mline(74., 214., "```"), mline(74., 228., "- not list")]);
    let out = md(&[page(vec![body(60.), code])]);
    assert!(out.ends_with("````\r\n# not heading\r\n```\r\n- not list\r\n````\r\n"), "{out}");
}

#[test]
fn inline_monospace_becomes_code_span_and_single_mono_line_too() {
    let spans = vec![plain("Çalıştır "), mono("cargo build"), plain(" komutunu "), mono("a`b"), plain(".")];
    let out = md(&[page(vec![body(60.), para(100., spans)])]);
    assert!(out.ends_with("Çalıştır `cargo build` komutunu ``a`b``.\r\n"), "{out}");
    // Tek satırlık kod bloğu satır içi kod olur.
    let out = md(&[page(vec![body(60.), para(100., vec![mono("cargo test")])])]);
    assert!(out.ends_with("\r\n\r\n`cargo test`\r\n"), "{out}");
}

/// Belgenin çoğu sabit aralıklıysa (daktilo belgesi) kod algılanmaz; yoksa her şey kod olurdu.
#[test]
fn mostly_monospace_document_is_not_code() {
    let blocks: Vec<Block> = (0..4).map(|i| text_block(vec![line_at(72., 100. + 40. * i as f32, vec![mono("Bu satır sabit aralıklı yazı tipiyle yazılmıştır.")]), line_at(72., 114. + 40. * i as f32, vec![mono("İkinci satır da öyle.")])])).collect();
    let out = md(&[page(blocks)]);
    assert!(!out.contains("```") && !out.contains('`'), "{out}");
}

#[test]
fn quote_rule_and_strikethrough() {
    let q1 = quote_of(text_block(vec![line_at(80., 200., vec![plain("Birinci alıntı satırı")]), line_at(80., 214., vec![plain("devam eder.")])]));
    let q2 = quote_of(para(240., vec![plain("İkinci alıntı paragrafı.")]).clone());
    let rule = Block::Rule { bbox: [72., 280., 523., 281.] };
    let struck = para(300., vec![plain("Bu "), Span { strike: true, ..plain("eski") }, plain(" yeni "), Span { strike: true, bold: true, ..plain("kalın") }, plain(".")]);
    let out = md(&[page(vec![body(60.), q1, q2, rule, struck])]);
    assert_eq!(
        out,
        format!("{BODY_TEXT}\r\n\r\n> Birinci alıntı satırı devam eder.\r\n>\r\n> İkinci alıntı paragrafı.\r\n\r\n---\r\n\r\nBu ~~eski~~ yeni **~~kalın~~**.\r\n")
    );
}

/// Alıntı içindeki liste ve başlık işareti alıntı önekiyle yazılır.
#[test]
fn quote_with_list_keeps_prefix_on_every_line() {
    let l = |y, t: &str| line_at(80., y, vec![plain(t)]);
    let q = quote_of(text_block(vec![l(200., "• bir"), l(214., "• iki")]));
    let out = md(&[page(vec![body(60.), q])]);
    assert!(out.ends_with("> - bir\r\n> - iki\r\n"), "{out}");
}

fn image_at(name: &str, y: f32) -> Block {
    Block::Image { name: name.into(), bbox: [50., y, 110., y + 20.] }
}

#[test]
fn repeated_header_image_is_dropped_only_when_strip_is_on_and_files_are_pruned() {
    let pages: Vec<PageModel> = (1..=3).map(|n| page(vec![image_at("resim-001.png", 20.), text(300., &format!("Metin {n}.")), image_at("resim-002.png", 400. + n as f32)])).collect();
    let on = to_markdown(&pages, &opts(true));
    assert!(!on.contains("resim-001"), "{on}");
    assert_eq!(on.matches("resim-002.png").count(), 3, "{on}");
    let off = to_markdown(&pages, &opts(false));
    assert_eq!(off.matches("resim-001.png").count(), 3, "{off}");
    assert_eq!(kept_images(&pages, true), ["resim-002.png"]);
    assert_eq!(kept_images(&pages, false), ["resim-001.png", "resim-002.png"]);
    // Tek sayfada ya da farklı konumlarda tekrar sayılmaz.
    let one = vec![page(vec![image_at("resim-001.png", 20.)]), page(vec![image_at("resim-001.png", 60.)])];
    assert!(to_markdown(&one, &opts(true)).contains("resim-001.png"));
}

/// Aynı resim dosyası birden çok yerde aynı bağlantıyla yazılır (yinelenen dosya yok).
#[test]
fn same_image_name_links_the_same_file_each_time() {
    let out = md(&[page(vec![body(60.), image_at("resim-001.png", 300.)]), page(vec![image_at("resim-001.png", 300.)])]);
    assert_eq!(out.matches("![](img/resim-001.png)").count(), 2, "{out}");
}

/// Karar 1: orijinal blok sınırında satır sonu tiresi kaldırılmaz (`parça-` + `numara` iki ayrı blok); aynı bloktaki sarılmış sözcük birleşir.
#[test]
fn hyphen_at_an_original_block_boundary_is_kept() {
    let mut second = line_at(72., 114., vec![plain("numara burada")]);
    second.block_break = true;
    let merged = text_block(vec![line_at(72., 100., vec![plain("liste parça-")]), second]);
    let wrapped = text_block(vec![line_at(72., 200., vec![plain("bel-")]), line_at(72., 214., vec![plain("geler çok")])]);
    let out = md(&[page(vec![body(60.), merged, wrapped])]);
    assert!(out.contains("liste parça- numara burada"), "{out}");
    assert!(out.contains("belgeler çok"), "{out}");
}

fn mline(x: f32, y: f32, t: &str) -> Line {
    line_at(x, y, vec![mono(t)])
}

/// Karar 2: kodda ortak girinti, sondaki boşluk ve içteki boşluklar korunur; boş satır yalnız geometriden gelir (tek aralık bile).
#[test]
fn code_keeps_common_indent_trailing_and_inner_spaces_and_blank_from_geometry() {
    // Her satır 5,5 pt/karakter; metin baştaki boşlukları taşır (kutu onları da kapsar). İki satır arası 28 pt = 2 satır aralığı → bir boş satır.
    let code = text_block(vec![mline(74., 200., "    a  =  1  "), mline(74., 228., "    b")]);
    let out = md(&[page(vec![body(60.), code])]);
    assert!(out.ends_with("```\r\n    a  =  1  \r\n\r\n    b\r\n```\r\n"), "{out:?}");
    // Normal satır aralığında boş satır yok.
    let tight = text_block(vec![mline(74., 200., "x"), mline(74., 214., "y"), mline(74., 228., "z")]);
    assert!(md(&[page(vec![body(60.), tight])]).ends_with("```\r\nx\r\ny\r\nz\r\n```\r\n"));
}

#[test]
fn inline_code_keeps_repeated_spaces() {
    let out = md(&[page(vec![body(60.), para(100., vec![plain("Yaz "), mono("a  b   c"), plain(" şöyle.")])])]);
    assert!(out.ends_with("Yaz `a  b   c` şöyle.\r\n"), "{out:?}");
}

/// Karar 5: aynı dosya farklı yerde/boyutta görünüyorsa tekrar sayılmaz; kutusu da eşleşiyorsa ayıklanır.
#[test]
fn header_image_drop_needs_matching_displayed_bounds() {
    let img = |x: f32, w: f32| Block::Image { name: "resim-001.png".into(), bbox: [x, 20., x + w, 40.] };
    let pages = |a: Block, b: Block| vec![page(vec![a, text(300., "Birinci.")]), page(vec![b, text(300., "Ikinci.")])];
    assert!(to_markdown(&pages(img(50., 60.), img(300., 60.)), &opts(true)).matches("resim-001.png").count() == 2);
    assert!(to_markdown(&pages(img(50., 60.), img(50., 120.)), &opts(true)).matches("resim-001.png").count() == 2);
    assert!(!to_markdown(&pages(img(50., 60.), img(52., 60.)), &opts(true)).contains("resim-001.png"));
    // Başlıkta tekrar eden resim ayıklanırken gövdedeki kullanımı ve dosyası kalır.
    let mixed = vec![page(vec![img(50., 60.), text(300., "Birinci."), Block::Image { name: "resim-001.png".into(), bbox: [100., 400., 300., 500.] }]), page(vec![img(50., 60.), text(300., "Ikinci.")])];
    let out = to_markdown(&mixed, &opts(true));
    assert_eq!(out.matches("resim-001.png").count(), 1, "{out}");
    assert_eq!(kept_images(&mixed, true), ["resim-001.png"]);
}
