use super::{markdown_screen, md_image_bytes, resolve_md_link, MdHeading};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("yadatas-mdscreen-{}-{}", std::process::id(), COUNTER.fetch_add(1, Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nxxxxxxxx";

#[test]
fn screen_headings_match_pdf_ids() {
    let s = markdown_screen("# A\n## B\n## B", None);
    let h = |level, text: &str, id: &str| MdHeading { level, text: text.into(), id: id.into() };
    assert_eq!(s.headings, vec![h(1, "A", "a"), h(2, "B", "b"), h(2, "B", "b-1")]);
    assert!(s.html.contains("id=\"b-1\""));
}

#[test]
fn screen_escapes_raw_html() {
    let s = markdown_screen("<script>x</script>\n\ntext <img src=x onerror=y>", None);
    assert!(!s.html.contains("<script") && !s.html.contains("<img src=x"));
    assert!(s.html.contains("&lt;script&gt;") && s.html.contains("&lt;img"));
}

#[test]
fn screen_link_policy() {
    let ok = markdown_screen("[a](kurulum.md) [b](https://x.y) [c](#k)", None);
    assert_eq!(ok.html.matches("<a href=").count(), 3);
    for bad in ["C:\\x.md", "\\\\s\\p\\x.md", "file:///x", "javascript:alert(1)"] {
        let s = markdown_screen(&format!("[zz](<{bad}>)"), None);
        assert!(!s.html.contains("href"), "{bad}: {}", s.html);
        assert!(s.html.contains("zz"));
    }
}

#[test]
fn screen_local_image_and_web_note() {
    let d = Dir::new();
    std::fs::write(d.0.join("r.png"), PNG).unwrap();
    let s = markdown_screen("![r](r.png) ![w](https://x/y.png)", Some(&d.0));
    assert_eq!(s.images.len(), 1);
    assert_eq!(s.images[0].mime, "image/png");
    assert_eq!(s.images[0].name, "img/0");
    assert_eq!(s.web_images, 1);
    assert!(s.html.contains("src=\"img/0\"") && s.html.contains("md-imgnote"));
    let (bytes, mime) = md_image_bytes(&s.images[0].key).unwrap();
    assert_eq!((bytes.as_slice(), mime), (PNG, "image/png"));
}

#[test]
fn screen_untitled_has_no_local_resolution() {
    let s = markdown_screen("![r](r.png)", None);
    assert!(s.images.is_empty());
    assert_eq!(s.failed_images, 1);
}

#[test]
fn screen_mermaid_stays_code() {
    let s = markdown_screen("```mermaid\ngraph TD\n```", None);
    assert!(s.html.contains("<pre><code class=\"language-mermaid\">"));
}

#[test]
fn screen_task_and_table() {
    let s = markdown_screen("- [x] a\n- [ ] b\n\n| a | b |\n|--:|:-:|\n| 1 | 2 |", None);
    assert!(s.html.contains("<input type=\"checkbox\" checked disabled>") && s.html.contains("<input type=\"checkbox\" disabled>"));
    assert!(s.html.contains("style=\"text-align:right\"") && s.html.contains("style=\"text-align:center\""));
}

#[test]
fn resolve_md_link_rules() {
    let d = Dir::new();
    let sub = d.0.join("alt");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(d.0.join("b.md"), "x").unwrap();
    std::fs::write(d.0.join("alt b.md"), "x").unwrap();
    std::fs::write(d.0.join("c.md"), "x").unwrap();
    let r = |h: &str| resolve_md_link(Some(&d.0), h);
    assert_eq!(r("b.md#x"), Some(d.0.join("b.md")));
    assert_eq!(r("alt%20b.md"), Some(d.0.join("alt b.md")));
    assert_eq!(resolve_md_link(Some(&sub), "../c.md"), Some(d.0.join("c.md")));
    for bad in ["/x.md", "\\x.md", "C:\\x.md", "\\\\s\\p\\x.md", "file:///x", "x.exe"] {
        assert_eq!(r(bad), None, "{bad}");
    }
    let abs = d.0.join("b.md").to_string_lossy().into_owned();
    let enc = abs.replace(':', "%3A").replace(char::from(92u8), "%5C");
    let enc_slash = abs.replace(':', "%3A").replace(char::from(92u8), "/");
    for bad in [abs.as_str(), enc.as_str(), enc_slash.as_str(), "/b.md"] {
        assert_eq!(r(bad), None, "{bad}");
        let s = markdown_screen(&format!("[zz](<{bad}>)"), Some(&d.0));
        assert!(!s.html.contains("href"), "{bad}: {}", s.html);
    }
    assert_eq!(r("yok.md"), None);
    assert_eq!(resolve_md_link(None, "b.md"), None);
}

#[test]
fn screen_image_mime_sniff() {
    let d = Dir::new();
    let files: [(&str, &[u8], Option<&str>); 6] = [
        ("a.png", PNG, Some("image/png")),
        ("b.jpg", b"\xff\xd8\xff\xe0xxxx", Some("image/jpeg")),
        ("c.gif", b"GIF89axxxx", Some("image/gif")),
        ("d.webp", b"RIFF\0\0\0\0WEBPxxxx", Some("image/webp")),
        ("e.bmp", b"BMxxxxxxxxxxxx(\0\0\0xxxx", Some("image/bmp")),
        ("f.tif", b"II*\0xxxxxxxx", None),
    ];
    let mut md = String::new();
    for (name, bytes, _) in &files {
        std::fs::write(d.0.join(name), bytes).unwrap();
        md.push_str(&format!("![{name}]({name}) "));
    }
    let s = markdown_screen(&md, Some(&d.0));
    let mimes: Vec<_> = s.images.iter().map(|i| i.mime).collect();
    assert_eq!(mimes, ["image/png", "image/jpeg", "image/gif", "image/webp", "image/bmp"]);
    assert_eq!(s.failed_images, 1);
    assert!(s.html.contains("data-kind=\"failed\""));
}
