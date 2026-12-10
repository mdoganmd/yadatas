use pdf_core::{CoreError, DocWorker};
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}

#[test] fn info_matches_document() {
    let w = DocWorker::spawn(fixture("mixed.pdf"), None).unwrap();
    assert_eq!(w.info().page_count, 2);
    assert_eq!(w.info().pages.len(), 2);
}
#[test] fn renders_from_another_thread() {
    let w = std::sync::Arc::new(DocWorker::spawn(fixture("small.pdf"), None).unwrap());
    let w2 = w.clone();
    let p = std::thread::spawn(move || w2.render(0, 1.0, 1)).join().unwrap().unwrap();
    assert_eq!((p.width, p.height), (595, 842));
}
#[test] fn stale_generation_is_cancelled_without_rendering() {
    let w = DocWorker::spawn(fixture("report.pdf"), None).unwrap();
    w.set_generation(5);
    assert!(matches!(w.render(0, 1.0, 4), Err(CoreError::Cancelled)));
    assert!(w.render(0, 1.0, 5).is_ok());
}
#[test] fn queued_stale_requests_are_dropped() {
    // 200 isteği eski nesille sıraya koy, nesli ilerlet, yeni nesille bir istek gönder:
    let w = std::sync::Arc::new(DocWorker::spawn(fixture("report.pdf"), None).unwrap());
    let handles: Vec<_> = (0..200u32).map(|i| { let w = w.clone(); std::thread::spawn(move || w.render(i % 100, 2.0, 1)) }).collect();
    w.set_generation(2);
    let t = std::time::Instant::now();
    assert!(w.render(0, 1.0, 2).is_ok());
    let cancelled = handles.into_iter().map(|h| h.join().unwrap()).filter(|r| matches!(r, Err(CoreError::Cancelled))).count();
    assert!(cancelled >= 150, "iptal edilen: {cancelled}");
    assert!(t.elapsed().as_secs() < 5);
}
#[test] fn spawn_propagates_open_errors() {
    assert!(matches!(DocWorker::spawn(fixture("corrupt.pdf"), None), Err(CoreError::Corrupt)));
    assert!(matches!(DocWorker::spawn(fixture("encrypted.pdf"), None), Err(CoreError::NeedsPassword)));
}
#[test] fn drop_releases_the_file() {
    let tmp = std::env::temp_dir().join("pdf-core-drop-test.pdf");
    std::fs::copy(fixture("small.pdf"), &tmp).unwrap();
    drop(DocWorker::spawn(tmp.clone(), None).unwrap());
    std::fs::remove_file(&tmp).unwrap();
}

#[test] fn search_across_pages_in_order() {
    let w = DocWorker::spawn(fixture("report.pdf"), None).unwrap();
    let pages: Vec<u32> = w.search("Sayfa 1", 0, 100, 1000).unwrap().iter().map(|h| h.page).collect();
    assert_eq!(pages, vec![0, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 99]);   // "Sayfa 1", "Sayfa 10".."19", "Sayfa 100"
}
#[test] fn search_range_is_clamped_and_capped() {
    let w = DocWorker::spawn(fixture("report.pdf"), None).unwrap();
    assert_eq!(w.search("Sayfa", 0, 100, 10).unwrap().len(), 10);
    assert!(w.search("Sayfa", 100, 200, 10).unwrap().is_empty());
    assert_eq!(w.search("Sayfa 100", 90, 9999, 10).unwrap().len(), 1);
}
#[test] fn links_from_worker() { assert_eq!(DocWorker::spawn(fixture("links.pdf"), None).unwrap().links(0).unwrap().len(), 3); }
