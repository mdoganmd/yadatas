use super::*;
use crate::edit_cmds::{reload_document_inner, save_document_inner};
use crate::recovery::Recovery;
use crate::store::Store;

fn fx(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/udf-sentetik").join(name)
}

/// Boş veri klasörü ve onu bilen `Sessions`.
fn setup(name: &str) -> (PathBuf, Sessions) {
    let d = crate::testtmp::dir(&format!("udftab-{name}"));
    std::fs::create_dir_all(&d).unwrap();
    let s = Sessions::new();
    s.set_data_dir(d.join("data"));
    (d, s)
}

fn tmp_files(d: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(d.join("data").join("udf-tmp")).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default()
}

fn copy_udf(d: &Path, from: &str, to: &str) -> PathBuf {
    let p = d.join(to);
    std::fs::copy(fx(from), &p).unwrap();
    p
}

#[test]
fn opens_udf_into_temp() {
    let (d, _) = setup("temp");
    let (temp, entry) = open_udf(&d.join("data"), &fx("duz-dilekce.udf")).unwrap();
    assert_eq!(temp.parent().unwrap(), d.join("data").join("udf-tmp"));
    assert_eq!(temp.extension().unwrap(), "pdf");
    assert_eq!(temp.file_stem().unwrap().len(), 16);
    assert_eq!(entry.source, fx("duz-dilekce.udf"));
    assert!(!entry.incomplete);
    assert!(DocWorker::spawn(temp, None).unwrap().info().page_count >= 1);
}

#[test]
fn opens_turkish_spaced_udf() {
    let (d, s) = setup("turkish");
    let (id, worker, _) = s.open(fx("Örnek Dilekçe ğüşıöç.udf"), None, "main", |_| true).unwrap();
    assert!(worker.info().page_count >= 1);
    assert!(s.file(id).unwrap().0.to_string_lossy().ends_with("Örnek Dilekçe ğüşıöç.udf"));
    let info = doc_dto(&s, id, &worker, &worker.info(), None);
    assert_eq!(info.file_name, "Örnek Dilekçe ğüşıöç.udf");
    drop(d);
}

#[test]
fn bad_udf_refused() {
    let (d, s) = setup("bad");
    assert_eq!(s.open(fx("bozuk-zip.udf"), None, "main", |_| true).unwrap_err().error.code, "udf_open_failed");
    assert!(tmp_files(&d).is_empty());
}

#[test]
fn signers_in_entry() {
    let (d, s) = setup("signers");
    let id = s.open(fx("iki-imzali.udf"), None, "main", |_| true).unwrap().0;
    let u = s.udf(id).unwrap();
    assert_eq!(u.signers.as_ref().unwrap().len(), 2);
    assert_eq!(u.verify_code.as_deref(), Some("AB12CD34"));
    assert!(u.signed);
    let bad = s.open(fx("imza-bozuk.udf"), None, "main", |_| true).unwrap().0;
    let u = s.udf(bad).unwrap();
    assert!(u.signers.is_err() && u.signed);
    drop(d);
}

#[test]
fn unsigned_and_unreadable_signature_still_draw_the_code() {
    let (d, _) = setup("code");
    for name in ["karar.udf", "imza-bozuk-kodlu.udf"] {
        let (temp, _) = open_udf(&d.join("data"), &fx(name)).unwrap();
        let worker = DocWorker::spawn(temp, None).unwrap();
        let page = worker.render(0, 2., 0).unwrap();
        // QR'ın yeri (sağ ve alt kenardan 29 ve 22 pt, 30 pt kare): kod verilmezse burası boş kalır.
        let dark = (page.height - 104..page.height - 44)
            .flat_map(|y| (page.width - 118..page.width - 58).map(move |x| ((y * page.width + x) * 4) as usize))
            .filter(|&i| page.rgba[i] < 128)
            .count();
        assert!(dark > 600, "{name}: {dark}");
    }
}

#[test]
fn same_udf_focuses_existing() {
    let (d, s) = setup("same");
    let a = s.open(fx("duz-dilekce.udf"), None, "main", |_| true).unwrap().0;
    let b = s.open(fx("duz-dilekce.udf"), None, "main", |_| true).unwrap().0;
    assert_eq!(a, b);
    assert_eq!(tmp_files(&d).len(), 1);
}

#[test]
fn temp_removed_on_close() {
    let (d, s) = setup("close");
    let (id, worker, _) = s.open(fx("duz-dilekce.udf"), None, "main", |_| true).unwrap();
    assert_eq!(tmp_files(&d).len(), 1);
    drop(worker);
    s.close(id);
    assert!(tmp_files(&d).is_empty());
}

#[test]
fn temp_removed_on_window_close() {
    let (d, s) = setup("window");
    let (id, worker, _) = s.open(fx("duz-dilekce.udf"), None, "w2", |_| true).unwrap();
    drop(worker);
    assert_eq!(s.close_owned("w2"), [id]);
    assert!(tmp_files(&d).is_empty());
}

#[test]
fn reload_reconverts_udf() {
    let (d, s) = setup("reload");
    let source = copy_udf(&d, "duz-dilekce.udf", "a.udf");
    let id = s.open(source.clone(), None, "main", |_| true).unwrap().0;
    let old = s.udf(id).unwrap().temp;
    std::fs::copy(fx("iki-imzali.udf"), &source).unwrap();
    assert_eq!(source_status(&s, id), Some("changed"));
    let info = reload_document_inner(&s, &Recovery::new(&d), id).unwrap();
    assert_eq!(info.file_name, "a.udf");
    let udf = info.udf.unwrap();
    assert!(udf.signers.len() == 2 && !udf.incomplete);
    assert!(s.file(id).unwrap().0.to_string_lossy().ends_with("a.udf"));
    let new = s.udf(id).unwrap().temp;
    assert!(!old.exists() && new.exists() && old != new);
    assert_eq!(tmp_files(&d), [new]);
    assert_eq!(source_status(&s, id), Some("same"));
}

