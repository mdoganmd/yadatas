use crate::produce::{stamp_of, Hooks};
use crate::workspace::Workspace;
use crate::{
    CoreError, DocWorker, DraftOp, FieldValue, FileStatus, Fill, FindQuery, FontName, LineEdit,
    Mark, MarkOp, OriginStamp, OutlinePolicy, PageRef, PointPt, RecoveryOutcome, RectPt, Rgb,
    SaveTarget, WriteRequest, WriteWarning,
};
use mupdf::pdf::document::{Encryption, PdfWriteOptions};
use mupdf::pdf::{PdfAnnotationType, PdfDocument};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("yadatas-recovery-{}-{name}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn open(path: PathBuf, password: Option<&str>) -> Workspace {
    Workspace::open(path, password.map(str::to_owned)).unwrap()
}

fn save(ws: &mut Workspace, target: PathBuf) -> Result<crate::SaveOutcome, CoreError> {
    ws.save(SaveTarget::As(target), u64::MAX, &Hooks::default(), false, Default::default())
}

fn add_note(ws: &mut Workspace, page: u32) {
    ws.apply_mark(
        page,
        MarkOp::Add(Mark::Note {
            at: PointPt { x: 40., y: 200. },
            text: "Not".into(),
            created: String::new(),
        }),
    )
    .unwrap();
}

fn fill_form(ws: &mut Workspace) -> FieldValue {
    let field = ws
        .fields(0)
        .unwrap()
        .fields
        .into_iter()
        .find(|f| f.name == "adsoyad")
        .unwrap();
    let value = FieldValue::Text("Deneme".into());
    ws.set_field(0, field.obj, value.clone()).unwrap();
    value
}

const ORIGINAL: &str = "Bu satir yerinden oynamamali.";
const CORRECTION: &str = "Yeni satir";
const ERASED: &str = "12345678901";

struct RecoveryPair {
    original: PathBuf,
    copy: PathBuf,
    stamp: Option<OriginStamp>,
}

impl RecoveryPair {
    fn new(temp: &Temp) -> Self {
        let original = temp.path("original.pdf");
        let copy = temp.path("copy.pdf");
        std::fs::copy(fixture("report.pdf"), &original).unwrap();
        std::fs::copy(fixture("forms.pdf"), &copy).unwrap();
        let stamp = open(original.clone(), None).origin_stamp();
        Self {
            original,
            copy,
            stamp,
        }
    }

    fn recover(&self) -> DocWorker {
        DocWorker::spawn_recovered(self.copy.clone(), self.original.clone(), None, self.stamp)
            .unwrap()
    }
}

#[test]
fn open_recovered_linked() {
    let temp = Temp::new("linked");
    let pair = RecoveryPair::new(&temp);
    let worker = pair.recover();
    assert_eq!(worker.path(), pair.original);
    assert!(worker.is_recovered());
    assert_eq!(worker.origin_stamp(), pair.stamp);
    assert_eq!(worker.file_status().unwrap(), FileStatus::Same);
    std::fs::remove_file(&pair.copy).unwrap();
    assert!(worker.form_info().unwrap().has_fields);
    assert!(!open(pair.original, None).form_info().has_fields);
}

#[test]
fn open_recovered_overwrite_unchanged() {
    let temp = Temp::new("overwrite");
    let pair = RecoveryPair::new(&temp);
    let worker = pair.recover();
    worker.save(SaveTarget::Overwrite).unwrap();
    assert_eq!(worker.path(), pair.original);
    assert!(!worker.is_recovered());
    assert_eq!(worker.file_status().unwrap(), FileStatus::Same);
    drop(worker);
    assert!(open(pair.original, None).form_info().has_fields);
}

