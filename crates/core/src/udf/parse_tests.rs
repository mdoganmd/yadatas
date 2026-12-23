use super::*;
use std::path::PathBuf;

fn fx(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/udf-sentetik").join(name)
}

fn open(name: &str) -> UdfPackage {
    read_package(&fx(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn paras(blocks: &[Block]) -> Vec<&Paragraph> {
    blocks.iter().filter_map(|b| if let Block::Paragraph(p) = b { Some(p) } else { None }).collect()
}

fn ptext(p: &Paragraph) -> String {
    p.runs.iter().map(|r| r.text.as_str()).collect()
}

#[test]
fn reads_plain_petition() {
    let c = open("duz-dilekce.udf").content;
    assert_eq!((c.page.width_pt, c.page.height_pt), (595.0, 842.0));
    assert_eq!((c.page.left, c.page.right, c.page.top, c.page.bottom), (70.8, 56.7, 56.7, 56.7));
    let Block::Paragraph(p) = &c.body[0] else { panic!("first block is not a paragraph") };
    assert_eq!(p.align, Align::Center);
    assert!(p.runs[0].bold && p.runs[0].text.starts_with("ANKARA"));
    let ps = paras(&c.body);
    assert_eq!(ps[2].align, Align::Justify);
    assert_eq!(ps[2].first_line, 28.0);
    assert!(c.header.is_none() && c.footer.is_none());
}

#[test]
fn tab_runs_and_stops() {
    let c = open("sekmeli.udf").content;
    let ps = paras(&c.body);
    assert!(ps[0].runs.iter().any(|r| r.kind == RunKind::Tab));
    assert_eq!(ps[0].tab_stops, vec![(70.0, Align::Left), (140.0, Align::Left)]);
    assert_eq!(ptext(ps[0]).replace('\t', "|").trim_end(), "Davacı|: Ali Veli");
}

#[test]
fn tables_and_images() {
    let c = open("tablolu.udf").content;
    let tables: Vec<&Table> = c.body.iter().filter_map(|b| if let Block::Table(t) = b { Some(t) } else { None }).collect();
    assert_eq!(tables.len(), 2);
    assert!(tables[0].border && tables[0].rows.len() == 2 && tables[0].rows.iter().all(|r| r.len() == 2));
    assert!(!tables[1].border && tables[1].rows.len() == 1 && tables[1].rows[0].len() == 2);
    let Block::Paragraph(p) = &tables[0].rows[1][1][0] else { panic!() };
    assert_eq!(ptext(p).trim_end(), "Sağ alt");

    let c = open("resimli.udf").content;
    let Some(Block::Image(img)) = c.body.iter().find(|b| matches!(b, Block::Image(_))) else { panic!("no image") };
    assert!(img.png.starts_with(b"\x89PNG"));
    assert_eq!(img.align, Align::Center);
    let Some(Block::Table(t)) = c.body.iter().find(|b| matches!(b, Block::Table(_))) else { panic!() };
    assert!(matches!(t.rows[0][0][0], Block::Image(_)));
}

#[test]
fn header_footer() {
    let c = open("ust-alt-bilgi.udf").content;
    let h = c.header.unwrap();
    assert_eq!(h.start_page, 2);
    assert!(paras(&h.blocks)[0].runs[0].text.contains("Esas No"));
    let f = c.footer.unwrap();
    let pn = f.page_number.unwrap();
    assert!(pn.bold && !pn.italic && pn.size == 11.0 && pn.separator == "/");
    assert_eq!(f.start_page, 1);
    assert_eq!(paras(&c.body).len(), 110);
}

#[test]
fn utf16_offsets() {
    let c = open("turkce.udf").content;
    let ps = paras(&c.body);
    let bold = ps[2].runs.iter().find(|r| r.bold).unwrap();
    assert_eq!(bold.text, "KALIN ŞEY");
    assert!(ps[2].runs[0].text.contains('\u{1F600}'));
}

#[test]
fn turkish_text_exact() {
    let c = open("turkce.udf").content;
    assert!(String::from_utf16(&c.text).unwrap().contains("ğüşıöçİĞÜŞÖÇ"));
    let ps = paras(&c.body);
    assert!(ptext(ps[0]).contains("ğüşıöçİĞÜŞÖÇ"));
    assert!(ps[1].runs.iter().any(|r| r.italic) && ps[1].runs.iter().any(|r| r.underline) && ps[1].runs.iter().any(|r| r.size == Some(20.0)));
}

#[test]
fn orphan_and_overflowing_ranges_keep_text() {
    let c = open("tasan-konum.udf").content;
    let texts: Vec<String> = paras(&c.body).iter().map(|p| ptext(p).trim().to_string()).collect();
    assert_eq!(texts, vec!["Birinci satır", "Kapsanmayan satır", "Son satır", ""]);
}

#[test]
fn unknown_format_id_still_parses() {
    let bytes = mupdf::archive::Archive::open(fx("duz-dilekce.udf").to_str().unwrap()).unwrap().read("content.xml").unwrap();
    let xml = String::from_utf8(bytes).unwrap();
    assert!(xml.contains("format_id=\"1.8\""));
    let c = parse::parse_content(&xml.replace("format_id=\"1.8\"", "format_id=\"9.9\"")).unwrap();
    assert_eq!(paras(&c.body).len(), 5);
}

#[test]
fn bad_files_fail_cleanly() {
    for n in ["bozuk-zip.udf", "xml-bozuk.udf", "yok.udf"] {
        assert_eq!(read_package(&fx(n)).unwrap_err(), CoreError::UdfOpenFailed, "{n}");
    }
}

#[test]
fn verify_code_and_sign_bytes() {
    let p = open("iki-imzali.udf");
    assert_eq!(p.verify_code.as_deref(), Some("AB12CD34"));
    assert!(p.sign.is_some_and(|s| s.len() > 100 && s[0] == 0x30));
    let p = open("duz-dilekce.udf");
    assert!(p.sign.is_none() && p.verify_code.is_none());
    assert_eq!(open("imza-bozuk.udf").sign.map(|s| s.len()), Some(10));
}

#[test]
fn turkish_file_name_opens() {
    assert!(read_package(&fx("Örnek Dilekçe ğüşıöç.udf")).is_ok());
}

#[test]
fn xml_entities_and_cdata() {
    let xml = "<?xml version=\"1.0\"?><template><content><![CDATA[a<b&c\n]]></content><elements><paragraph><content startOffset=\"0\" length=\"4\" family=\"A &amp; B &#65;&#x42;\"/></paragraph></elements></template>";
    let c = parse::parse_content(xml).unwrap();
    assert_eq!(String::from_utf16(&c.text).unwrap(), "a<b&c\n");
    let Block::Paragraph(p) = &c.body[0] else { panic!() };
    assert_eq!(p.runs[0].family.as_deref(), Some("A & B AB"));
    assert_eq!(p.runs[0].text, "a<b&");
}

fn plain_xml() -> String {
    let bytes = mupdf::archive::Archive::open(fx("duz-dilekce.udf").to_str().unwrap()).unwrap().read("content.xml").unwrap();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn landscape_swaps_page_size() {
    let c = parse::parse_content(&plain_xml().replace("paperOrientation=\"1\"", "paperOrientation=\"2\"")).unwrap();
    assert_eq!((c.page.width_pt, c.page.height_pt), (842.0, 595.0));
}

#[test]
fn encodings_are_strict() {
    let xml = plain_xml();
    let mut le = vec![0xFF, 0xFE];
    le.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(paras(&parse::parse_content_bytes(&le).unwrap().body).len(), 5);
    let mut bad = xml.into_bytes();
    bad.extend([0xFF, 0xFE, 0xFD]);
    assert_eq!(parse::parse_content_bytes(&bad).unwrap_err(), CoreError::UdfOpenFailed);
}

#[test]
fn deep_nesting_fails_cleanly() {
    let deep = format!("<template>{}{}</template>", "<a>".repeat(10_000), "</a>".repeat(10_000));
    assert_eq!(parse::parse_content(&deep).unwrap_err(), CoreError::UdfOpenFailed);
}

#[test]
fn non_finite_numbers_are_absent_and_big_offsets_exact() {
    let xml = "<template><content><![CDATA[ab\r\ncd]]></content><elements><paragraph LeftIndent=\"NaN\" RightIndent=\"inf\"><content startOffset=\"0\" length=\"3\"/></paragraph></elements></template>";
    let c = parse::parse_content(xml).unwrap();
    assert_eq!(String::from_utf16(&c.text).unwrap(), "ab\ncd");
    let Block::Paragraph(p) = &c.body[0] else { panic!() };
    assert_eq!((p.left_indent, p.right_indent), (0.0, 0.0));
    assert_eq!(p.runs[0].text, "ab\n");
    // 2^24 + 1 f32'de kesin değildir; usize okunmazsa "x" çıkardı
    let text = "x".repeat(16_777_217) + "y";
    let xml = format!("<template><content><![CDATA[{text}]]></content><elements><paragraph><content startOffset=\"16777217\" length=\"1\"/></paragraph></elements></template>");
    let Block::Paragraph(p) = &parse::parse_content(&xml).unwrap().body[1] else { panic!() };
    assert_eq!(p.runs[0].text, "y");
}

#[test]
fn whitespace_inside_plain_content_is_kept() {
    let c = parse::parse_content("<template><content>  a b  </content></template>").unwrap();
    assert_eq!(String::from_utf16(&c.text).unwrap(), "  a b  ");
}

#[test]
fn pretty_printed_cdata_offsets() {
    let xml = "<template>\n<content>\n  <![CDATA[Merhaba dünya\n]]>\n</content>\n<elements><paragraph><content startOffset=\"0\" length=\"7\" bold=\"true\"/></paragraph></elements></template>";
    let c = parse::parse_content(xml).unwrap();
    assert_eq!(String::from_utf16(&c.text).unwrap(), "Merhaba dünya\n");
    let Block::Paragraph(p) = &c.body[0] else { panic!() };
    assert!(p.runs[0].bold && p.runs[0].text == "Merhaba");
}

#[test]
fn odd_utf16_byte_fails() {
    assert_eq!(parse::parse_content_bytes(&[0xFF, 0xFE, 0x3C]).unwrap_err(), CoreError::UdfOpenFailed);
}

fn doc(text: &str, elements: &str) -> String {
    format!("<?xml version=\"1.0\"?><template><content><![CDATA[{text}]]></content><elements>{elements}</elements></template>")
}

#[test]
fn overlapping_huge_runs_are_refused_fast() {
    let text = "x".repeat(1_000_000);
    let runs = "<content startOffset=\"0\" length=\"1000000\"/>".repeat(20_000);
    let xml = doc(&text, &format!("<paragraph>{runs}</paragraph>"));
    let t = std::time::Instant::now();
    assert_eq!(parse::parse_content(&xml).unwrap_err(), CoreError::UdfOpenFailed);
    assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
}

#[test]
fn large_uncovered_text_is_linear() {
    let text = "satır\n".repeat(100_000);
    let paras = "<paragraph><content startOffset=\"0\" length=\"1\"/></paragraph>".repeat(2_000);
    let t = std::time::Instant::now();
    let c = parse::parse_content(&doc(&text, &paras)).unwrap();
    assert!(t.elapsed().as_secs() < 2, "{:?}", t.elapsed());
    assert!(c.body.len() >= 100_000);
}

#[test]
fn bad_numbers_are_clamped() {
    let xml = doc("a\n", "<paragraph TabSet=\"NaN:0,inf:0,1e30:0,70:0\" LeftIndent=\"1e30\" SpaceAbove=\"inf\"><content startOffset=\"0\" length=\"2\" size=\"1e30\"/></paragraph>");
    let c = parse::parse_content(&xml).unwrap();
    let Block::Paragraph(p) = &c.body[0] else { panic!() };
    assert_eq!(p.tab_stops, vec![(70.0, Align::Left)]);
    assert_eq!(p.left_indent, 5000.0);
    assert_eq!(p.space_above, 0.0);
    assert_eq!(p.runs[0].size, Some(1000.0));
}

#[test]
fn tab_alignments_and_malformed_tabset() {
    let xml = doc("a", "<paragraph TabSet=\"200:5:0,83.0:2:0, 100:1:0,120:4:0,x:1,,:2,150,-3:0:0,90:q\"><content startOffset=\"0\" length=\"1\"/></paragraph>");
    let c = parse::parse_content(&xml).unwrap();
    let Block::Paragraph(p) = &c.body[0] else { panic!() };
    use Align::{Center, Left, Right};
    assert_eq!(p.tab_stops, vec![(83.0, Center), (90.0, Left), (100.0, Right), (120.0, Right), (150.0, Left), (200.0, Left)]);
}

fn item(attrs: &str) -> String {
    format!("<paragraph {attrs}><content startOffset=\"0\" length=\"1\"/></paragraph>")
}

fn markers(elements: &str) -> Vec<Option<String>> {
    paras(&parse::parse_content(&doc("a", elements)).unwrap().body).iter().map(|p| p.marker.clone()).collect()
}

fn numbered(id: u32, level: &str, kind: &str) -> String {
    item(&format!("Numbered=\"true\" ListId=\"{id}\" ListLevel=\"{level}\" NumberType=\"NUMBER_TYPE_{kind}\""))
}

#[test]
fn list_counters_and_kinds() {
    let n = |id, level| numbered(id, level, "NUMBER_TRE");
    let xml = [n(1, "1"), item(""), n(1, "1"), n(1, "2"), n(1, "2"), n(2, "1"), n(1, "1"), n(1, "2"), n(1, "0"), n(1, "1"), n(2, "1")].concat();
    let got: Vec<String> = markers(&xml).into_iter().map(Option::unwrap_or_default).collect();
    assert_eq!(got, ["1-", "", "2-", "1-", "2-", "1-", "3-", "1-", "1-", "1-", "2-"]);

    let kinds = [("NUMBER_DOT", "1."), ("CHAR_SMALL_PARENTHESIS", "a)"), ("CHAR_BIG_DOT", "A."), ("ROMAN_SMALL_TRE", "i-"), ("ROMAN_BIG_PARENTHESIS", "I)"), ("SOMETHING_TRE", "1.")];
    for (kind, want) in kinds {
        assert_eq!(markers(&numbered(9, "1", kind)), [Some(want.to_string())], "{kind}");
    }
    let many = numbered(3, "1", "CHAR_SMALL_DOT").repeat(28);
    assert_eq!(markers(&many)[25..], [Some("z.".into()), Some("aa.".into()), Some("ab.".into())]);
    let many = numbered(3, "1", "ROMAN_SMALL_DOT").repeat(4000);
    assert_eq!((markers(&many)[3998].as_deref(), markers(&many)[3999].as_deref()), (Some("mmmcmxcix."), Some("4000.")));
    // Boş numaralı paragraf da sayılır.
    let xml = doc("a", &format!("{}<paragraph Numbered=\"true\" ListId=\"4\"/>{}", numbered(4, "1", "NUMBER_DOT"), numbered(4, "1", "NUMBER_DOT")));
    let c = parse::parse_content(&xml).unwrap();
    assert_eq!(paras(&c.body).iter().filter_map(|p| p.marker.as_deref()).collect::<Vec<_>>(), ["1.", "2.", "3."]);
}

#[test]
fn bullets() {
    for (kind, want) in [("ELLIPSE", "•"), ("RECTANGLE", "■"), ("ARROW", "➤"), ("DIAMOND", "◆"), ("DIAMOND_2", "◊"), ("TRIANGLE", "▲"), ("RECTANGLE_D", "□"), ("YENI", "•")] {
        assert_eq!(markers(&item(&format!("Bulleted=\"true\" BulletType=\"BULLET_TYPE_{kind}\""))), [Some(want.to_string())], "{kind}");
    }
}

#[test]
fn hostile_list_levels_are_cheap() {
    let xml: String = (0..50_000usize).map(|i| numbered(1, &(i * 1_000_000_007).to_string(), "NUMBER_DOT")).collect();
    let t = std::time::Instant::now();
    assert_eq!(markers(&xml).len(), 50_000);
    assert!(t.elapsed().as_secs() < 60, "{:?}", t.elapsed());
}

#[test]
fn tab_element_covering_text_keeps_it() {
    let xml = doc("ab\tcd\t", "<paragraph><tab startOffset=\"0\" length=\"5\"/><tab startOffset=\"5\" length=\"1\"/></paragraph>");
    let c = parse::parse_content(&xml).unwrap();
    let Block::Paragraph(p) = &c.body[0] else { panic!() };
    assert_eq!(ptext(p), "ab\tcd\t");
    assert_eq!(p.runs.iter().map(|r| r.kind).collect::<Vec<_>>(), [RunKind::Text, RunKind::Tab, RunKind::Text, RunKind::Tab]);
}
