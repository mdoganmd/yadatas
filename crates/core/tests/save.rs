use mupdf::{Document, TextPageFlags};
use pdf_core::{CoreError, DocWorker, PageRef, RenderedPage, SaveTarget};
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}
fn same(a: &RenderedPage, b: &RenderedPage) -> bool {
    (a.width, a.height) == (b.width, b.height) && a.rgba == b.rgba
}

struct Tmp(PathBuf);
impl Tmp {
    fn new(test: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("app-1c1-save-{test}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn copy(&self, fixture_name: &str, name: &str) -> PathBuf {
        let p = self.path(name);
        std::fs::copy(fixture(fixture_name), &p).unwrap();
        p
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open(p: &Path, pw: Option<&str>) -> Document {
    let mut d = Document::open(p.to_str().unwrap()).unwrap();
    if d.needs_password().unwrap() {
        assert!(d.authenticate(pw.expect("password needed")).unwrap());
    }
    d
}
fn text(d: &Document, i: i32) -> String {
    d.load_page(i).unwrap().to_text_page(TextPageFlags::empty()).unwrap().to_text().unwrap()
}
fn without_page(w: &DocWorker, skip: u32) -> Vec<PageRef> {
    w.pages().unwrap().into_iter().filter(|p| p.page != skip).collect()
}

#[test]
fn overwrite_open_file_then_render() {
    let t = Tmp::new("overwrite");
    let f = t.copy("report.pdf", "belge.pdf");
    let w = DocWorker::spawn(f.clone(), None).unwrap();
    let old1 = w.render(1, 1.0, 1).unwrap();
    w.apply(without_page(&w, 1)).unwrap();
    let want: Vec<_> = (0..3).map(|i| w.render(i, 1.0, 1).unwrap()).collect();
    let out = w.save(SaveTarget::Overwrite).unwrap();
    assert!(!out.history_cleared);
    assert_eq!(out.info.page_count, 99);
    assert_eq!(open(&f, None).page_count().unwrap(), 99);
    for (i, x) in want.iter().enumerate() {
        assert!(same(&w.render(i as u32, 1.0, 1).unwrap(), x));
    }
    let info = w.undo().unwrap().unwrap();
    assert_eq!(info.page_count, 100);
    assert!(same(&w.render(1, 1.0, 1).unwrap(), &old1));
    assert_eq!(w.path(), f);
}

#[test]
fn overwrite_over_limit_clears_history() {
    let t = Tmp::new("limit");
    let f = t.copy("report.pdf", "belge.pdf");
    let w = DocWorker::spawn(f, None).unwrap();
    w.set_backup_limit_for_tests(1024);
    w.apply(without_page(&w, 1)).unwrap();
    let out = w.save(SaveTarget::Overwrite).unwrap();
    assert!(out.history_cleared);
    assert!(!w.info().can_undo);
    assert_eq!(w.info().page_count, 99);
    assert!(w.render(0, 1.0, 1).is_ok());
}

#[test]
fn save_as_keeps_history_and_original() {
    let t = Tmp::new("saveas");
    let f = t.copy("report.pdf", "belge.pdf");
    let before = std::fs::read(&f).unwrap();
    let w = DocWorker::spawn(f.clone(), None).unwrap();
    w.apply(without_page(&w, 1)).unwrap();
    let n = t.path("yeni.pdf");
    let out = w.save(SaveTarget::As(n.clone())).unwrap();
    assert!(!out.history_cleared);
    assert_eq!(std::fs::read(&f).unwrap(), before);
    assert_eq!(open(&n, None).page_count().unwrap(), 99);
    assert_eq!(w.path(), n);
    assert_eq!(w.undo().unwrap().unwrap().page_count, 100);
    assert!(w.render(1, 1.0, 1).is_ok());
}

#[test]
fn encrypted_overwrite_reopens_without_prompt() {
    let t = Tmp::new("enc");
    let f = t.copy("encrypted_outline.pdf", "belge.pdf");
    let w = DocWorker::spawn(f.clone(), Some("test123".into())).unwrap();
    let first = w.pages().unwrap()[0];
    w.apply(vec![first]).unwrap();
    let out = w.save(SaveTarget::Overwrite).unwrap();
    assert_eq!(out.info.page_count, 1);
    assert!(w.render(0, 1.0, 1).is_ok());
    assert_eq!(open(&f, Some("test123")).page_count().unwrap(), 1);
    assert!(Document::open(f.to_str().unwrap()).unwrap().needs_password().unwrap());
    // Yedekten açılan eski kaynak da parolasız çizilir.
    assert_eq!(w.undo().unwrap().unwrap().page_count, 6);
    assert!(w.render(5, 1.0, 1).is_ok());
}

#[test]
fn extract_writes_unique_unencrypted() {
    let t = Tmp::new("extract");
    let f = t.copy("encrypted_outline.pdf", "belge.pdf");
    let w = DocWorker::spawn(f, Some("test123".into())).unwrap();
    let pages = w.pages().unwrap()[1..3].to_vec();
    let (p1, _) = w.extract(pages.clone(), t.0.clone(), "belge".into()).unwrap();
    let (p2, _) = w.extract(pages, t.0.clone(), "belge".into()).unwrap();
    assert_eq!(p1.file_name().unwrap(), "belge_2-3.pdf");
    assert_eq!(p2.file_name().unwrap(), "belge_2-3 (2).pdf");
    let d = Document::open(p2.to_str().unwrap()).unwrap();
    assert!(!d.needs_password().unwrap());
    assert_eq!(d.page_count().unwrap(), 2);
}

#[test]
fn split_reports_progress_on_failure() {
    let t = Tmp::new("split");
    let f = t.copy("outline.pdf", "belge.pdf");
    let w = DocWorker::spawn(f, None).unwrap();
    w.set_split_failure_for_tests(Some(1));
    let rep = w.split(vec![vec![0], vec![1], vec![2]], t.0.clone(), "b".into());
    assert_eq!(rep.written.len(), 1);
    assert_eq!(rep.failed, Some((1, CoreError::Locked)));
    assert!(t.path("b_1.pdf").exists());
    let none = std::fs::read_dir(&t.0).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp")).count();
    assert_eq!(none, 0);
}

#[test]
fn merge_orders_sources() {
    let t = Tmp::new("merge");
    let a = t.copy("outline.pdf", "a.pdf");
    let b = t.copy("small.pdf", "b.pdf");
    let c = t.copy("annots.pdf", "c.pdf");
    let w = DocWorker::spawn(a.clone(), None).unwrap();
    let s1 = w.add_source(b.clone(), None).unwrap();
    let s2 = w.add_source(c.clone(), None).unwrap();
    let out = t.path("birlesik.pdf");
    w.merge(vec![s2.source, 0, s1.source], out.clone()).unwrap();
    let (da, db, dc, dm) = (open(&a, None), open(&b, None), open(&c, None), open(&out, None));
    let (na, nb, nc) = (da.page_count().unwrap(), db.page_count().unwrap(), dc.page_count().unwrap());
    assert_eq!(dm.page_count().unwrap(), na + nb + nc);
    assert_eq!(text(&dm, 0), text(&dc, 0));
    assert_eq!(text(&dm, nc), text(&da, 0));
    assert_eq!(text(&dm, nc + na), text(&db, 0));
    assert_eq!(w.merge(vec![0], out).unwrap_err(), CoreError::TargetExists);
}

#[test]
fn merge_duplicate_card_gets_its_own_bookmark() {
    let t = Tmp::new("mergedup");
    let a = t.copy("outline.pdf", "bir.pdf");
    let b = t.copy("small.pdf", "iki.pdf");
    let w = DocWorker::spawn(a.clone(), None).unwrap();
    let s1 = w.add_source(b.clone(), None).unwrap();
    let out = t.path("birlesik.pdf");
    w.merge(vec![0, s1.source, 0], out.clone()).unwrap();
    let (na, nb) = (open(&a, None).page_count().unwrap() as u32, open(&b, None).page_count().unwrap() as u32);
    let top = open(&out, None).outlines().unwrap();
    assert_eq!(top.iter().map(|o| o.title.as_str()).collect::<Vec<_>>(), vec!["bir", "iki", "bir"]);
    let pages: Vec<u32> = top.iter().map(|o| o.dest.unwrap().loc.page_number).collect();
    assert_eq!(pages, vec![0, na, na + nb]);
    assert_eq!(top[2].down.len(), top[0].down.len());
    assert_eq!(top[2].down[0].dest.map(|x| x.loc.page_number), top[0].down[0].dest.map(|x| x.loc.page_number + na + nb));
}

#[test]
fn repeated_overwrites_keep_backup_within_limit() {
    let t = Tmp::new("backuplimit");
    let f = t.copy("report.pdf", "belge.pdf");
    let size = std::fs::metadata(&f).unwrap().len();
    let limit = size * 3 / 2;
    let w = DocWorker::spawn(f, None).unwrap();
    w.set_backup_limit_for_tests(limit);
    let mut cleared = false;
    for _ in 0..3 {
        let last = w.pages().unwrap().len() as u32 - 1;
        w.apply(without_page(&w, last)).unwrap();
        cleared |= w.save(SaveTarget::Overwrite).unwrap().history_cleared;
        assert!(w.backup_bytes_for_tests() <= limit);
    }
    assert!(cleared);
    assert!(w.render(0, 1.0, 1).is_ok());
}

#[test]
fn memory_source_released_once_trimmed_from_history() {
    let t = Tmp::new("release");
    let f = t.copy("report.pdf", "belge.pdf");
    let w = DocWorker::spawn(f, None).unwrap();
    w.apply(without_page(&w, 1)).unwrap();
    w.save(SaveTarget::Overwrite).unwrap();
    assert!(w.backup_bytes_for_tests() > 0);
    // 101 adım: özgün listeyi tutan en eski geri alma adımı sınırdan düşer.
    for i in 0..101u16 {
        let mut pages = w.pages().unwrap();
        pages[0].rotation = if i % 2 == 0 { 90 } else { 0 };
        w.apply(pages).unwrap();
    }
    assert_eq!(w.backup_bytes_for_tests(), 0);
    assert!(w.render(0, 1.0, 1).is_ok());
}

#[test]
fn save_from_memory_source_after_undo() {
    let t = Tmp::new("frommem");
    let f = t.copy("report.pdf", "belge.pdf");
    let w = DocWorker::spawn(f.clone(), None).unwrap();
    let old1 = w.render(1, 1.0, 1).unwrap();
    w.apply(without_page(&w, 1)).unwrap();
    w.save(SaveTarget::Overwrite).unwrap();
    assert_eq!(w.undo().unwrap().unwrap().page_count, 100);
    // Liste bellekteki eski kaynağa dönüyor: Farklı kaydet ondan yazar.
    let n = t.path("yeni.pdf");
    assert_eq!(w.save(SaveTarget::As(n.clone())).unwrap().info.page_count, 100);
    let (dn, df) = (open(&n, None), open(&f, None));
    assert_eq!(dn.page_count().unwrap(), 100);
    assert_eq!(text(&dn, 1), text(&open(&fixture("report.pdf"), None), 1));
    assert_eq!(df.page_count().unwrap(), 99);
    drop((dn, df));
    assert!(same(&w.render(1, 1.0, 1).unwrap(), &old1));
    // Aynı akış üzerine yazarak: geçerli dosya `yeni.pdf`, liste yine eski kaynaktan.
    w.apply(without_page(&w, 3)).unwrap();
    assert_eq!(w.save(SaveTarget::Overwrite).unwrap().info.page_count, 99);
    assert_eq!(open(&n, None).page_count().unwrap(), 99);
    assert!(w.render(3, 1.0, 1).is_ok());
}

#[test]
fn encryption_removed_warning_only_for_unencrypted_output_of_encrypted_source() {
    use pdf_core::WriteWarning::EncryptionRemoved;
    let t = Tmp::new("encwarn");
    let f = t.copy("encrypted_outline.pdf", "belge.pdf");
    let w = DocWorker::spawn(f, Some("test123".into())).unwrap();
    let pages = w.pages().unwrap()[1..3].to_vec();
    assert!(w.extract(pages, t.0.clone(), "belge".into()).unwrap().1.contains(&EncryptionRemoved));
    let rep = w.split(vec![vec![0], vec![1]], t.0.clone(), "belge".into());
    assert!(rep.failed.is_none() && rep.warnings.contains(&EncryptionRemoved));
    w.add_source(fixture("small.pdf"), None).unwrap();
    assert!(w.merge(vec![0, 1], t.path("m.pdf")).unwrap().contains(&EncryptionRemoved));
    // Kaydet şifreyi korur: uyarı yok.
    let first = w.pages().unwrap()[0];
    w.apply(vec![first]).unwrap();
    assert!(!w.save(SaveTarget::Overwrite).unwrap().warnings.contains(&EncryptionRemoved));
    // Şifresiz kaynaklarda uyarı yok.
    let p = DocWorker::spawn(t.copy("report.pdf", "r.pdf"), None).unwrap();
    p.add_source(fixture("small.pdf"), None).unwrap();
    assert!(!p.merge(vec![0, 1], t.path("m2.pdf")).unwrap().contains(&EncryptionRemoved));
    let pages = p.pages().unwrap()[..1].to_vec();
    assert!(!p.extract(pages, t.0.clone(), "r".into()).unwrap().1.contains(&EncryptionRemoved));
}

#[test]
fn save_never_warns_even_when_an_added_source_is_encrypted() {
    use pdf_core::WriteWarning::EncryptionRemoved;
    let t = Tmp::new("encsave");
    let w = DocWorker::spawn(t.copy("report.pdf", "belge.pdf"), None).unwrap();
    let src = w.add_source(fixture("encrypted_outline.pdf"), Some("test123".into())).unwrap();
    let mut pages = w.pages().unwrap();
    pages.push(PageRef { source: src.source, page: 0, rotation: 0 });
    w.apply(pages).unwrap();
    assert!(!w.save(SaveTarget::Overwrite).unwrap().warnings.contains(&EncryptionRemoved));
}

#[test]
fn adding_the_open_file_again_reuses_the_source_and_save_still_works() {
    let t = Tmp::new("sameadd");
    let f = t.copy("report.pdf", "belge.pdf");
    let w = DocWorker::spawn(f.clone(), None).unwrap();
    let n = w.pages().unwrap().len();
    let src = w.add_source(f, None).unwrap();
    assert_eq!(src.source, 0);
    assert_eq!(src.pages.len(), n);
    let mut pages = w.pages().unwrap();
    pages.push(PageRef { source: 0, page: 0, rotation: 0 });
    w.apply(pages).unwrap();
    assert_eq!(w.save(SaveTarget::Overwrite).unwrap().info.page_count as usize, n + 1);
}

#[test]
fn save_as_back_to_previous_file_succeeds_and_undo_still_works() {
    let t = Tmp::new("back-to-previous");
    let a = t.copy("report.pdf", "a.pdf");
    let w = DocWorker::spawn(a.clone(), None).unwrap();
    let original = w.render(1, 0.2, 1).unwrap();
    w.apply(without_page(&w, 1)).unwrap();
    let b = t.path("b.pdf");
    w.save(SaveTarget::As(b.clone())).unwrap();
    assert!(!w.save(SaveTarget::As(a.clone())).unwrap().history_cleared);
    assert_eq!(w.path(), a);
    assert_eq!(open(&a, None).page_count().unwrap(), 99);
    assert_eq!(open(&b, None).page_count().unwrap(), 99);
    assert_eq!(w.undo().unwrap().unwrap().page_count, 100);
    assert!(same(&w.render(1, 0.2, 1).unwrap(), &original));
}

#[test]
fn save_as_onto_source_used_by_current_list_is_still_refused() {
    let t = Tmp::new("current-source");
    let w = DocWorker::spawn(t.copy("report.pdf", "a.pdf"), None).unwrap();
    let c = t.copy("small.pdf", "c.pdf");
    let src = w.add_source(c.clone(), None).unwrap();
    let mut pages = w.pages().unwrap();
    pages.push(PageRef { source: src.source, page: 0, rotation: 0 });
    w.apply(pages.clone()).unwrap();
    let before = std::fs::read(&c).unwrap();
    assert_eq!(w.save(SaveTarget::As(c.clone())).unwrap_err(), CoreError::Locked);
    assert_eq!(std::fs::read(c).unwrap(), before);
    assert_eq!(w.pages().unwrap(), pages);
}

#[test]
fn save_as_back_over_limit_clears_history() {
    let t = Tmp::new("back-over-limit");
    let a = t.copy("report.pdf", "a.pdf");
    let w = DocWorker::spawn(a.clone(), None).unwrap();
    w.apply(without_page(&w, 1)).unwrap();
    w.save(SaveTarget::As(t.path("b.pdf"))).unwrap();
    w.set_backup_limit_for_tests(1);
    assert!(w.save(SaveTarget::As(a.clone())).unwrap().history_cleared);
    assert!(!w.info().can_undo);
    assert!(w.backup_bytes_for_tests() <= 1);
    assert_eq!(open(&a, None).page_count().unwrap(), 99);
    assert!(w.render(1, 0.2, 1).is_ok());
}