#[test]
fn open_recovered_overwrite_reopen_failed_allows_retry() {
    let temp = Temp::new("overwrite-reopen-failed");
    let pair = RecoveryPair::new(&temp);
    let mut ws =
        Workspace::open_recovered(pair.copy, pair.original.clone(), None, pair.stamp).unwrap();
    let hooks = Hooks {
        fail_reopen: true,
        ..Default::default()
    };
    for _ in 0..2 {
        assert!(matches!(
            ws.save(SaveTarget::Overwrite, u64::MAX, &hooks, false, Default::default()).unwrap(),
            crate::SaveOutcome::PlacedNotReopened(_)
        ));
        let saved = open(pair.original.clone(), None);
        assert!(saved.form_info().has_fields);
        assert!(ws.recovered.is_none());
        assert_eq!(ws.origin_stamp(), saved.origin_stamp());
        assert_eq!(ws.file_status(), FileStatus::Same);
    }
    ws.save(SaveTarget::Overwrite, u64::MAX, &Hooks::default(), false, Default::default())
        .unwrap();
}

#[test]
fn open_recovered_original_changed_refuses_overwrite() {
    let temp = Temp::new("changed");
    let pair = RecoveryPair::new(&temp);
    let worker = pair.recover();
    let mut changed = std::fs::read(&pair.original).unwrap();
    changed[0] = b'!';
    std::fs::write(&pair.original, &changed).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&pair.original)
        .unwrap()
        .set_modified(UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000))
        .unwrap();
    assert_eq!(
        stamp_of(&pair.original).unwrap().0,
        pair.stamp.unwrap().size
    );
    assert_eq!(worker.file_status().unwrap(), FileStatus::Changed);
    assert_eq!(
        worker.save(SaveTarget::Overwrite).unwrap_err(),
        CoreError::SourceChanged
    );
    assert_eq!(std::fs::read(&pair.original).unwrap(), changed);
    assert!(worker.is_recovered());
}

#[test]
fn open_recovered_changed_before_swap() {
    let temp = Temp::new("changed-before-swap");
    let pair = RecoveryPair::new(&temp);
    let mut ws =
        Workspace::open_recovered(pair.copy, pair.original.clone(), None, pair.stamp).unwrap();
    let hooks = Hooks {
        before_swap: Some(|target| std::fs::write(target, b"external replacement").unwrap()),
        ..Default::default()
    };
    assert_eq!(
        ws.save(SaveTarget::Overwrite, u64::MAX, &hooks, false, Default::default())
            .unwrap_err(),
        CoreError::SourceChanged
    );
    assert_eq!(
        std::fs::read(pair.original).unwrap(),
        b"external replacement"
    );
    assert!(ws.form_info().has_fields);
    assert_eq!(ws.file_status(), FileStatus::Changed);
}

fn replacement_request(pages: Vec<PageRef>, target: PathBuf) -> WriteRequest {
    WriteRequest {
        merge: false,
        options: Default::default(),
        pages,
        target,
        keep_encryption: true,
        outline: OutlinePolicy::Remap,
        allow_replace: true,
        marks: None,
        fields: None,
        flatten: false,
        redactions: None,
        clean_metadata: false,
        page_info: None,
    }
}

#[test]
fn open_recovered_write_checks_original_stamp() {
    let temp = Temp::new("write-original");
    let pair = RecoveryPair::new(&temp);
    let worker = pair.recover();
    let subdir = temp.path("subdir");
    std::fs::create_dir(&subdir).unwrap();
    let alias = subdir.join("../original.pdf");
    let request = || replacement_request(worker.pages().unwrap(), alias.clone());
    let original = std::fs::read(&pair.original).unwrap();
    std::fs::write(&pair.original, b"external replacement").unwrap();
    assert_eq!(
        worker.write(request()).unwrap_err(),
        CoreError::SourceChanged
    );
    assert_eq!(
        std::fs::read(&pair.original).unwrap(),
        b"external replacement"
    );
    drop(worker);

    std::fs::write(&pair.original, original).unwrap();
    let pair = RecoveryPair {
        stamp: open(pair.original.clone(), None).origin_stamp(),
        ..pair
    };
    let worker = pair.recover();
    worker
        .write(replacement_request(worker.pages().unwrap(), alias))
        .unwrap();
    assert!(open(pair.original, None).form_info().has_fields);
}

