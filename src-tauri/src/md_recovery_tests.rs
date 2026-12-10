use super::*;
use crate::store::SettingsPatch;
use crate::recovery::now_ms;

const NOW: u64 = 2 * WEEK;

fn setup(on: bool) -> (PathBuf, Store, Recovery) {
    let root = crate::testtmp::dir("mdrec");
    let store = Store::load(root.clone());
    let recovery = Recovery::new(&root);
    recovery.set_settings(&store, SettingsPatch { auto_recovery: Some(on), ..SettingsPatch::default() }, |_| {}).unwrap();
    (root, store, recovery)
}

fn rec(original: Option<&str>, name: &str, at: u64) -> MdRecord {
    MdRecord {
        version: 1,
        original: original.map(str::to_owned),
        file_name: name.to_owned(),
        text: "# Merhaba\r\nçğ".to_owned(),
        line_ending: LineEndingDto::Crlf,
        bom: true,
        edited_at: at,
        stamp: original.map(|_| FileStampDto { size: 3, mtime_ms: 4 }),
    }
}

fn file(recovery: &Recovery, id: &str) -> PathBuf {
    recovery.dir.join("md").join(format!("{id}.json"))
}

#[test]
fn untitled_record_roundtrip() {
    let (_r, store, recovery) = setup(true);
    let id = recovery.md_write(&store, None, rec(None, "Adsız.md", NOW)).unwrap();
    assert!(valid_id(&id));
    recovery.md_unbind(&id);
    let o = recovery.md_open(&id).unwrap();
    assert_eq!(o.original, None);
    assert_eq!(o.file_name, "Adsız.md");
    assert_eq!(o.text, "# Merhaba\r\nçğ");
    assert!(o.bom);
    assert_eq!(o.external, None);
    let again = recovery.md_write(&store, Some(id.clone()), rec(None, "Adsız.md", NOW + 1)).unwrap();
    assert_eq!(again, id);
}

#[test]
fn named_record_lists_with_kind_md() {
    let (root, store, recovery) = setup(true);
    let orig = root.join("not.md");
    let orig = orig.to_string_lossy().into_owned();
    let id = recovery.md_write(&store, None, rec(Some(&orig), "not.md", NOW)).unwrap();
    recovery.md_unbind(&id);
    let items = recovery.list(NOW).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, id);
    assert_eq!(items[0].kind, "md");
    assert!(!items[0].encrypted && !items[0].broken);
    assert_eq!(items[0].file_name, "not.md");
    assert_eq!(items[0].original.as_deref(), Some(Path::new(&orig)));
    // Dosya yok: "missing".
    assert_eq!(recovery.md_open(&id).unwrap().external, Some("missing"));
}

#[test]
fn sweep_removes_after_week() {
    let (_r, store, recovery) = setup(true);
    let old = recovery.md_write(&store, None, rec(None, "a.md", NOW - WEEK)).unwrap();
    let fresh = recovery.md_write(&store, None, rec(None, "b.md", NOW - DAY)).unwrap();
    recovery.md_unbind(&old);
    recovery.md_unbind(&fresh);
    let items = recovery.list(NOW).unwrap();
    assert_eq!(items.iter().map(|i| i.id.clone()).collect::<Vec<_>>(), vec![fresh.clone()]);
    assert!(!file(&recovery, &old).exists());
    assert!(file(&recovery, &fresh).exists());
}

#[test]
fn settings_off_deletes_md_records() {
    let (_r, store, recovery) = setup(true);
    let id = recovery.md_write(&store, None, rec(None, "a.md", NOW)).unwrap();
    assert!(file(&recovery, &id).exists());
    recovery.set_settings(&store, SettingsPatch { auto_recovery: Some(false), ..SettingsPatch::default() }, |_| {}).unwrap();
    assert!(!file(&recovery, &id).exists());
    // Ayar kapalıyken yazım dosya bırakmaz.
    let id2 = recovery.md_write(&store, None, rec(None, "a.md", NOW)).unwrap();
    assert!(!file(&recovery, &id2).exists());
}

#[test]
fn discard_removes_file() {
    let (_r, store, recovery) = setup(true);
    let id = recovery.md_write(&store, None, rec(None, "a.md", NOW)).unwrap();
    recovery.md_discard(&id).unwrap();
    assert!(!file(&recovery, &id).exists());
    recovery.md_discard(&id).unwrap();
    assert!(recovery.md_discard("zz").is_err());
}

#[test]
fn bound_record_not_listed() {
    let (_r, store, recovery) = setup(true);
    let id = recovery.md_write(&store, None, rec(None, "a.md", NOW - 10 * DAY)).unwrap();
    // Süreçte açık sekmeye bağlı: ne listelenir ne silinir (eski olsa bile).
    assert!(recovery.list(NOW).unwrap().is_empty());
    recovery.delete(&id).unwrap();
    assert!(file(&recovery, &id).exists());
    recovery.md_unbind(&id);
    assert_eq!(recovery.list(NOW).unwrap().len(), 0, "bir haftadan eski olduğu için süpürülür");
    assert!(!file(&recovery, &id).exists());
}

#[test]
fn delete_removes_unbound_md_record() {
    let (_r, store, recovery) = setup(true);
    let id = recovery.md_write(&store, None, rec(None, "a.md", NOW)).unwrap();
    recovery.md_unbind(&id);
    recovery.delete(&id).unwrap();
    assert!(!file(&recovery, &id).exists());
}

#[test]
fn late_write_after_discard_does_not_resurrect() {
    let (_r, store, recovery) = setup(true);
    let id = recovery.md_write(&store, None, rec(None, "a.md", NOW)).unwrap();
    recovery.md_discard(&id).unwrap();
    assert_eq!(recovery.md_write(&store, Some(id.clone()), rec(None, "a.md", NOW)).unwrap(), id);
    assert!(!file(&recovery, &id).exists());
}

#[test]
fn invalid_ids_and_relative_original_rejected() {
    let (_r, store, recovery) = setup(true);
    assert!(recovery.md_write(&store, Some("zz".into()), rec(None, "a.md", NOW)).is_err());
    assert!(recovery.md_open("zz").is_err());
    let e = recovery.md_write(&store, None, rec(Some("rel/a.md"), "a.md", NOW)).unwrap_err();
    assert_eq!(e.code, "invalid_name");
}

#[test]
fn second_open_is_already_open() {
    let (_r, store, recovery) = setup(true);
    let id = recovery.md_write(&store, None, rec(None, "a.md", NOW)).unwrap();
    recovery.md_unbind(&id);
    recovery.md_open(&id).unwrap();
    assert_eq!(recovery.md_open(&id).unwrap_err().code, "recovery_already_open");
}

#[test]
fn corrupt_record_listed_broken_and_tmp_swept() {
    let (_r, store, recovery) = setup(true);
    let id = recovery.md_write(&store, None, rec(None, "a.md", NOW)).unwrap();
    recovery.md_unbind(&id);
    fs::write(file(&recovery, &id), b"{bozuk").unwrap();
    let tmp = recovery.dir.join("md").join(format!(".{id}.9.tmp"));
    fs::write(&tmp, b"x").unwrap();
    let now = now_ms();
    let items = recovery.list(now).unwrap();
    assert_eq!(items.len(), 1);
    assert!(items[0].broken && items[0].kind == "md");
    assert!(!tmp.exists());
}
