use pdf_core::{CoreError, Document};
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}

#[test]
fn links_against_mupdf() {
    assert!(pdf_core::mupdf_version().starts_with("1."));
}

#[test] fn opens_small() {
    let d = Document::open(&fixture("small.pdf"), None).unwrap();
    assert_eq!(d.page_count(), 2);
    let s = d.page_size(0).unwrap();
    assert!((s.width - 595.0).abs() < 0.5 && (s.height - 842.0).abs() < 0.5);
}
#[test] fn opens_path_with_turkish_chars_and_spaces() {
    assert_eq!(Document::open(&fixture("türkçe adı ğüşiöç.pdf"), None).unwrap().page_count(), 2);
}
#[test] fn rotated_page_reports_rotated_size() {
    let s = Document::open(&fixture("rotated.pdf"), None).unwrap().page_size(0).unwrap();
    assert!((s.width - 842.0).abs() < 0.5 && (s.height - 595.0).abs() < 0.5);
}
#[test] fn mixed_sizes() {
    let d = Document::open(&fixture("mixed.pdf"), None).unwrap();
    assert!((d.page_size(1).unwrap().width - 1191.0).abs() < 1.0);
}
#[test] fn missing_file() { assert!(matches!(Document::open(&fixture("yok.pdf"), None), Err(CoreError::NotFound))); }
#[test] fn corrupt_file() { assert!(matches!(Document::open(&fixture("corrupt.pdf"), None), Err(CoreError::Corrupt))); }
#[test] fn encrypted_needs_password() { assert!(matches!(Document::open(&fixture("encrypted.pdf"), None), Err(CoreError::NeedsPassword))); }
#[test] fn encrypted_wrong_password() { assert!(matches!(Document::open(&fixture("encrypted.pdf"), Some("yanlis")), Err(CoreError::WrongPassword))); }
#[test] fn encrypted_right_password() { assert_eq!(Document::open(&fixture("encrypted.pdf"), Some("test123")).unwrap().page_count(), 2); }
#[test] fn page_out_of_range() {
    let d = Document::open(&fixture("small.pdf"), None).unwrap();
    assert!(matches!(d.page_size(2), Err(CoreError::PageOutOfRange)));
}
