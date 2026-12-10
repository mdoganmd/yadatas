use crate::dto::{warning_codes, ErrorDto, FieldValueDto, FlattenedDto, FormInfoDto, PageFieldsDto, SetFieldDto};
use crate::edit_cmds::{blocking, dto, locked_by_other_tab};
use crate::sessions::Sessions;
use std::path::PathBuf;
use tauri::{AppHandle, Manager, State};

#[tauri::command]
pub async fn form_info(sessions: State<'_, Sessions>, doc_id: u32) -> Result<FormInfoDto, ErrorDto> {
    let worker = sessions.get(doc_id)?;
    blocking(move || {
        let i = worker.form_info()?;
        Ok(FormInfoDto { has_fields: i.has_fields, has_scripts: i.has_scripts, xfa: i.xfa })
    }).await
}

#[tauri::command]
pub async fn page_fields(sessions: State<'_, Sessions>, doc_id: u32, index: u32) -> Result<PageFieldsDto, ErrorDto> {
    let worker = sessions.get(doc_id)?;
    blocking(move || {
        let r = worker.fields(index)?;
        Ok(PageFieldsDto { fields: r.fields.into_iter().map(Into::into).collect(), skipped: r.skipped })
    }).await
}

#[tauri::command]
pub async fn set_field(sessions: State<'_, Sessions>, doc_id: u32, index: u32, obj: i32, value: FieldValueDto, name: String, kind: String) -> Result<SetFieldDto, ErrorDto> {
    let worker = sessions.get_rw(doc_id)?;
    blocking(move || {
        let r = worker.set_field_expect(index, obj, value.into(), name, &kind)?;
        Ok(SetFieldDto { info: dto(doc_id, &worker, &r.info), fields: r.fields.into_iter().map(Into::into).collect(), dropped_history: r.dropped_history })
    }).await
}

/// Kaydet-farklı kaydet ile aynı kurallar: başka sekmede açık dosyanın üzerine yazılmaz (`target_open`); açık kaynağın
/// üzerine yazım çekirdekte `flatten_same_file` olur. Sekme özgün belgede kalır, oturum dosyası değişmez.
pub fn save_flattened_inner(sessions: &Sessions, doc_id: u32, path: PathBuf, clean_metadata: bool) -> Result<FlattenedDto, ErrorDto> {
    let worker = sessions.get_rw(doc_id)?;
    let abs = std::path::absolute(&path).map_err(|_| ErrorDto { code: "not_found", page: None, draft: None, reason: None })?;
    if sessions.open_elsewhere(&abs, doc_id) {
        return Err(ErrorDto { code: "target_open", page: None, draft: None, reason: None });
    }
    let warnings = worker.save_flattened(abs.clone(), clean_metadata).map_err(ErrorDto::from).map_err(|e| locked_by_other_tab(sessions, doc_id, &abs, e))?;
    Ok(FlattenedDto { warnings: warning_codes(warnings) })
}

