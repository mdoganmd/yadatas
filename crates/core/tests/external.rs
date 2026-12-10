use pdf_core::{CoreError, DocWorker, FileStatus, PageRef, SaveTarget};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}
struct Tmp(PathBuf);
impl Tmp {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pdf-external-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn copy(&self, name: &str) -> PathBuf {
        let path = self.0.join("document.pdf");
        std::fs::copy(fixture(name), &path).unwrap();
        path
    }
}
impl Drop for Tmp {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}
fn replace(path: &Path, name: &str) {
    std::fs::write(path, std::fs::read(fixture(name)).unwrap()).unwrap();
}
#[test]
fn file_status_same_after_open() {
    let t = Tmp::new("same");
    let w = DocWorker::spawn(t.copy("small.pdf"), None).unwrap();
    assert_eq!(w.file_status().unwrap(), FileStatus::Same);
}
#[test]
fn external_write_reports_changed() {
    let t = Tmp::new("changed");
    let p = t.copy("small.pdf");
    let w = DocWorker::spawn(p.clone(), None).unwrap();
    replace(&p, "report.pdf");
    assert_eq!(w.file_status().unwrap(), FileStatus::Changed);
}
#[test]
fn own_save_is_not_external_change() {
    let t = Tmp::new("own");
    let w = DocWorker::spawn(t.copy("report.pdf"), None).unwrap();
    w.apply(w.pages().unwrap()[..1].to_vec()).unwrap();
    w.save(SaveTarget::Overwrite).unwrap();
    assert_eq!(w.file_status().unwrap(), FileStatus::Same);
}
#[test]
fn save_as_follows_new_file() {
    let t = Tmp::new("as");
    let p = t.copy("small.pdf");
    let w = DocWorker::spawn(p.clone(), None).unwrap();
    let new = t.0.join("new.pdf");
    w.save(SaveTarget::As(new.clone())).unwrap();
    replace(&p, "report.pdf");
    assert_eq!(w.file_status().unwrap(), FileStatus::Same);
    replace(&new, "report.pdf");
    assert_eq!(w.file_status().unwrap(), FileStatus::Changed);
}
#[test]
fn check_during_save_waits_for_save() {
    let t = Tmp::new("during");
    let w = Arc::new(DocWorker::spawn(t.copy("report.pdf"), None).unwrap());
    w.apply(w.pages().unwrap()[..50].to_vec()).unwrap();
    std::thread::scope(|scope| {
        let saving = scope.spawn(|| w.save(SaveTarget::Overwrite).unwrap());
        for _ in 0..20 { assert_eq!(w.file_status().unwrap(), FileStatus::Same); }
        saving.join().unwrap();
    });
    assert_eq!(w.info().page_count, 50);
}
#[test]
fn reload_reads_new_content_and_clears_history() {
    let t = Tmp::new("reload");
    let p = t.copy("small.pdf");
    let w = DocWorker::spawn(p.clone(), None).unwrap();
    w.add_source(fixture("report.pdf"), None).unwrap();
    let mut pages = w.pages().unwrap();
    pages[0].rotation = 90;
    w.apply(pages).unwrap();
    replace(&p, "report.pdf");
    let info = w.reload().unwrap();
    assert_eq!(info.page_count, 100);
    assert!(!info.can_undo && !info.can_redo);
    assert!(w.pages().unwrap().iter().all(|p| p.source == 0 && p.rotation == 0));
    assert!(w.undo().unwrap().is_none());
    assert_eq!(w.file_status().unwrap(), FileStatus::Same);
    assert!(w.render(99, 0.1, 1).is_ok());
    assert_eq!(w.apply(vec![PageRef { source: 1, page: 0, rotation: 0 }]).unwrap_err(), CoreError::InvalidPages);
    assert_eq!(w.add_source(fixture("report.pdf"), None).unwrap().source, 1);
}
#[test]
fn reload_encrypted_uses_stored_password() {
    let t = Tmp::new("encrypted");
    let p = t.copy("encrypted.pdf");
    let w = DocWorker::spawn(p.clone(), Some("test123".into())).unwrap();
    replace(&p, "encrypted.pdf");
    let info = w.reload().unwrap();
    assert!(info.page_count > 0);
    assert!(w.render(0, 0.1, 1).is_ok());
}

#[test]
fn failed_reload_keeps_the_previous_history() {
    let t = Tmp::new("failed");
    let p = t.copy("small.pdf");
    let w = DocWorker::spawn(p.clone(), None).unwrap();
    let mut pages = w.pages().unwrap();
    pages[0].rotation = 90;
    w.apply(pages.clone()).unwrap();
    std::fs::write(&p, b"not a PDF").unwrap();
    assert!(w.reload().is_err());
    assert_eq!(w.pages().unwrap(), pages);
    assert!(w.info().can_undo);
    assert_eq!(w.file_status().unwrap(), FileStatus::Changed);
}

#[test]
fn save_as_back_to_changed_previous_source_is_refused() {
    let t = Tmp::new("back-changed");
    let a = t.copy("report.pdf");
    let w = DocWorker::spawn(a.clone(), None).unwrap();
    w.apply(w.pages().unwrap()[..2].to_vec()).unwrap();
    w.save(SaveTarget::As(t.0.join("new.pdf"))).unwrap();
    replace(&a, "small.pdf");
    let before = std::fs::read(&a).unwrap();
    assert_eq!(w.save(SaveTarget::As(a.clone())).unwrap_err(), CoreError::SourceChanged);
    assert_eq!(std::fs::read(a).unwrap(), before);
    assert!(w.info().can_undo);
}
