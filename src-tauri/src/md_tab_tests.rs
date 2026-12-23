use super::*;
use crate::store::Store;

fn setup(name: &str) -> (PathBuf, Store) {
    let d = crate::testtmp::dir(&format!("mdtab-{name}"));
    std::fs::create_dir_all(&d).unwrap();
    let store = Store::load(d.join("data"));
    (d, store)
}

fn p(d: &Path, n: &str) -> String {
    d.join(n).to_string_lossy().into_owned()
}

#[test]
fn open_returns_stamp_and_flags() {
    let (d, s) = setup("open");
    std::fs::write(d.join("a.md"), b"\xef\xbb\xbf# Ba\xc5\x9f\r\nx\r\n").unwrap();
    let o = md_open_inner(&s, &p(&d, "a.md"), true).unwrap();
    assert_eq!((o.encoding, o.line_ending, o.text.as_str(), o.file_name.as_str()), ("utf8bom", "crlf", "# Baş\nx\n", "a.md"));
    assert_eq!(o.stamp, stamp(&d.join("a.md")).unwrap().into());
    std::fs::write(d.join("b.txt"), "x").unwrap();
    assert_eq!(md_open_inner(&s, &p(&d, "b.txt"), true).err().unwrap().code, "unsupported");
}

#[test]
fn save_then_status_same() {
    let (d, s) = setup("same");
    let f = p(&d, "a.md");
    let st = md_save_inner(&s, &f, "a\nb\n", LineEndingDto::Crlf, true, None).unwrap();
    assert_eq!(std::fs::read(&f).unwrap(), b"\xef\xbb\xbfa\r\nb\r\n");
    let r = md_status_inner(&f, st);
    assert_eq!((r.status, r.stamp), ("same", Some(st)));
}

#[test]
fn external_write_then_status_changed() {
    let (d, s) = setup("changed");
    let f = p(&d, "a.md");
    let st = md_save_inner(&s, &f, "a", LineEndingDto::Lf, false, None).unwrap();
    std::fs::write(&f, "daha uzun metin").unwrap();
    let r = md_status_inner(&f, st);
    assert_eq!(r.status, "changed");
    assert_eq!(r.stamp, Some(stamp(&d.join("a.md")).unwrap().into()));
    assert_ne!(r.stamp, Some(st));
}

#[test]
fn delete_then_status_missing() {
    let (d, s) = setup("missing");
    let f = p(&d, "a.md");
    let st = md_save_inner(&s, &f, "a", LineEndingDto::Lf, false, None).unwrap();
    std::fs::remove_file(&f).unwrap();
    let r = md_status_inner(&f, st);
    assert_eq!((r.status, r.stamp), ("missing", None));
    // Silinmiş dosyaya eski damgayla da yazılır.
    md_save_inner(&s, &f, "yeni", LineEndingDto::Lf, false, Some(st)).unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "yeni");
}

#[test]
fn save_with_stale_expected_returns_changed_and_keeps_file() {
    let (d, s) = setup("stale");
    let f = p(&d, "a.md");
    let st = md_save_inner(&s, &f, "a", LineEndingDto::Lf, false, None).unwrap();
    std::fs::write(&f, "dışarıdan").unwrap();
    let e = md_save_inner(&s, &f, "benim", LineEndingDto::Lf, false, Some(st)).err().unwrap();
    assert_eq!(e.code, "changed_on_disk");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "dışarıdan");
}

#[test]
fn save_with_new_stamp_or_none_overwrites() {
    let (d, s) = setup("overwrite");
    let f = p(&d, "a.md");
    md_save_inner(&s, &f, "a", LineEndingDto::Lf, false, None).unwrap();
    std::fs::write(&f, "dışarıdan").unwrap();
    let seen = stamp(&d.join("a.md")).unwrap().into();
    let new = md_save_inner(&s, &f, "benim", LineEndingDto::Lf, false, Some(seen)).unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "benim");
    assert_eq!(md_status_inner(&f, new).status, "same"); // kendi kaydımız dışarıda değişim sayılmaz
    std::fs::write(&f, "yine dışarıdan").unwrap();
    md_save_inner(&s, &f, "son", LineEndingDto::Lf, false, None).unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "son");
}

#[test]
fn save_pdf_target_open_rejected() {
    let (d, s) = setup("pdf");
    let sessions = Sessions::new();
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/small.pdf");
    let open = d.join("acik.pdf");
    std::fs::copy(src, &open).unwrap();
    sessions.open(open.clone(), None, "main", |_| true).unwrap();
    let e = md_save_pdf_inner(&sessions, &s, "# x", None, &open.to_string_lossy(), None).err().unwrap();
    assert_eq!(e.code, "target_open");
    let ok = md_save_pdf_inner(&sessions, &s, "# x", None, &p(&d, "yeni.pdf"), None).unwrap();
    assert_eq!(ok.web_images, 0);
    assert!(d.join("yeni.pdf").is_file());
}

