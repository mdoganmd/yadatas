#![cfg(windows)]
use pdf_core::{font_stats, DocWorker, Document};
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}

#[test]
fn finds_installed_fonts_and_flags_the_missing_one() {
    pdf_core::install_font_loader();
    let p = Document::open(&fixture("nonembedded.pdf"), None).unwrap().render_page(0, 1.0).unwrap();
    assert!(p.font_substituted, "YokBoyleBirYaziTipi bulunamamalı");
    let s = font_stats();
    assert!(s.index_built);
    assert!(s.lookups >= 3, "{s:?}");
    assert!(s.hits >= 2, "Calibri,Bold ve Verdana Windows 10/11'de vardır: {s:?}");
}

#[test]
fn substitution_flag_stays_set_after_other_operations_consumed_the_miss() {
    pdf_core::install_font_loader();
    let w = DocWorker::spawn(fixture("nonembedded.pdf"), None).unwrap();
    w.search("Eksik", 0, 1, 10).unwrap();
    w.links(0).unwrap();
    assert!(w.render(0, 0.3, 0).unwrap().font_substituted);
    // MuPDF yazı tipini artık önbellekten alır; bayrak yine de yanmalı.
    assert!(w.render(0, 1.0, 0).unwrap().font_substituted);
    assert!(w.render(0, 1.5, 0).unwrap().font_substituted);
}