#[test]
fn open_recovered_write_checks_stamp_before_swap() {
    let temp = Temp::new("write-changed-before-swap");
    let pair = RecoveryPair::new(&temp);
    let mut ws =
        Workspace::open_recovered(pair.copy, pair.original.clone(), None, pair.stamp).unwrap();
    let req = replacement_request(ws.list().to_vec(), pair.original.clone());
    let hooks = Hooks {
        before_swap: Some(|target| std::fs::write(target, b"external replacement").unwrap()),
        ..Default::default()
    };
    assert_eq!(
        crate::produce::write(&mut ws, req, &hooks).unwrap_err(),
        CoreError::SourceChanged
    );
    assert_eq!(
        std::fs::read(pair.original).unwrap(),
        b"external replacement"
    );
}

#[test]
fn open_recovered_missing() {
    let temp = Temp::new("missing");
    let pair = RecoveryPair::new(&temp);
    std::fs::remove_file(&pair.original).unwrap();
    let worker = pair.recover();
    assert_eq!(worker.file_status().unwrap(), FileStatus::Missing);
    assert_eq!(
        worker.save(SaveTarget::Overwrite).unwrap_err(),
        CoreError::SourceChanged
    );
    assert!(!pair.original.exists());
    let target = temp.path("saved.pdf");
    worker.save(SaveTarget::As(target.clone())).unwrap();
    assert_eq!(worker.path(), target);
    assert!(!worker.is_recovered());
    assert_eq!(worker.file_status().unwrap(), FileStatus::Same);
    drop(worker);
    assert!(open(target, None).form_info().has_fields);
}

#[test]
fn open_recovered_save_as_to_original_alias() {
    let temp = Temp::new("alias");
    let mut pair = RecoveryPair::new(&temp);
    let subdir = temp.path("subdir");
    std::fs::create_dir(&subdir).unwrap();
    let alias = subdir.join("../original.pdf");
    let original = std::fs::read(&pair.original).unwrap();
    let worker = pair.recover();
    std::fs::write(&pair.original, b"external replacement").unwrap();
    assert_eq!(
        worker.save(SaveTarget::As(alias.clone())).unwrap_err(),
        CoreError::SourceChanged
    );
    assert_eq!(
        std::fs::read(&pair.original).unwrap(),
        b"external replacement"
    );
    drop(worker);
    std::fs::write(&pair.original, original).unwrap();
    pair.stamp = open(pair.original.clone(), None).origin_stamp();
    let worker = pair.recover();
    worker.save(SaveTarget::As(alias)).unwrap();
    assert!(!worker.is_recovered());
    drop(worker);
    assert!(open(pair.original, None).form_info().has_fields);
}

#[test]
fn open_recovered_unknown_stamp() {
    let temp = Temp::new("unknown");
    let mut pair = RecoveryPair::new(&temp);
    pair.stamp = None;
    let worker = pair.recover();
    assert_eq!(worker.file_status().unwrap(), FileStatus::Changed);
    assert_eq!(
        worker.save(SaveTarget::Overwrite).unwrap_err(),
        CoreError::SourceChanged
    );
    let original = std::fs::read(&pair.original).unwrap();
    assert_eq!(
        worker
            .save(SaveTarget::As(pair.original.clone()))
            .unwrap_err(),
        CoreError::SourceChanged
    );
    assert_eq!(std::fs::read(&pair.original).unwrap(), original);
    std::fs::remove_file(&pair.original).unwrap();
    assert_eq!(worker.file_status().unwrap(), FileStatus::Missing);
    assert_eq!(
        worker.save(SaveTarget::Overwrite).unwrap_err(),
        CoreError::SourceChanged
    );
    assert_eq!(
        worker
            .write(replacement_request(
                worker.pages().unwrap(),
                pair.original.clone(),
            ))
            .unwrap_err(),
        CoreError::SourceChanged
    );
    worker.save(SaveTarget::As(pair.original.clone())).unwrap();
    assert!(!worker.is_recovered());
    assert_eq!(worker.file_status().unwrap(), FileStatus::Same);
    drop(worker);
    assert!(open(pair.original, None).form_info().has_fields);
}

