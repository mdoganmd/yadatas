use super::{markdown_text_to_pdf, read_md_text, write_md_text, write_md_text_guarded, LineEnding, MdEncoding, PageSetup};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("yadatas-mdio-{}-{}", std::process::id(), COUNTER.fetch_add(1, Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn names(&self) -> Vec<String> {
        let mut n: Vec<String> = std::fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        n.sort();
        n
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn read_detects_crlf_bom() {
    let d = Dir::new();
    let p = d.0.join("a.md");
    std::fs::write(&p, b"\xef\xbb\xbfa\r\nb\r\n").unwrap();
    let t = read_md_text(&p).unwrap();
    assert_eq!((t.encoding, t.line_ending, t.text.as_str()), (MdEncoding::Utf8Bom, LineEnding::Crlf, "a\nb\n"));
}

#[test]
fn read_1254() {
    let d = Dir::new();
    let p = d.0.join("a.md");
    std::fs::write(&p, [0xf0, 0xfc, 0xfe]).unwrap();
    let t = read_md_text(&p).unwrap();
    assert_eq!((t.encoding, t.text.as_str()), (MdEncoding::Win1254, "ğüş"));
}

#[test]
fn save_preserves_crlf_and_bom() {
    let d = Dir::new();
    let p = d.0.join("a.md");
    std::fs::write(&p, b"\xef\xbb\xbfa\r\nb\r\n").unwrap();
    let t = read_md_text(&p).unwrap();
    write_md_text(&p, &t.text.replace('b', "c"), t.line_ending, t.encoding == MdEncoding::Utf8Bom).unwrap();
    assert_eq!(std::fs::read(&p).unwrap(), b"\xef\xbb\xbfa\r\nc\r\n");
    assert_eq!(d.names(), ["a.md"]);
}

#[test]
fn save_mixed_uses_majority() {
    let d = Dir::new();
    let p = d.0.join("a.md");
    std::fs::write(&p, b"a\r\nb\r\nc\n").unwrap();
    assert_eq!(read_md_text(&p).unwrap().line_ending, LineEnding::Crlf);
}

#[test]
fn write_is_atomic_on_failure() {
    let d = Dir::new();
    let p = d.0.join("a.md");
    std::fs::write(&p, "eski").unwrap();
    let mut perm = std::fs::metadata(&p).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&p, perm.clone()).unwrap();
    assert!(write_md_text(&p, "yeni", LineEnding::Lf, false).is_err());
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "eski");
    assert_eq!(d.names(), ["a.md"]);
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    std::fs::set_permissions(&p, perm).unwrap();
}

#[test]
fn write_does_not_touch_user_tmp() {
    let d = Dir::new();
    std::fs::write(d.0.join("x.md.tmp"), "kullanici").unwrap();
    write_md_text(&d.0.join("x.md"), "a", LineEnding::Lf, false).unwrap();
    assert_eq!(std::fs::read_to_string(d.0.join("x.md.tmp")).unwrap(), "kullanici");
    assert_eq!(d.names(), ["x.md", "x.md.tmp"]);
}

#[test]
fn text_to_pdf_writes_pdf() {
    let d = Dir::new();
    let out = d.0.join("o.pdf");
    markdown_text_to_pdf("# T\nmetin", None, PageSetup::default(), &out, &AtomicBool::new(false)).unwrap();
    assert!(std::fs::read(&out).unwrap().starts_with(b"%PDF"));
    assert_eq!(d.names(), ["o.pdf"]);
}

#[test]
fn text_to_pdf_overwrites_existing_target() {
    let d = Dir::new();
    let out = d.0.join("o.pdf");
    std::fs::write(&out, "eski").unwrap();
    markdown_text_to_pdf("# T", Some(&d.0), PageSetup::default(), &out, &AtomicBool::new(false)).unwrap();
    assert!(std::fs::read(&out).unwrap().starts_with(b"%PDF"));
    assert_eq!(d.names(), ["o.pdf"]);
}

#[test]
fn line_ending_lf_majority_and_tie_picks_lf() {
    let d = Dir::new();
    let p = d.0.join("a.md");
    std::fs::write(&p, b"a\r\nb\nc\n").unwrap();
    assert_eq!(read_md_text(&p).unwrap().line_ending, LineEnding::Lf);
    std::fs::write(&p, b"a\r\nb\n").unwrap();
    assert_eq!(read_md_text(&p).unwrap().line_ending, LineEnding::Lf);
}

#[test]
fn read_utf16() {
    let d = Dir::new();
    let p = d.0.join("a.md");
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend("ğ\r\nb".encode_utf16().flat_map(u16::to_le_bytes));
    std::fs::write(&p, bytes).unwrap();
    let t = read_md_text(&p).unwrap();
    assert_eq!((t.encoding, t.line_ending, t.text.as_str()), (MdEncoding::Utf16Le, LineEnding::Crlf, "ğ\nb"));
}

#[test]
fn guarded_write_aborts_cleanly() {
    let d = Dir::new();
    let p = d.0.join("a.md");
    std::fs::write(&p, "eski").unwrap();
    let r = write_md_text_guarded(&p, "yeni", LineEnding::Lf, false, || Err(crate::CoreError::Locked));
    assert!(matches!(r, Err(crate::CoreError::Locked)));
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "eski");
    assert_eq!(d.names(), ["a.md"]);
}

#[test]
fn text_to_pdf_without_dir_skips_local_images() {
    let d = Dir::new();
    let img = d.0.join("i.png");
    image::RgbImage::new(2, 2).save(&img).unwrap();
    let out = d.0.join("o.pdf");
    let md = format!("![x](<{}>)", img.to_string_lossy());
    match markdown_text_to_pdf(&md, None, PageSetup::default(), &out, &AtomicBool::new(false)).unwrap() {
        super::MdFileOutcome::Written { failed_images, .. } => assert_eq!(failed_images, 1),
        other => panic!("{other:?}"),
    }
}
