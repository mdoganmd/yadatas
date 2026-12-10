use pdf_core::{CoreError, DocWorker, LinkTarget, PageRef, RenderedPage};
use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}
fn r(source: u32, page: u32, rotation: u16) -> PageRef {
    PageRef { source, page, rotation }
}
fn same(a: &RenderedPage, b: &RenderedPage, tol: u8) -> bool {
    (a.width, a.height) == (b.width, b.height) && a.rgba.iter().zip(&b.rgba).all(|(x, y)| x.abs_diff(*y) <= tol)
}
fn rot90(p: &RenderedPage) -> RenderedPage {
    let (w, h) = (p.width as usize, p.height as usize);
    let mut rgba = vec![0u8; p.rgba.len()];
    // saat yönü 90°: (x, y) -> (h - 1 - y, x); yeni genişlik h
    for y in 0..h {
        for x in 0..w {
            let (nx, ny) = (h - 1 - y, x);
            rgba[(ny * h + nx) * 4..][..4].copy_from_slice(&p.rgba[(y * w + x) * 4..][..4]);
        }
    }
    RenderedPage { width: h as u32, height: w as u32, rgba, downscaled: false, font_substituted: false }
}

#[test]
fn apply_reorders_and_render_follows() {
    let w = DocWorker::spawn(fixture("report.pdf"), None).unwrap();
    let expected = w.render(2, 1.0, 1).unwrap();
    let info = w.apply(vec![r(0, 2, 0), r(0, 0, 0)]).unwrap();
    assert_eq!(info.page_count, 2);
    assert!(same(&w.render(0, 1.0, 1).unwrap(), &expected, 0));
}

#[test]
fn rotation_swaps_size_and_rotates_pixels() {
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    let plain = w.render(0, 1.0, 1).unwrap();
    let size = w.info().pages[0];
    let info = w.apply(vec![r(0, 0, 90)]).unwrap();
    assert_eq!((info.pages[0].width, info.pages[0].height), (size.height, size.width));
    let (got, want) = (w.render(0, 1.0, 1).unwrap(), rot90(&plain));
    let bad = got.rgba.iter().zip(&want.rgba).filter(|(a, b)| a.abs_diff(**b) > 1).count();
    // Kenar piksellerinde ızgara kayması olabilir: baytların %0,1'inden azı ±1'den fazla ayrışır.
    assert_eq!((got.width, got.height), (want.width, want.height));
    assert!(bad * 1000 < got.rgba.len(), "ayrışan bayt: {bad}");
}

#[test]
fn add_source_then_apply_mixed() {
    let w = DocWorker::spawn(fixture("report.pdf"), None).unwrap();
    let src = w.add_source(fixture("small.pdf"), None).unwrap();
    assert_eq!(src.source, 1);
    assert!(!src.pages.is_empty());
    let expected = DocWorker::spawn(fixture("small.pdf"), None).unwrap().render(0, 1.0, 1).unwrap();
    w.apply(vec![r(1, 0, 0), r(0, 0, 0)]).unwrap();
    assert!(same(&w.render(0, 1.0, 1).unwrap(), &expected, 0));
}

#[test]
fn search_maps_to_display_index() {
    let w = DocWorker::spawn(fixture("outline.pdf"), None).unwrap();
    w.apply(vec![r(0, 4, 0), r(0, 0, 0)]).unwrap();
    let hits = w.search("Sayfa 5 i", 0, 10, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].page, 0);
    let plain = hits;
    // dönük sayfada dikdörtgenler döndürülmüş sınırların içinde
    let info = w.apply(vec![r(0, 4, 90)]).unwrap();
    let (pw, ph) = (info.pages[0].width, info.pages[0].height);
    let hit = &w.search("Sayfa 5 i", 0, 10, 10).unwrap()[0];
    // 90° saat yönü: (x, y, w, h) -> (H - y - h, x, h, w); H döndürülmemiş yükseklik = döndürülmüş genişlik (pw).
    // Kesin beklenen değer, 90 ile 270'in karışmasını yakalar.
    assert_eq!(hit.rects.len(), plain[0].rects.len());
    for (q, p) in hit.rects.iter().zip(&plain[0].rects) {
        assert!(q.x >= -0.5 && q.y >= -0.5 && q.x + q.w <= pw + 0.5 && q.y + q.h <= ph + 0.5, "{q:?} {pw}x{ph}");
        let want = [pw - p.y - p.h, p.x, p.h, p.w];
        let got = [q.x, q.y, q.w, q.h];
        assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.01), "{got:?} vs {want:?}");
    }
}