#[test]
fn read_only_commands_refused() {
    let (d, s) = setup("readonly");
    let id = s.open(fx("duz-dilekce.udf"), None, "main", |_| true).unwrap().0;
    let store = Store::load(d.join("store"));
    let recovery = Recovery::new(&d);
    assert_eq!(save_document_inner(&s, &store, &recovery, id, None, false, None).err().unwrap().code, "read_only_udf");
    assert_eq!(s.get_rw(id).err().unwrap().code, "read_only_udf"); // işaret, alan, sayfa vb. komutların ortak kapısı
    // Kaydet hatasının `doc`'u `.udf` adını ve `udf` alanını taşır (geçici 16 hex adı değil).
    let err = crate::edit_cmds::with_current_doc(&s, id, save_document_inner(&s, &store, &recovery, id, None, false, None).err().unwrap());
    let doc = err.doc.unwrap();
    assert_eq!(doc.file_name, "duz-dilekce.udf");
    assert!(doc.udf.is_some());
    // İşaret komutu da aynı kapıdan döner.
    assert_eq!(crate::marks_cmds::apply_mark_inner(&s, id, 0, serde_json::from_value(serde_json::json!({"kind": "delete", "id": 1})).unwrap()).err().unwrap().code, "read_only_udf");
    assert_eq!(crate::redact_cmds::erase_inner(&s, &recovery, id, false).err().unwrap().code, "read_only_udf");
    assert!(s.get(id).is_ok());
    // Kurtarma kaydı da yazılmaz.
    assert!(s.recovery_worker(id).unwrap().is_none());
}

#[test]
fn startup_sweep_before_prefetch() {
    let lib = include_str!("lib.rs");
    let sweep = lib.find("udf_tab::sweep_udf_tmp(").unwrap();
    let start = lib.find("Prefetch::start(").unwrap();
    assert!(sweep < start);
    let line = lib[lib[..sweep].rfind('\n').unwrap()..sweep].to_owned();
    assert!(!line.contains("spawn"), "süpürme eşzamanlı olmalı");
}

#[test]
fn startup_sweeps_udf_tmp() {
    let (d, _) = setup("sweep");
    let dir = d.join("data").join("udf-tmp");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("0123456789abcdef.pdf"), b"x").unwrap();
    sweep_udf_tmp(&d.join("data"));
    assert!(tmp_files(&d).is_empty());
}

#[test]
fn save_as_pdf_keeps_tab() {
    let (d, s) = setup("saveas");
    let id = s.open(fx("duz-dilekce.udf"), None, "main", |_| true).unwrap().0;
    let temp = s.udf(id).unwrap().temp;
    let target = d.join("out.pdf");
    std::fs::write(&target, b"eski").unwrap(); // var olan hedefin yerine geçer
    save_udf_pdf_inner(&s, id, target.clone()).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), std::fs::read(&temp).unwrap());
    assert!(temp.exists() && s.get(id).is_ok());
    assert_eq!(s.udf(id).unwrap().temp, temp);
    assert_eq!(std::fs::read_dir(&d).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".part")).count(), 0);
    // `.pdf` olmayan hedef ve başka sekmede açık hedef reddedilir.
    assert_eq!(save_udf_pdf_inner(&s, id, d.join("x.txt")).unwrap_err().code, "invalid_name");
    std::fs::copy(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/small.pdf"), &target).unwrap();
    s.open(target.clone(), None, "main", |_| true).unwrap();
    assert_eq!(save_udf_pdf_inner(&s, id, target).unwrap_err().code, "target_open");
}

#[test]
fn file_status_tracks_source() {
    let (d, s) = setup("status");
    let source = copy_udf(&d, "duz-dilekce.udf", "a.udf");
    let id = s.open(source.clone(), None, "main", |_| true).unwrap().0;
    assert_eq!(source_status(&s, id), Some("same"));
    let file = std::fs::File::options().write(true).open(&source).unwrap();
    file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60)).unwrap();
    drop(file);
    assert_eq!(source_status(&s, id), Some("changed"));
    std::fs::remove_file(&source).unwrap();
    assert_eq!(source_status(&s, id), Some("missing"));
    assert_eq!(source_status(&s, 999), None);
}

#[test]
fn history_keeps_udf_path() {
    let (d, s) = setup("history");
    let store = Store::load(d.join("store"));
    let source = copy_udf(&d, "duz-dilekce.udf", "a.udf");
    crate::commands::open_with_history(&s, &store, source.clone(), None, "main", |_| true).unwrap();
    let recent = store.recent(5);
    assert_eq!(recent[0].path, std::path::absolute(&source).unwrap());
}

#[test]
fn temp_delete_retried_when_worker_still_held() {
    let (d, s) = setup("retry");
    let (id, worker, _) = s.open(fx("duz-dilekce.udf"), None, "main", |_| true).unwrap();
    let held = s.get(id).unwrap(); // uçuştaki komut işçiyi tutuyor
    let old = s.udf(id).unwrap().temp;
    drop(worker);
    s.close(id);
    assert!(old.exists(), "işçi tutulurken silinemez");
    drop(held);
    // Sonraki bir close/open bekleyen silmeyi yeniden dener.
    s.open(fx("iki-imzali.udf"), None, "main", |_| true).unwrap();
    assert!(!old.exists());
    assert_eq!(tmp_files(&d).len(), 1);
}