#[test]
fn open_recovered_save_as_missing_original_keeps_new_file() {
    let temp = Temp::new("save-as-original-created");
    let pair = RecoveryPair::new(&temp);
    std::fs::remove_file(&pair.original).unwrap();
    let mut ws =
        Workspace::open_recovered(pair.copy, pair.original.clone(), None, pair.stamp).unwrap();
    let hooks = Hooks {
        before_swap: Some(|target| std::fs::write(target, b"external replacement").unwrap()),
        ..Default::default()
    };
    assert_eq!(
        ws.save(
            SaveTarget::As(pair.original.clone()),
            u64::MAX,
            &hooks,
            false
        , Default::default())
        .unwrap_err(),
        CoreError::TargetExists
    );
    assert_eq!(
        std::fs::read(pair.original).unwrap(),
        b"external replacement"
    );
    assert!(ws.recovered.is_some());
}

#[test]
fn open_recovered_flatten_allowed() {
    let temp = Temp::new("flatten");
    let pair = RecoveryPair::new(&temp);
    let worker = pair.recover();
    std::fs::remove_file(&pair.original).unwrap();
    let target = temp.path("flattened.pdf");
    worker.save_flattened(target.clone(), false).unwrap();
    assert!(!open(target, None).form_info().has_fields);
    assert_eq!(worker.path(), pair.original);
    assert!(worker.is_recovered());
    assert!(worker.form_info().unwrap().has_fields);
}

#[test]
fn open_recovered_reload() {
    let temp = Temp::new("reload");
    let pair = RecoveryPair::new(&temp);
    let worker = pair.recover();
    std::fs::remove_file(&pair.original).unwrap();
    assert_eq!(worker.reload().unwrap_err(), CoreError::NotFound);
    assert!(worker.is_recovered());
    assert!(worker.form_info().unwrap().has_fields);
    std::fs::copy(fixture("report.pdf"), &pair.original).unwrap();
    worker.reload().unwrap();
    assert_eq!(worker.file_status().unwrap(), FileStatus::Same);
    assert!(!worker.is_recovered());
    assert!(!worker.form_info().unwrap().has_fields);
}

#[test]
fn open_recovered_signed_from_bytes() {
    let temp = Temp::new("signed");
    let original = temp.path("missing.pdf");
    let copy = temp.path("signed.pdf");
    std::fs::copy(fixture("signed.pdf"), &copy).unwrap();
    let worker = DocWorker::spawn_recovered(copy, original, None, None).unwrap();
    assert!(worker.info().signed);
}

#[test]
fn open_recovered_encrypted() {
    let temp = Temp::new("encrypted-open");
    let original = temp.path("missing.pdf");
    let copy = fixture("encrypted.pdf");
    let recover = |password: Option<&str>| {
        DocWorker::spawn_recovered(
            copy.clone(),
            original.clone(),
            password.map(str::to_owned),
            None,
        )
    };
    assert_eq!(recover(None).err(), Some(CoreError::NeedsPassword));
    assert_eq!(
        recover(Some("yanlis")).err(),
        Some(CoreError::WrongPassword)
    );
    let worker = recover(Some("test123")).unwrap();
    assert!(worker.is_recovered());
    assert!(worker.info().page_count > 0);
}

#[test]
fn open_recovered_overwrite_keeps_encryption() {
    let temp = Temp::new("encrypted-overwrite");
    let original = temp.path("original.pdf");
    let copy = fixture("encrypted.pdf");
    std::fs::copy(&copy, &original).unwrap();
    let stamp = open(original.clone(), Some("test123")).origin_stamp();
    let worker =
        DocWorker::spawn_recovered(copy, original.clone(), Some("test123".into()), stamp).unwrap();
    worker.save(SaveTarget::Overwrite).unwrap();
    assert!(!worker.is_recovered());
    drop(worker);
    assert_eq!(
        Workspace::open(original.clone(), None).err(),
        Some(CoreError::NeedsPassword)
    );
    assert!(open(original, Some("test123")).info().page_count > 0);
}

fn correct(ws: &mut Workspace, page: u32) {
    let line = ws
        .edit_lines(page)
        .unwrap()
        .lines
        .into_iter()
        .find(|line| line.text == ORIGINAL)
        .unwrap();
    ws.edit_line(
        page,
        LineEdit {
            line: line.rect,
            text: CORRECTION.into(),
            font: line.nearest,
            original: line.original,
            size: line.size,
            bold: line.bold,
            italic: line.italic,
            color: line.color,
        },
    )
    .unwrap();
}

