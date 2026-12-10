use mupdf::pdf::PdfDocument;
use mupdf::{Document, TextPageFlags};
use pdf_core::{CoreError, DocWorker, MergeEntry, OutlinePolicy, PageRef, WriteRequest};
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}
fn r(source: u32, page: u32, rotation: u16) -> PageRef {
    PageRef { source, page, rotation }
}

/// Test klasörü; düşünce (başarısız testte de) salt okunur öznitelikleri kaldırıp siler.
struct Tmp(PathBuf);
impl Tmp {
    fn new(test: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("app-1c1-{test}"));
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
    fn leftovers(&self) -> Vec<String> {
        std::fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".tmp"))
            .collect()
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        if let Ok(rd) = std::fs::read_dir(&self.0) {
            for e in rd.flatten() {
                if let Ok(m) = e.metadata() {
                    let mut p = m.permissions();
                    if p.readonly() {
                        #[allow(clippy::permissions_set_readonly_false)]
                        p.set_readonly(false);
                        let _ = std::fs::set_permissions(e.path(), p);
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn req(pages: Vec<PageRef>, target: &Path) -> WriteRequest {
    WriteRequest { merge: false, options: Default::default(), pages, target: target.to_path_buf(), keep_encryption: true, outline: OutlinePolicy::Remap, allow_replace: true, marks: None, fields: None, flatten: false, redactions: None, clean_metadata: false, page_info: None }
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
fn rotation(p: &Path, i: i32) -> i32 {
    PdfDocument::open(p.to_str().unwrap()).unwrap().load_pdf_page(i).unwrap().rotation().unwrap()
}
fn outline_flat(d: &Document) -> Vec<(String, Option<u32>)> {
    d.outlines().unwrap().iter().map(|o| (o.title.clone(), o.dest.map(|x| x.loc.page_number))).collect()
}

#[test]
fn writes_order_rotation_and_content() {
    let t = Tmp::new("order");
    let out = t.path("out.pdf");
    let w = DocWorker::spawn(fixture("report.pdf"), None).unwrap();
    w.write(req(vec![r(0, 3, 0), r(0, 0, 0), r(0, 1, 90)], &out)).unwrap();
    let d = open(&out, None);
    assert_eq!(d.page_count().unwrap(), 3);
    assert!(text(&d, 0).starts_with("Sayfa 4\n"));
    assert!(text(&d, 1).starts_with("Sayfa 1\n"));
    assert!(text(&d, 2).contains("Sayfa 2"));
    drop(d);
    assert_eq!(rotation(&out, 2), 90);
    assert_eq!(rotation(&out, 0), 0);
    assert!(t.leftovers().is_empty());
}

/// Bayt dizisinde "Sayfa <n>" etiketi (arkasında rakam yoksa) var mı; düz metin ya da onaltılık dize (`<53617966...>`) olarak.
fn has_label(bytes: &[u8], n: u32) -> bool {
    let plain = format!("Sayfa {n}").into_bytes();
    let hex: Vec<u8> = plain.iter().flat_map(|b| format!("{b:02x}").into_bytes()).collect();
    let digit_next = |w: &[u8]| w.len() == 2 && (w[0] == b'3') && w[1].is_ascii_digit();
    bytes.windows(plain.len() + 1).any(|w| w.starts_with(&plain) && !w[plain.len()].is_ascii_digit())
        || bytes.windows(hex.len() + 2).any(|w| w.starts_with(&hex) && !digit_next(&w[hex.len()..]))
}
/// Her nesne akışı MuPDF ile çözülüp birleştirilir.
fn all_streams(p: &Path) -> Vec<u8> {
    let mut d = PdfDocument::open(p.to_str().unwrap()).unwrap();
    if d.needs_password().unwrap() {
        d.authenticate("test123").unwrap();
    }
    let mut out = Vec::new();
    for x in 1..d.xref_len().unwrap() as i32 {
        if let Ok(s) = d.xref_stream(x) {
            out.extend(s);
            out.push(b'\n');
        }
    }
    out
}

#[test]
fn deleted_page_text_absent_from_raw_bytes() {
    let t = Tmp::new("deleted");
    let out = t.path("out.pdf");
    let w = DocWorker::spawn(fixture("report.pdf"), None).unwrap();
    // Kontrol: kaynakta etiket bulunuyor (aramanın işe yaradığını kanıtlar).
    assert!(has_label(&all_streams(&fixture("report.pdf")), 2));
    let pages: Vec<PageRef> = (0..100).filter(|&p| p != 1).map(|p| r(0, p, 0)).collect();
    w.write(req(pages, &out)).unwrap();
    assert!(!has_label(&all_streams(&out), 2), "decoded streams still contain the deleted page");
    assert!(!has_label(&std::fs::read(&out).unwrap(), 2), "raw bytes still contain the deleted page");
    assert!(has_label(&all_streams(&out), 3));
}

#[test]
fn outline_and_links_follow_new_order() {
    let t = Tmp::new("outline");
    let out = t.path("out.pdf");
    let w = DocWorker::spawn(fixture("outline.pdf"), None).unwrap();
    let pages = [5, 0, 1, 3, 4].iter().map(|&p| r(0, p, 0)).collect();
    w.write(req(pages, &out)).unwrap();
    let d = open(&out, None);
    // Özgün: s.2->1, s.4->3, s.6->5; s.3 silindi. Yeni sıra [s6,s1,s2,s4,s5].
    assert_eq!(
        outline_flat(&d),
        vec![("Bölüm 2".to_string(), Some(2)), ("Bölüm 4".to_string(), Some(3)), ("Bölüm 6".to_string(), Some(0))]
    );
    // Özgün s.1'deki bağlantı özgün s.5'e gider; s.1 artık 2. sırada (indeks 1), s.5 5. sırada (indeks 4).
    let links: Vec<_> = d.load_page(1).unwrap().links().unwrap().map(|l| l.dest.map(|x| x.loc.page_number)).collect();
    assert_eq!(links, vec![Some(4)]);
}

#[test]
fn link_to_deleted_page_is_removed() {
    let t = Tmp::new("deadlink");
    let out = t.path("out.pdf");
    let w = DocWorker::spawn(fixture("outline.pdf"), None).unwrap();
    // Özgün s.5 (bağlantı hedefi) silinir.
    let pages = [0, 1, 2, 3, 5].iter().map(|&p| r(0, p, 0)).collect();
    w.write(req(pages, &out)).unwrap();
    let d = open(&out, None);
    assert_eq!(d.load_page(0).unwrap().links().unwrap().count(), 0);
    assert!(!has_label(&all_streams(&out), 5));
}

#[test]
fn merge_per_source_headings() {
    let t = Tmp::new("merge");
    let out = t.path("out.pdf");
    let w = DocWorker::spawn(fixture("outline.pdf"), None).unwrap();
    w.add_source(fixture("small.pdf"), None).unwrap();
    let mut pages: Vec<PageRef> = (0..6).map(|p| r(0, p, 0)).collect();
    pages.extend([r(1, 0, 0), r(1, 1, 0)]);
    let mut rq = req(pages, &out);
    rq.outline = OutlinePolicy::PerEntry(vec![MergeEntry { name: "outline".into(), source: 0, start: 0 }, MergeEntry { name: "small".into(), source: 1, start: 6 }]);
    w.write(rq).unwrap();
    let d = open(&out, None);
    assert_eq!(d.page_count().unwrap(), 8);
    let top = d.outlines().unwrap();
    assert_eq!(top.iter().map(|o| o.title.as_str()).collect::<Vec<_>>(), vec!["outline", "small"]);
    assert_eq!(top[0].down.len(), 3);
    assert_eq!(top[0].down[0].dest.map(|x| x.loc.page_number), Some(1));
    assert!(text(&d, 6).contains("Sayin Ahmet"));
}

#[test]
fn encrypted_keep_with_grafted_pages() {
    let t = Tmp::new("enckeep");
    let out = t.path("out.pdf");
    let w = DocWorker::spawn(fixture("encrypted_outline.pdf"), Some("test123".into())).unwrap();
    w.add_source(fixture("small.pdf"), None).unwrap();
    let mut pages: Vec<PageRef> = (0..6).map(|p| r(0, p, 0)).collect();
    pages.push(r(1, 0, 0));
    w.write(req(pages, &out)).unwrap();
    let mut d = Document::open(out.to_str().unwrap()).unwrap();
    assert!(d.needs_password().unwrap());
    assert!(!d.authenticate("").unwrap());
    assert!(d.authenticate("test123").unwrap());
    assert_eq!(d.page_count().unwrap(), 7);
    assert!(text(&d, 6).contains("Sayin Ahmet"));
    assert!(text(&d, 2).contains("Sayfa 3"));
    drop(d);
    let mut orig = PdfDocument::open(fixture("encrypted_outline.pdf").to_str().unwrap()).unwrap();
    orig.authenticate("test123").unwrap();
    let mut new = PdfDocument::open(out.to_str().unwrap()).unwrap();
    new.authenticate("test123").unwrap();
    assert_eq!(new.permissions().bits(), orig.permissions().bits());
}

#[test]
fn no_encryption_when_not_kept() {
    let t = Tmp::new("encdrop");
    let out = t.path("out.pdf");
    let w = DocWorker::spawn(fixture("encrypted_outline.pdf"), Some("test123".into())).unwrap();
    w.add_source(fixture("small.pdf"), None).unwrap();
    let mut pages: Vec<PageRef> = (0..6).map(|p| r(0, p, 0)).collect();
    pages.push(r(1, 0, 0));
    let mut rq = req(pages, &out);
    rq.keep_encryption = false;
    w.write(rq).unwrap();
    let d = Document::open(out.to_str().unwrap()).unwrap();
    assert!(!d.needs_password().unwrap());
    assert_eq!(d.page_count().unwrap(), 7);
}

#[test]
fn read_only_target_reported() {
    let t = Tmp::new("readonly");
    let target = t.copy("small.pdf", "hedef.pdf");
    let before = std::fs::read(&target).unwrap();
    let mut perm = std::fs::metadata(&target).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&target, perm).unwrap();
    let w = DocWorker::spawn(fixture("report.pdf"), None).unwrap();
    assert_eq!(w.write(req(vec![r(0, 0, 0)], &target)).unwrap_err(), CoreError::ReadOnly);
    assert_eq!(std::fs::read(&target).unwrap(), before);
    assert!(t.leftovers().is_empty());
}

#[cfg(windows)]
#[test]
fn locked_target_is_reported() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = Tmp::new("locked");
    let target = t.copy("small.pdf", "hedef.pdf");
    let before = std::fs::read(&target).unwrap();
    let hold = std::fs::OpenOptions::new().read(true).share_mode(0).open(&target).unwrap();
    let w = DocWorker::spawn(fixture("report.pdf"), None).unwrap();
    assert_eq!(w.write(req(vec![r(0, 0, 0)], &target)).unwrap_err(), CoreError::Locked);
    drop(hold);
    assert_eq!(std::fs::read(&target).unwrap(), before);
    assert!(t.leftovers().is_empty());
}

#[test]
fn source_changed_refuses() {
    let t = Tmp::new("changed");
    let src = t.copy("small.pdf", "kaynak.pdf");
    let target = t.copy("outline.pdf", "hedef.pdf");
    let before = std::fs::read(&target).unwrap();
    let w = DocWorker::spawn(src.clone(), None).unwrap();
    std::fs::copy(fixture("outline.pdf"), &src).unwrap();
    assert_eq!(w.write(req(vec![r(0, 0, 0)], &target)).unwrap_err(), CoreError::SourceChanged);
    assert_eq!(std::fs::read(&target).unwrap(), before);
    assert!(t.leftovers().is_empty());
}

#[test]
fn target_exists_without_replace() {
    let t = Tmp::new("exists");
    let target = t.copy("small.pdf", "hedef.pdf");
    let before = std::fs::read(&target).unwrap();
    let w = DocWorker::spawn(fixture("report.pdf"), None).unwrap();
    let mut rq = req(vec![r(0, 0, 0)], &target);
    rq.allow_replace = false;
    assert_eq!(w.write(rq).unwrap_err(), CoreError::TargetExists);
    assert_eq!(std::fs::read(&target).unwrap(), before);
}

#[test]
fn invalid_pages_rejected() {
    let t = Tmp::new("invalid");
    let w = DocWorker::spawn(fixture("small.pdf"), None).unwrap();
    assert_eq!(w.write(req(vec![], &t.path("a.pdf"))).unwrap_err(), CoreError::InvalidPages);
    assert_eq!(w.write(req(vec![r(0, 9, 0)], &t.path("a.pdf"))).unwrap_err(), CoreError::InvalidPages);
    assert_eq!(w.write(req(vec![r(3, 0, 0)], &t.path("a.pdf"))).unwrap_err(), CoreError::InvalidPages);
    assert_eq!(w.write(req(vec![r(0, 0, 45)], &t.path("a.pdf"))).unwrap_err(), CoreError::InvalidPages);
    assert!(!t.path("a.pdf").exists());
}

/// Hedef kaynak 0'ın dosyasıysa: bırak, değiştir, yeniden aç; çalışma alanı yeni dosyayı gösterir.
#[test]
fn overwriting_source_zero_reopens_it() {
    let t = Tmp::new("selfwrite");
    let target = t.copy("outline.pdf", "belge.pdf");
    let w = DocWorker::spawn(target.clone(), None).unwrap();
    w.write(req(vec![r(0, 5, 0), r(0, 0, 90)], &target)).unwrap();
    assert!(t.leftovers().is_empty());
    assert_eq!(open(&target, None).page_count().unwrap(), 2);
    assert_eq!(w.info().page_count, 2);
    assert_eq!(w.pages().unwrap(), vec![r(0, 0, 0), r(0, 1, 0)]);
    assert!(w.render(0, 1.0, 1).is_ok());
    // İkinci yazım yeni dosyayı kaynak olarak kullanabilir.
    w.write(req(vec![r(0, 1, 0)], &target)).unwrap();
    assert_eq!(open(&target, None).page_count().unwrap(), 1);
}

/// `/Type /Page` nesnelerinin sayısı (xref taraması).
fn page_objects(p: &Path) -> usize {
    let d = PdfDocument::open(p.to_str().unwrap()).unwrap();
    (1..d.xref_len().unwrap() as i32)
        .filter(|&x| {
            d.xref_object(x)
                .ok()
                .flatten()
                .and_then(|o| o.get_dict("Type").ok().flatten())
                .is_some_and(|t| t.as_name().is_ok_and(|n| n == b"Page"))
        })
        .count()
}

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

/// Silinen sayfa etiket ağacı, adlandırılmış hedef, OpenAction, form alanı ve /IRT ile başvurulsa da dosyada kalmaz.
#[test]
fn tagged_deleted_page_leaves_no_trace() {
    let t = Tmp::new("tagged");
    let out = t.path("out.pdf");
    let w = DocWorker::spawn(fixture("tagged.pdf"), None).unwrap();
    // Kontrol: kaynakta gizli içerik ve başvurular gerçekten var.
    let src = std::fs::read(fixture("tagged.pdf")).unwrap();
    for n in ["Gizli sayfa", "StructTreeRoot", "OpenAction", "gizlialan", "/IRT"] {
        assert!(contains(&src, n), "fixture lacks {n}");
    }
    let report = w.write(req(vec![r(0, 0, 0), r(0, 2, 0)], &out)).unwrap();
    assert!(report.warnings.contains(&pdf_core::WriteWarning::TagsRemoved));
    let raw = std::fs::read(&out).unwrap();
    let streams = all_streams(&out);
    for n in ["Gizli", "gizli", "GizliDeger", "StructTreeRoot", "OpenAction", "/IRT"] {
        assert!(!contains(&raw, n), "raw still contains {n}");
        assert!(!contains(&streams, n), "streams still contain {n}");
    }
    assert!(contains(&raw, "eskiacik") && contains(&raw, "(acik)"), "kept destinations must stay");
    assert_eq!(page_objects(&out), 2);
    let d = open(&out, None);
    assert_eq!(d.page_count().unwrap(), 2);
    assert!(text(&d, 1).contains("Acik sayfa 3"));
    drop(d);
    // Kalan sayfadaki metin ek açıklaması durur (yalnız /IRT düşer).
    let pd = PdfDocument::open(out.to_str().unwrap()).unwrap();
    assert_eq!(pd.load_pdf_page(0).unwrap().annotations().count(), 1);
}

/// Başka kaynaktan gelen sayfa vurgu/metin ek açıklamalarını korur; açılır pencere ve iç bağlantı atlanır,
/// kaynak sayfa ağacı sürüklenmez (doğrulamadaki sayfa nesnesi sayımı bunu yakalar).
#[test]
fn annotations_survive_graft_from_other_source() {
    let t = Tmp::new("annots");
    let out = t.path("out.pdf");
    let w = DocWorker::spawn(fixture("report.pdf"), None).unwrap();
    w.add_source(fixture("annots.pdf"), None).unwrap();
    let report = w.write(req(vec![r(0, 0, 0), r(1, 0, 0)], &out)).unwrap();
    assert!(report.warnings.is_empty());
    let pd = PdfDocument::open(out.to_str().unwrap()).unwrap();
    assert_eq!(pd.load_pdf_page(1).unwrap().annotations().count(), 2);
    assert_eq!(pd.load_pdf_page(0).unwrap().annotations().count(), 0);
    let raw = std::fs::read(&out).unwrap();
    assert!(contains(&raw, "vurgu notu") && contains(&raw, "metin notu"));
    assert!(!contains(&raw, "/Popup"));
    assert_eq!(page_objects(&out), 2);
}

#[test]
fn widget_page_from_other_source_warns() {
    let t = Tmp::new("widgetwarn");
    let out = t.path("out.pdf");
    let w = DocWorker::spawn(fixture("report.pdf"), None).unwrap();
    w.add_source(fixture("small.pdf"), None).unwrap();
    let report = w.write(req(vec![r(0, 0, 0), r(1, 0, 0)], &out)).unwrap();
    assert_eq!(report.warnings, vec![pdf_core::WriteWarning::FormFieldsDropped]);
    let pd = PdfDocument::open(out.to_str().unwrap()).unwrap();
    assert_eq!(pd.load_pdf_page(1).unwrap().widgets().count(), 0);
}

/// Özgün dosyada sayfa ağacı dışında başvurulan bir sayfa nesnesi varsa düz yeniden sıralama yazımı reddedilmez.
#[test]
fn orphan_page_object_in_source_does_not_block_reorder() {
    let t = Tmp::new("orphan");
    let out = t.path("out.pdf");
    let w = DocWorker::spawn(fixture("orphan.pdf"), None).unwrap();
    // Kontrol: fixture gerçekten ağaç dışı bir sayfa nesnesi taşıyor (3 nesne, 2 sayfa).
    assert_eq!(page_objects(&fixture("orphan.pdf")), 3);
    w.write(req(vec![r(0, 1, 0), r(0, 0, 90)], &out)).unwrap();
    let d = open(&out, None);
    assert_eq!(d.page_count().unwrap(), 2);
    assert!(text(&d, 0).contains("Ikinci"));
}

/// Temizlenmeyen bir başvuru (kalan sayfanın /AA eylemi) silinen sayfayı dosyada tutarsa yedek denetim yazımı reddeder.
#[test]
fn unscrubbed_referrer_to_deleted_page_fails_verify() {
    let t = Tmp::new("leak");
    let target = t.copy("small.pdf", "hedef.pdf");
    let before = std::fs::read(&target).unwrap();
    let w = DocWorker::spawn(fixture("leak.pdf"), None).unwrap();
    assert_eq!(w.write(req(vec![r(0, 0, 0), r(0, 2, 0)], &target)).unwrap_err(), CoreError::VerifyFailed);
    assert_eq!(std::fs::read(&target).unwrap(), before);
    assert!(t.leftovers().is_empty());
    // Silme olmadan aynı belge sorunsuz yazılır.
    let out = t.path("tam.pdf");
    w.write(req(vec![r(0, 2, 0), r(0, 1, 0), r(0, 0, 0)], &out)).unwrap();
}

/// Ulaşılamaz (artımlı güncelleme artığı) bir sayfa nesnesi yedek denetimin payını şişirmez: sızıntı yine yakalanır.
#[test]
fn unreachable_stale_page_does_not_inflate_backstop() {
    let t = Tmp::new("stale");
    let target = t.copy("small.pdf", "hedef.pdf");
    let before = std::fs::read(&target).unwrap();
    // Kontrol: dosyada 4 sayfa nesnesi var, ağaçta 3.
    assert_eq!(page_objects(&fixture("stale.pdf")), 4);
    let w = DocWorker::spawn(fixture("stale.pdf"), None).unwrap();
    assert_eq!(w.write(req(vec![r(0, 0, 0), r(0, 2, 0)], &target)).unwrap_err(), CoreError::VerifyFailed);
    assert_eq!(std::fs::read(&target).unwrap(), before);
    assert!(t.leftovers().is_empty());
    // Silme yoksa denetim çalışmaz; düz yeniden sıralama başarılı.
    let out = t.path("tam.pdf");
    w.write(req(vec![r(0, 2, 0), r(0, 0, 0), r(0, 1, 0)], &out)).unwrap();
}

/// Ulaşılabilir ağaç dışı sayfa varken silme de başarılı olur (taban ulaşılabilir yetimi sayar).
#[test]
fn deletion_with_reachable_orphan_succeeds() {
    let t = Tmp::new("orphandel");
    let out = t.path("out.pdf");
    let w = DocWorker::spawn(fixture("orphan.pdf"), None).unwrap();
    w.write(req(vec![r(0, 0, 0)], &out)).unwrap();
    assert_eq!(open(&out, None).page_count().unwrap(), 1);
}

/// Aynı doğrudan (dolaylı olmayan) yazı tipi sözlüğünü taşıyan belgeler farklı iş parçacıklarında aynı anda yazılır ve
/// okunur. MuPDF'in paylaşılan önbelleği anahtarları karşılaştırırken başka iş parçacığının belgesine dokunuyordu (çökme).
#[test]
fn concurrent_writes_and_reads_with_shared_font_dicts() {
    let t = Tmp::new("concurrent");
    let dir = t.0.clone();
    let writers = (0..3).map(|k| {
        let dir = dir.clone();
        std::thread::spawn(move || {
            let w = DocWorker::spawn(fixture(if k == 0 { "orphan.pdf" } else { "tagged.pdf" }), None).unwrap();
            for i in 0..15 {
                let out = dir.join(format!("w{k}-{i}.pdf"));
                w.write(req(vec![r(0, 1, 90), r(0, 0, 0)], &out)).unwrap();
                w.write(req(vec![r(0, 0, 0)], &out)).unwrap();
            }
        })
    });
    let readers = ["annots.pdf", "leak.pdf"].map(|f| {
        std::thread::spawn(move || {
            for _ in 0..60 {
                let d = open(&fixture(f), None);
                for i in 0..d.page_count().unwrap() {
                    text(&d, i);
                }
            }
        })
    });
    for h in writers.collect::<Vec<_>>().into_iter().chain(readers) {
        h.join().unwrap();
    }
}

