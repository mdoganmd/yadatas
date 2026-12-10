use pdf_core::{DocWorker, SaveTarget};
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}

#[test]
fn meta_fixture_fields_read() {
    let p = DocWorker::spawn(fixture("meta.pdf"), None).unwrap().properties().unwrap();
    assert_eq!(p.title.as_deref(), Some("Deneme Raporu"));
    assert_eq!(p.author.as_deref(), Some("Ayşe Yılmaz"));
    assert_eq!(p.subject.as_deref(), Some("Özet"));
    assert_eq!(p.keywords.as_deref(), Some("deneme, rapor"));
    assert_eq!(p.creator.as_deref(), Some("make_fixtures"));
    assert_eq!(p.producer.as_deref(), Some("PyMuPDF"));
    assert_eq!(p.created.as_deref(), Some("2026-10-14T09:42:00+03:00"));
    assert_eq!(p.modified.as_deref(), Some("2026-11-03T16:08:00+03:00"));
    assert!(p.pdf_version.as_deref().is_some_and(|v| v.starts_with("1.")), "{:?}", p.pdf_version);
    assert!(!p.encrypted && p.can_print && p.can_copy && p.can_annotate && p.can_fill_forms);
    assert_eq!(p.file_size, Some(std::fs::metadata(fixture("meta.pdf")).unwrap().len()));
}

#[test]
fn missing_fields_are_none() {
    let p = DocWorker::spawn(fixture("small.pdf"), None).unwrap().properties().unwrap();
    assert_eq!(p.title, None);
    assert_eq!(p.keywords, None);
}

#[test]
fn encrypted_permissions() {
    let p = DocWorker::spawn(fixture("encrypted_outline.pdf"), Some("test123".into())).unwrap().properties().unwrap();
    assert!(p.encrypted);
    assert!(p.can_print);
    assert!(!p.can_annotate && !p.can_fill_forms, "fixture grants only PRINT");
}

#[test]
fn fonts_list_embedded_and_not() {
    let f = DocWorker::spawn(fixture("nonembedded.pdf"), None).unwrap().fonts().unwrap();
    assert!(f.iter().any(|x| !x.embedded), "{f:?}");
    let r = DocWorker::spawn(fixture("report.pdf"), None).unwrap().fonts().unwrap();
    assert!(!r.is_empty());
    assert!(r.iter().all(|x| !x.name.contains('+')), "{r:?}");
}

#[test]
fn fonts_unique_and_sorted() {
    for name in ["report.pdf", "nonembedded.pdf"] {
        let f = DocWorker::spawn(fixture(name), None).unwrap().fonts().unwrap();
        let keys: Vec<_> = f.iter().map(|x| (x.name.to_lowercase(), x.kind.clone())).collect();
        let mut sorted = keys.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(keys, sorted, "{name}");
    }
}

#[test]
fn properties_follow_saved_file() {
    let dir = std::env::temp_dir().join(format!("pdfapp-props-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let target = dir.join("copy.pdf");
    let w = DocWorker::spawn(fixture("meta.pdf"), None).unwrap();
    w.apply(vec![pdf_core::PageRef { source: 0, page: 0, rotation: 0 }]).unwrap();
    w.save(SaveTarget::As(target.clone())).unwrap();
    let size = std::fs::metadata(&target).unwrap().len();
    assert_eq!(w.properties().unwrap().file_size, Some(size));
    drop(w);
    let _ = std::fs::remove_dir_all(&dir);
}
