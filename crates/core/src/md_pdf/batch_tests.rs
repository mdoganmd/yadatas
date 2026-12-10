use super::markdown::IMAGE_HOOK;
use super::story::{BEFORE_PUBLISH, PAGE_HOOK};
use super::{convert_markdown, MdFileOutcome, MdProgress, MdResult, PageSetup};
use crate::CoreError;
use mupdf::{Document, MetadataName, TextPageFlags};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::Arc;

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("yadatas-mdbatch-{}-{}", std::process::id(), COUNTER.fetch_add(1, Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(inputs: Vec<PathBuf>, dir: Option<&Path>) -> MdResult {
    convert_markdown(inputs, PageSetup::default(), dir, &Arc::new(AtomicBool::new(false)), |_| {})
}

fn written(outcome: &MdFileOutcome) -> &PathBuf {
    match outcome {
        MdFileOutcome::Written { path, .. } => path,
        MdFileOutcome::Failed(e) => panic!("beklenmedik hata: {e:?}"),
    }
}

fn text_of(path: &Path) -> String {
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

fn title_of(path: &Path) -> String {
    Document::open(path.to_str().unwrap()).unwrap().metadata(MetadataName::Title).unwrap()
}

#[test]
fn batch_writes_pdf_per_md_and_keeps_source() {
    let dir = Dir::new();
    let (a, b) = (dir.file("a.md", b"# A\n\nmerhaba"), dir.file("b.md", b"# B\n\ndunya"));
    let mut events = Vec::new();
    let result = convert_markdown(vec![a, b], PageSetup::default(), None, &Arc::new(AtomicBool::new(false)), |e| {
        events.push(match e {
            MdProgress::Started { file } => format!("s{file}"),
            MdProgress::Finished { file, .. } => format!("f{file}"),
        })
    });
    assert!(!result.cancelled);
    assert_eq!(events, ["s0", "f0", "s1", "f1"]);
    assert_eq!(dir.names(), ["a.md", "a.pdf", "b.md", "b.pdf"]);
    assert!(text_of(written(&result.outcomes[0])).contains("merhaba"));
    assert_eq!(std::fs::read(dir.0.join("a.md")).unwrap(), b"# A\n\nmerhaba");
}

#[test]
fn batch_name_collision_gets_suffix() {
    let dir = Dir::new();
    let a = dir.file("a.md", b"x");
    dir.file("a.pdf", b"eski");
    let result = run(vec![a], None);
    assert_eq!(written(&result.outcomes[0]), &dir.0.join("a (2).pdf"));
    assert_eq!(std::fs::read(dir.0.join("a.pdf")).unwrap(), b"eski");
}

#[test]
fn batch_one_bad_file_others_continue() {
    let dir = Dir::new();
    let big = dir.0.join("big.md");
    std::fs::File::create(&big).unwrap().set_len(50 * 1024 * 1024 + 1).unwrap();
    let result = run(vec![dir.0.join("yok.md"), big, dir.file("iyi.md", b"tamam")], None);
    assert!(matches!(result.outcomes[0], MdFileOutcome::Failed(_)));
    assert!(matches!(result.outcomes[1], MdFileOutcome::Failed(CoreError::FileTooLarge)));
    assert!(written(&result.outcomes[2]).exists());
    assert_eq!(dir.names(), ["big.md", "iyi.md", "iyi.pdf"]);
}

#[test]
fn batch_empty_md_writes_one_blank_page() {
    let dir = Dir::new();
    let inputs = vec![dir.file("1.md", b""), dir.file("2.md", b" \n\t\n"), dir.file("3.md", b"\xEF\xBB\xBF"), dir.file("4.md", b"<!-- yalniz yorum\nikinci satir -->\n")];
    for outcome in run(inputs, None).outcomes {
        assert!(matches!(outcome, MdFileOutcome::Written { empty: true, .. }), "{outcome:?}");
        let path = written(&outcome);
        let doc = Document::open(path.to_str().unwrap()).unwrap();
        assert_eq!(doc.page_count().unwrap(), 1);
        assert!(text_of(path).trim().chars().all(|c| c.is_ascii_digit()), "yalniz sayfa numarasi olmali");
    }
    let full = run(vec![dir.file("5.md", b"dolu")], None);
    assert!(matches!(full.outcomes[0], MdFileOutcome::Written { empty: false, .. }));
}

#[test]
fn batch_reports_image_and_encoding_notes() {
    let dir = Dir::new();
    // 1254: "ğ" 0xF0; geçerli UTF-8 değil.
    let md = dir.file("n.md", b"![a](https://example.com/a.png)\n\n![b](yok.png)\n\n\xF0");
    match &run(vec![md], None).outcomes[0] {
        MdFileOutcome::Written { failed_images, web_images, decoded_1254, .. } => assert_eq!((*failed_images, *web_images, *decoded_1254), (1, 1, true)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn batch_cancel_leaves_no_partial_file() {
    let dir = Dir::new();
    let long: String = (0..400).map(|i| format!("paragraf {i}\n\n")).collect();
    let md = dir.file("u.md", long.as_bytes());
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    PAGE_HOOK.with(|h| *h.borrow_mut() = Some(Box::new(move |_| flag.store(true, Relaxed))));
    let result = convert_markdown(vec![md], PageSetup::default(), None, &cancel, |_| {});
    PAGE_HOOK.with(|h| *h.borrow_mut() = None);
    assert!(result.cancelled);
    assert!(result.outcomes.is_empty());
    assert_eq!(dir.names(), ["u.md"]);
}

#[test]
fn batch_source_mode_writes_beside_source() {
    let (src, out) = (Dir::new(), Dir::new());
    let md = src.file("r.md", b"metin");
    let beside = run(vec![md.clone()], None);
    assert_eq!(written(&beside.outcomes[0]), &src.0.join("r.pdf"));
    let elsewhere = run(vec![md], Some(&out.0));
    assert_eq!(written(&elsewhere.outcomes[0]), &out.0.join("r.pdf"));
}

#[test]
fn batch_titles_come_from_first_h1_then_file_name() {
    let dir = Dir::new();
    let result = run(vec![dir.file("dosya.md", "metin\n\n# İlk Başlık\n\n# İkinci".as_bytes()), dir.file("adsiz.md", b"yalniz metin")], None);
    assert_eq!(title_of(written(&result.outcomes[0])), "İlk Başlık");
    assert_eq!(title_of(written(&result.outcomes[1])), "adsiz");
}

#[test]
fn batch_round_trip_reads_back_every_element() {
    let dir = Dir::new();
    let md = "# Büyük Başlık\n\nGövde **kalınmetin** ve *eğikmetin* ve ~~çizilimetin~~ ile `satiriçikod`.\n\n\
        - [x] yapıldımadde\n- [ ] yapılmadımadde\n\n\
        1. birinciözel\n2. ikincisıralı\n   - içiçeliste\n\n\
        > alıntımetni\n\n```\nkodbloğusatırı\n```\n\n\
        | Sütun A | Sütun B |\n|---|---|\n| hücre11 | hücre12 |\n| hücre21 | hücre22 |\n\n\
        [bağlantımetni](https://example.com)\n";
    let result = run(vec![dir.file("t.md", md.as_bytes())], None);
    let text = text_of(written(&result.outcomes[0]));
    for want in [
        "Büyük Başlık", "kalınmetin", "eğikmetin", "çizilimetin", "satiriçikod", "yapıldımadde", "yapılmadımadde", "birinciözel",
        "ikincisıralı", "içiçeliste", "alıntımetni", "kodbloğusatırı", "Sütun A", "Sütun B", "hücre11", "hücre12", "hücre21", "hücre22", "bağlantımetni",
    ] {
        assert!(text.contains(want), "eksik: {want}\n{text}");
    }
    assert!(text.contains('☑') || text.contains("[x]"), "{text}");
    assert!(text.contains('☐') || text.contains("[ ]"), "{text}");
    assert!(text.contains("1.") && text.contains("2."), "sıralı liste numaraları\n{text}");
}

fn page_count(path: &Path) -> i32 {
    Document::open(path.to_str().unwrap()).unwrap().page_count().unwrap()
}

#[test]
fn batch_blank_detection_follows_rendered_blocks() {
    let dir = Dir::new();
    // Boş liste maddesi, çizgi ve tablo çizim üretir: boş sayılmaz.
    for (i, md) in ["1.
", "---
", "|a|b|
|-|-|
", "- [ ]
"].iter().enumerate() {
        let result = run(vec![dir.file(&format!("d{i}.md"), md.as_bytes())], None);
        assert!(matches!(result.outcomes[0], MdFileOutcome::Written { empty: false, .. }), "{md:?}");
    }
    // Uzun yorum-only dosya tek sayfa kalır.
    let long: String = (0..300).map(|i| format!("<!-- yorum {i}

")).collect::<String>() + "-->
";
    let result = run(vec![dir.file("uzun.md", long.as_bytes())], None);
    assert!(matches!(result.outcomes[0], MdFileOutcome::Written { empty: true, .. }));
    assert_eq!(page_count(written(&result.outcomes[0])), 1);
}

#[test]
fn batch_publish_collision_takes_next_name() {
    let dir = Dir::new();
    let md = dir.file("a.md", b"metin");
    let taken = dir.0.join("a.pdf");
    let t = taken.clone();
    BEFORE_PUBLISH.with(|h| *h.borrow_mut() = Some(Box::new(move |target| {
        assert_eq!(target, t);
        std::fs::write(target, b"baska").unwrap();
    })));
    let result = run(vec![md], None);
    BEFORE_PUBLISH.with(|h| *h.borrow_mut() = None);
    assert_eq!(written(&result.outcomes[0]), &dir.0.join("a (2).pdf"));
    assert_eq!(std::fs::read(&taken).unwrap(), b"baska");
    assert_eq!(dir.names(), ["a (2).pdf", "a.md", "a.pdf"]);
}

#[test]
fn batch_cancel_during_image_preprocessing_stops_before_next_image() {
    let dir = Dir::new();
    let mut bytes = Vec::new();
    image::RgbImage::from_pixel(4, 4, image::Rgb([9, 9, 9])).write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
    dir.file("a.png", &bytes);
    dir.file("b.png", &bytes);
    let md = dir.file("i.md", b"![A](a.png)

![B](b.png)
");
    let cancel = Arc::new(AtomicBool::new(false));
    let (flag, calls) = (Arc::clone(&cancel), Arc::new(AtomicU32::new(0)));
    let counter = Arc::clone(&calls);
    IMAGE_HOOK.with(|h| *h.borrow_mut() = Some(Box::new(move || {
        counter.fetch_add(1, Relaxed);
        flag.store(true, Relaxed);
    })));
    let result = convert_markdown(vec![md], PageSetup::default(), None, &cancel, |_| {});
    IMAGE_HOOK.with(|h| *h.borrow_mut() = None);
    assert!(result.cancelled && result.outcomes.is_empty());
    assert_eq!(calls.load(Relaxed), 1, "ikinci resim işlenmemeli");
    assert_eq!(dir.names(), ["a.png", "b.png", "i.md"]);
}