#[test]
fn open_and_save_add_recent() {
    let (d, s) = setup("recent");
    std::fs::write(d.join("a.md"), "x").unwrap();
    md_open_inner(&s, &p(&d, "a.md"), true).unwrap();
    md_save_inner(&s, &p(&d, "b.md"), "y", LineEndingDto::Lf, false, None).unwrap();
    let names: Vec<_> = s.recent(5).iter().map(|e| e.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["b.md", "a.md"]);
}

#[test]
fn background_open_keeps_recent_order() {
    let (d, s) = setup("recentbg");
    std::fs::write(d.join("a.md"), "x").unwrap();
    std::fs::write(d.join("b.md"), "y").unwrap();
    let names = || s.recent(5).iter().map(|e| e.path.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
    md_open_inner(&s, &p(&d, "a.md"), true).unwrap();
    md_open_inner(&s, &p(&d, "b.md"), true).unwrap();
    md_open_inner(&s, &p(&d, "a.md"), false).unwrap();
    assert_eq!(names(), ["b.md", "a.md"]);
    md_open_inner(&s, &p(&d, "a.md"), true).unwrap();
    assert_eq!(names(), ["a.md", "b.md"]);
}

#[test]
fn image_fetch_by_key() {
    let (d, _) = setup("img");
    let png = b"\x89PNG\r\n\x1a\nxxxxxxxx";
    std::fs::write(d.join("r.png"), png).unwrap();
    let scr = md_render_inner("![r](r.png)", Some(&p(&d, "a.md"))).unwrap();
    assert_eq!(scr.images.len(), 1);
    assert_eq!(md_image_bytes(&scr.images[0].key).unwrap().0, png);
    assert!(md_image_bytes("yok").is_none());
}

#[test]
fn render_rejects_over_limit() {
    let big = "a".repeat(MAX_TEXT_BYTES + 1);
    assert_eq!(md_render_inner(&big, None).err().unwrap().code, "file_too_large");
    assert!(md_render_inner("# ok", None).is_ok());
}

#[test]
fn change_inside_replace_window_is_caught_and_file_kept() {
    let (d, _) = setup("window");
    let f = d.join("a.md");
    std::fs::write(&f, "a").unwrap();
    let exp: FileStampDto = stamp(&f).unwrap().into();
    // Aynı denetim, yazma ile yer değiştirme arasında dışarıdan değişiklik olduğunda.
    let changed = std::cell::Cell::new(false);
    let r = write_md_text_guarded(&f, "benim", LineEnding::Lf, false, || {
        std::fs::write(&f, "dışarıdan uzun").unwrap();
        if FileStampDto::from(stamp(&f).unwrap()) != exp {
            changed.set(true);
            return Err(CoreError::SourceChanged);
        }
        Ok(())
    });
    assert!(r.is_err() && changed.get());
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "dışarıdan uzun");
    // md_save_inner'ın kendisi: bayat damga yine reddedilir ve geçici dosya kalmaz.
    let (_, s) = setup("window2");
    let st = md_save_inner(&s, &f.to_string_lossy(), "x", LineEndingDto::Lf, false, None).unwrap();
    std::fs::write(&f, "başka").unwrap();
    assert_eq!(md_save_inner(&s, &f.to_string_lossy(), "y", LineEndingDto::Lf, false, Some(st)).err().unwrap().code, "changed_on_disk");
    assert_eq!(std::fs::read_dir(&d).unwrap().flatten().filter(|e| e.path().is_file()).count(), 1);
}

#[test]
fn status_rejects_non_markdown() {
    let (d, _) = setup("statusext");
    std::fs::write(d.join("a.txt"), "x").unwrap();
    assert_eq!(md_status_inner(&p(&d, "a.txt"), FileStampDto { size: 1, mtime_ms: 1 }).status, "missing");
}

#[test]
fn paper_arg_only_when_setting_unset() {
    let (_, s) = setup("paper");
    assert_eq!(page_setup(&s, Some("letter")).paper, Paper::Letter);
    s.update(serde_json::from_str(r#"{"markdown":{"paper":"a4"}}"#).unwrap()).unwrap();
    assert_eq!(page_setup(&s, Some("letter")).paper, Paper::A4);
    assert_eq!(s.settings().markdown.unwrap().paper.as_deref(), Some("a4"));
}
