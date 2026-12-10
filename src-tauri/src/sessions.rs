use crate::dto::ErrorDto;
use crate::udf_tab::{is_udf, open_udf, remove_temp, UdfEntry};
use pdf_core::{CoreError, DocWorker, FileStatus, OriginStamp};
use std::collections::HashMap;
use crate::store::{stamp, FileStamp};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

struct Entry {
    worker: Arc<DocWorker>,
    path: PathBuf,
    canonical: Option<PathBuf>,
    stamp: Option<FileStamp>,
    /// Araç oturumu (Böl/Birleştir/Ayır çalışma alanı): tekilleştirmeye girmez, geçmişe yazılmaz.
    tool: bool,
    owner: String,
    /// Yalnız kilit iletisi için izlenir. Bırakılan kaynaklar yeniden yüklemeye kadar listede kalabilir.
    added_sources: Vec<PathBuf>,
    previous_files: Vec<PathBuf>,
    /// UDF sekmesi: `path` `.udf` yoludur, işçi ise geçici PDF'i açar.
    udf: Option<UdfEntry>,
}

#[derive(Default)]
struct Inner {
    next_id: u32,
    data_dir: Option<PathBuf>,
    /// Işçiyi hâlâ tutan bir komut yüzünden silinemeyen geçici PDF'ler; sonraki close/open çağrılarında yeniden denenir.
    stale_temps: Vec<PathBuf>,
    docs: HashMap<u32, Entry>,
}

pub struct Sessions(Mutex<Inner>);

type Opened = (u32, Arc<DocWorker>, Option<FileStamp>);
type OpenResult = Result<Opened, OpenError>;

#[derive(Debug)]
pub(crate) struct OpenError {
    pub error: ErrorDto,
    pub other: Option<(String, u32)>,
}

impl From<ErrorDto> for OpenError {
    fn from(error: ErrorDto) -> Self {
        Self { error, other: None }
    }
}

