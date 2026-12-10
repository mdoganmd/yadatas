//! Düzenleme işlemlerinin hız ölçümü (300 sayfa). Çalıştırma:
//! `cargo test -p pdf-core --release --test perf_edit -j 2 -- --ignored --nocapture`
use pdf_core::{DocWorker, SaveTarget};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn report() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/report.pdf")
}

struct Tmp(PathBuf);
impl Tmp {
    fn new() -> Tmp {
        let d = std::env::temp_dir().join("app-1c1-perf-edit");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// report.pdf'in 3 kopyasını birleştirip 300 sayfalık dosya üretir (süre ölçülmez).
fn make_300(dir: &Path) -> PathBuf {
    let copies: Vec<PathBuf> = (0..3).map(|i| { let p = dir.join(format!("kopya{i}.pdf")); std::fs::copy(report(), &p).unwrap(); p }).collect();
    let w = DocWorker::spawn(copies[0].clone(), None).unwrap();
    for c in &copies[1..] { w.add_source(c.clone(), None).unwrap(); }
    let out = dir.join("uzun300.pdf");
    w.merge(vec![0, 1, 2], out.clone()).unwrap();
    out
}

#[test]
#[ignore]
fn edit_operations_on_300_pages() {
    if cfg!(debug_assertions) {
        eprintln!("UYARI: hata ayıklama derlemesi; süreler anlamsızdır, --release ile çalıştırın.");
    }
    let t = Tmp::new();
    let long = make_300(&t.0);

    // Kaydet: 2. sayfa silinmiş, üzerine yaz.
    let w = DocWorker::spawn(long.clone(), None).unwrap();
    assert_eq!(w.pages().unwrap().len(), 300);
    w.apply(w.pages().unwrap().into_iter().enumerate().filter(|(i, _)| *i != 1).map(|(_, p)| p).collect()).unwrap();
    let s = Instant::now();
    let out = w.save(SaveTarget::Overwrite).unwrap();
    println!("KAYDET (300 sayfa, s.2 silinmiş): {:.3} sn", s.elapsed().as_secs_f64());
    assert_eq!(out.info.page_count, 299);

    // Böl: her 10 sayfada bir (30 parça).
    let dir = t.0.join("bol");
    std::fs::create_dir_all(&dir).unwrap();
    let src = t.0.join("kaynak");
    std::fs::create_dir_all(&src).unwrap();
    let w = DocWorker::spawn(make_300(&src), None).unwrap();
    let parts: Vec<Vec<u32>> = (0..30).map(|i| (i * 10..i * 10 + 10).collect()).collect();
    let s = Instant::now();
    let rep = w.split(parts, dir.clone(), "uzun".into());
    println!("BÖL (300 sayfa, her 10 sayfa, 30 dosya): {:.3} sn", s.elapsed().as_secs_f64());
    assert!(rep.failed.is_none());
    assert_eq!(rep.written.len(), 30);

    // Birleştir: 3 x 100 sayfa.
    let copies: Vec<PathBuf> = (0..3).map(|i| { let p = t.0.join(format!("b{i}.pdf")); std::fs::copy(report(), &p).unwrap(); p }).collect();
    let w = DocWorker::spawn(copies[0].clone(), None).unwrap();
    for c in &copies[1..] { w.add_source(c.clone(), None).unwrap(); }
    let target = t.0.join("birlesik.pdf");
    let s = Instant::now();
    w.merge(vec![0, 1, 2], target.clone()).unwrap();
    println!("BİRLEŞTİR (3 x 100 sayfa): {:.3} sn", s.elapsed().as_secs_f64());
    assert!(target.exists());
}