fn erase(ws: &mut Workspace) {
    let hit = ws
        .find(FindQuery::Text(ERASED.into()), 1)
        .unwrap()
        .hits
        .remove(0);
    ws.apply_draft(DraftOp::Add(
        hit.rects
            .into_iter()
            .map(|r| (hit.page, r, Fill::White))
            .collect(),
    ))
    .unwrap();
    assert_eq!(ws.erase().unwrap().info.redacted, 1);
}

fn assert_correction(ws: &mut Workspace, page: u32) {
    assert!(ws
        .marks(page)
        .unwrap()
        .marks
        .iter()
        .any(|m| matches!(&m.mark, Mark::TextBox { text, bake: false, .. } if text == CORRECTION)));
    assert!(ws.search(ORIGINAL, page, page + 1, 1).unwrap().is_empty());
    let pdf = PdfDocument::open(ws.path().to_str().unwrap()).unwrap();
    let page = pdf.load_pdf_page(page as i32).unwrap();
    assert!(page
        .annotations()
        .any(|a| a.r#type().unwrap() == PdfAnnotationType::FreeText));
}

#[test]
fn recovery_write_roundtrip() {
    let t = Temp::new("roundtrip");
    let mut ws = open(fixture("forms.pdf"), None);
    let value = fill_form(&mut ws);
    let extra = ws.add_source(fixture("small.pdf"), None).unwrap().source;
    let mut pages = ws.list().to_vec();
    assert!(pages.len() > 1);
    pages.remove(1);
    pages.push(PageRef {
        source: extra,
        page: 0,
        rotation: 0,
    });
    ws.apply(pages).unwrap();
    let last = ws.list().len() as u32 - 1;
    correct(&mut ws, last);
    let mut pages = ws.list().to_vec();
    pages[0].rotation = 90;
    ws.apply(pages).unwrap();
    add_note(&mut ws, 0);
    let ink = Mark::Ink {
        strokes: vec![vec![PointPt { x: 10., y: 10. }, PointPt { x: 30., y: 15. }]],
        color: Rgb(0, 0, 0),
        width: 2.,
        highlighter: false,
        stamp: false,
    };
    ws.apply_mark(0, MarkOp::Add(ink)).unwrap();
    ws.apply_mark(
        0,
        MarkOp::Add(Mark::TextBox {
            rect: RectPt {
                x: 150.,
                y: 230.,
                w: 120.,
                h: 30.,
            },
            text: "Metin kutusu".into(),
            font: FontName::Arial,
            original: None,
            bake: false,
            size: 12.,
            bold: false,
            italic: false,
            color: Rgb(0, 0, 0),
            upright: 0,
        }),
    )
    .unwrap();
    let target = t.path("copy.pdf");
    let expected = ws.info();
    ws.write_recovery(&target).unwrap();
    let mut copy = open(target, None);
    assert_eq!(copy.info().pages, expected.pages);
    let marks = copy.marks(0).unwrap().marks;
    assert!(marks
        .iter()
        .any(|m| matches!(&m.mark, Mark::Note { text, .. } if text == "Not")));
    assert!(marks.iter().any(|m| matches!(&m.mark, Mark::Ink { .. })));
    assert!(marks
        .iter()
        .any(|m| matches!(&m.mark, Mark::TextBox { text, .. } if text == "Metin kutusu")));
    assert!(copy
        .fields(0)
        .unwrap()
        .fields
        .iter()
        .any(|f| f.name == "adsoyad" && f.value == value));
    assert_correction(&mut copy, last);
}

#[test]
fn recovery_bake_box_stays_editable() {
    let t = Temp::new("bake");
    let mut ws = open(fixture("small.pdf"), None);
    correct(&mut ws, 0);
    let target = t.path("copy.pdf");
    ws.write_recovery(&target).unwrap();
    assert_correction(&mut open(target, None), 0);
    assert!(ws
        .mark_snapshot
        .values()
        .flat_map(|marks| marks.iter())
        .any(|m| matches!(&m.mark, Mark::TextBox { text, bake: true, .. } if text == CORRECTION)));
}

#[test]
fn recovery_write_keeps_workspace_state() {
    let t = Temp::new("state");
    let mut ws = open(fixture("forms.pdf"), None);
    fill_form(&mut ws);
    add_note(&mut ws, 0);
    let mut rotated = ws.list().to_vec();
    rotated[0].rotation = 90;
    ws.apply(rotated.clone()).unwrap();
    ws.undo().unwrap();
    let expected_keys = ws.info().keys;
    let pages = ws.list().to_vec();
    let stamps: Vec<_> = ws.sources.iter().map(|s| s.stamp).collect();
    let path = ws.path().to_owned();
    let marks = ws.mark_snapshot.clone();
    let fields = ws.field_snapshot.clone();
    ws.write_recovery(&t.path("copy.pdf")).unwrap();
    assert_eq!(ws.path(), path);
    assert_eq!(ws.list(), pages);
    assert_eq!(ws.info().keys, expected_keys);
    assert_eq!(
        ws.sources.iter().map(|s| s.stamp).collect::<Vec<_>>(),
        stamps
    );
    assert!(Arc::ptr_eq(&marks, &ws.mark_snapshot));
    assert!(Arc::ptr_eq(&fields, &ws.field_snapshot));
    ws.undo().unwrap();
    assert!(ws.mark_snapshot.is_empty());
    ws.redo().unwrap();
    assert_eq!(ws.mark_snapshot, marks);
    ws.redo().unwrap();
    assert_eq!(ws.list(), rotated);
}

#[test]
fn recovery_copy_has_no_erased_text() {
    let t = Temp::new("erased");
    let mut ws = open(fixture("small.pdf"), None);
    erase(&mut ws);
    let target = t.path("copy.pdf");
    assert_eq!(
        ws.write_recovery_with(
            &target,
            &Hooks {
                leak_redacted: true,
                ..Hooks::default()
            }
        ),
        Err(CoreError::RedactVerifyFailed)
    );
    assert!(!target.exists());
    ws.write_recovery(&target).unwrap();
    let bytes = std::fs::read(target).unwrap();
    assert!(!crate::redact_verify::file_leaks(&bytes, None, &[ERASED], false).unwrap());
    assert_eq!(ws.info().redacted, 1);
}

#[test]
fn recovery_off_page_like_save() {
    let t = Temp::new("off-page");
    let source = t.path("source.pdf");
    let mut pdf = PdfDocument::open(fixture("small.pdf").to_str().unwrap()).unwrap();
    let info = pdf
        .new_object_from_str(&format!("<< /Title ({ERASED}) >>"))
        .unwrap();
    let info = pdf.add_object(&info).unwrap();
    pdf.trailer().unwrap().dict_put("Info", info).unwrap();
    pdf.save(source.to_str().unwrap()).unwrap();
    drop(pdf);
    let mut ws = open(source, None);
    assert_eq!(
        crate::props::properties(&ws).unwrap().title.as_deref(),
        Some(ERASED)
    );
    erase(&mut ws);
    ws.apply(vec![ws.list()[1]]).unwrap();
    let target = t.path("copy.pdf");
    assert_eq!(
        ws.write_recovery_with(
            &target,
            &Hooks {
                force_verify_fail: true,
                ..Hooks::default()
            }
        ),
        Err(CoreError::VerifyFailed)
    );
    assert!(!target.exists());
    let recovery = ws.write_recovery(&target);
    let saved = t.path("saved.pdf");
    match save(&mut ws, saved.clone()) {
        Ok(saved_outcome) => {
            assert_eq!(
                recovery,
                Ok(RecoveryOutcome::Written {
                    encrypted: false,
                    warnings: saved_outcome.warnings.clone()
                })
            );
            for path in [target, saved] {
                let copy = open(path.clone(), None);
                assert!(crate::props::properties(&copy).unwrap().title.is_none());
                assert!(!crate::redact_verify::file_leaks(
                    &std::fs::read(path).unwrap(),
                    None,
                    &[ERASED],
                    false
                )
                .unwrap());
            }
        }
        Err(CoreError::RedactVerifyFailed) => {
            assert_eq!(recovery, Err(CoreError::RedactVerifyFailed));
            assert!(!target.exists() && !saved.exists());
        }
        Err(e) => panic!("Beklenmeyen kayıt hatası: {e:?}"),
    }
}

#[test]
fn recovery_encrypted_copy_needs_password() {
    let t = Temp::new("encrypted");
    let worker = DocWorker::spawn(fixture("encrypted.pdf"), Some("test123".into())).unwrap();
    let text_before = worker.search(ERASED, 0, 1, 1).unwrap().len();
    assert_eq!(text_before, 1);
    let target = t.path("copy.pdf");
    assert!(matches!(
        worker.write_recovery(target.clone()).unwrap(),
        RecoveryOutcome::Written {
            encrypted: true,
            ..
        }
    ));
    assert!(matches!(
        crate::Document::open(&target, None),
        Err(CoreError::NeedsPassword)
    ));
    assert_eq!(open(target.clone(), Some("test123")).list().len(), 2);
    assert_eq!(worker.search(ERASED, 0, 1, 1).unwrap().len(), text_before);
    assert!(!std::fs::read(target)
        .unwrap()
        .windows(b"test123".len())
        .any(|b| b == b"test123"));
}

fn append(ws: &mut Workspace, source: PathBuf, password: Option<&str>) {
    let source = ws
        .add_source(source, password.map(str::to_owned))
        .unwrap()
        .source;
    let mut pages = ws.list().to_vec();
    pages.push(PageRef {
        source,
        page: 0,
        rotation: 0,
    });
    ws.apply(pages).unwrap();
}

#[test]
fn recovery_mixed_encryption_skipped() {
    let t = Temp::new("mixed");
    let out_dir = t.path("recovery");
    std::fs::create_dir(&out_dir).unwrap();
    let target = out_dir.join("copy.pdf");
    let mut ws = open(fixture("small.pdf"), None);
    append(&mut ws, fixture("encrypted.pdf"), Some("test123"));
    assert_eq!(
        ws.write_recovery(&target),
        Ok(RecoveryOutcome::MixedEncryption)
    );
    assert_eq!(std::fs::read_dir(&out_dir).unwrap().count(), 0);

    let mut ws = open(fixture("encrypted.pdf"), Some("test123"));
    let second = t.path("second.pdf");
    let pdf = PdfDocument::open(fixture("small.pdf").to_str().unwrap()).unwrap();
    let mut options = PdfWriteOptions::default();
    options
        .set_encryption(Encryption::Aes256)
        .set_owner_password("owner-456")
        .set_user_password("test456");
    pdf.save_with_options(second.to_str().unwrap(), options)
        .unwrap();
    drop(pdf);
    append(&mut ws, second, Some("test456"));
    assert_eq!(
        ws.write_recovery(&target),
        Ok(RecoveryOutcome::MixedEncryption)
    );
    assert_eq!(std::fs::read_dir(&out_dir).unwrap().count(), 0);
    ws.undo().unwrap();
    append(&mut ws, fixture("encrypted_outline.pdf"), Some("test123"));
    assert_eq!(
        ws.write_recovery(&target),
        Ok(RecoveryOutcome::MixedEncryption)
    );
    assert_eq!(std::fs::read_dir(&out_dir).unwrap().count(), 0);
    ws.undo().unwrap();
    append(&mut ws, fixture("small.pdf"), None);
    assert!(matches!(
        ws.write_recovery(&target).unwrap(),
        RecoveryOutcome::Written {
            encrypted: true,
            ..
        }
    ));
    assert_eq!(open(target, Some("test123")).list().len(), 3);

    let source = t.path("lineage.pdf");
    std::fs::copy(fixture("encrypted.pdf"), &source).unwrap();
    let mut ws = open(source, Some("test123"));
    let mut rotated = ws.list().to_vec();
    rotated[0].rotation = 90;
    ws.apply(rotated).unwrap();
    ws.save(SaveTarget::Overwrite, u64::MAX, &Hooks::default(), false, Default::default())
        .unwrap();
    ws.undo().unwrap();
    let old = ws.list()[0];
    assert!(ws.sources[old.source as usize].bytes.is_some());
    ws.apply(vec![
        PageRef {
            source: ws.primary as u32,
            page: 1,
            rotation: 0,
        },
        old,
    ])
    .unwrap();
    let target = out_dir.join("lineage.pdf");
    assert!(matches!(
        ws.write_recovery(&target).unwrap(),
        RecoveryOutcome::Written {
            encrypted: true,
            ..
        }
    ));
    assert_eq!(open(target, Some("test123")).list().len(), 2);
}

#[test]
fn recovery_after_remove_password_and_undo() {
    let t = Temp::new("remove-password-undo");
    let mut ws = open(fixture("encrypted.pdf"), Some("test123"));
    let mut pages = ws.list().to_vec();
    pages.reverse();
    ws.apply(pages).unwrap();
    ws.save(
        SaveTarget::As(t.path("plain.pdf")), u64::MAX, &Hooks::default(), false,
        crate::SaveOptions { compress: None, security: Some(crate::Security::Remove) },
    ).unwrap();
    assert!(!ws.undo().unwrap().encrypted);
    assert!(ws.sources[0].needs_password);
    for lineage in [true, false] {
        // İlk kaynak, soy bayrağı olmadan da oturuma aittir.
        ws.sources[0].lineage = lineage;
        let recovery = t.path(&format!("recovery-{lineage}.pdf"));
        assert!(matches!(ws.write_recovery(&recovery).unwrap(), RecoveryOutcome::Written { encrypted: false, .. }));
        assert_eq!(open(recovery, None).list().len(), 2);
    }
}

#[test]
fn recovery_write_is_atomic() {
    let t = Temp::new("atomic");
    let mut ws = open(fixture("small.pdf"), None);
    let target = t.path("copy.pdf");
    ws.write_recovery(&target).unwrap();
    let before = std::fs::read(&target).unwrap();
    add_note(&mut ws, 0);
    assert_eq!(
        ws.write_recovery_with(
            &target,
            &Hooks {
                fail_sync: true,
                ..Hooks::default()
            }
        ),
        Err(CoreError::DiskFull)
    );
    assert_eq!(std::fs::read(&target).unwrap(), before);
    assert_eq!(std::fs::read_dir(&t.0).unwrap().count(), 1);
    let source = ws.path().to_owned();
    assert_eq!(ws.write_recovery(&source), Err(CoreError::TargetExists));
}

#[test]
fn recovery_source_changed() {
    let t = Temp::new("changed");
    let source = t.path("source.pdf");
    std::fs::copy(fixture("small.pdf"), &source).unwrap();
    let worker = DocWorker::spawn(source.clone(), None).unwrap();
    let (size, mtime) = stamp_of(&source).unwrap();
    let mtime_ns = mtime.map(|time| time.duration_since(UNIX_EPOCH).unwrap().as_nanos() as u64);
    let stamp = Some(OriginStamp { size, mtime_ns });
    assert_eq!(worker.origin_stamp(), stamp);
    std::fs::write(&source, std::fs::read(fixture("report.pdf")).unwrap()).unwrap();
    assert_eq!(worker.origin_stamp(), stamp);
    let target = t.path("copy.pdf");
    assert_eq!(
        worker.write_recovery(target.clone()),
        Err(CoreError::SourceChanged)
    );
    assert!(!target.exists());
}

#[test]
fn recovery_form_pages_like_save() {
    let t = Temp::new("form");
    let mut ws = open(fixture("forms.pdf"), None);
    fill_form(&mut ws);
    let mut pages = ws.list().to_vec();
    pages.push(pages[0]);
    ws.apply(pages).unwrap();
    append(&mut ws, fixture("forms_noap.pdf"), None);
    let recovery = t.path("copy.pdf");
    let saved = t.path("saved.pdf");
    let outcome = ws.write_recovery(&recovery).unwrap();
    let saved_outcome = save(&mut ws, saved.clone()).unwrap();
    assert!(saved_outcome
        .warnings
        .contains(&WriteWarning::FormFieldsDropped));
    assert_eq!(
        outcome,
        RecoveryOutcome::Written {
            encrypted: false,
            warnings: saved_outcome.warnings.clone()
        }
    );
    let fields = |path| {
        let mut ws = open(path, None);
        (0..ws.list().len() as u32)
            .map(|page| {
                ws.fields(page)
                    .unwrap()
                    .fields
                    .into_iter()
                    .map(|f| (f.name, f.kind, f.value, f.readonly))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(fields(recovery), fields(saved));
}
