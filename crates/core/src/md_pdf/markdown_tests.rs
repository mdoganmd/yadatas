use super::markdown::{markdown_to_html, markdown_to_html_in, read_markdown};
use super::paths::{classify_path, decide, resolve_image, resolve_image_with, Decision, ImageRef};
use super::{render_html, PageSetup};
use crate::CoreError;
use mupdf::{Document, TextPageFlags};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("yadatas-mdmd-{}-{}", std::process::id(), COUNTER.fetch_add(1, Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    image::RgbImage::from_pixel(width, height, image::Rgb([200, 30, 30]))
        .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    bytes
}

fn html(md: &str) -> String {
    markdown_to_html(md, Path::new("C:\\")).html
}

fn never_remote(_: char) -> bool {
    false
}

#[test]
fn elements_map_to_html() {
    let md = "# Bir\n\n## İki\n\n### Üç\n\n**kalın** *italik* ~~çizili~~ `kod`\n\n- a\n  - b\n- c\n\n1. bir\n2. iki\n\n- [x] bitti\n- [ ] açık\n\n> alıntı\n\n```\nlet x = 1;\n```\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n---\n";
    let h = html(md);
    for tag in [
        "<h1", "<h2", "<h3", "<strong>kalın</strong>", "<em>italik</em>", "<del>çizili</del>", "<code>kod</code>", "<ul>", "<ol>",
        "<blockquote>", "<pre><code>let x = 1;", "<table>", "<th>A</th>", "<td>1</td>", "<hr>",
    ] {
        assert!(h.contains(tag), "{tag} missing in {h}");
    }
    // İç içe liste: ikinci <ul>, <li>a içinde açılır.
    assert!(h.contains("<li>a\n<ul>") || h.contains("<li>a<ul>"), "{h}");
}

#[test]
fn raw_html_is_escaped_and_not_active() {
    let h = html("<script>alert(1)</script>\n\nmetin <img src=x> <iframe src=y></iframe>\n\n[t](javascript:alert(1))\n");
    for bad in ["<script", "<iframe", "<img", "<a "] {
        assert!(!h.contains(bad), "{bad} active in {h}");
    }
    assert!(h.contains("&lt;script&gt;"));
    assert!(h.contains("&lt;img src=x&gt;"));
    assert!(h.contains("&lt;iframe"));
    assert!(h.contains("t</p>"), "link text kept: {h}");
}

#[test]
fn multi_line_html_comment_is_skipped() {
    let h = html("önce\n\n<!-- bir\niki\nüç -->\n\nsonra <!-- satır içi --> son\n\n<!-- tek -->\n");
    assert!(!h.contains("iki") && !h.contains("satır içi") && !h.contains("tek") && !h.contains("&lt;!--"), "{h}");
    assert!(h.contains("önce") && h.contains("sonra") && h.contains("son"));
    assert!(!h.contains("<p></p>"), "{h}");
}

#[test]
fn heading_ids_follow_github_rule() {
    let doc = markdown_to_html("# Çağrı ve İğne!\n\n## Giriş\n\n## Giriş\n\n[x](#giriş-1) ve [y](#giri%C5%9F-1)\n", Path::new("C:\\"));
    assert!(doc.html.contains("id=\"çağrı-ve-iğne\""), "{}", doc.html);
    assert!(doc.html.contains("<h2 id=\"giriş\">") && doc.html.contains("<h2 id=\"giriş-1\">"), "{}", doc.html);
    assert!(doc.html.contains("href=\"#giriş-1\"") || doc.html.contains("href=\"#giri%C5%9F-1\""), "{}", doc.html);
    assert_eq!(doc.title.as_deref(), Some("Çağrı ve İğne!"));
}

#[test]
fn local_links_become_plain_text() {
    let h = html("[n](diger.md) [f](file:///C:/a) [w](https://a.b/c) [m](mailto:a@b.c) [i](#x) <https://auto.example/p> https://bare.example/q\n");
    assert!(!h.contains("diger.md") && !h.contains("file:"), "{h}");
    assert!(h.contains("<a href=\"https://a.b/c\">w</a>"));
    assert!(h.contains("<a href=\"mailto:a@b.c\">m</a>"));
    assert!(h.contains("<a href=\"#x\">i</a>"));
    assert!(h.contains("<a href=\"https://auto.example/p\">"));
    assert!(!h.contains("href=\"https://bare.example/q\""), "bare URL must stay text: {h}");
    assert!(h.contains("https://bare.example/q"));
}

#[test]
fn decide_literal_path_strings() {
    let blocked = [
        "\\\\srv\\s\\a.png",
        "//srv/s/a.png",
        "file://srv/a.png",
        "file://localhost/C:/a.png",
        "file:////srv/s/a.png",
        "\\\\localhost\\c$\\a.png",
        "\\\\?\\UNC\\srv\\s\\a.png",
        "\\\\?\\GLOBALROOT\\Device\\x",
        "\\\\?\\Volume{1234}\\a.png",
        "\\\\.\\CON",
        "\\\\.\\C:\\a.png",
        "C:a.png",
        "CON",
        "nul.png",
        "sub/COM1.txt",
        "a/LPT9",
        "a.png:stream",
        "ftp://x/a.png",
    ];
    for s in blocked {
        assert_eq!(decide(s), Decision::Blocked, "{s}");
    }
    for s in ["https://a/b.png", "HTTP://a/b.png"] {
        assert_eq!(decide(s), Decision::Web, "{s}");
    }
    for s in ["\\\\?\\C:\\a\\b.png", "C:\\a\\b.png", "file:///C:/a/b.png", "../x.png", "a%20b.png", "COM10.png", "console.png"] {
        assert!(matches!(decide(s), Decision::Path(_)), "{s}");
    }
    let Decision::Path(p) = decide("file:///C:/a%20b/c.png") else { panic!() };
    assert_eq!((p.drive, p.comps), (Some('C'), vec!["a b".to_string(), "c.png".to_string()]));
    let Decision::Path(p) = classify_path("\\\\?\\C:\\a\\..\\b.png") else { panic!() };
    assert_eq!(p.drive, Some('C'));
}

#[test]
fn resolve_image_rules() {
    let dir = Dir::new();
    let sub = dir.0.join("a").join("b");
    std::fs::create_dir_all(&sub).unwrap();
    dir.file("x.png", &png(4, 4));
    dir.file("boş ad.png", &png(4, 4));
    let abs = dir.0.join("x.png");
    assert_eq!(resolve_image(&sub, "../../x.png"), ImageRef::Local(dir.0.join("x.png")));
    assert!(matches!(resolve_image(&dir.0, abs.to_str().unwrap()), ImageRef::Local(_)));
    assert!(matches!(resolve_image(&dir.0, &format!("file:///{}", abs.to_str().unwrap().replace('\\', "/"))), ImageRef::Local(_)));
    assert!(matches!(resolve_image(&dir.0, "bo%C5%9F%20ad.png"), ImageRef::Local(_)));
    assert!(matches!(resolve_image(&dir.0, &format!("\\\\?\\{}", abs.to_str().unwrap())), ImageRef::Local(_)));
    assert_eq!(resolve_image(&dir.0, "yok.png"), ImageRef::Missing);
    assert_eq!(resolve_image(&dir.0, "a"), ImageRef::Missing, "a directory is not a file");
    assert_eq!(resolve_image(&dir.0, "x.png\\y"), ImageRef::Missing);
    assert_eq!(resolve_image(&dir.0, ""), ImageRef::Missing);
    assert_eq!(resolve_image(&dir.0, "https://a/b.png"), ImageRef::Web);
    for s in ["\\\\srv\\s\\a.png", "//srv/s/a.png", "file://srv/a.png", "\\\\?\\UNC\\srv\\s\\a.png", "CON"] {
        assert_eq!(resolve_image(&dir.0, s), ImageRef::Blocked, "{s}");
    }
}

#[test]
fn network_drive_and_share_md_are_blocked_with_injected_drive_type() {
    let dir = Dir::new();
    dir.file("x.png", &png(4, 4));
    let remote_z = |c: char| c.eq_ignore_ascii_case(&'z');
    assert_eq!(resolve_image_with(&dir.0, "Z:\\a.png", &remote_z), ImageRef::Blocked);
    assert_eq!(resolve_image_with(&dir.0, "z:/a.png", &remote_z), ImageRef::Blocked);
    assert_eq!(resolve_image_with(&dir.0, "file:///Z:/a.png", &remote_z), ImageRef::Blocked);
    assert_eq!(resolve_image_with(&dir.0, "Z:a.png", &never_remote), ImageRef::Blocked, "drive-relative");
    // Yerel sürücüdeki mutlak yol, ağ sürücüsü olarak işaretlenmemişse serbest.
    let abs = dir.0.join("x.png");
    assert!(matches!(resolve_image_with(&dir.0, abs.to_str().unwrap(), &remote_z), ImageRef::Local(_)));
    // `.md`'nin kendisi ağ sürücüsündeyse göreli resimler engellenir, yerel mutlak olanlar değil.
    let md_remote = |c: char| c.eq_ignore_ascii_case(&dir.0.to_string_lossy().chars().next().unwrap());
    assert_eq!(resolve_image_with(&dir.0, "x.png", &md_remote), ImageRef::Blocked);
    assert_eq!(resolve_image_with(Path::new("\\\\srv\\share\\docs"), "x.png", &never_remote), ImageRef::Blocked);
    assert_eq!(resolve_image_with(&dir.0, "x.png", &never_remote), ImageRef::Local(dir.0.join("x.png")));
}

#[cfg(windows)]
#[test]
fn symlink_to_unc_is_blocked_and_local_symlink_resolves() {
    use std::os::windows::fs::{symlink_dir, symlink_file};
    let dir = Dir::new();
    dir.file("real.png", &png(4, 4));
    let unc_link = dir.0.join("unc.png");
    if symlink_file("\\\\srv-yok\\share\\a.png", &unc_link).is_err() {
        eprintln!("symlink oluşturulamadı (yönetici/geliştirici kipi yok): test atlandı");
        return;
    }
    assert_eq!(resolve_image(&dir.0, "unc.png"), ImageRef::Blocked);
    symlink_file(dir.0.join("real.png"), dir.0.join("ok.png")).unwrap();
    assert!(matches!(resolve_image(&dir.0, "ok.png"), ImageRef::Local(_)));
    symlink_dir("\\\\?\\UNC\\srv-yok\\share", dir.0.join("d")).unwrap();
    assert_eq!(resolve_image(&dir.0, "d/a.png"), ImageRef::Blocked);
    symlink_file("b.png", dir.0.join("a.png")).unwrap();
    symlink_file("a.png", dir.0.join("b.png")).unwrap();
    assert_eq!(resolve_image(&dir.0, "a.png"), ImageRef::Blocked, "link loop is bounded");
}

#[test]
fn local_images_are_embedded_deduped_and_counted() {
    let dir = Dir::new();
    dir.file("a.png", &png(10, 10));
    let mut doc = markdown_to_html("![bir](a.png) ve ![iki](./a.png)\n", &dir.0);
    assert_eq!(doc.images.len(), 1);
    assert_eq!(doc.failed_images, 0);
    assert!(doc.html.contains("<img src=\"img/0\" alt=\"bir\">") && doc.html.contains("<img src=\"img/0\" alt=\"iki\">"), "{}", doc.html);
    let _ = doc.story_images();
    assert!(doc.image_bytes.is_empty());
}

#[test]
fn image_counts_and_placeholders() {
    let dir = Dir::new();
    dir.file("bozuk.png", b"\x89PNG\r\n\x1a\nnot really a png");
    let md = "![Eksik bir](yok1.png) ![Eksik iki](yok2.png) ![Bozuk](bozuk.png) ![Web resmi](https://e.example/p.png) ![Ağ](//srv/s/a.png)\n";
    let doc = markdown_to_html(md, &dir.0);
    assert_eq!((doc.failed_images, doc.web_images), (4, 1), "{}", doc.html);
    for t in ["Eksik bir", "Eksik iki", "Bozuk", "Web resmi", "Ağ"] {
        assert!(doc.html.contains(t), "{t}");
    }
    assert!(doc.html.contains("<a href=\"https://e.example/p.png\">https://e.example/p.png</a>"));
    assert!(!doc.html.contains("<img"), "{}", doc.html);
}

#[test]
fn webp_is_counted_failed() {
    let dir = Dir::new();
    // Gerçek 1×1 WebP (RIFF/WEBP/VP8L).
    let webp = [
        0x52, 0x49, 0x46, 0x46, 0x1a, 0, 0, 0, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x4c, 0x0d, 0, 0, 0, 0x2f, 0, 0, 0, 0x10, 0x07, 0x10,
        0x11, 0x11, 0x88, 0x88, 0xfe, 0x07, 0,
    ];
    dir.file("a.webp", &webp);
    let err = crate::convert::probe_image(&dir.0.join("a.webp")).unwrap_err();
    assert_eq!((err.code, err.format), (CoreError::ImageUnsupported, Some("WebP")), "WebP-specific branch");
    let doc = markdown_to_html("![Web P](a.webp)\n", &dir.0);
    assert_eq!(doc.failed_images, 1);
    assert!(doc.html.contains("Web P") && !doc.html.contains("<img"));
}

#[test]
fn over_100_megapixel_image_is_counted_failed() {
    let dir = Dir::new();
    // Yalnız başlık: 20000×20000 = 400 MP; gövde yok, piksel sınırı baytlar okunmadan devreye girer.
    let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    b.extend_from_slice(&20000u32.to_be_bytes());
    b.extend_from_slice(&20000u32.to_be_bytes());
    b.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
    dir.file("dev.png", &b);
    dir.file("ok.png", &png(4, 4));
    let doc = markdown_to_html("![Dev](dev.png) ![Ok](ok.png)\n", &dir.0);
    assert_eq!(doc.failed_images, 1);
    assert_eq!(doc.images.len(), 1, "4x4 control is embedded; only the 400 MP one fails");
    assert!(doc.html.contains("<img src=\"img/0\" alt=\"Ok\">") && !doc.html.contains("alt=\"Dev\""));
}

#[test]
fn checkbox_uses_symbol_glyphs_when_font_present_else_brackets() {
    let md = "- [x] bitti\n- [ ] açık\n";
    let empty = Dir::new();
    let doc = markdown_to_html_in(md, Path::new("C:\\"), &empty.0, &never_remote);
    assert!(doc.html.contains("[x] bitti") && doc.html.contains("[ ] açık"), "{}", doc.html);
    assert!(!doc.html.contains("<span class=\"sym\">"));
    let fonts = PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("Fonts");
    if fonts.join("seguisym.ttf").exists() {
        let doc = markdown_to_html_in(md, Path::new("C:\\"), &fonts, &never_remote);
        assert!(doc.html.contains("<span class=\"sym\">☑</span> bitti") && doc.html.contains("<span class=\"sym\">☐</span> açık"), "{}", doc.html);
    } else {
        eprintln!("seguisym.ttf yok: glif yolu atlandı");
    }
}

#[test]
fn read_markdown_utf8_bom_and_1254_fallback() {
    let dir = Dir::new();
    let mut with_bom = vec![0xef, 0xbb, 0xbf];
    with_bom.extend("Çağrı".as_bytes());
    let src = read_markdown(&dir.file("a.md", &with_bom)).unwrap();
    assert_eq!((src.text.as_str(), src.decoded_1254), ("Çağrı", false));
    // Windows-1254: Ç=C7 ğ=F0 ı=FD İ=DD Ş=DE ş=FE; 0x92 = ’.
    let src = read_markdown(&dir.file("b.md", b"\xc7a\xf0r\xfd \xdd\xde\xfe \x92")).unwrap();
    assert_eq!((src.text.as_str(), src.decoded_1254), ("Çağrı İŞş ’", true));
}

#[test]
fn read_markdown_decodes_utf16_with_bom_and_rejects_bomless() {
    let dir = Dir::new();
    let units: Vec<u16> = "Çağrı İğne\n".encode_utf16().collect();
    let le: Vec<u8> = [0xff, 0xfe].into_iter().chain(units.iter().flat_map(|u| u.to_le_bytes())).collect();
    let be: Vec<u8> = [0xfe, 0xff].into_iter().chain(units.iter().flat_map(|u| u.to_be_bytes())).collect();
    for (name, bytes) in [("le.md", le.clone()), ("be.md", be)] {
        let src = read_markdown(&dir.file(name, &bytes)).unwrap();
        assert_eq!((src.text.as_str(), src.decoded_1254), ("Çağrı İğne\n", false), "{name}");
    }
    // BOM'suz UTF-16: 1254 sayılmaz, hata.
    let bomless = &le[2..];
    assert_eq!(read_markdown(&dir.file("n.md", bomless)).err(), Some(CoreError::Corrupt));
    assert_eq!(read_markdown(&dir.0.join("yok.md")).err(), Some(CoreError::NotFound));
}

#[test]
fn read_markdown_rejects_over_50mb() {
    let dir = Dir::new();
    let p = dir.0.join("big.md");
    let f = std::fs::File::create(&p).unwrap();
    f.set_len(50 * 1024 * 1024 + 1).unwrap();
    drop(f);
    assert_eq!(read_markdown(&p).err(), Some(CoreError::FileTooLarge));
}

fn pdf_text(path: &Path) -> String {
    let doc = Document::open(path.to_str().unwrap()).unwrap();
    let mut out = String::new();
    for p in 0..doc.page_count().unwrap() {
        let tp = doc.load_page(p).unwrap().to_text_page(TextPageFlags::empty()).unwrap();
        for block in tp.blocks() {
            for line in block.lines() {
                out.extend(line.chars().filter_map(|c| c.char()));
                out.push('\n');
            }
        }
    }
    out
}

#[test]
fn failed_images_render_alt_text_not_image_placeholder() {
    let dir = Dir::new();
    let md = "# Başlık\n\n![Kayıp resim](yok.png) ve ![Ağ resmi](//srv/s/a.png) ve ![Web](https://e.example/p.png)\n\n- [x] bitti\n- [ ] açık\n";
    let mut doc = markdown_to_html(md, &dir.0);
    let images = doc.story_images();
    let out = dir.0.join("o.pdf");
    render_html(&doc.html, PageSetup::default(), &images, &out, "t", &AtomicBool::new(false)).unwrap();
    let text = pdf_text(&out);
    assert!(!text.contains("[image]"), "{text}");
    for t in ["Kayıp resim", "Ağ resmi", "https://e.example/p.png", "bitti", "açık"] {
        assert!(text.contains(t), "{t} missing in {text}");
    }
}

fn image_blocks(path: &Path) -> usize {
    let doc = Document::open(path.to_str().unwrap()).unwrap();
    (0..doc.page_count().unwrap())
        .map(|p| {
            let tp = doc.load_page(p).unwrap().to_text_page(TextPageFlags::PRESERVE_IMAGES).unwrap();
            tp.blocks().filter(|b| b.r#type() == mupdf::text_page::TextBlockType::Image).count()
        })
        .sum()
}

#[test]
fn corrupt_body_images_never_reach_the_pdf_as_placeholder() {
    let dir = Dir::new();
    // Geçerli başlık, bozuk gövde.
    let mut bad_png = png(8, 8);
    let cut = bad_png.len() / 2;
    for b in &mut bad_png[cut - 8..cut + 8] {
        *b ^= 0xa5;
    }
    let mut bad_png2 = png(8, 8)[..33].to_vec();
    bad_png2.extend_from_slice(&[0, 0, 0, 8, b'I', b'D', b'A', b'T', 1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 0]);
    dir.file("bad1.png", &bad_png);
    dir.file("bad2.png", &bad_png2);
    // Kesik JPEG: gerçek JPEG'in ilk bölümü.
    let jpg = cmyk_jpeg();
    dir.file("cut.jpg", &jpg[..jpg.len() - 2]);
    dir.file("ok.png", &png(8, 8));
    let md = "![Bir](bad1.png) ![İki](bad2.png) ![Üç](cut.jpg) ![Tamam](ok.png)\n";
    let mut doc = markdown_to_html(md, &dir.0);
    let images = doc.story_images();
    let out = dir.0.join("o.pdf");
    render_html(&doc.html, PageSetup::default(), &images, &out, "t", &AtomicBool::new(false)).unwrap();
    let text = pdf_text(&out);
    assert!(!text.contains("[image]"), "{text}");
    assert_eq!(doc.failed_images, 3, "{}", doc.html);
    assert_eq!(image_blocks(&out), 1, "only the good image is drawn");
}

#[test]
fn story_images_keys_match_img_n_through_render() {
    let dir = Dir::new();
    dir.file("a.png", &png(40, 40));
    dir.file("b.png", &png(50, 50));
    let mut doc = markdown_to_html("![A](a.png)\n\n![B](b.png)\n", &dir.0);
    assert_eq!(doc.images.len(), 2);
    let images = doc.story_images();
    let out = dir.0.join("o.pdf");
    render_html(&doc.html, PageSetup::default(), &images, &out, "t", &AtomicBool::new(false)).unwrap();
    assert_eq!(image_blocks(&out), 2);
    assert!(!pdf_text(&out).contains("[image]"));
}

#[test]
fn md_dir_under_symlink_to_remote_blocks_relative_images() {
    use std::os::windows::fs::symlink_dir;
    let dir = Dir::new();
    let link = dir.0.join("lnk");
    if symlink_dir(r"Q:\share", &link).is_err() {
        eprintln!("SKIPPED: symlink oluşturulamadı");
        return;
    }
    let remote_q = |c: char| c.eq_ignore_ascii_case(&'q');
    assert_eq!(resolve_image_with(&link, "x.png", &remote_q), ImageRef::Blocked);
    let doc = super::markdown::markdown_to_html_in("![A](x.png)", &link, Path::new("C:\nofonts"), &remote_q);
    assert_eq!(doc.failed_images, 1);
}

#[test]
fn raw_html_is_text_everywhere() {
    let cases = [
        "| a | b |\n|---|---|\n| <script>x</script> | <img src=x> |\n",
        "# <script>x</script> başlık\n",
        "[<script>x</script>](https://a.b/)\n",
        "![<script>x</script> <img src=x>](yok.png)\n",
        "`<script>x</script>`\n\n```\n<iframe src=y>\n```\n",
        "> <iframe src=y>\n",
        "- <script>x</script>\n",
        "[a](JAVASCRIPT:alert(1)) [b](&#106;avascript:alert(1)) [c](data:text/html,x) [d]( vbscript:x) [e](vbscript:x) <javascript:x>\n",
    ];
    for md in cases {
        let h = markdown_to_html(md, Path::new("C:\\")).html;
        for bad in ["<script", "<iframe", "<img", "href=\"javascript", "href=\"data:", "href=\"vbscript", "href=\" vbscript", "href=\"&#106;"] {
            assert!(!h.contains(bad), "{bad} active for {md:?}: {h}");
        }
        assert!(!h.to_ascii_lowercase().contains("href=\"javascript"), "{md:?}: {h}");
    }
}

#[test]
fn image_alt_is_text_only_nested_images_keep_outer_and_alt_feeds_heading_id() {
    let dir = Dir::new();
    dir.file("a.png", &png(4, 4));
    let h = markdown_to_html("![dış **kalın** `kod` ![iç](yok.png) son](a.png)\n", &dir.0);
    assert_eq!(h.images.len(), 1, "{}", h.html);
    assert!(h.html.contains("<img src=\"img/0\" alt=\"dış kalın kod iç son\">"), "{}", h.html);
    assert!(!h.html.contains("<strong>") && !h.html.contains("<code>"), "{}", h.html);
    assert_eq!(h.failed_images, 0, "inner image is only alt text");
    let h = markdown_to_html("# Logo ![Şirket](yok.png)\n", &dir.0);
    assert!(h.html.contains("id=\"logo-şirket\""), "{}", h.html);
    assert_eq!(h.title.as_deref(), Some("Logo Şirket"));
}

#[test]
fn slug_keeps_combining_marks_and_comment_state_does_not_leak() {
    // "i̇" = i + U+0307, "é" decomposed.
    let h = html("# Cafe\u{301} i\u{307}\n");
    assert!(h.contains("id=\"cafe\u{301}-i\u{307}\""), "{h}");
    let h = html("önce <!--> görünür <!-- x --> son\n\nsonraki paragraf\n");
    assert!(h.contains("görünür") && h.contains("sonraki paragraf"), "{h}");
}

#[test]
fn local_src_query_and_fragment_are_stripped_and_dedup_is_exact_path() {
    let dir = Dir::new();
    dir.file("a.png", &png(4, 4));
    let doc = markdown_to_html("![1](a.png?raw=1) ![2](a.png#x) ![3](A.PNG) ![4](a%23b.png)\n", &dir.0);
    // `A.PNG` ayrı bir girdi (dizin büyük/küçük harfe duyarlı olabilir): aynı baytlar iki kez tutulur, yanlış resim kullanılmaz.
    assert_eq!(doc.images.len(), 2, "{}", doc.html);
    assert_eq!(doc.failed_images, 1, "a%23b.png does not exist");
    assert_eq!(doc.html.matches("src=\"img/0\"").count(), 2);
    assert_eq!(doc.html.matches("src=\"img/1\"").count(), 1);
}

#[test]
fn more_literal_path_strings() {
    for s in [
        "%5C%5Csrv%5Cs%5Ca.png",
        "file:///%5C%5Csrv/s/a.png",
        "file:%2F%2Fsrv/a.png",
        "/\\srv\\s\\a.png",
        "file:/\\srv\\a.png",
        "file://///srv/s/a.png",
        r"\??\UNC\srv\s\a.png",
        r"\\?\C:a.png",
        "FILE://SRV/a.png",
        "CON.",
        "CON ",
        "COM¹",
        "a.png::$DATA",
        "CONIN$",
        "x/CONOUT$.png",
    ] {
        assert_eq!(decide(s), Decision::Blocked, "{s}");
    }
    // Tek ters bölülü `\?\C:a.png`: `?` sorgu başlangıcı sayılır, geriye kök (boş bileşen) kalır -> yerel dosya değil (Missing).
    assert_eq!(decide(r"\?\C:a.png"), Decision::Path(super::paths::Parsed { drive: None, rooted: true, comps: vec![] }));
}

#[test]
fn file_url_and_verbatim_prefix_keep_their_question_mark_and_strip_real_queries() {
    let comps = |s: &str| match decide(s) {
        Decision::Path(p) => (p.drive, p.comps),
        other => panic!("{s}: {other:?}"),
    };
    let want = (Some('C'), vec!["a".to_string(), "b.png".to_string()]);
    assert_eq!(comps(r"\\?\C:\a\b.png?x=1#f"), want);
    assert_eq!(comps("//?/C:/a/b.png#top"), want);
    assert_eq!(comps("file:////?/C:/a/b.png?x=1"), want);
    assert_eq!(comps(r"file:///\\?\C:\a\b.png#f"), want);
    assert_eq!(comps("file:///C:/a/b.png?x=1#f"), want);
    assert_eq!(comps("C:/a/b.png?x=1"), want);
    assert_eq!(comps("C:/a/b%2Epng"), want);
}

#[test]
fn slug_keeps_japanese_voiced_marks() {
    // か + U+3099 (결합 dakuten) NFD biçimi.
    let h = html("# か\u{3099}き\n");
    assert!(h.contains("id=\"か\u{3099}き\""), "{h}");
}

fn bmp_with_compression(compression: u32, payload: &[u8]) -> Vec<u8> {
    let mut b = b"BM".to_vec();
    b.extend_from_slice(&(54 + payload.len() as u32).to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&4i32.to_le_bytes());
    b.extend_from_slice(&4i32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&(if compression == 0 { 24u16 } else { 0 }).to_le_bytes());
    b.extend_from_slice(&compression.to_le_bytes());
    b.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    b.extend_from_slice(&[0; 16]);
    b.extend_from_slice(payload);
    b
}

#[test]
fn bmp_with_embedded_codec_is_rejected_before_decoding() {
    let dir = Dir::new();
    // Gömülü PNG gerçekten çözülebilir: engel olmasa resim olarak eklenirdi (dış başlık 4x4, iç 8x8).
    dir.file("png.bmp", &bmp_with_compression(5, &png(8, 8)));
    dir.file("jpeg.bmp", &bmp_with_compression(4, &cmyk_jpeg()));
    dir.file("plain.bmp", &bmp_with_compression(0, &[200; 48]));
    let doc = markdown_to_html("![J](jpeg.bmp) ![P](png.bmp) ![Ok](plain.bmp)\n", &dir.0);
    assert_eq!(doc.failed_images, 2, "{}", doc.html);
    assert_eq!(doc.images.len(), 1, "plain BMP control is embedded");
    assert!(doc.html.contains("alt=\"Ok\"") && !doc.html.contains("alt=\"J\"") && !doc.html.contains("alt=\"P\""));
}

#[test]
fn jpeg_that_is_not_strictly_clean_becomes_alt_text() {
    let dir = Dir::new();
    let jpg = cmyk_jpeg();
    dir.file("good.jpg", &jpg);
    // APP2 uyarısı + EOI: hoşgörülü çözücü açar, sıkı doğrulama reddeder.
    let warn = [&jpg[..2], &[0xff, 0xe2, 0x00, 0x10][..], b"ICC_PROFILE".as_slice(), &[0, 1, 0][..], &jpg[2..]].concat();
    dir.file("warn.jpg", &warn);
    let cut = jpg[..jpg.len() - 2].to_vec();
    dir.file("cut.jpg", &cut);
    assert!(crate::image_tools::jpeg_passthrough_safe(&jpg) && !crate::image_tools::jpeg_passthrough_safe(&cut), "fixture premise");
    let doc = markdown_to_html("![G](good.jpg) ![C](cut.jpg)\n", &dir.0);
    assert_eq!((doc.images.len(), doc.failed_images), (1, 1), "{}", doc.html);
}

#[test]
fn file_over_remaining_budget_is_not_read_at_all() {
    let dir = Dir::new();
    let mut big = png(8, 8);
    big.resize(100_000, 0);
    dir.file("big.png", &big);
    dir.file("small.png", &png(8, 8));
    let doc = super::markdown::markdown_to_html_with("![B](big.png) ![S](small.png)\n", &dir.0, Path::new("C:\\nofonts"), &never_remote, 10_000);
    assert_eq!((doc.images.len(), doc.failed_images), (1, 1), "{}", doc.html);
    assert_eq!(doc.image_bytes[0].len(), png(8, 8).len());
}

/// Sahte dosya sistemi: `links` bağlantı hedeflerini, `plain` düz girdileri verir (gerçek symlink gerekmez).
struct FakeFs {
    links: Vec<(String, String)>,
    plain: Vec<String>,
    /// Çevrimdışı/bilinmeyen yeniden yönlendirme girdileri.
    blocked: Vec<String>,
    /// `stat` çağrılarının sırası (reddedilen bileşenin altına bakılmadığını kanıtlar).
    seen: std::cell::RefCell<Vec<String>>,
}

impl super::paths::LinkFs for FakeFs {
    fn stat(&self, p: &Path) -> super::paths::Entry {
        use super::paths::Entry;
        let k = p.to_string_lossy().replace('/', "\\").to_lowercase();
        self.seen.borrow_mut().push(k.clone());
        let same = |x: &String| x.replace('/', "\\").to_lowercase() == k;
        if let Some((_, t)) = self.links.iter().find(|(l, _)| same(l)) {
            return Entry::Link(PathBuf::from(t));
        }
        if self.blocked.iter().any(same) {
            return Entry::Blocked;
        }
        if self.plain.iter().any(same) { Entry::Plain } else { Entry::Missing }
    }
}

fn fake(links: &[(&str, &str)], plain: &[&str]) -> FakeFs {
    FakeFs {
        links: links.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(),
        plain: plain.iter().map(|s| s.to_string()).collect(),
        blocked: vec![],
        seen: Default::default(),
    }
}

#[test]
fn walk_with_injected_links_blocks_remote_rooted_loops_and_fanout() {
    use super::paths::{checked_dir, resolve_path};
    let remote_q = |c: char| c.eq_ignore_ascii_case(&'q');
    let base = Path::new("C:/docs");
    // Bağlantı hedefi ağ sürücüsü.
    let f = fake(&[("C:/docs/a.png", "Q:/x.png")], &["C:/docs"]);
    assert_eq!(resolve_path(&f, Some(base), "a.png", &remote_q), Err(ImageRef::Blocked));
    // Aynı bağlantı sürücü ağda değilse yürür (hedef var değil -> Missing).
    assert_eq!(resolve_path(&f, Some(base), "a.png", &never_remote), Err(ImageRef::Missing));
    // Sürücüsüz köklü hedef.
    let f = fake(&[("C:/docs/b.png", "/x.png")], &[]);
    assert_eq!(resolve_path(&f, Some(base), "b.png", &never_remote), Err(ImageRef::Blocked));
    // UNC hedef.
    let f = fake(&[("C:/docs/c.png", "//srv/s/c.png")], &[]);
    assert_eq!(resolve_path(&f, Some(base), "c.png", &never_remote), Err(ImageRef::Blocked));
    // Döngü.
    let f = fake(&[("C:/docs/l1", "l2"), ("C:/docs/l2", "l1")], &[]);
    assert_eq!(resolve_path(&f, Some(base), "l1", &never_remote), Err(ImageRef::Blocked));
    // Çoğalan bağlantı ağacı: her bağlantı kendini iki kez çözer. 14 düzey = derinlik sınırı (16) altında, ama 4096'dan çok ziyaret.
    let tree = |levels: usize| {
        let mut f = fake(&[], &[]);
        for i in 0..levels {
            f.links.push((format!("C:/docs/f{i}"), format!("f{}/../f{}", i + 1, i + 1)));
        }
        f.plain.push(format!("C:/docs/f{levels}"));
        f
    };
    assert_eq!(resolve_path(&tree(14), Some(base), "f0", &never_remote), Err(ImageRef::Blocked), "visit budget");
    assert_eq!(resolve_path(&tree(5), Some(base), "f0", &never_remote), Ok(PathBuf::from("C:/docs\\f5")), "small tree resolves, so depth is not the cause");
    // md_dir bağlantısı ağa gidiyorsa göreli resimler engelli; temiz klasörde taban korunur.
    let f = fake(&[("C:/mnt", "Q:/share")], &[]);
    assert_eq!(checked_dir(&f, Path::new("C:/mnt"), &remote_q), None);
    assert_eq!(checked_dir(&f, Path::new("Q:/x"), &remote_q), None);
    let f = fake(&[("C:/mnt", "//srv/share")], &[]);
    assert_eq!(checked_dir(&f, Path::new("C:/mnt/sub"), &never_remote), None);
    assert_eq!(checked_dir(&fake(&[], &["C:/ok"]), Path::new("C:/ok"), &remote_q), Some(PathBuf::from("C:/ok")));
    assert_eq!(resolve_path(&fake(&[], &[]), None, "a.png", &never_remote), Err(ImageRef::Blocked), "no base -> relative blocked");
}

#[test]
fn rejected_component_is_never_looked_below() {
    use super::paths::resolve_path;
    let mut f = fake(&[], &["C:/docs/ok"]);
    f.blocked.push("C:/docs/cloud".into());
    let base = Path::new("C:/docs");
    assert_eq!(resolve_path(&f, Some(base), "cloud/deep/a.png", &never_remote), Err(ImageRef::Blocked));
    assert_eq!(f.seen.borrow().as_slice(), ["c:\\docs\\cloud"], "no child lookup after the offline/redirect component");
    // Aynı kural md_dir bileşenleri için de geçerli.
    let mut g = fake(&[], &[]);
    g.blocked.push("C:/onedrive".into());
    assert_eq!(super::paths::checked_dir(&g, Path::new("C:/onedrive/docs"), &never_remote), None);
    assert_eq!(g.seen.borrow().len(), 1);
}

#[test]
fn drive_alias_targets_are_classified() {
    use super::paths::alias_is_local;
    let table = |c: char| match c.to_ascii_uppercase() {
        'C' => Some(r"\Device\HarddiskVolume3".to_string()),
        'S' => Some(r"\??\C:\work".to_string()),
        'T' => Some(r"\??\S:\x".to_string()),
        'N' => Some(r"\??\UNC\srv\share".to_string()),
        'M' => Some(r"\Device\LanmanRedirector\;M:000\srv\share".to_string()),
        _ => None,
    };
    let local = |c: char| alias_is_local(&table(c).unwrap(), &table, 0);
    assert!(local('C') && local('S') && local('T'), "volume and subst chains to a local volume are local");
    assert!(!local('N') && !local('M'), "UNC and redirector aliases are remote");
    assert!(!alias_is_local(r"\??\Q:\x", &table, 0), "unknown inner drive");
    assert!(!alias_is_local(r"\Device\Mystery", &table, 0), "unknown device is not trusted");
    // Gerçek sürücü: geçici klasörün sürücüsü yerel olmalı.
    let letter = std::env::temp_dir().to_string_lossy().chars().next().unwrap();
    assert!(!super::paths::drive_is_remote(letter));
}

#[test]
fn offline_attributes_are_detected() {
    use super::paths::is_offline;
    assert!(is_offline(0x400000) && is_offline(0x1000) && is_offline(0x40000 | 0x20));
    assert!(!is_offline(0x20 | 0x1));
}

#[test]
fn image_byte_budget_turns_extra_images_into_alt_text() {
    let dir = Dir::new();
    let one = png(20, 20);
    dir.file("a.png", &one);
    dir.file("b.png", &png(21, 21));
    dir.file("c.png", &png(22, 22));
    let budget = one.len() as u64 * 2 + 10;
    let doc = super::markdown::markdown_to_html_with("![A](a.png) ![B](b.png) ![C](c.png)\n", &dir.0, Path::new("C:\nofonts"), &never_remote, budget);
    assert_eq!(doc.images.len(), 2, "{}", doc.html);
    assert_eq!(doc.failed_images, 1);
    assert!(!doc.html.contains("alt=\"C\"") && doc.html.contains("C"));
    // Aynı resmi tekrar kullanmak bütçeyi tüketmez.
    let doc = super::markdown::markdown_to_html_with("![A](a.png) ![A2](a.png) ![A3](a.png)\n", &dir.0, Path::new("C:\nofonts"), &never_remote, one.len() as u64 + 1);
    assert_eq!((doc.images.len(), doc.failed_images), (1, 0));
}

/// 16x8 CMYK JPEG (image_tools testleriyle aynı).
fn cmyk_jpeg() -> Vec<u8> {
    let hex = "ffd8ffee000e41646f626500640000000000ffdb0043000302020302020303030304030304050805050404050a070706080c0a0c0c0b0a0b0b0d0e12100d0e110e0b0b1016101113141515150c0f171816141812141514ffc000140800080010044311004d11005911004b1100ffc4001f0000010501010101010100000000000000000102030405060708090a0bffc400b5100002010303020403050504040000017d01020300041105122131410613516107227114328191a1082342b1c11552d1f02433627282090a161718191a25262728292a3435363738393a434445464748494a535455565758595a636465666768696a737475767778797a838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1f2f3f4f5f6f7f8f9faffda000e0443004d0059004b00003f00fcaaafd53afd53afd53a28a28affd9";
    (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn table_alignment_is_inline_styled() {
    let h = html("| a | b | c |\n| --- | ---: | :---: |\n| 1 | 2 | 3 |\n");
    for tag in [
        "<th>a</th>", "<th style=\"text-align: right\">b</th>", "<th style=\"text-align: center\">c</th>",
        "<td>1</td>", "<td style=\"text-align: right\">2</td>", "<td style=\"text-align: center\">3</td>",
    ] {
        assert!(h.contains(tag), "{tag} missing in {h}");
    }
}
