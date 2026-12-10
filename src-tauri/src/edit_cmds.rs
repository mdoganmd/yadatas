//! Sayfa düzenleme, kaydetme, çıkarma, bölme ve birleştirme komutları. Gövdeler düz işlevlerdir (birim testi için);
//! komutlar yalnızca `spawn_blocking` ile saran ince kabuklardır.
use crate::commands::page_response;
use crate::dto::{warning_codes, ApplyMarkDto, CompressLevelDto, DocInfoDto, EditLinesDto, ErrorDto, EstimateSizeDto, ExtractDto, LineEditDto, MergeDto, PageRefDto, SaveDto, SaveErrorDto, SaveOptionsDto, SourceDto, SplitDto};
use crate::recovery::Recovery;
use crate::sessions::Sessions;
use crate::store::{stamp, Lang, Store};
use pdf_core::{CoreError, DocInfo, DocWorker, FileStatus, PageRef, SaveOptions, SaveOutcome, SaveTarget};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::ipc::Response;
use tauri::{AppHandle, Manager, State};

fn internal<T>(_: T) -> ErrorDto {
    ErrorDto { code: "internal", page: None, draft: None, reason: None }
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Çıktı adlarının kökü: geçerli dosyanın adı (Kaydet sonrası yeni dosya).
fn base_of(worker: &DocWorker) -> String {
    worker.path().file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

pub(crate) fn dto(id: u32, worker: &DocWorker, info: &DocInfo) -> DocInfoDto {
    DocInfoDto::new(id, info, name_of(&worker.path()), None)
}

fn refs(pages: Vec<PageRefDto>) -> Vec<PageRef> {
    pages.into_iter().map(Into::into).collect()
}

/// Kaydetme sonrası oturumun yolu/damgası ve kalınan yer kaydı yeni dosyayı izler.
fn follow_file(sessions: &Sessions, store: &Store, id: u32, new_path: PathBuf) {
    let Some((old, _)) = sessions.file(id) else { return };
    let st = stamp(&new_path);
    sessions.set_file(id, new_path.clone(), st);
    if let Some(st) = st {
        store.moved(&old, &new_path, st);
    }
}

pub fn save_document_inner(sessions: &Sessions, store: &Store, recovery: &Recovery, doc_id: u32, path: Option<PathBuf>, clean_metadata: bool, options: Option<SaveOptionsDto>) -> Result<SaveDto, SaveErrorDto> {
    sessions.get_rw(doc_id)?;
    let options: SaveOptions = options.map(TryInto::try_into).transpose().map_err(ErrorDto::from)?.unwrap_or_default();
    let (worker, _saving) = recovery.saving(sessions, doc_id)?;
    let target = match path {
        None => None,
        Some(p) => {
            let abs = std::path::absolute(&p).map_err(|_| ErrorDto { code: "not_found", page: None, draft: None, reason: None })?;
            if sessions.open_elsewhere(&abs, doc_id) {
                return Err(ErrorDto::code("target_open").into());
            }
            Some(abs)
        }
    };
    let result = worker.save_with_options(match &target {
        None => SaveTarget::Overwrite,
        Some(t) => SaveTarget::As(t.clone()),
    }, clean_metadata, options);
    let held = target.clone().unwrap_or_else(|| worker.path());
    let saved = finish_save(sessions, store, doc_id, &worker, result).map_err(|mut e| {
        if e.code == "locked" {
            e.code = locked_by_other_tab(sessions, doc_id, &held, ErrorDto::code(e.code)).code;
        }
        e
    })?;
    let _ = recovery.discard(doc_id);
    Ok(saved)
}

/// Yer değiştirme "kilitli" diye başarısız olduysa: hedef başka bir sekmenin açık dosyasıysa `target_open`, bu belgenin kendi kaynağıysa `target_is_source`.
pub(crate) fn locked_by_other_tab(sessions: &Sessions, doc_id: u32, target: &Path, e: ErrorDto) -> ErrorDto {
    if e.code == "locked" && sessions.held_elsewhere(target, doc_id) {
        ErrorDto { code: "target_open", page: None, draft: None, reason: None }
    } else if e.code == "locked" && sessions.holds_added_source(doc_id, target) {
        ErrorDto { code: "target_is_source", page: None, draft: None, reason: None }
    } else {
        e
    }
}

/// Oturum her zaman çekirdeğin tuttuğu dosyayı (`worker.path()`) izler.
fn finish_save(
    sessions: &Sessions,
    store: &Store,
    doc_id: u32,
    worker: &DocWorker,
    result: Result<SaveOutcome, CoreError>,
) -> Result<SaveDto, SaveErrorDto> {
    match result {
        Ok(SaveOutcome::Reopened(out)) => {
            follow_file(sessions, store, doc_id, worker.path());
            Ok(SaveDto { doc: dto(doc_id, worker, &out.info), history_cleared: out.history_cleared, warnings: warning_codes(out.warnings), redaction_verified: out.redaction_verified })
        }
        Ok(SaveOutcome::PlacedNotReopened(out)) => {
            follow_file(sessions, store, doc_id, worker.path());
            Err(SaveErrorDto { warnings: warning_codes(out.warnings), ..ErrorDto::code("placed_not_reopened").into() })
        }
        Err(e) => Err(ErrorDto::from(e).into()),
    }
}

/// Çıktı adı kökü: UDF sekmesinde `.udf` kaynağının adı (geçici dosyanın 16 hex adı değil).
fn base_for(sessions: &Sessions, doc_id: u32, worker: &DocWorker) -> String {
    sessions.udf(doc_id).and_then(|u| u.source.file_stem().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| base_of(worker))
}

pub fn split_inner(worker: &DocWorker, base: String, parts: Vec<Vec<u32>>, dir: PathBuf, language: Option<Lang>) -> SplitDto {
    let rep = worker.split_named(parts, dir, base, language == Some(Lang::En));
    SplitDto {
        written: rep.written.iter().map(|p| name_of(p)).collect(),
        failed_at: rep.failed.as_ref().map(|(i, _)| *i as u32),
        error: rep.failed.map(|(_, e)| ErrorDto::from(e).code),
        warnings: warning_codes(rep.warnings),
    }
}

/// Yalnız var olan `.pdf` dosyası ya da klasör işletim sistemine verilir.
pub fn reveal_allowed(p: &Path) -> bool {
    p.is_dir() || (p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf") || e.eq_ignore_ascii_case("udf")))
}

pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, ErrorDto> + Send + 'static) -> Result<T, ErrorDto> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(internal)?
}

pub fn reload_document_inner(sessions: &Sessions, recovery: &Recovery, doc_id: u32) -> Result<DocInfoDto, ErrorDto> {
    if let Some(udf) = sessions.udf(doc_id) {
        // Çekirdeğin `reload`/`path` yolu kullanılmaz: sekme yolu geçici PDF'e dönmesin.
        return crate::udf_tab::reload_udf(sessions, doc_id, udf);
    }
    let worker = sessions.get(doc_id)?;
    let info = worker.reload()?;
    let path = worker.path();
    sessions.set_file(doc_id, path.clone(), stamp(&path));
    sessions.release_extra(doc_id);
    let _ = recovery.discard(doc_id);
    Ok(dto(doc_id, &worker, &info))
}

#[tauri::command]
pub async fn file_status(app: AppHandle, doc_id: u32) -> Result<String, ErrorDto> {
    blocking(move || {
        let sessions = app.state::<Sessions>();
        if let Some(status) = crate::udf_tab::source_status(&sessions, doc_id) {
            return Ok(status.to_owned());
        }
        let w = sessions.get(doc_id)?;
        Ok(match w.file_status()? {
            FileStatus::Same => "same",
            FileStatus::Changed => "changed",
            FileStatus::Missing => "missing",
        }.to_owned())
    }).await
}

#[tauri::command]
pub async fn reload_document(app: AppHandle, doc_id: u32) -> Result<DocInfoDto, ErrorDto> {
    blocking(move || reload_document_inner(&app.state::<Sessions>(), &app.state::<Recovery>(), doc_id)).await
}

#[tauri::command]
pub async fn edit_lines(sessions: State<'_, Sessions>, doc_id: u32, index: u32) -> Result<EditLinesDto, ErrorDto> {
    let worker = sessions.get(doc_id)?;
    blocking(move || Ok(worker.edit_lines(index)?.into())).await
}

#[tauri::command]
pub async fn edit_line(sessions: State<'_, Sessions>, doc_id: u32, index: u32, edit: LineEditDto) -> Result<ApplyMarkDto, ErrorDto> {
    let worker = sessions.get_rw(doc_id)?;
    blocking(move || {
        let result = worker.edit_line(index, edit.into())?;
        Ok(ApplyMarkDto {
            info: dto(doc_id, &worker, &result.info),
            marks: result.marks.into_iter().map(Into::into).collect(),
            dropped_history: result.dropped_history,
            behind_hidden: result.behind_hidden,
            font_warning: result.font_warning,
        })
    }).await
}

#[tauri::command]
pub async fn apply_pages(app: AppHandle, doc_id: u32, pages: Vec<PageRefDto>, identified: Option<bool>) -> Result<DocInfoDto, ErrorDto> {
    blocking(move || {
        let w = app.state::<Sessions>().get_rw(doc_id)?;
        let info = if identified.unwrap_or_else(|| pages.iter().any(|page| page.uid.is_some())) {
            let uids = pages.iter().map(|page| page.uid).collect();
            w.apply_with_uids(refs(pages), uids)?
        } else {
            w.apply(refs(pages))?
        };
        Ok(dto(doc_id, &w, &info))
    })
    .await
}

#[tauri::command]
pub async fn undo_pages(app: AppHandle, doc_id: u32) -> Result<Option<DocInfoDto>, ErrorDto> {
    blocking(move || {
        let w = app.state::<Sessions>().get_rw(doc_id)?;
        Ok(w.undo()?.map(|info| dto(doc_id, &w, &info)))
    })
    .await
}

#[tauri::command]
pub async fn redo_pages(app: AppHandle, doc_id: u32) -> Result<Option<DocInfoDto>, ErrorDto> {
    blocking(move || {
        let w = app.state::<Sessions>().get_rw(doc_id)?;
        Ok(w.redo()?.map(|info| dto(doc_id, &w, &info)))
    })
    .await
}

#[tauri::command]
pub async fn add_source(app: AppHandle, doc_id: u32, path: String, password: Option<String>) -> Result<SourceDto, ErrorDto> {
    blocking(move || {
        let w = app.state::<Sessions>().get_rw(doc_id)?;
        let sessions = app.state::<Sessions>();
        let info = w.add_source(PathBuf::from(&path), password)?;
        if let Ok(abs) = std::path::absolute(&path) {
            sessions.hold(doc_id, abs);
        }
        Ok(info.into())
    })
    .await
}

#[tauri::command]
pub async fn render_ref(app: AppHandle, doc_id: u32, source: u32, page: u32, rotation: u16, scale: f32, uid: Option<pdf_core::PageUid>) -> Result<Response, ErrorDto> {
    blocking(move || {
        let w: Arc<DocWorker> = app.state::<Sessions>().get(doc_id)?;
        Ok(page_response(&w.render_ref_with_uid(PageRef { source, page, rotation }, uid, scale)?))
    })
    .await
}

/// Kaydetme hatasına belgenin güncel bilgisi eklenir (UDF sekmesinde `.udf` adı ve `udf` alanıyla).
pub(crate) fn with_current_doc(sessions: &Sessions, doc_id: u32, mut e: SaveErrorDto) -> SaveErrorDto {
    e.doc = sessions.get(doc_id).ok().map(|w| Box::new(crate::udf_tab::doc_dto(sessions, doc_id, &w, &w.info(), None)));
    e
}

#[tauri::command]
pub async fn save_document(app: AppHandle, doc_id: u32, path: Option<String>, clean_metadata: Option<bool>, options: Option<SaveOptionsDto>) -> Result<SaveDto, SaveErrorDto> {
    tauri::async_runtime::spawn_blocking(move || {
        let sessions = app.state::<Sessions>();
        save_document_inner(&sessions, &app.state::<Store>(), &app.state::<Recovery>(), doc_id, path.map(PathBuf::from), clean_metadata.unwrap_or(false), options).map_err(|e| with_current_doc(&sessions, doc_id, e))
    }).await.map_err(|_| SaveErrorDto::from(ErrorDto::code("internal")))?
}

#[tauri::command]
pub async fn estimate_compressed_size(app: AppHandle, doc_id: u32, level: CompressLevelDto, request_id: u64) -> Result<EstimateSizeDto, ErrorDto> {
    blocking(move || {
        let worker = app.state::<Sessions>().get(doc_id)?;
        let estimate = worker.estimate_size_request(level.into(), request_id)?;
        Ok(EstimateSizeDto { request_id, bytes: estimate.bytes, plain_bytes: estimate.plain_bytes })
    }).await
}

#[tauri::command]
pub fn cancel_estimate(sessions: State<'_, Sessions>, doc_id: u32, request_id: u64) -> Result<(), ErrorDto> {
    sessions.get(doc_id)?.cancel_estimate(request_id);
    Ok(())
}

#[tauri::command]
pub async fn extract_pages(app: AppHandle, doc_id: u32, pages: Vec<PageRefDto>, dir: String, language: Option<Lang>) -> Result<ExtractDto, ErrorDto> {
    blocking(move || {
        let sessions = app.state::<Sessions>();
        let w = sessions.get(doc_id)?;
        let uids = pages.iter().map(|page| page.uid).collect();
        let (p, warnings) = w.extract_named(refs(pages), uids, PathBuf::from(dir), base_for(&sessions, doc_id, &w), language == Some(Lang::En))?;
        Ok(ExtractDto { file_name: name_of(&p), warnings: warning_codes(warnings) })
    })
    .await
}

/// Araç oturumu: geçmişe yazılmaz, tekilleştirmeye girmez; `close_document` ile kapanır.
#[tauri::command]
pub async fn open_workspace(app: AppHandle, window: tauri::Window, path: String, password: Option<String>) -> Result<DocInfoDto, ErrorDto> {
    blocking(move || {
        let (id, w, _) = app.state::<Sessions>().open_workspace(
            PathBuf::from(path), password, window.label(), |label| app.state::<crate::windows::Windows>().is_open(label),
        )?;
        Ok(dto(id, &w, &w.info()))
    })
    .await
}

#[tauri::command]
pub async fn split_pdf(app: AppHandle, doc_id: u32, parts: Vec<Vec<u32>>, dir: String, language: Option<Lang>) -> Result<SplitDto, ErrorDto> {
    blocking(move || {
        split_command_inner(&app.state::<Sessions>(), doc_id, parts, PathBuf::from(dir), language)
    })
    .await
}

/// Açık sekmede bekleyen silme veya düzeltme varsa diskteki eski kopyadan bölme yapılmaz.
pub fn split_command_inner(sessions: &Sessions, doc_id: u32, parts: Vec<Vec<u32>>, dir: PathBuf, language: Option<Lang>) -> Result<SplitDto, ErrorDto> {
    let w = sessions.get(doc_id)?;
    if let Some(error) = pending_tab_edits(sessions, &w, &[0])? {
        return Err(error.into());
    }
    Ok(split_inner(&w, base_for(sessions, doc_id, &w), parts, dir, language))
}

/// Kullanıcının yazdığı çıktı adı → `.pdf`siz kök; boş, yol ayracı ya da Windows'ta yasak karakter içeren ad reddedilir.
fn output_stem(name: &str) -> Result<&str, ErrorDto> {
    let name = name.trim();
    let n = name.len();
    let stem = if n >= 4 && name.is_char_boundary(n - 4) && name[n - 4..].eq_ignore_ascii_case(".pdf") { &name[..n - 4] } else { name };
    let stem = stem.trim_end();
    let bad = stem.is_empty()
        || stem.chars().count() > 200
        || stem.ends_with('.')
        || stem.chars().any(pdf_core::is_invalid_name_char)
        || pdf_core::is_reserved_device(stem);
    if bad {
        Err(ErrorDto { code: "invalid_name", page: None, draft: None, reason: None })
    } else {
        Ok(stem)
    }
}

/// Karar 3: seçilen girdilerden biri bir sekmede açıksa ve orada kaydedilmemiş silmesi varsa birleştirme başlamaz (diskteki silinmemiş hâl yazılırdı).
/// Aynı oturumun kendi silmesini çekirdek, işçi kuyruğunda yazmadan önce denetler.
fn pending_tab_edits(sessions: &Sessions, worker: &DocWorker, order: &[u32]) -> Result<Option<CoreError>, ErrorDto> {
    let paths = worker.source_paths()?;
    let mut correction = None;
    for &s in order {
        let Some(p) = paths.get(s as usize) else { continue };
        // Kuyruktan sorulur: sekmede sırada bekleyen bir Sil önce sonuçlanır. Kilit dışında beklenir.
        for tab in sessions.tab_workers_for(p) {
            if let Some(error) = tab.pending_merge_error()? {
                if error == CoreError::RedactPending {
                    return Ok(Some(error));
                }
                correction = Some(error);
            }
        }
    }
    Ok(correction)
}

/// Hedef çakışmayan adla (` (2)` …) çözülür; çekirdek yine de var olanın üzerine yazmaz (`target_exists`).
pub fn merge_inner(worker: &DocWorker, order: Vec<u32>, dir: &Path, name: &str) -> Result<MergeDto, ErrorDto> {
    let target = pdf_core::unique_path(dir, output_stem(name)?);
    let warnings = warning_codes(worker.merge(order, target.clone())?);
    Ok(MergeDto { file_name: name_of(&target), warnings })
}

/// `merge_pdfs` komutunun gövdesi: sekme denetimi + birleştirme.
pub fn merge_command_inner(sessions: &Sessions, doc_id: u32, order: Vec<u32>, dir: &Path, name: &str) -> Result<MergeDto, ErrorDto> {
    let w = sessions.get(doc_id)?;
    if let Some(error) = pending_tab_edits(sessions, &w, &order)? {
        return Err(error.into());
    }
    merge_inner(&w, order, dir, name)
}

#[tauri::command]
pub async fn merge_pdfs(app: AppHandle, doc_id: u32, order: Vec<u32>, dir: String, name: String) -> Result<MergeDto, ErrorDto> {
    blocking(move || {
        merge_command_inner(&app.state::<Sessions>(), doc_id, order, Path::new(&dir), &name)
    })
    .await
}

#[tauri::command]
pub async fn reveal_in_folder(path: String, open_folder: Option<bool>) -> Result<(), ErrorDto> {
    blocking(move || {
        let p = PathBuf::from(path);
        let open_folder = open_folder.unwrap_or(false);
        if !(if open_folder { p.is_dir() } else { reveal_allowed(&p) }) {
            return Err(ErrorDto { code: "not_found", page: None, draft: None, reason: None });
        }
        if open_folder {
            tauri_plugin_opener::open_path(&p, None::<&str>).map_err(internal)
        } else {
            tauri_plugin_opener::reveal_item_in_dir(&p).map_err(internal)
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures").join(name)
    }
    fn tmpdir(name: &str) -> PathBuf {
        let d = crate::testtmp::dir(&format!("editcmds-{name}"));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[cfg(windows)]
    #[test]
    fn save_survives_child_process_spawns() {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        use std::sync::Barrier;
        // CREATE_NO_WINDOW (windows özelliği açık değil, sabit elle yazıldı).
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        const ROUNDS: usize = 60;
        let d = tmpdir("save-child-spawns");
        let path = d.join("small.pdf");
        std::fs::copy(fixture("small.pdf"), &path).unwrap();
        let sessions = Sessions::new();
        let store = Store::load(d.join("data"));
        let recovery = Recovery::new(&d);
        let id = sessions.open(path, None, "main", |_| true).unwrap().0;
        let round = Barrier::new(2);

        let (saves, children) = std::thread::scope(|scope| {
            let children = scope.spawn(|| {
                (0..ROUNDS).map(|_| {
                    round.wait();
                    Command::new("cmd").args(["/C", "exit"]).creation_flags(CREATE_NO_WINDOW).output()
                }).collect::<Vec<_>>()
            });
            // Hata olsa bile diğer iş parçacığı bir sonraki turda beklemesin.
            let saves = (0..ROUNDS).map(|_| {
                round.wait();
                save_document_inner(&sessions, &store, &recovery, id, None, false, None)
            }).collect::<Vec<_>>();
            (saves, children.join().unwrap())
        });
        sessions.close(id);

        for child in children {
            assert!(child.unwrap().status.success());
        }
        for (i, saved) in saves.into_iter().enumerate() {
            assert!(saved.is_ok(), "{}. kayıt başarısız: {:?}", i + 1, saved.err());
        }
    }

    #[test]
    fn reload_refreshes_session_stamp_and_releases_added_sources() {
        let d = tmpdir("external-reload");
        let a = d.join("a.pdf");
        std::fs::copy(fixture("small.pdf"), &a).unwrap();
        let s = Sessions::new();
        let (id, w, _) = s.open(a.clone(), None, "main", |_| true).unwrap();
        let extra = std::path::absolute(fixture("report.pdf")).unwrap();
        w.add_source(extra.clone(), None).unwrap();
        s.hold(id, extra.clone());
        std::fs::write(&a, std::fs::read(fixture("report.pdf")).unwrap()).unwrap();
        let info = reload_document_inner(&s, &Recovery::new(&d), id).unwrap();
        assert_eq!(info.page_count, 100);
        assert_eq!(s.file(id).unwrap().1, stamp(&a).unwrap());
        assert!(!s.holds_added_source(id, &extra));
        drop(w);
        s.close(id);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn save_as_target_open_elsewhere_refused() {
        let d = tmpdir("target-open");
        let (a, b) = (d.join("a.pdf"), d.join("b.pdf"));
        std::fs::copy(fixture("small.pdf"), &a).unwrap();
        std::fs::copy(fixture("report.pdf"), &b).unwrap();
        let s = Sessions::new();
        let store = Store::load(d.join("data"));
        let ida = s.open(a.clone(), None, "main", |_| true).unwrap().0;
        let idb = s.open(b.clone(), None, "main", |_| true).unwrap().0;
        let before = std::fs::read(&b).unwrap();
        assert_eq!(save_document_inner(&s, &store, &Recovery::new(&d), ida, Some(b.clone()), false, None).err().unwrap().code, "target_open");
        assert_eq!(std::fs::read(&b).unwrap(), before);
        s.close(ida);
        s.close(idb);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn locked_maps_to_target_open_only_when_another_tab_holds_the_file() {
        let d = tmpdir("locked-map");
        let (a, b) = (d.join("a.pdf"), d.join("b.pdf"));
        std::fs::copy(fixture("small.pdf"), &a).unwrap();
        std::fs::copy(fixture("report.pdf"), &b).unwrap();
        let s = Sessions::new();
        let ida = s.open(a.clone(), None, "main", |_| true).unwrap().0;
        let idb = s.open(b.clone(), None, "main", |_| true).unwrap().0;
        let abs = |p: &PathBuf| std::path::absolute(p).unwrap();
        let locked = || ErrorDto { code: "locked", page: None, draft: None, reason: None };
        // b yalnız b sekmesinin: başka tutan yok, ileti `locked` kalır.
        assert_eq!(locked_by_other_tab(&s, idb, &abs(&b), locked()).code, "locked");
        // a sekmesi c'yi ek kaynak olarak tutuyor: c'ye yazan öteki sekme `target_open` görür.
        let c = d.join("c.pdf");
        s.hold(ida, abs(&c));
        assert_eq!(locked_by_other_tab(&s, idb, &abs(&c), locked()).code, "target_open");
        // başka hata kodları değişmez
        assert_eq!(locked_by_other_tab(&s, idb, &abs(&c), ErrorDto { code: "read_only", page: None, draft: None, reason: None }).code, "read_only");
        // a sekmesinin kendi kaynağı c'ye Farklı kaydet: `target_is_source`; başka sekme hâlâ `target_open` görür.
        assert_eq!(locked_by_other_tab(&s, ida, &abs(&c), locked()).code, "target_is_source");
        assert_eq!(locked_by_other_tab(&s, idb, &abs(&c), locked()).code, "target_open");
        s.close(ida);
        s.close(idb);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn save_as_onto_own_added_source_reports_target_is_source() {
        let d = tmpdir("own-source");
        let (a, c) = (d.join("a.pdf"), d.join("c.pdf"));
        std::fs::copy(fixture("small.pdf"), &a).unwrap();
        std::fs::copy(fixture("report.pdf"), &c).unwrap();
        let s = Sessions::new();
        let store = Store::load(d.join("data"));
        let ida = s.open(a.clone(), None, "main", |_| true).unwrap().0;
        let wa = s.get(ida).unwrap();
        let source = wa.add_source(c.clone(), None).unwrap().source;
        wa.apply(vec![PageRef { source: 0, page: 0, rotation: 0 }, PageRef { source, page: 0, rotation: 0 }]).unwrap();
        s.hold(ida, std::path::absolute(&c).unwrap()); // add_source komutunun yaptığı gibi
        assert_eq!(save_document_inner(&s, &store, &Recovery::new(&d), ida, Some(c.clone()), false, None).err().unwrap().code, "target_is_source");
        s.close(ida);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn save_as_back_does_not_report_old_primary_as_added_source() {
        let d = tmpdir("save-as-back-lock");
        let (a, b) = (d.join("a.pdf"), d.join("b.pdf"));
        std::fs::copy(fixture("small.pdf"), &a).unwrap();
        let s = Sessions::new();
        let store = Store::load(d.join("data"));
        let recovery = Recovery::new(&d);
        let id = s.open(a.clone(), None, "main", |_| true).unwrap().0;
        let worker = s.get(id).unwrap();
        let mut pages = pdf_core::identity(0, worker.info().page_count);
        pages[0].rotation = 90;
        worker.apply(pages).unwrap();
        drop(worker);
        save_document_inner(&s, &store, &recovery, id, Some(b), false, None).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // Okuma ve yazma paylaşılır, dosyanın yer değiştirmesi engellenir.
            let _lock = std::fs::OpenOptions::new().read(true).share_mode(1 | 2).open(&a).unwrap();
            assert_eq!(save_document_inner(&s, &store, &recovery, id, Some(a.clone()), false, None).err().unwrap().code, "locked");
        }
        assert_eq!(locked_by_other_tab(&s, id, &a, ErrorDto::code("locked")).code, "locked");
        save_document_inner(&s, &store, &recovery, id, Some(a), false, None).unwrap();
        s.close(id);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn save_as_keeps_old_file_held_and_other_tab_save_reports_target_open() {
        let d = tmpdir("held-old");
        let (a, b) = (d.join("a.pdf"), d.join("b.pdf"));
        std::fs::copy(fixture("report.pdf"), &a).unwrap();
        let s = Sessions::new();
        let store = Store::load(d.join("data"));
        let id1 = s.open(a.clone(), None, "main", |_| true).unwrap().0;
        let recovery = Recovery::new(&d);
        save_document_inner(&s, &store, &recovery, id1, Some(b.clone()), false, None).unwrap();
        let (id2, w2, _) = s.open(a.clone(), None, "main", |_| true).unwrap();
        assert_ne!(id1, id2);
        w2.apply(pdf_core::identity(0, w2.info().page_count)[..1].to_vec()).unwrap();
        let err = save_document_inner(&s, &store, &recovery, id2, None, false, None).err().unwrap();
        assert_eq!(err.code, "target_open");
        s.close(id1);
        s.close(id2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn save_as_follows_the_new_file() {
        let d = tmpdir("save-as");
        let a = d.join("a.pdf");
        std::fs::copy(fixture("report.pdf"), &a).unwrap();
        let s = Sessions::new();
        let store = Store::load(d.join("data"));
        let (id, w, st) = s.open(a.clone(), None, "main", |_| true).unwrap();
        store.opened(&std::path::absolute(&a).unwrap(), st.unwrap());
        let n = w.info().page_count;
        w.apply(pdf_core::identity(0, n)[..1].to_vec()).unwrap();
        let new = d.join("neu.pdf");
        let out = save_document_inner(&s, &store, &Recovery::new(&d), id, Some(new.clone()), false, None).unwrap();
        assert_eq!(out.doc.page_count, 1);
        assert_eq!(out.doc.file_name, "neu.pdf");
        let (p, st2) = s.file(id).unwrap();
        assert_eq!(p, std::path::absolute(&new).unwrap());
        assert_eq!(st2.size, std::fs::metadata(&new).unwrap().len());
        assert_eq!(store.recent(5)[0].path, p);
        // Yeni yol artık bu sekmeye tekilleşir.
        assert_eq!(s.open(new, None, "main", |_| true).unwrap().0, id);
        s.close(id);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn placed_not_reopened_keeps_session_on_the_worker_file() {
        // Çekirdek yeniden açma hatasında eski dosyada kalır; kancaya ulaşılamadığından hata sonucu doğrudan verilir.
        let d = tmpdir("reopen-failed");
        let a = d.join("a.pdf");
        std::fs::copy(fixture("report.pdf"), &a).unwrap();
        let s = Sessions::new();
        let store = Store::load(d.join("data"));
        let (id, w, st) = s.open(a.clone(), None, "main", |_| true).unwrap();
        let abs = std::path::absolute(&a).unwrap();
        store.opened(&abs, st.unwrap());
        store.update_position(&abs, st.unwrap(), 3, 1.5, 0.25, false).unwrap();
        let placed = SaveOutcome::PlacedNotReopened(pdf_core::SavedDocument {
            info: w.info(), history_cleared: false, warnings: vec![pdf_core::WriteWarning::CompressionFailed], redaction_verified: false,
        });
        let err = finish_save(&s, &store, id, &w, Ok(placed)).err().unwrap();
        assert_eq!(err.code, "placed_not_reopened");
        assert_eq!(serde_json::to_value(&err).unwrap()["warnings"], serde_json::json!(["compression_failed"]));
        assert_eq!(s.file(id).unwrap().0, w.path());
        assert_eq!(store.recent(5).len(), 1);
        assert_eq!(store.recent(5)[0].path, w.path());
        assert_eq!(store.recent(5)[0].page, 3);
        assert_eq!(s.open(a, None, "main", |_| true).unwrap().0, id); // eski yol aynı sekmeye tekilleşir
        s.close(id);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn reveal_accepts_only_existing_pdf_or_dir() {
        assert!(reveal_allowed(&fixture("small.pdf")));
        assert!(reveal_allowed(&std::env::temp_dir()));
        assert!(reveal_allowed(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/udf-sentetik/duz-dilekce.udf")));
        assert!(!reveal_allowed(&fixture("yok.pdf")));
        assert!(!reveal_allowed(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")));
    }

    #[test]
    fn merge_names_are_unique_validated_and_never_overwrite() {
        let d = tmpdir("merge");
        let s = Sessions::new();
        let (id, w, _) = s.open_workspace(fixture("small.pdf"), None, "main", |_| true).unwrap();
        let order = vec![0u32];
        let r = merge_inner(&w, order.clone(), &d, "birlesik.pdf").unwrap();
        assert_eq!(r.file_name, "birlesik.pdf");
        let first = std::fs::read(d.join("birlesik.pdf")).unwrap();
        let r = merge_inner(&w, order.clone(), &d, "birlesik").unwrap();
        assert_eq!(r.file_name, "birlesik (2).pdf");
        assert_eq!(std::fs::read(d.join("birlesik.pdf")).unwrap(), first);
        for bad in ["", " ", ".pdf", "a/b.pdf", "a\\b", "a:b", "a?.pdf", "x.", "CON", "nul.pdf", "Com1.txt.pdf", "LPT9", "aux.x", &"a".repeat(201)] {
            assert_eq!(merge_inner(&w, order.clone(), &d, bad).err().unwrap().code, "invalid_name", "{bad}");
        }
        for ok in ["COM0", "CONSOLE", "com10"] {
            assert!(output_stem(ok).is_ok(), "{ok}");
        }
        s.close(id);
        let _ = std::fs::remove_dir_all(&d);
    }

    fn erased_save(name: &str, clean: bool) -> (bool, bool) {
        let d = tmpdir(name);
        let a = d.join("a.pdf");
        std::fs::copy(fixture("redact_personal.pdf"), &a).unwrap();
        let s = Sessions::new();
        let store = Store::load(d.join("data"));
        let (id, w, _) = s.open(a, None, "main", |_| true).unwrap();
        // Yalnız TC numarası silinir; ad belge bilgisinde kalır ve silinmez.
        let hit = w.find(pdf_core::FindQuery::Text("28491057310".into()), 10).unwrap().hits.remove(0);
        let items = hit.rects.iter().map(|r| (hit.page, *r, pdf_core::Fill::Black)).collect();
        w.apply_draft(pdf_core::DraftOp::Add(items)).unwrap();
        w.erase().unwrap();
        let out = save_document_inner(&s, &store, &Recovery::new(&d), id, Some(d.join("b.pdf")), clean, None).unwrap();
        assert_eq!(out.doc.redacted, 0);
        let kept = DocWorker::spawn(d.join("b.pdf"), None).unwrap().properties().unwrap().title.is_some();
        s.close(id);
        let _ = std::fs::remove_dir_all(&d);
        (out.redaction_verified, kept)
    }

    #[test]
    fn clean_metadata_flag_reaches_the_core() {
        // Fixture'ın belge bilgisinde başlık var.
        assert_eq!(erased_save("save-clean", true), (true, false));
        assert_eq!(erased_save("save-keep", false), (true, true));
    }

    /// Sekmede bir alan silinir; döndürülen sekme, Birleştir'in aynı dosyayı alacağı durumdadır.
    fn erased_tab(s: &Sessions, p: &Path, drop_first_page: bool) -> u32 {
        let (tab, tw, _) = s.open(p.to_path_buf(), None, "main", |_| true).unwrap();
        let rect = pdf_core::RectPt { x: 0., y: 0., w: 100., h: 100. };
        tw.apply_draft(pdf_core::DraftOp::Add(vec![(0, rect, pdf_core::Fill::White)])).unwrap();
        tw.erase().unwrap();
        if drop_first_page {
            tw.apply(tw.pages().unwrap()[1..].to_vec()).unwrap();
            assert_eq!(tw.info().redacted, 0, "sayaç görünen sayfalara bakar; koruma ona bağlı olmamalı");
        }
        tab
    }

    fn files_in(d: &Path) -> usize {
        std::fs::read_dir(d).unwrap().count()
    }

    #[test]
    fn merge_command_blocked_when_an_open_tab_has_unsaved_erasures() {
        let d = tmpdir("merge-tab");
        let out = d.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let p = d.join("t.pdf");
        std::fs::copy(fixture("redact_personal.pdf"), &p).unwrap();
        let s = Sessions::new();
        let tab = erased_tab(&s, &p, false);
        // Girdi birinci ve ikinci sırada; aynı dosya. Komutun gövdesi çağrılır.
        let (id1, _, _) = s.open_workspace(p.clone(), None, "main", |_| true).unwrap();
        assert_eq!(merge_command_inner(&s, id1, vec![0], &out, "m").err().unwrap().code, "redact_pending");
        let (id2, w2, _) = s.open_workspace(fixture("small.pdf"), None, "main", |_| true).unwrap();
        w2.add_source(p.clone(), None).unwrap();
        assert_eq!(merge_command_inner(&s, id2, vec![0, 1], &out, "m").err().unwrap().code, "redact_pending");
        assert_eq!(files_in(&out), 0);
        // Silinmiş sekme seçilmediyse engel yok.
        assert!(merge_command_inner(&s, id2, vec![0], &out, "ok").is_ok());
        for id in [tab, id1, id2] {
            s.close(id);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn merge_and_split_commands_distinguish_corrections_from_pending_redactions() {
        let d = tmpdir("merge-corrected-tab");
        let s = Sessions::new();
        let p = fixture("edit_basic.pdf");
        let (tab, tw, _) = s.open(p.clone(), None, "main", |_| true).unwrap();
        let (id, _, _) = s.open_workspace(p, None, "main", |_| true).unwrap();
        let lines = tw.edit_lines(0).unwrap().lines;
        let line = lines.iter().find(|l| l.text == "Times satiri").unwrap();
        tw.edit_line(0, pdf_core::LineEdit {
            line: line.rect, text: "Yeni".into(), font: line.nearest, original: None,
            size: line.size, bold: line.bold, italic: line.italic, color: line.color,
        }).unwrap();
        assert_eq!(merge_command_inner(&s, id, vec![0], &d, "m").err().unwrap().code, "edit_pending");
        assert_eq!(split_command_inner(&s, id, vec![vec![0]], d.clone(), None).err().unwrap().code, "edit_pending");
        let other = lines.iter().find(|l| l.text == "Helvetica satiri").unwrap();
        tw.apply_draft(pdf_core::DraftOp::Add(vec![(0, other.rect, pdf_core::Fill::White)])).unwrap();
        tw.erase().unwrap();
        assert_eq!(merge_command_inner(&s, id, vec![0], &d, "m").err().unwrap().code, "redact_pending");
        assert_eq!(split_command_inner(&s, id, vec![vec![0]], d.clone(), None).err().unwrap().code, "redact_pending");
        assert_eq!(files_in(&d), 0);
        for x in [tab, id] {
            s.close(x);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn split_command_blocked_when_an_open_tab_has_unsaved_erasures() {
        let d = tmpdir("split-tab");
        let out = d.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let p = d.join("t.pdf");
        std::fs::copy(fixture("redact_personal.pdf"), &p).unwrap();
        let s = Sessions::new();
        let tab = erased_tab(&s, &p, false);
        let (id, _, _) = s.open_workspace(p.clone(), None, "main", |_| true).unwrap();
        assert_eq!(split_command_inner(&s, id, vec![vec![0]], out.clone(), None).err().unwrap().code, "redact_pending");
        assert_eq!(files_in(&out), 0);
        // Silmesi olmayan dosya bölünür.
        let (other, _, _) = s.open_workspace(fixture("small.pdf"), None, "main", |_| true).unwrap();
        assert!(split_command_inner(&s, other, vec![vec![0]], out.clone(), None).unwrap().failed_at.is_none());
        for x in [tab, id, other] {
            s.close(x);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn merge_blocked_after_erased_page_is_removed_from_the_tab() {
        let d = tmpdir("merge-removed");
        let out = d.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let p = d.join("t.pdf");
        std::fs::copy(fixture("redact_personal.pdf"), &p).unwrap();
        let s = Sessions::new();
        let tab = erased_tab(&s, &p, true);
        let (id, _, _) = s.open_workspace(p, None, "main", |_| true).unwrap();
        assert_eq!(merge_command_inner(&s, id, vec![0], &out, "m").err().unwrap().code, "redact_pending");
        assert_eq!(files_in(&out), 0);
        s.close(tab);
        s.close(id);
        let _ = std::fs::remove_dir_all(&d);
    }

    // Aynı dosyaya başka yoldan (bağlantı noktası) gelen Birleştir de sekmenin silmesini görür; yönetici hakkı gerekmez.
    #[test]
    fn merge_blocked_through_a_junction_alias() {
        let d = tmpdir("merge-junction");
        let (real, link, out) = (d.join("real"), d.join("link"), d.join("out"));
        for x in [&real, &out] {
            std::fs::create_dir_all(x).unwrap();
        }
        std::fs::copy(fixture("redact_personal.pdf"), real.join("t.pdf")).unwrap();
        let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&real).output().unwrap().status.success();
        assert!(made, "mklink /J başarısız");
        let s = Sessions::new();
        let tab = erased_tab(&s, &real.join("t.pdf"), false);
        let (id, _, _) = s.open_workspace(link.join("t.pdf"), None, "main", |_| true).unwrap();
        assert_eq!(merge_command_inner(&s, id, vec![0], &out, "m").err().unwrap().code, "redact_pending");
        assert_eq!(files_in(&out), 0);
        s.close(tab);
        s.close(id);
        let _ = std::process::Command::new("cmd").args(["/C", "rmdir"]).arg(&link).output();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn merge_blocked_with_pending_redactions() {
        let d = tmpdir("merge-redacted");
        let s = Sessions::new();
        let (id, w, _) = s.open_workspace(fixture("redact_personal.pdf"), None, "main", |_| true).unwrap();
        let rect = pdf_core::RectPt { x: 0., y: 0., w: 100., h: 100. };
        w.apply_draft(pdf_core::DraftOp::Add(vec![(0, rect, pdf_core::Fill::White)])).unwrap();
        // Taslak yetmez; yalnız silinmiş (dosyaya yazılmamış) yer engeller.
        assert!(merge_inner(&w, vec![0], &d, "a").is_ok());
        w.erase().unwrap();
        assert!(w.info().redacted > 0);
        assert_eq!(merge_inner(&w, vec![0], &d, "b").err().unwrap().code, "redact_pending");
        assert!(!d.join("b.pdf").exists());
        s.close(id);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn split_reports_names_and_failure_code() {
        let d = tmpdir("split");
        let s = Sessions::new();
        let (id, w, _) = s.open(fixture("report.pdf"), None, "main", |_| true).unwrap();
        let r = split_inner(&w, base_of(&w), vec![vec![0], vec![1]], d.clone(), Some(Lang::Tr));
        assert_eq!(r.written, ["report_1.pdf", "report_2.pdf"]);
        assert_eq!((r.written.len(), r.failed_at, r.error), (2, None, None));
        assert!(r.written.iter().all(|n| n.ends_with(".pdf") && !n.contains(std::path::MAIN_SEPARATOR)));
        let english_dir = d.join("en");
        std::fs::create_dir(&english_dir).unwrap();
        let english = split_inner(&w, base_of(&w), vec![vec![0], vec![1]], english_dir, Some(Lang::En));
        assert_eq!(english.written, ["report_1.pdf", "report_2.pdf"]);
        let bad = split_inner(&w, base_of(&w), vec![vec![0], vec![9999]], d.clone(), None);
        assert_eq!((bad.written.len(), bad.failed_at, bad.error), (1, Some(1), Some("invalid_pages")));
        s.close(id);
        let _ = std::fs::remove_dir_all(&d);
    }
}
