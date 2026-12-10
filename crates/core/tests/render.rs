use pdf_core::{CoreError, Document, MAX_PIXELS};
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}
fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(name)
}

#[test] fn renders_a4_at_scale_1_5() {
    let p = Document::open(&fixture("small.pdf"), None).unwrap().render_page(0, 1.5).unwrap();
    assert_eq!((p.width, p.height), (893, 1263));
    assert_eq!(p.rgba.len(), 893 * 1263 * 4);
    assert!(!p.downscaled);
    assert_eq!(&p.rgba[0..4], &[255, 255, 255, 255]);
    assert!(p.rgba.chunks(4).any(|px| px[0] < 128));
    assert!(p.rgba.chunks(4).all(|px| px[3] == 255));
}
#[test] fn matches_golden_image() {
    let p = Document::open(&fixture("small.pdf"), None).unwrap().render_page(0, 1.0).unwrap();
    let golden = image::open(golden("small-p1-x1.png")).unwrap().to_rgba8();
    assert_eq!((p.width, p.height), golden.dimensions());
    let differing = p.rgba.chunks(4).zip(golden.pixels()).filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b.0[i]) > 8)).count();
    assert!(differing * 1000 <= p.rgba.len() / 4, "piksellerin binde birinden fazlası farklı: {differing}");
}
#[test] fn rotated_page_renders_landscape() {
    let p = Document::open(&fixture("rotated.pdf"), None).unwrap().render_page(0, 1.0).unwrap();
    assert!(p.width > p.height);
}
#[test] fn huge_page_is_downscaled_not_oom() {
    let p = Document::open(&fixture("poster.pdf"), None).unwrap().render_page(0, 1.0).unwrap();
    assert!(p.downscaled);
    assert!((p.width as u64) * (p.height as u64) <= MAX_PIXELS);
    assert_eq!(p.width, p.height);
}
#[test] fn high_zoom_is_capped() {
    let p = Document::open(&fixture("small.pdf"), None).unwrap().render_page(0, 40.0).unwrap();
    assert!(p.downscaled && (p.width as u64) * (p.height as u64) <= MAX_PIXELS);
}
#[test] fn out_of_range() {
    assert!(matches!(Document::open(&fixture("small.pdf"), None).unwrap().render_page(9, 1.0), Err(CoreError::PageOutOfRange)));
}
#[test] fn bad_scale() {
    let d = Document::open(&fixture("small.pdf"), None).unwrap();
    for s in [0.0, -1.0, f32::NAN, f32::INFINITY] { assert!(matches!(d.render_page(0, s), Err(CoreError::Internal(_)))); }
}
#[test] fn extreme_scales_are_capped_and_keep_portrait() {
    let d = Document::open(&fixture("small.pdf"), None).unwrap();
    for s in [1e7, f32::MAX] {
        let p = d.render_page(0, s).unwrap();
        assert!(p.downscaled && (p.width as u64) * (p.height as u64) <= MAX_PIXELS);
        assert!(p.height > p.width);
    }
}
// Arayüzün layoutPages düzeni: genişlik aygıt pikseline yuvarlanır, ölçek o genişliği verir; bitmap tam o boyutta çıkmalı.
#[test] fn snapped_scale_gives_exact_bitmap_dims() {
    for name in ["small.pdf", "rotated.pdf"] {
        let d = Document::open(&fixture(name), None).unwrap();
        let size = d.page_size(0).unwrap();
        let (w, h) = (f64::from(size.width), f64::from(size.height));
        for dpr in [1.0f64, 1.25, 1.5] { for zoom in [1.0f64, 1.1, 1.75] {
            let w_dev = (w * 96.0 / 72.0 * zoom * dpr).round();
            let scale = (w_dev / w) as f32;
            let p = d.render_page(0, scale).unwrap();
            assert_eq!(f64::from(p.width), w_dev, "{name} dpr {dpr} zoom {zoom}");
            assert_eq!(f64::from(p.height), (h * f64::from(scale) - 0.001).ceil(), "{name} dpr {dpr} zoom {zoom}");
        } }
    }
}
