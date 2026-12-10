use pdf_core::{CoreError, DocWorker, Document, RenderPool};
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}

#[test] fn pool_output_matches_single_threaded_render() {
    for (f, i, s) in [("small.pdf", 0, 1.5), ("rotated.pdf", 0, 1.0), ("mixed.pdf", 1, 0.7), ("poster.pdf", 0, 1.0)] {
        let direct = Document::open(&fixture(f), None).unwrap().render_page(i, s).unwrap();
        let pooled = DocWorker::spawn_with_pool(fixture(f), None, RenderPool::new(3)).unwrap().render(i, s, 1).unwrap();
        assert_eq!((pooled.width, pooled.height, pooled.downscaled), (direct.width, direct.height, direct.downscaled), "{f}");
        assert!(pooled.rgba == direct.rgba, "{f}: pikseller farklı");
    }
}
#[test] fn concurrent_requests_match_single_threaded_pixels() {
    let w = std::sync::Arc::new(DocWorker::spawn_with_pool(fixture("report.pdf"), None, RenderPool::new(4)).unwrap());
    let direct = Document::open(&fixture("report.pdf"), None).unwrap();
    let hs: Vec<_> = (0..40u32).map(|i| { let w = w.clone(); std::thread::spawn(move || w.render(i, 1.0, 1)) }).collect();
    for (i, h) in hs.into_iter().enumerate() {
        let actual = h.join().unwrap().unwrap();
        let expected = direct.render_page(i as u32, 1.0).unwrap();
        assert_eq!((actual.width, actual.height), (expected.width, expected.height));
        assert!(actual.rgba == expected.rgba, "sayfa {i}: pikseller farklı");
    }
}
#[test] fn stale_generation_jobs_are_cancelled_not_rendered() {
    let w = std::sync::Arc::new(DocWorker::spawn_with_pool(fixture("report.pdf"), None, RenderPool::new(1)).unwrap());
    let gate = std::sync::Arc::new(std::sync::Barrier::new(41));
    let hs: Vec<_> = (0..40u32).map(|i| {
        let w = w.clone(); let gate = gate.clone();
        std::thread::spawn(move || { gate.wait(); w.render(i, 1.0, 1) })
    }).collect();
    w.set_generation(2);
    gate.wait();
    for h in hs { assert!(matches!(h.join().unwrap(), Err(CoreError::Cancelled))); }
    assert!(w.render(0, 1.0, 2).is_ok());
}
#[test] fn closing_while_rendering_releases_the_file() {
    let tmp = std::env::temp_dir().join(format!("pdf-core-pool-drop-{}.pdf", std::process::id()));
    std::fs::copy(fixture("report.pdf"), &tmp).unwrap();
    let w = std::sync::Arc::new(DocWorker::spawn_with_pool(tmp.clone(), None, RenderPool::new(2)).unwrap());
    let hs: Vec<_> = (0..10u32).map(|i| { let w = w.clone(); std::thread::spawn(move || { let _ = w.render(i, 2.0, 1); }) }).collect();
    for h in hs { h.join().unwrap(); }
    drop(w);
    std::fs::remove_file(&tmp).unwrap();
}
#[test] fn global_pool_size_is_bounded() { let n = RenderPool::global().threads(); assert!((1..=4).contains(&n)); }
#[test] fn missing_font_flag_still_arrives_through_the_pool() {
    pdf_core::install_font_loader();
    let w = DocWorker::spawn_with_pool(fixture("nonembedded.pdf"), None, RenderPool::new(2)).unwrap();
    w.search("Eksik", 0, 1, 10).unwrap();
    assert!(w.render(0, 0.3, 0).unwrap().font_substituted);
    assert!(w.render(0, 1.0, 0).unwrap().font_substituted);
}

// Sınırları (0, 0)'dan başlamayan (kesirli CropBox) sayfa: iki çizim yolu da tam ceil(w·s) × ceil(h·s) çıkarır ve birebir aynıdır.
#[test] fn offset_crop_box_gives_exact_dims_in_both_paths() {
    let pdf = "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/CropBox[50.3 40.7 450.9 600.4]/Contents 4 0 R>>endobj\n\
4 0 obj<</Length 36>>stream\n0 0 1 rg 60 50 100 100 re f\nendstream\nendobj\ntrailer<</Root 1 0 R/Size 5>>\n%%EOF\n";
    let path = std::env::temp_dir().join(format!("offset-crop-{}.pdf", std::process::id()));
    std::fs::write(&path, pdf).unwrap();
    let d = Document::open(&path, None).unwrap();
    let size = d.page_size(0).unwrap();
    let (w, h) = (f64::from(size.width), f64::from(size.height));
    assert!((w - 400.6).abs() < 0.01 && (h - 559.7).abs() < 0.01, "{w} {h}");
    let worker = DocWorker::spawn_with_pool(path.clone(), None, RenderPool::new(2)).unwrap();
    for s in [0.5f32, 1.0, 1.3328, 1.7777, 2.5] {
        let direct = d.render_page(0, s).unwrap();
        let pooled = worker.render(0, s, 1).unwrap();
        let (ew, eh) = ((w * f64::from(s) - 0.001).ceil(), (h * f64::from(s) - 0.001).ceil());
        assert_eq!((f64::from(direct.width), f64::from(direct.height)), (ew, eh), "scale {s}");
        assert_eq!((pooled.width, pooled.height), (direct.width, direct.height), "pooled {s}");
        assert!(pooled.rgba == direct.rgba, "pixels differ at {s}");
    }
    drop((d, worker));
    let _ = std::fs::remove_file(path);
}
