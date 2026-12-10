use pdf_core::Document;
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}

#[test] #[ignore] fn first_page_of_report_under_100ms() {
    let t = std::time::Instant::now();
    Document::open(&fixture("report.pdf"), None).unwrap().render_page(0, 1.5).unwrap();
    assert!(t.elapsed().as_millis() <= 100, "{} ms", t.elapsed().as_millis());
}

#[test] #[ignore] fn first_page_with_font_lookup_under_100ms() {
    pdf_core::install_font_loader(); let t = std::time::Instant::now();
    Document::open(&fixture("nonembedded.pdf"), None).unwrap().render_page(0, 1.5).unwrap();
    assert!(t.elapsed().as_millis() <= 100, "{} ms", t.elapsed().as_millis());
}

#[test] #[ignore] fn pool_speeds_up_rendering_many_pages() {
    use pdf_core::{DocWorker, RenderPool};
    let run = |threads| {
        let w = std::sync::Arc::new(DocWorker::spawn_with_pool(fixture("report.pdf"), None, RenderPool::new(threads)).unwrap());
        let t = std::time::Instant::now();
        let hs: Vec<_> = (0..16u32).map(|i| { let w = w.clone(); std::thread::spawn(move || w.render(i, 3.0, 1).unwrap()) }).collect();
        for h in hs { h.join().unwrap(); }
        t.elapsed().as_secs_f64()
    };
    let (one, four) = (run(1), run(4));
    println!("1 iş parçacığı {one:.3} sn, 4 iş parçacığı {four:.3} sn, hızlanma {:.2}x", one / four);
    assert!(one / four >= 1.5, "hızlanma yetersiz: {:.2}x", one / four);
}