#[tauri::command]
pub async fn save_flattened(app: AppHandle, doc_id: u32, path: String, clean_metadata: bool) -> Result<FlattenedDto, ErrorDto> {
    blocking(move || save_flattened_inner(&app.state::<Sessions>(), doc_id, PathBuf::from(path), clean_metadata)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures").join(name)
    }
    fn tmpdir(name: &str) -> PathBuf {
        let d = crate::testtmp::dir(&format!("formcmds-{name}"));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn flattened_save_keeps_copy() {
        use crate::dto::RecoveryWriteDto;
        use crate::recovery::Recovery;
        use crate::store::SettingsPatch;
        let d = tmpdir("flatten-recovery");
        let store = Store::load(d.clone());
        let recovery = Recovery::new(&d);
        recovery.set_settings(&store, SettingsPatch { auto_recovery: Some(true), ..SettingsPatch::default() }, |_| {}).unwrap();
        let sessions = Sessions::new();
        let doc = sessions.open(fixture("small.pdf"), None, "main", |_| true).unwrap().0;
        assert_eq!(recovery.write(&sessions, &store, doc, 1, 1234, 1).unwrap(), RecoveryWriteDto::Written);
        save_flattened_inner(&sessions, doc, d.join("flattened.pdf"), false).unwrap();
        assert_eq!(std::fs::read_dir(d.join("recovery")).unwrap().count(), 2);
    }

    #[test]
    fn flatten_onto_a_file_open_in_another_tab_is_refused_and_writes_nothing() {
        let d = tmpdir("target-open");
        let (a, b) = (d.join("a.pdf"), d.join("b.pdf"));
        std::fs::copy(fixture("small.pdf"), &a).unwrap();
        std::fs::copy(fixture("report.pdf"), &b).unwrap();
        let s = Sessions::new();
        let ida = s.open(a, None, "main", |_| true).unwrap().0;
        let idb = s.open(b.clone(), None, "main", |_| true).unwrap().0;
        let before = std::fs::read(&b).unwrap();
        assert_eq!(save_flattened_inner(&s, ida, b.clone(), false).err().unwrap().code, "target_open");
        assert_eq!(std::fs::read(&b).unwrap(), before);
        s.close(ida);
        s.close(idb);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn flatten_onto_own_open_file_or_source_is_refused() {
        let d = tmpdir("own-file");
        let (a, c) = (d.join("a.pdf"), d.join("c.pdf"));
        std::fs::copy(fixture("small.pdf"), &a).unwrap();
        std::fs::copy(fixture("report.pdf"), &c).unwrap();
        let s = Sessions::new();
        let id = s.open(a.clone(), None, "main", |_| true).unwrap().0;
        let w = s.get(id).unwrap();
        let before = std::fs::read(&a).unwrap();
        assert_eq!(save_flattened_inner(&s, id, a.clone(), false).err().unwrap().code, "flatten_same_file");
        assert_eq!(std::fs::read(&a).unwrap(), before);
        w.add_source(c.clone(), None).unwrap();
        s.hold(id, std::path::absolute(&c).unwrap());
        let before = std::fs::read(&c).unwrap();
        let code = save_flattened_inner(&s, id, c.clone(), false).err().unwrap().code;
        assert!(code == "flatten_same_file" || code == "target_is_source", "{code}");
        assert_eq!(std::fs::read(&c).unwrap(), before);
        s.close(id);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn flatten_onto_a_source_held_by_another_tab_reports_target_open() {
        let d = tmpdir("held-elsewhere");
        let (a, b, c) = (d.join("a.pdf"), d.join("b.pdf"), d.join("c.pdf"));
        std::fs::copy(fixture("small.pdf"), &a).unwrap();
        std::fs::copy(fixture("small.pdf"), &b).unwrap();
        std::fs::copy(fixture("report.pdf"), &c).unwrap();
        let s = Sessions::new();
        let ida = s.open(a, None, "main", |_| true).unwrap().0;
        let idb = s.open(b, None, "main", |_| true).unwrap().0;
        s.get(ida).unwrap().add_source(c.clone(), None).unwrap();
        s.hold(ida, std::path::absolute(&c).unwrap());
        let before = std::fs::read(&c).unwrap();
        assert_eq!(save_flattened_inner(&s, idb, c.clone(), false).err().unwrap().code, "target_open");
        assert_eq!(std::fs::read(&c).unwrap(), before);
        s.close(ida);
        s.close(idb);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn flatten_success_leaves_file_history_and_store_unchanged() {
        let d = tmpdir("success");
        let a = d.join("a.pdf");
        std::fs::copy(fixture("report.pdf"), &a).unwrap();
        let s = Sessions::new();
        let store = Store::load(d.join("data"));
        let (id, w, st) = s.open(a.clone(), None, "main", |_| true).unwrap();
        let abs = std::path::absolute(&a).unwrap();
        store.opened(&abs, st.unwrap());
        w.apply(pdf_core::identity(0, w.info().page_count)[..2].to_vec()).unwrap();
        let (path, stamp, info, recent) = (s.file(id).unwrap(), w.path(), w.info(), store.recent(5));
        let out = d.join("flat.pdf");
        save_flattened_inner(&s, id, out.clone(), false).unwrap();
        assert!(out.is_file());
        assert_eq!(s.file(id).unwrap(), path);
        assert_eq!(w.path(), stamp);
        assert_eq!((w.info().page_count, w.info().can_undo, w.info().can_redo), (info.page_count, info.can_undo, info.can_redo));
        assert_eq!(store.recent(5)[0].path, recent[0].path);
        assert_eq!(store.recent(5).len(), recent.len());
        s.close(id);
        let _ = std::fs::remove_dir_all(&d);
    }
}