fn same(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

impl Sessions {
    pub fn new() -> Sessions {
        Sessions(Mutex::new(Inner::default()))
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Veri klasörü; UDF geçici dosyaları `<veri>/udf-tmp` altına yazılır.
    pub fn set_data_dir(&self, dir: PathBuf) {
        self.lock().data_dir = Some(dir);
    }

    /// Bekleyen (ve varsa yeni) geçici dosyaları silmeyi dener; silinemeyenler listede kalır. Dosya işlemi kilit dışında.
    pub(crate) fn sweep_temps(&self, add: impl IntoIterator<Item = PathBuf>) {
        let mut pending = std::mem::take(&mut self.lock().stale_temps);
        pending.extend(add);
        pending.retain(|p| std::fs::remove_file(p).is_err() && p.exists());
        self.lock().stale_temps.extend(pending);
    }

    pub(crate) fn udf_dir(&self) -> Result<PathBuf, ErrorDto> {
        self.lock().data_dir.clone().ok_or_else(|| ErrorDto::code("internal"))
    }

    pub(crate) fn udf(&self, doc_id: u32) -> Option<UdfEntry> {
        self.lock().docs.get(&doc_id).and_then(|e| e.udf.clone())
    }

    /// UDF yeniden çevrildi: yeni işçi ve geçici dosya girer, eskisi bırakılır ve silinir.
    pub(crate) fn replace_worker(&self, doc_id: u32, worker: Arc<DocWorker>, udf: UdfEntry) -> Result<(), ErrorDto> {
        let (old, old_temp) = {
            let mut inner = self.lock();
            let Some(e) = inner.docs.get_mut(&doc_id).filter(|e| e.udf.is_some()) else {
                drop(inner);
                drop(worker);
                remove_temp(&udf.temp);
                return Err(ErrorDto::code("unknown_document"));
            };
            e.stamp = stamp(&udf.source);
            let old_temp = e.udf.replace(udf).map(|u| u.temp);
            (std::mem::replace(&mut e.worker, worker), old_temp)
        };
        old.close_ocr();
        old.close_estimates();
        old.set_generation(u64::MAX);
        drop(old);
        self.sweep_temps(old_temp);
        Ok(())
    }

    /// Belgeyi değiştiren komutların tek kapısı: UDF sekmesi salt okunurdur.
    pub fn get_rw(&self, doc_id: u32) -> Result<Arc<DocWorker>, ErrorDto> {
        let inner = self.lock();
        let entry = inner.docs.get(&doc_id).ok_or_else(|| ErrorDto::code("unknown_document"))?;
        if entry.udf.is_some() {
            return Err(ErrorDto::code("read_only_udf"));
        }
        Ok(entry.worker.clone())
    }

    fn find(inner: &Inner, path: &Path, canonical: Option<&Path>, owner: &str) -> Option<OpenResult> {
        let (id, entry) = inner.docs.iter().find(|(_, e)| {
            !e.tool && (same(&e.path, path) || canonical.is_some_and(|target| e.canonical.as_deref() == Some(target)))
        })?;
        Some(if entry.owner == owner {
            Ok((*id, entry.worker.clone(), entry.stamp))
        } else {
            Err(OpenError {
                error: ErrorDto::code("open_in_other_window"),
                other: Some((entry.owner.clone(), *id)),
            })
        })
    }

    pub fn open(&self, path: PathBuf, password: Option<String>, owner: &str, alive: impl Fn(&str) -> bool) -> OpenResult {
        self.open_as(path, password, owner, alive, false, || {})
    }

    /// Araç oturumları sekmelerle veya birbirleriyle birleşmez.
    pub fn open_workspace(&self, path: PathBuf, password: Option<String>, owner: &str, alive: impl Fn(&str) -> bool) -> Result<Opened, ErrorDto> {
        self.open_as(path, password, owner, alive, true, || {}).map_err(|e| e.error)
    }

    fn open_as(&self, path: PathBuf, password: Option<String>, owner: &str, alive: impl Fn(&str) -> bool, tool: bool, before_insert: impl FnOnce()) -> OpenResult {
        self.sweep_temps(None);
        let path = std::path::absolute(&path).map_err(|_| ErrorDto::code("not_found"))?;
        // Dosya sistemi çağrısı diğer pencerelerin oturum kilidini tutmasın.
        let canonical = std::fs::canonicalize(&path).ok();
        if !tool {
            if let Some(found) = Self::find(&self.lock(), &path, canonical.as_deref(), owner) {
                return found;
            }
        }
        let (worker, udf) = if !tool && is_udf(&path) {
            let dir = self.udf_dir()?;
            let (temp, udf) = open_udf(&dir, &path)?;
            match DocWorker::spawn(temp.clone(), None) {
                Ok(worker) => (Arc::new(worker), Some(udf)),
                Err(e) => {
                    remove_temp(&temp);
                    return Err(ErrorDto::from(e).into());
                }
            }
        } else {
            (Arc::new(DocWorker::spawn(path.clone(), password).map_err(ErrorDto::from)?), None)
        };
        let stamp = stamp(&path);
        before_insert();
        let mut inner = self.lock();
        // Kullanılmayan işçi bırakılır; UDF ise ikinci geçici dosya silinir.
        let discard = |worker: Arc<DocWorker>, udf: Option<UdfEntry>| {
            drop(worker);
            if let Some(u) = udf {
                remove_temp(&u.temp);
            }
        };
        if !tool {
            if let Some(found) = Self::find(&inner, &path, canonical.as_deref(), owner) {
                discard(worker, udf);
                return found;
            }
        }
        if !alive(owner) {
            discard(worker, udf);
            return Err(ErrorDto::code("unknown_document").into());
        }
        inner.next_id += 1;
        let id = inner.next_id;
        inner.docs.insert(id, Entry { worker: worker.clone(), path, canonical, stamp, tool, owner: owner.to_owned(), added_sources: Vec::new(), previous_files: Vec::new(), udf });
        Ok((id, worker, stamp))
    }

    pub fn open_recovered(
        &self, copy: PathBuf, path: PathBuf, password: Option<String>, expected: Option<OriginStamp>,
        owner: &str, alive: impl Fn(&str) -> bool,
    ) -> Result<(u32, Arc<DocWorker>, FileStatus), ErrorDto> {
        let already_open = || ErrorDto::code("recovery_already_open");
        let canonical = std::fs::canonicalize(&path).ok();
        if Self::find(&self.lock(), &path, canonical.as_deref(), owner).is_some() {
            return Err(already_open());
        }
        let worker = Arc::new(DocWorker::spawn_recovered(copy, path.clone(), password, expected).map_err(|e| match e {
            CoreError::NotFound | CoreError::PageOutOfRange | CoreError::Internal(_) => CoreError::Corrupt,
            other => other,
        })?);
        if worker.info().page_count == 0 {
            return Err(CoreError::Corrupt.into());
        }
        let external = worker.file_status()?;
        let stamp = stamp(&path);
        let mut inner = self.lock();
        if Self::find(&inner, &path, canonical.as_deref(), owner).is_some() {
            return Err(already_open());
        }
        if !alive(owner) {
            return Err(ErrorDto::code("unknown_document"));
        }
        inner.next_id += 1;
        let id = inner.next_id;
        inner.docs.insert(id, Entry { worker: worker.clone(), path, canonical, stamp, tool: false, owner: owner.to_owned(), added_sources: Vec::new(), previous_files: Vec::new(), udf: None });
        Ok((id, worker, external))
    }

    pub fn recovery_worker(&self, doc_id: u32) -> Result<Option<Arc<DocWorker>>, ErrorDto> {
        let inner = self.lock();
        let entry = inner.docs.get(&doc_id).ok_or_else(|| ErrorDto::code("unknown_document"))?;
        // UDF sekmesinde düzenleme olmadığı için kurtarma kaydı da yazılmaz.
        Ok((!entry.tool && entry.udf.is_none()).then(|| entry.worker.clone()))
    }

    /// `path`, `except` dışındaki bir sekme oturumunda açık mı (araç oturumları sayılmaz).
    pub fn open_elsewhere(&self, path: &Path, except: u32) -> bool {
        self.lock().docs.iter().any(|(id, e)| *id != except && !e.tool && same(&e.path, path))
    }

    /// `path`, `except` dışındaki bir sekmenin ana yolu ya da hâlâ tuttuğu bir kaynak dosyası mı.
    pub fn held_elsewhere(&self, path: &Path, except: u32) -> bool {
        self.lock().docs.iter().any(|(id, e)| {
            *id != except && (same(&e.path, path) || e.added_sources.iter().chain(&e.previous_files).any(|x| same(x, path)))
        })
    }

    /// `path` dosyasını açık tutan sekme işçileri (araç oturumları sayılmaz); dosya kimliğiyle eşleşir (bağlantı noktası, kısa ad).
    pub fn tab_workers_for(&self, path: &Path) -> Vec<Arc<DocWorker>> {
        // Dosya sistemi çağrıları (canonicalize) kilit dışında yapılır.
        let tabs: Vec<(PathBuf, Arc<DocWorker>)> = self.lock().docs.values().filter(|e| !e.tool).map(|e| (e.path.clone(), e.worker.clone())).collect();
        let target = std::fs::canonicalize(path).ok();
        tabs.into_iter()
            .filter(|(p, _)| same(p, path) || target.as_ref().is_some_and(|t| std::fs::canonicalize(p).is_ok_and(|c| &c == t)))
            .map(|(_, w)| w)
            .collect()
    }

    /// Oturum `path`'i sayfa eklemek için açtı mı.
    pub fn holds_added_source(&self, doc_id: u32, path: &Path) -> bool {
        self.lock().docs.get(&doc_id).is_some_and(|e| !same(&e.path, path) && e.added_sources.iter().any(|x| same(x, path)))
    }

    /// Oturumun sayfa eklemek için açtığı dosyayı not eder.
    pub fn hold(&self, doc_id: u32, path: PathBuf) {
        if let Some(e) = self.lock().docs.get_mut(&doc_id) {
            if !same(&e.path, &path) && !e.added_sources.iter().any(|x| same(x, &path)) {
                e.added_sources.push(path);
            }
        }
    }

    /// Kaydetme sonrası oturumun yolu ve damgası yeni dosyanınkine çevrilir.
    pub fn set_file(&self, doc_id: u32, path: PathBuf, stamp: Option<FileStamp>) {
        let canonical = std::fs::canonicalize(&path).ok();
        if let Some(e) = self.lock().docs.get_mut(&doc_id) {
            if !same(&e.path, &path) && !e.previous_files.iter().any(|x| same(x, &e.path)) {
                e.previous_files.push(e.path.clone());
            }
            e.path = path;
            e.canonical = canonical;
            e.stamp = stamp;
        }
    }

    /// Yeniden yükleme diğer kaynakları ve geçmişi bıraktı.
    pub fn release_extra(&self, doc_id: u32) {
        if let Some(e) = self.lock().docs.get_mut(&doc_id) {
            e.added_sources.clear();
            e.previous_files.clear();
        }
    }

    /// Açılışta kaydedilen mutlak yol ve damga; bilinmeyen id → None.
    pub fn file(&self, doc_id: u32) -> Option<(PathBuf, FileStamp)> {
        self.lock().docs.get(&doc_id).map(|e| (e.path.clone(), e.stamp.unwrap_or(FileStamp { size: 0, mtime_ms: 0 })))
    }

    pub fn get(&self, doc_id: u32) -> Result<Arc<DocWorker>, ErrorDto> {
        self.lock().docs.get(&doc_id).map(|e| e.worker.clone()).ok_or(ErrorDto { code: "unknown_document", page: None, draft: None, reason: None })
    }

    pub fn owner(&self, doc_id: u32) -> Option<String> {
        self.lock().docs.get(&doc_id).map(|entry| entry.owner.clone())
    }

    pub fn docs_of(&self, owner: &str) -> Vec<u32> {
        self.lock().docs.iter().filter_map(|(&id, entry)| (entry.owner == owner).then_some(id)).collect()
    }

    pub(crate) fn close_ocr_owned(&self, owner: &str) {
        for entry in self.lock().docs.values().filter(|entry| entry.owner == owner) {
            entry.worker.close_ocr();
        }
    }

    pub fn close_owned(&self, owner: &str) -> Vec<u32> {
        let removed = {
            let mut inner = self.lock();
            let ids: Vec<_> = inner.docs.iter().filter_map(|(&id, entry)| (entry.owner == owner).then_some(id)).collect();
            ids.into_iter().filter_map(|id| inner.docs.remove(&id).map(|entry| (id, entry))).collect::<Vec<_>>()
        };
        let closed = removed.into_iter().map(|(id, entry)| {
            entry.worker.close_ocr();
            entry.worker.close_estimates();
            entry.worker.set_generation(u64::MAX);
            let temp = entry.udf.as_ref().map(|u| u.temp.clone());
            drop(entry);
            (id, temp)
        }).collect::<Vec<_>>();
        let ids: Vec<u32> = closed.iter().map(|(id, _)| *id).collect();
        self.sweep_temps(closed.into_iter().filter_map(|(_, t)| t));
        ids
    }

    /// Bilinmeyen id sessizce yok sayılır.
    pub fn close(&self, doc_id: u32) {
        // Kilit bırakıldıktan sonra düşür: iş parçacığı birleştirme kaydı tutmasın.
        let removed = self.lock().docs.remove(&doc_id);
        // Uçuştaki render komutları worker'ı tutar: sıradaki havuz işleri baştan iptal sayılsın, sonraki belgenin ilk sayfasının önüne geçmesin.
        if let Some(e) = &removed {
            e.worker.close_ocr();
            e.worker.close_estimates();
            e.worker.set_generation(u64::MAX);
        }
        let temp = removed.as_ref().and_then(|e| e.udf.as_ref()).map(|u| u.temp.clone());
        drop(removed);
        // Geçici PDF, işçi bırakıldıktan sonra silinir.
        self.sweep_temps(temp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::ErrorDto;
    use pdf_core::CoreError;

    fn fixture(name: &str) -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures").join(name)
    }

    #[test]
    fn closed_tab_and_window_reject_estimates_on_retained_worker() {
        let sessions = Sessions::new();
        for window_close in [false, true] {
            let (id, _, _) = sessions.open(fixture("small.pdf"), None, "main", |_| true).unwrap();
            let worker = sessions.get(id).unwrap();
            if window_close {
                assert_eq!(sessions.close_owned("main"), [id]);
            } else {
                sessions.close(id);
            }
            assert_eq!(worker.estimate_size(pdf_core::CompressLevel::Light), Err(CoreError::Cancelled));
        }
    }

    #[test]
    fn open_other_owner_refused() {
        let s = Sessions::new();
        let path = fixture("small.pdf");
        let doc = s.open(path.clone(), None, "main", |_| true).unwrap().0;
        let err = s.open(path, None, "w2", |_| true).unwrap_err();
        assert_eq!(err.error.code, "open_in_other_window");
        assert_eq!(err.other, Some(("main".into(), doc)));
    }

    #[test]
    fn concurrent_open_other_owner_refused() {
        let s = Sessions::new();
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let open = |owner| {
                s.open_as(fixture("small.pdf"), None, owner, |_| true, false, || {
                    barrier.wait();
                })
            };
            let a = scope.spawn(move || open("main"));
            let b = scope.spawn(move || open("w2"));
            let (owner, opened, err) = match (a.join().unwrap(), b.join().unwrap()) {
                (Ok(opened), Err(err)) => ("main", opened, err),
                (Err(err), Ok(opened)) => ("w2", opened, err),
                result => panic!("{result:?}"),
            };
            assert_eq!(err.error.code, "open_in_other_window");
            assert_eq!(err.other, Some((owner.into(), opened.0)));
            assert_eq!(s.lock().docs.len(), 1);
        });
    }

    #[test]
    fn find_does_no_io_under_lock() {
        let s = Sessions::new();
        let path = fixture("small.pdf");
        let id = s.open(path.clone(), None, "main", |_| true).unwrap().0;
        let canonical = std::fs::canonicalize(&path).unwrap();
        let absolute = std::path::absolute(&path).unwrap();
        let upper = PathBuf::from(absolute.to_string_lossy().to_uppercase());
        let missing = path.with_file_name("missing-sessions-alias.pdf");
        assert!(!missing.exists());

        let inner = s.lock();
        assert_eq!(inner.docs[&id].canonical.as_deref(), Some(canonical.as_path()));
        let err = Sessions::find(&inner, &missing, Some(&canonical), "w2").unwrap().unwrap_err();
        assert_eq!(err.other, Some(("main".into(), id)));
        assert_eq!(Sessions::find(&inner, &upper, None, "main").unwrap().unwrap().0, id);
        assert!(Sessions::find(&inner, &missing, None, "w2").is_none());
    }

    #[test]
    fn set_file_refreshes_canonical() {
        let s = Sessions::new();
        let old = fixture("small.pdf");
        let new = fixture("report.pdf");
        let id = s.open(old.clone(), None, "main", |_| true).unwrap().0;
        let canonical = std::fs::canonicalize(&new).unwrap();
        s.set_file(id, new.clone(), stamp(&new));
        assert_eq!(s.lock().docs[&id].canonical.as_deref(), Some(canonical.as_path()));
        let err = s.open(new, None, "w2", |_| true).unwrap_err();
        assert_eq!(err.other, Some(("main".into(), id)));
        assert_ne!(s.open(old, None, "w2", |_| true).unwrap().0, id);
    }

    #[cfg(windows)]
    #[test]
    fn alias_path_refused() {
        let root = crate::testtmp::dir("sessions-alias");
        let source = root.join("real");
        std::fs::create_dir_all(&source).unwrap();
        let path = source.join("small.pdf");
        std::fs::copy(fixture("small.pdf"), &path).unwrap();
        let alias = root.join("alias");
        let output = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&alias)
            .arg(&source)
            .output()
            .unwrap();
        assert!(output.status.success());
        let s = Sessions::new();
        let id = s.open(path, None, "main", |_| true).unwrap().0;
        let err = s.open(alias.join("small.pdf"), None, "w2", |_| true).unwrap_err();
        assert_eq!(err.error.code, "open_in_other_window");
        assert_eq!(err.other, Some(("main".into(), id)));
        drop(s);
        std::fs::remove_dir(alias).unwrap();
    }

    #[test]
    fn dead_owner_not_inserted() {
        let root = crate::testtmp::dir("sessions-dead");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("small.pdf");
        std::fs::copy(fixture("small.pdf"), &path).unwrap();
        let s = Sessions::new();
        let alive = std::cell::Cell::new(true);
        let result = s.open_as(path.clone(), None, "w2", |_| alive.get(), false, || {
            alive.set(false);
            assert!(s.close_owned("w2").is_empty());
        });
        assert_eq!(result.unwrap_err().error.code, "unknown_document");
        assert!(s.docs_of("w2").is_empty());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn open_assigns_increasing_ids() {
        let s = Sessions::new();
        assert_eq!(s.open(fixture("small.pdf"), None, "main", |_| true).unwrap().0, 1);
        assert_eq!(s.open(fixture("report.pdf"), None, "main", |_| true).unwrap().0, 2);
    }
    #[test]
    fn get_unknown_is_error() {
        assert_eq!(Sessions::new().get(99).unwrap_err().code, "unknown_document");
    }
    #[test]
    fn open_error_maps_to_code() {
        assert_eq!(Sessions::new().open(fixture("corrupt.pdf"), None, "main", |_| true).unwrap_err().error.code, "corrupt");
    }
    #[test]
    fn close_removes_and_releases_file() {
        let tmp = std::env::temp_dir().join("app-sessions-close-test.pdf");
        std::fs::copy(fixture("small.pdf"), &tmp).unwrap();
        let s = Sessions::new();
        let (id, worker, _) = s.open(tmp.clone(), None, "main", |_| true).unwrap();
        drop(worker);
        s.close(id);
        assert_eq!(s.get(id).unwrap_err().code, "unknown_document");
        std::fs::remove_file(&tmp).unwrap();
        s.close(id); // ikinci kapatma hata vermez
    }
    #[test]
    fn close_cancels_queued_renders() {
        let s = Sessions::new();
        let (id, worker, _) = s.open(fixture("report.pdf"), None, "main", |_| true).unwrap();
        let hs: Vec<_> = (0..60u32).map(|i| { let w = worker.clone(); std::thread::spawn(move || w.render(i % 12, 3.0, 1)) }).collect();
        s.close(id);
        let cancelled = hs.into_iter().map(|h| h.join().unwrap()).filter(|r| matches!(r, Err(CoreError::Cancelled))).count();
        assert!(cancelled >= 20, "iptal edilen: {cancelled}");
    }
    #[test]
    fn open_same_owner_reuses() {
        let s = Sessions::new();
        let a = s.open(fixture("small.pdf"), None, "main", |_| true).unwrap().0;
        let upper = PathBuf::from(fixture("small.pdf").to_string_lossy().to_uppercase());
        assert_eq!(s.open(upper, None, "main", |_| true).unwrap().0, a);
        assert_eq!(s.open(fixture("report.pdf"), None, "main", |_| true).unwrap().0, a + 1);
    }
    #[test]
    fn password_is_passed_through() {
        let s = Sessions::new();
        assert_eq!(s.open(fixture("encrypted.pdf"), None, "main", |_| true).unwrap_err().error.code, "needs_password");
        assert_eq!(s.open(fixture("encrypted.pdf"), Some("yanlis".into()), "main", |_| true).unwrap_err().error.code, "wrong_password");
        assert!(s.open(fixture("encrypted.pdf"), Some("test123".into()), "main", |_| true).is_ok());
    }
    #[test]
    fn file_returns_absolute_path_and_stamp() {
        let s = Sessions::new();
        let (id, _, _) = s.open(fixture("small.pdf"), None, "main", |_| true).unwrap();
        let (p, st) = s.file(id).unwrap();
        assert!(p.is_absolute());
        assert_eq!(st.size, std::fs::metadata(fixture("small.pdf")).unwrap().len());
        assert!(s.file(999).is_none());
    }
    #[test]
    fn tool_sessions_owned_not_deduped() {
        let s = Sessions::new();
        let a = s.open(fixture("small.pdf"), None, "main", |_| true).unwrap().0;
        let w = s.open_workspace(fixture("small.pdf"), None, "w2", |_| true).unwrap().0;
        let w_second = s.open_workspace(fixture("small.pdf"), None, "w2", |_| true).unwrap().0;
        assert_ne!(a, w);
        assert_ne!(w, w_second);
        assert_eq!(s.owner(w).as_deref(), Some("w2"));
        assert_eq!(s.open(fixture("small.pdf"), None, "main", |_| true).unwrap().0, a);
        assert!(!s.open_elsewhere(&std::path::absolute(fixture("small.pdf")).unwrap(), a));
        let mut closed = s.close_owned("w2");
        closed.sort_unstable();
        assert_eq!(closed, [w, w_second]);
        assert!(s.get(w).is_err() && s.get(w_second).is_err());
        assert!(s.get(a).is_ok());
    }
    #[test]
    fn tool_sessions_count_for_held_elsewhere_but_not_open_elsewhere() {
        let s = Sessions::new();
        let a = std::path::absolute(fixture("small.pdf")).unwrap();
        let tab = s.open(fixture("report.pdf"), None, "main", |_| true).unwrap().0;
        s.open_workspace(fixture("small.pdf"), None, "main", |_| true).unwrap();
        assert!(s.held_elsewhere(&a, tab));
        assert!(!s.open_elsewhere(&a, tab));
    }
    #[test]
    fn open_returns_the_stored_stamp_once() {
        let s = Sessions::new();
        let (id, _, st) = s.open(fixture("small.pdf"), None, "main", |_| true).unwrap();
        assert_eq!(st.unwrap().size, s.file(id).unwrap().1.size);
        assert_eq!(s.open(fixture("small.pdf"), None, "main", |_| true).unwrap().2, st);
    }
    #[cfg(windows)]
    #[test]
    fn locked_open_maps_to_locked() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = std::env::temp_dir().join(format!("app-sessions-locked-{}.pdf", std::process::id()));
        std::fs::copy(fixture("small.pdf"), &tmp).unwrap();
        let hold = std::fs::OpenOptions::new().read(true).write(true).share_mode(0).open(&tmp).unwrap();
        assert_eq!(Sessions::new().open(tmp.clone(), None, "main", |_| true).unwrap_err().error.code, "locked");
        drop(hold);
        assert!(Sessions::new().open(tmp.clone(), None, "main", |_| true).is_ok());
        std::fs::remove_file(&tmp).unwrap();
    }
    #[test]
    fn core_errors_map_to_codes() {
        assert_eq!(ErrorDto::from(CoreError::NeedsPassword).code, "needs_password");
        assert_eq!(ErrorDto::from(CoreError::Internal("x".into())).code, "internal");
        for (e, c) in [
            (CoreError::InvalidPages, "invalid_pages"), (CoreError::TargetExists, "target_exists"), (CoreError::Locked, "locked"),
            (CoreError::DiskFull, "disk_full"), (CoreError::ReadOnly, "read_only"), (CoreError::SourceChanged, "source_changed"),
            (CoreError::VerifyFailed, "verify_failed"), (CoreError::EncryptionKeepFailed, "encryption_keep_failed"),
            (CoreError::SavedReopenFailed, "saved_reopen_failed"), (CoreError::UdfOpenFailed, "udf_open_failed"),
        ] {
            assert_eq!(ErrorDto::from(e).code, c);
        }
    }
}
