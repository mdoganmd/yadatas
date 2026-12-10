use pdf_core::{font_stats, Document, FontStats};
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}

#[test]
fn ordinary_documents_never_touch_the_font_index() {
    pdf_core::install_font_loader();
    for f in ["small.pdf", "report.pdf", "rotated.pdf", "mixed.pdf", "türkçe adı ğüşiöç.pdf"] {
        let d = Document::open(&fixture(f), None).unwrap();
        for i in 0..d.page_count().min(3) {
            assert!(!d.render_page(i, 1.0).unwrap().font_substituted, "{f}");
        }
    }
    assert_eq!(font_stats(), FontStats { index_built: false, lookups: 0, hits: 0 });
}