#[test]
fn links_map_targets_and_drop_deleted() {
    let w = DocWorker::spawn(fixture("outline.pdf"), None).unwrap();
    let before = w.links(0).unwrap();
    assert!(before.iter().any(|l| l.target == LinkTarget::Page(4)));
    w.apply(vec![r(0, 0, 0), r(0, 1, 0), r(0, 4, 0)]).unwrap();
    assert!(w.links(0).unwrap().iter().any(|l| l.target == LinkTarget::Page(2)));
    w.apply(vec![r(0, 0, 0), r(0, 1, 0)]).unwrap();
    assert!(w.links(0).unwrap().iter().all(|l| !matches!(l.target, LinkTarget::Page(_))));
}

#[test]
fn invalid_pages_rejected() {
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    for bad in [vec![], vec![r(9, 0, 0)], vec![r(0, 999, 0)], vec![r(0, 0, 45)]] {
        assert_eq!(w.apply(bad).unwrap_err(), CoreError::InvalidPages);
    }
}

#[test]
fn undo_redo_through_worker() {
    let w = DocWorker::spawn(fixture("outline.pdf"), None).unwrap();
    let first = w.apply(vec![r(0, 1, 0), r(0, 0, 0)]).unwrap();
    assert!(first.can_undo && !first.can_redo);
    let second = w.apply(vec![r(0, 0, 90)]).unwrap();
    let back = w.undo().unwrap().unwrap();
    assert_eq!(back.keys, first.keys);
    assert!(back.can_redo);
    let fwd = w.redo().unwrap().unwrap();
    assert_eq!(fwd.keys, second.keys);
    assert!(!fwd.can_redo && fwd.can_undo);
    assert_eq!(w.pages().unwrap(), vec![r(0, 0, 90)]);
    assert!(w.redo().unwrap().is_none());
}

#[test]
fn signed_detected() {
    assert!(DocWorker::spawn(fixture("signed.pdf"), None).unwrap().info().signed);
    assert!(!DocWorker::spawn(fixture("report.pdf"), None).unwrap().info().signed);
}

#[test]
fn rotated_fixture_90_pixels() {
    let w = DocWorker::spawn(fixture("rotated.pdf"), None).unwrap();
    let plain = w.render(0, 1.0, 1).unwrap();
    w.apply(vec![r(0, 0, 90)]).unwrap();
    let (got, want) = (w.render(0, 1.0, 1).unwrap(), rot90(&plain));
    assert_eq!((got.width, got.height), (want.width, want.height));
    let bad = got.rgba.iter().zip(&want.rgba).filter(|(a, b)| a.abs_diff(**b) > 1).count();
    assert!(bad * 1000 < got.rgba.len(), "ayrışan bayt: {bad}");
}

#[test]
fn render_ref_rejects_bad_rotation() {
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    assert_eq!(w.render_ref(r(0, 0, 45), 1.0).err(), Some(CoreError::InvalidPages));
    assert!(w.render_ref(r(0, 0, 270), 1.0).is_ok());
}

#[test]
fn concurrent_applies_keep_info_in_step_with_the_list() {
    let w = std::sync::Arc::new(DocWorker::spawn(fixture("outline.pdf"), None).unwrap());
    for _ in 0..20 {
        let hs: Vec<_> = (0..4u32)
            .map(|i| {
                let w = w.clone();
                std::thread::spawn(move || w.apply(vec![r(0, i, 0), r(0, i + 1, 90)]).unwrap())
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        let keys: Vec<String> = w.pages().unwrap().iter().map(pdf_core::page_key).collect();
        assert_eq!(w.info().keys, keys);
    }
}
