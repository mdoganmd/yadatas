use crate::dto::{ErrorDto, RecoveryItemDto, RecoveryOpenDto, RecoveryWriteDto};
use crate::edit_cmds::{blocking, dto};
use crate::sessions::Sessions;
use crate::store::{Settings, SettingsPatch, Store};
use crate::windows::Windows;
use pdf_core::{CoreError, DocWorker, FileStatus, OriginStamp, RecoveryOutcome};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager, Window};

pub(crate) const DAY: u64 = 86_400_000;
pub(crate) const WEEK: u64 = 7 * DAY;
static ID_COUNTER: AtomicU32 = AtomicU32::new(0);

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    version: u32,
    original: PathBuf,
    pdf: String,
    saved_at: u64,
    edited_at: u64,
    rev: u64,
    page: u32,
    encrypted: bool,
    stamp: Option<Stamp>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stamp {
    size: u64,
    mtime_ns: Option<u64>,
}

#[derive(Default)]
struct Entry {
    id: Option<String>,
    gen: u64,
    seq: u64,
    saving: usize,
    writing: bool,
}

#[derive(Default)]
pub(crate) struct Inner {
    /// Bu süreçte açık bir Markdown sekmesine bağlı kayıtlar: listelenmez, silinmez, süpürülmez.
    pub(crate) md_bound: HashSet<String>,
    /// Bu süreçte silinmiş md kimlikleri: geç gelen yazım kaydı geri getirmez.
    pub(crate) md_discarded: HashSet<String>,
    docs: HashMap<u32, Arc<Mutex<Entry>>>,
    active: HashSet<String>,
    opening: HashMap<String, Arc<AtomicBool>>,
}

impl Inner {
    fn invalidate_open(&self, id: &str) {
        if let Some(attempt) = self.opening.get(id) {
            attempt.store(true, Ordering::Relaxed);
        }
    }

    fn is_bound(&self, id: &str) -> bool {
        self.docs
            .values()
            .any(|entry| lock(entry).id.as_deref() == Some(id))
    }
}

pub struct Recovery {
    pub(crate) dir: PathBuf,
    // Depo işlemleri belge kilidinden önce iç kilidi alır; PDF yazımı ikisini de bırakır.
    pub(crate) inner: Mutex<Inner>,
}

pub(crate) struct Saving(Arc<Mutex<Entry>>);

impl Drop for Saving {
    fn drop(&mut self) {
        lock(&self.0).saving -= 1;
    }
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn now_ms() -> u64 {
    millis(SystemTime::now())
}

fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(crate) fn expired(at: u64, now: u64) -> bool {
    now.saturating_sub(at) >= WEEK || at.saturating_sub(now) > DAY
}

pub(crate) fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn pdf_version(name: &str, id: &str) -> Option<(u64, u64)> {
    let (gen, seq) = name
        .strip_prefix(id)?
        .strip_prefix('.')?
        .strip_suffix(".pdf")?
        .split_once('.')?;
    if gen.is_empty()
        || seq.is_empty()
        || !gen.bytes().chain(seq.bytes()).all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some((gen.parse().ok()?, seq.parse().ok()?))
}

fn belongs(name: &str, id: &str) -> bool {
    name.trim_start_matches('.')
        .strip_prefix(id)
        .is_some_and(|rest| rest.starts_with('.'))
}

fn active_temp(name: &str, active: &HashSet<String>) -> bool {
    name.starts_with('.')
        && name.ends_with(".tmp")
        && active.iter().any(|pdf| {
            let stem = pdf.trim_end_matches(".pdf");
            name[1..]
                .strip_prefix(stem)
                .is_some_and(|rest| rest.starts_with('.'))
        })
}

pub(crate) fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub(crate) fn io_error(e: io::Error) -> ErrorDto {
    pdf_core::file_io_error(&e).into()
}

type RecoveryResult<T> = Result<T, ErrorDto>;

impl Recovery {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("recovery"),
            inner: Mutex::default(),
        }
    }

    pub(crate) fn saving(
        &self,
        sessions: &Sessions,
        doc: u32,
    ) -> RecoveryResult<(Arc<DocWorker>, Saving)> {
        let mut inner = lock(&self.inner);
        let worker = sessions.get(doc)?;
        let entry = inner.docs.entry(doc).or_default().clone();
        lock(&entry).saving += 1;
        Ok((worker, Saving(entry)))
    }

    pub(crate) fn new_id(&self, inner: &Inner) -> io::Result<String> {
        loop {
            let time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as u64;
            let n = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
            let id = format!("{time:016x}{:08x}{n:08x}", std::process::id());
            if !inner.is_bound(&id)
                && !inner.opening.contains_key(&id)
                && !self.names()?.iter().any(|name| belongs(name, &id))
            {
                return Ok(id);
            }
        }
    }

    fn names(&self) -> io::Result<Vec<String>> {
        let entries = match fs::read_dir(&self.dir) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            result => result?,
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry?;
            if entry.file_type().is_ok_and(|kind| kind.is_file()) {
                if let Ok(name) = entry.file_name().into_string() {
                    names.push(name);
                }
            }
        }
        Ok(names)
    }

    fn read_metadata(&self, id: &str) -> RecoveryResult<Metadata> {
        let bytes = fs::read(self.dir.join(format!("{id}.json"))).map_err(io_error)?;
        serde_json::from_slice(&bytes).map_err(|_| CoreError::Corrupt.into())
    }

    fn read_info(&self, id: &str) -> RecoveryResult<Metadata> {
        let m = self.read_metadata(id)?;
        if m.version != 1 || !m.original.is_absolute() || pdf_version(&m.pdf, id).is_none() {
            return Err(CoreError::Corrupt.into());
        }
        Ok(m)
    }

    fn publish(&self, id: &str, info: &Metadata) -> io::Result<()> {
        let target = self.dir.join(format!("{id}.json"));
        let temp = target.with_extension("json.tmp");
        let result = (|| {
            let data = serde_json::to_vec(info).map_err(io::Error::other)?;
            {
                let mut file = fs::File::options()
                    .create_new(true)
                    .write(true)
                    .open(&temp)?;
                file.write_all(&data)?;
                file.sync_all()?;
            }
            fs::rename(&temp, target)
        })();
        if result.is_err() {
            let _ = remove(&temp);
        }
        result
    }

    pub(crate) fn write(
        &self,
        sessions: &Sessions,
        store: &Store,
        doc: u32,
        rev: u64,
        edited_at: u64,
        page: u32,
    ) -> RecoveryResult<RecoveryWriteDto> {
        self.write_with(sessions, store, doc, rev, edited_at, page, || {})
    }

    #[allow(clippy::too_many_arguments)]
    fn write_with(
        &self,
        sessions: &Sessions,
        store: &Store,
        doc: u32,
        rev: u64,
        edited_at: u64,
        page: u32,
        before_publish: impl FnOnce(),
    ) -> RecoveryResult<RecoveryWriteDto> {
        use RecoveryWriteDto::{Mixed, Skipped, Written};
        let (entry, worker, id, gen, pdf) = {
            let mut inner = lock(&self.inner);
            if !store.auto_recovery() {
                return Ok(Skipped);
            }
            let Some(worker) = sessions.recovery_worker(doc)? else {
                return Ok(Skipped);
            };
            let entry = inner.docs.entry(doc).or_default().clone();
            let mut state = lock(&entry);
            if state.saving > 0 || state.writing {
                return Ok(Skipped);
            }
            let id = match &state.id {
                Some(id) => id.clone(),
                None => {
                    // Kimlik denetimi kendi belge kilidini yeniden almamalı.
                    drop(state);
                    let id = self.new_id(&inner).map_err(io_error)?;
                    state = lock(&entry);
                    state.id = Some(id.clone());
                    id
                }
            };
            fs::create_dir_all(&self.dir).map_err(io_error)?;
            let gen = state.gen;
            let pdf = loop {
                state.seq += 1;
                let pdf = format!("{id}.{gen}.{}.pdf", state.seq);
                if !self.dir.join(&pdf).try_exists().map_err(io_error)? {
                    break pdf;
                }
            };
            state.writing = true;
            inner.active.insert(pdf.clone());
            drop(state);
            (entry, worker, id, gen, pdf)
        };

        let target = self.dir.join(&pdf);
        let original = worker.path();
        let stamp = worker.origin_stamp().map(|s| Stamp {
            size: s.size,
            mtime_ns: s.mtime_ns,
        });
        let written = worker.write_recovery(target.clone());
        before_publish();

        let mut inner = lock(&self.inner);
        inner.active.remove(&pdf);
        let mut state = lock(&entry);
        state.writing = false;
        if state.gen != gen {
            let _ = remove(&target);
            return Ok(Skipped);
        }
        let encrypted = match written? {
            RecoveryOutcome::Written { encrypted, .. } => encrypted,
            RecoveryOutcome::MixedEncryption => {
                let _ = self.discard_locked(&inner, &mut state);
                return Ok(Mixed);
            }
        };
        let old = self.read_info(&id).ok();
        let info = Metadata {
            version: 1,
            original,
            pdf,
            saved_at: now_ms(),
            edited_at,
            rev,
            page,
            encrypted,
            stamp,
        };
        if let Err(error) = self.publish(&id, &info) {
            let _ = remove(&target);
            return Err(io_error(error));
        }
        if let Some(old) = old {
            let _ = remove(&self.dir.join(old.pdf));
        }
        Ok(Written)
    }

    fn remove_matching(&self, inner: &Inner, matches: impl Fn(&str) -> bool) -> io::Result<()> {
        let (pointers, files): (Vec<_>, Vec<_>) = self
            .names()?
            .into_iter()
            .filter(|name| matches(name))
            .partition(|name| name.ends_with(".json"));
        // Kilitli PDF, bilgi dosyası kaldırılınca listede görünmez.
        let mut first_error = None;
        for name in pointers {
            if let Err(e) = remove(&self.dir.join(name)) {
                first_error.get_or_insert(e);
            }
        }
        for name in files {
            if active_temp(&name, &inner.active) {
                continue;
            }
            if let Err(e) = remove(&self.dir.join(name)) {
                first_error.get_or_insert(e);
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    fn discard_locked(&self, inner: &Inner, state: &mut Entry) -> io::Result<()> {
        state.gen += 1;
        if let Some(id) = &state.id {
            inner.invalidate_open(id);
            self.remove_matching(inner, |name| belongs(name, id))?;
        }
        Ok(())
    }

    pub(crate) fn discard(&self, doc: u32) -> RecoveryResult<()> {
        let inner = lock(&self.inner);
        if let Some(entry) = inner.docs.get(&doc) {
            self.discard_locked(&inner, &mut lock(entry))
                .map_err(io_error)?;
        }
        Ok(())
    }

    pub(crate) fn close(&self, sessions: &Sessions, doc: u32) {
        let mut inner = lock(&self.inner);
        if let Some(entry) = inner.docs.remove(&doc) {
            let _ = self.discard_locked(&inner, &mut lock(&entry));
        }
        sessions.close(doc);
    }

    pub(crate) fn discard_docs(&self, ids: &[u32]) {
        let inner = lock(&self.inner);
        for id in ids {
            if let Some(entry) = inner.docs.get(id) {
                let _ = self.discard_locked(&inner, &mut lock(entry));
            }
        }
    }

    pub(crate) fn forget_docs(&self, ids: &[u32]) {
        let mut inner = lock(&self.inner);
        for id in ids {
            if let Some(entry) = inner.docs.remove(id) {
                // Uçuştaki yazım mevcut kurtarma kopyasının yerini almamalı.
                lock(&entry).gen += 1;
            }
        }
    }

    fn clear_all(&self, inner: &Inner) -> io::Result<()> {
        let md = self.md_clear();
        for attempt in inner.opening.values() {
            attempt.store(true, Ordering::Relaxed);
        }
        for entry in inner.docs.values() {
            lock(entry).gen += 1;
        }
        self.remove_matching(inner, |_| true).and(md)
    }

    pub(crate) fn set_settings(
        &self,
        store: &Store,
        patch: SettingsPatch,
        notify: impl FnOnce(&Settings),
    ) -> RecoveryResult<Settings> {
        let inner = lock(&self.inner);
        let was_enabled = store.auto_recovery();
        let merged = store.update(patch).map_err(io_error)?;
        let cleanup = if was_enabled && !merged.auto_recovery {
            self.clear_all(&inner).map_err(io_error)
        } else {
            Ok(())
        };
        // Kopya silinemese de yazılan ayar pencerelere ulaşmalı.
        notify(&merged);
        cleanup.map(|()| merged)
    }

    pub(crate) fn delete(&self, id: &str) -> RecoveryResult<()> {
        if !valid_id(id) {
            return Err(CoreError::NotFound.into());
        }
        let inner = lock(&self.inner);
        if inner.md_bound.contains(id) {
            return Ok(());
        }
        let md = self.md_remove(id);
        inner.invalidate_open(id);
        for entry in inner.docs.values() {
            let mut state = lock(entry);
            if state.id.as_deref() == Some(id) {
                return self.discard_locked(&inner, &mut state).map_err(io_error);
            }
        }
        md.map_err(io_error)?;
        self.remove_matching(&inner, |name| belongs(name, id))
            .map_err(io_error)
    }

    pub(crate) fn sweep_startup(&self) {
        let _ = self.sweep(now_ms(), |_, _| {});
        let _ = self.md_sweep(now_ms());
    }

    fn sweep(
        &self,
        now: u64,
        mut visit: impl FnMut(&str, Result<Metadata, u64>),
    ) -> RecoveryResult<()> {
        let inner = lock(&self.inner);
        match fs::metadata(&self.dir) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            result => {
                result.map_err(io_error)?;
            }
        }
        let names = self.names().map_err(io_error)?;
        let all: HashSet<_> = names.iter().map(String::as_str).collect();
        let mut referenced = HashSet::new();
        let mut unreadable = HashSet::new();
        for name in &names {
            let Some(id) = name.strip_suffix(".json").filter(|id| valid_id(id)) else {
                continue;
            };
            let path = self.dir.join(name);
            let info = match self.read_metadata(id) {
                Ok(info) if pdf_version(&info.pdf, id).is_none() => {
                    let _ = remove(&path);
                    continue;
                }
                Ok(info) if info.version == 1 && info.original.is_absolute() => info,
                _ => {
                    let Ok(edited_at) = fs::metadata(&path).and_then(|m| m.modified()).map(millis)
                    else {
                        // Tarih okunamadı: kopya yetim sayılıp silinmesin, sonraki süpürme yeniden dener.
                        unreadable.insert(id);
                        continue;
                    };
                    if expired(edited_at, now)
                        || !names.iter().any(|name| pdf_version(name, id).is_some())
                    {
                        let _ = remove(&path);
                    } else {
                        unreadable.insert(id);
                        if !inner.is_bound(id) {
                            visit(id, Err(edited_at));
                        }
                    }
                    continue;
                }
            };
            if expired(info.saved_at, now) || !all.contains(info.pdf.as_str()) {
                let _ = remove(&path);
                continue;
            }
            referenced.insert(info.pdf.clone());
            if !inner.is_bound(id) {
                visit(id, Ok(info));
            }
        }
        for name in &names {
            let unreadable_pair = name
                .split_once('.')
                .is_some_and(|(id, _)| unreadable.contains(id));
            let orphan_pdf = name.ends_with(".pdf")
                && !unreadable_pair
                && !referenced.contains(name)
                && !inner.active.contains(name);
            if orphan_pdf || (name.ends_with(".tmp") && !active_temp(name, &inner.active)) {
                let _ = remove(&self.dir.join(name));
            }
        }
        Ok(())
    }

    pub(crate) fn list(&self, now: u64) -> RecoveryResult<Vec<RecoveryItemDto>> {
        let mut candidates = Vec::new();
        self.sweep(now, |id, candidate| {
            candidates.push((id.to_owned(), candidate))
        })?;
        let mut items = Vec::new();
        for (id, candidate) in candidates {
            let item = match candidate {
                Ok(info) => {
                    let pdf = self.dir.join(&info.pdf);
                    let probe = pdf_core::probe_recovery_pdf(&pdf);
                    if !pdf.is_file() {
                        continue;
                    }
                    let (broken, encrypted) = match probe {
                        Ok(true) => (false, true),
                        Ok(false) => (false, info.encrypted),
                        Err(_) => (true, info.encrypted),
                    };
                    RecoveryItemDto::new(&id, info.original, info.edited_at, encrypted, broken)
                }
                Err(edited_at) => RecoveryItemDto::broken(&id, edited_at),
            };
            items.push(item);
        }
        items.extend(self.md_sweep(now).unwrap_or_default());
        let inner = lock(&self.inner);
        items.retain(|item| !inner.is_bound(&item.id));
        drop(inner);
        items.sort_by(|a, b| b.edited_at.cmp(&a.edited_at).then_with(|| a.id.cmp(&b.id)));
        Ok(items)
    }

    fn open(
        &self,
        sessions: &Sessions,
        id: &str,
        password: Option<String>,
        owner: &str,
        alive: impl Fn(&str) -> bool,
    ) -> RecoveryResult<RecoveryOpenDto> {
        self.open_with(sessions, id, password, (owner, alive), || {})
    }

    fn open_with(
        &self,
        sessions: &Sessions,
        id: &str,
        password: Option<String>,
        (owner, alive): (&str, impl Fn(&str) -> bool),
        before_bind: impl FnOnce(),
    ) -> RecoveryResult<RecoveryOpenDto> {
        if !valid_id(id) {
            return Err(CoreError::NotFound.into());
        }
        let attempt = {
            let mut inner = lock(&self.inner);
            if inner.is_bound(id) {
                return Err(ErrorDto::code("recovery_already_open"));
            }
            inner.opening.entry(id.to_owned()).or_default().clone()
        };
        let opened = (|| {
            let info = self.read_info(id)?;
            let pdf = self.dir.join(&info.pdf);
            let expected = info.stamp.as_ref().map(|s| OriginStamp {
                size: s.size,
                mtime_ns: s.mtime_ns,
            });
            let (doc_id, worker, external) =
                sessions.open_recovered(pdf, info.original.clone(), password, expected, owner, alive)?;
            before_bind();
            Ok::<_, ErrorDto>((info, doc_id, worker, external))
        })();

        let mut inner = lock(&self.inner);
        let invalidated = attempt.load(Ordering::Relaxed);
        if Arc::strong_count(&attempt) == 2 {
            inner.opening.remove(id);
        }
        drop(attempt);
        let (info, doc_id, worker, external) = opened?;
        // Silme başarısız olsa bile açılışın eski kopyayı bağlamasını önle.
        let error = if sessions.owner(doc_id).is_none() {
            Some(ErrorDto::code("unknown_document"))
        } else if invalidated || !self.dir.join(format!("{id}.json")).is_file() {
            Some(CoreError::NotFound.into())
        } else if !self.dir.join(&info.pdf).is_file() {
            Some(CoreError::Corrupt.into())
        } else if inner.is_bound(id) {
            Some(ErrorDto::code("recovery_already_open"))
        } else {
            None
        };
        if let Some(error) = error {
            drop(inner);
            sessions.close(doc_id);
            return Err(error);
        }
        let (gen, seq) = pdf_version(&info.pdf, id).expect("doğrulanmış kurtarma dosyası");
        inner.docs.insert(
            doc_id,
            Arc::new(Mutex::new(Entry {
                id: Some(id.to_owned()),
                gen,
                seq,
                ..Entry::default()
            })),
        );
        drop(inner);
        let doc = dto(doc_id, &worker, &worker.info());
        let resume_page = info.page.clamp(1, doc.page_count);
        Ok(RecoveryOpenDto {
            doc,
            path: info.original,
            external: match external {
                FileStatus::Same => "same",
                FileStatus::Changed => "changed",
                FileStatus::Missing => "missing",
            },
            resume_page,
        })
    }
}

#[tauri::command]
pub async fn recovery_write(
    app: AppHandle,
    doc_id: u32,
    rev: u64,
    edited_at: u64,
    page: u32,
) -> RecoveryResult<RecoveryWriteDto> {
    blocking(move || {
        app.state::<Recovery>().write(
            &app.state::<Sessions>(),
            &app.state::<Store>(),
            doc_id,
            rev,
            edited_at,
            page,
        )
    })
    .await
}

#[tauri::command]
pub async fn recovery_list(app: AppHandle, window: Window) -> RecoveryResult<Vec<RecoveryItemDto>> {
    blocking(move || crate::commands::main_only(window.label(), || Some(app.state::<Recovery>().list(now_ms()))).unwrap_or_else(|| Ok(Vec::new()))).await
}

#[tauri::command]
pub async fn recovery_open(
    app: AppHandle,
    window: Window,
    id: String,
    password: Option<String>,
) -> RecoveryResult<RecoveryOpenDto> {
    blocking(move || {
        app.state::<Recovery>()
            .open(&app.state::<Sessions>(), &id, password, window.label(), |label| app.state::<Windows>().is_open(label))
    })
    .await
}

#[tauri::command]
pub async fn recovery_delete(app: AppHandle, id: String) -> RecoveryResult<()> {
    blocking(move || app.state::<Recovery>().delete(&id)).await
}

#[tauri::command]
pub async fn recovery_discard_open(app: AppHandle, window: Window) -> RecoveryResult<()> {
    blocking(move || {
        let ids = app.state::<Sessions>().docs_of(window.label());
        app.state::<Recovery>().discard_docs(&ids);
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::close_document_inner;
    use crate::edit_cmds::{reload_document_inner, save_document_inner};
    use crate::redact_cmds::erase_inner;

    const PASSWORD: &str = "test123";
    const NOW: u64 = 2 * WEEK;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../tests/fixtures")
            .join(name)
    }

    fn setup() -> (PathBuf, Store, Recovery) {
        let root = crate::testtmp::dir("recovery");
        let store = Store::load(root.clone());
        let recovery = Recovery::new(&root);
        (root, store, recovery)
    }

    fn enable(store: &Store, recovery: &Recovery) {
        set_auto_recovery(store, recovery, true);
    }

    fn set_auto_recovery(store: &Store, recovery: &Recovery, enabled: bool) {
        recovery.set_settings(
            store,
            SettingsPatch { auto_recovery: Some(enabled), ..SettingsPatch::default() },
            |_| {},
        ).unwrap();
    }

    fn entries(recovery: &Recovery) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&recovery.dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn seed(recovery: &Recovery, id: &str, name: &str, saved_at: u64) -> Metadata {
        fs::create_dir_all(&recovery.dir).unwrap();
        let original = fixture(name);
        let pdf = format!("{id}.0.1.pdf");
        fs::copy(&original, recovery.dir.join(&pdf)).unwrap();
        let m = Metadata {
            version: 1,
            original,
            pdf,
            saved_at,
            edited_at: 1234,
            rev: 23,
            page: 1,
            encrypted: false,
            stamp: None,
        };
        recovery.publish(id, &m).unwrap();
        m
    }

    fn bound_id(recovery: &Recovery, doc: u32) -> String {
        lock(&lock(&recovery.inner).docs[&doc]).id.clone().unwrap()
    }

    #[cfg(windows)]
    fn hold_without_delete(path: &Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;

        fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(path)
            .unwrap()
    }

    fn copy_original(root: &Path, name: &str) -> PathBuf {
        fs::create_dir_all(root).unwrap();
        let p = root.join(name);
        fs::copy(fixture(name), &p).unwrap();
        p
    }

    fn erase_draft(sessions: &Sessions, doc: u32) {
        use pdf_core::{DraftOp, Fill, FindQuery};
        let w = sessions.get(doc).unwrap();
        let hit = w
            .find(FindQuery::Text("28491057310".into()), 10)
            .unwrap()
            .hits
            .remove(0);
        w.apply_draft(DraftOp::Add(
            hit.rects
                .into_iter()
                .map(|r| (hit.page, r, Fill::Black))
                .collect(),
        ))
        .unwrap();
    }

    #[test]
    fn discard_owned_keeps_other_windows() {
        let (_, store, recovery) = setup();
        enable(&store, &recovery);
        let sessions = Sessions::new();
        let a = sessions.open(fixture("small.pdf"), None, "main", |_| true).unwrap().0;
        let b = sessions.open(fixture("report.pdf"), None, "w2", |_| true).unwrap().0;
        for doc in [a, b] {
            assert_eq!(recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap(), RecoveryWriteDto::Written);
        }
        let kept = bound_id(&recovery, b);
        recovery.discard_docs(&sessions.docs_of("main"));
        assert_eq!(entries(&recovery).len(), 2);
        assert!(recovery.read_info(&kept).is_ok());
    }

    #[test]
    fn destroyed_window_closes_sessions_keeps_copies() {
        let (_, store, recovery) = setup();
        enable(&store, &recovery);
        let sessions = Sessions::new();
        let doc = sessions.open(fixture("small.pdf"), None, "w2", |_| true).unwrap().0;
        assert_eq!(recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap(), RecoveryWriteDto::Written);
        let id = bound_id(&recovery, doc);
        let result = recovery.write_with(&sessions, &store, doc, 2, NOW, 1, || {
            let closed = sessions.close_owned("w2");
            assert_eq!(closed, [doc]);
            recovery.forget_docs(&closed);
        });
        assert_eq!(result.unwrap(), RecoveryWriteDto::Skipped);
        assert!(sessions.get(doc).is_err());
        let items = recovery.list(now_ms()).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, id);
        assert_eq!(recovery.read_info(&id).unwrap().rev, 1);
        assert_eq!(entries(&recovery).len(), 2);
    }

    #[test]
    fn patch_merge_keeps_other_fields() {
        let (root, store, recovery) = setup();
        enable(&store, &recovery);
        let sessions = Sessions::new();
        let doc = sessions.open(fixture("small.pdf"), None, "main", |_| true).unwrap().0;
        assert_eq!(recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap(), RecoveryWriteDto::Written);
        recovery.set_settings(&store, SettingsPatch { auto_recovery: Some(false), open_links: Some(false), ..Default::default() }, |_| {}).unwrap();
        let merged = recovery.set_settings(&store, SettingsPatch { theme: Some(crate::store::Theme::Dark), ..Default::default() }, |_| {}).unwrap();
        assert!(!merged.auto_recovery);
        assert!(!merged.open_links);
        assert_eq!(merged.theme, crate::store::Theme::Dark);
        assert_eq!(Store::load(root).settings(), merged);
        assert_eq!(recovery.write(&sessions, &store, doc, 2, NOW, 1).unwrap(), RecoveryWriteDto::Skipped);
        assert!(entries(&recovery).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn saved_settings_are_notified_when_copy_removal_fails() {
        let (root, store, recovery) = setup();
        enable(&store, &recovery);
        let info = seed(&recovery, "0123456789abcdef0123456789abcdef", "small.pdf", now_ms());
        let _lock = hold_without_delete(&recovery.dir.join(info.pdf));
        let mut notified = None;
        let result = recovery.set_settings(
            &store,
            SettingsPatch { auto_recovery: Some(false), ..SettingsPatch::default() },
            |merged| notified = Some(merged.clone()),
        );
        assert!(result.is_err());
        let saved = Store::load(root).settings();
        assert!(!saved.auto_recovery);
        assert_eq!(notified, Some(saved));
    }

    #[test]
    fn recovery_write_list_delete_roundtrip() {
        let (root, store, recovery) = setup();
        enable(&store, &recovery);
        assert!(!recovery.dir.exists());
        let sessions = Sessions::new();
        let original = copy_original(&root, "small.pdf");
        let doc = sessions.open(original.clone(), None, "main", |_| true).unwrap().0;
        assert_eq!(
            recovery.write(&sessions, &store, doc, 41, 1234, 1).unwrap(),
            RecoveryWriteDto::Written
        );
        let list = Recovery::new(&root).list(now_ms()).unwrap();
        let [item] = &list[..] else {
            panic!("expected one item")
        };
        assert_eq!(
            (
                &item.file_name[..],
                item.original.as_ref().unwrap(),
                item.edited_at,
                item.broken
            ),
            ("small.pdf", &original, 1234, false)
        );
        assert_eq!(recovery.read_info(&item.id).unwrap().rev, 41);
        recovery.delete(&item.id).unwrap();
        assert!(entries(&recovery).is_empty());
    }

    #[test]
    fn recovery_pair_crash_points() {
        let (_, _, recovery) = setup();
        let id = "0123456789abcdef0123456789abcdef";
        let mut m = seed(&recovery, id, "small.pdf", NOW);
        let tmp = recovery.dir.join(format!(".{id}.0.2.partial.tmp"));
        fs::write(tmp, b"%PDF-").unwrap();
        let expected_old = vec![m.pdf.clone(), format!("{id}.json")];
        let list = recovery.list(NOW).unwrap();
        assert_eq!(list.len(), 1);
        assert!(!list[0].broken);
        assert_eq!(entries(&recovery), expected_old);

        let next = format!("{id}.0.2.pdf");
        fs::copy(fixture("small.pdf"), recovery.dir.join(&next)).unwrap();
        assert!(!recovery.list(NOW).unwrap()[0].broken);
        assert_eq!(entries(&recovery), expected_old);

        fs::copy(fixture("small.pdf"), recovery.dir.join(&next)).unwrap();
        m.pdf = next.clone();
        fs::write(
            recovery.dir.join(format!("{id}.json")),
            serde_json::to_vec(&m).unwrap(),
        )
        .unwrap();
        assert!(!recovery.list(NOW).unwrap()[0].broken);
        assert_eq!(entries(&recovery), vec![next, format!("{id}.json")]);
    }

    #[test]
    fn recovery_failed_publication_keeps_previous_pair() {
        let (root, store, recovery) = setup();
        enable(&store, &recovery);
        let sessions = Sessions::new();
        let doc = sessions.open(fixture("small.pdf"), None, "main", |_| true).unwrap().0;
        recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap();
        let id = bound_id(&recovery, doc);
        let original = entries(&recovery);
        let blocked = recovery.dir.join(format!("{id}.json.tmp"));
        fs::create_dir(&blocked).unwrap();
        assert!(recovery.write(&sessions, &store, doc, 2, NOW, 1).is_err());
        fs::remove_dir(blocked).unwrap();
        assert_eq!(entries(&recovery), original);
        assert_eq!(recovery.read_info(&id).unwrap().rev, 1);
        assert!(!Recovery::new(&root).list(now_ms()).unwrap()[0].broken);
    }

    #[test]
    fn recovery_sweeps_leftovers() {
        let (_, _, recovery) = setup();
        let id = "0123456789abcdef0123456789abcdef";
        let mut m = seed(&recovery, id, "small.pdf", NOW);
        fs::write(recovery.dir.join("unused.tmp"), b"").unwrap();
        m.pdf = format!("{id}.0.2.pdf");
        fs::write(
            recovery.dir.join(format!("{id}.json")),
            serde_json::to_vec(&m).unwrap(),
        )
        .unwrap();
        assert!(recovery.list(NOW).unwrap().is_empty());
        assert!(entries(&recovery).is_empty());
    }

    #[test]
    #[cfg(windows)]
    fn locked_recovery_pdf_is_hidden_after_save_and_removed_by_later_sweep() {
        use std::os::windows::fs::OpenOptionsExt;

        let (root, store, recovery) = setup();
        enable(&store, &recovery);
        let sessions = Sessions::new();
        let original = copy_original(&root, "small.pdf");
        let doc = sessions.open(original, None, "main", |_| true).unwrap().0;
        recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap();
        let id = bound_id(&recovery, doc);
        let pdf = recovery.dir.join(recovery.read_info(&id).unwrap().pdf);
        let hold = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&pdf)
            .unwrap();

        let saved = save_document_inner(&sessions, &store, &recovery, doc, None, false, None);
        assert!(!recovery.dir.join(format!("{id}.json")).exists());
        assert!(saved.is_ok());
        assert!(pdf.exists());
        assert!(Recovery::new(&root).list(now_ms()).unwrap().is_empty());
        assert!(pdf.exists());

        drop(hold);
        assert!(recovery.list(now_ms()).unwrap().is_empty());
        assert!(entries(&recovery).is_empty());
    }

    #[test]
    fn startup_sweep_removes_orphan_with_recovery_off() {
        let (_, store, recovery) = setup();
        assert!(!store.auto_recovery());
        recovery.sweep_startup();
        assert!(!recovery.dir.exists());

        let kept_id = "0123456789abcdef0123456789abcdef";
        let kept = seed(&recovery, kept_id, "small.pdf", now_ms());
        let orphan = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.0.1.pdf";
        fs::copy(fixture("small.pdf"), recovery.dir.join(orphan)).unwrap();

        recovery.sweep_startup();
        assert_eq!(
            entries(&recovery),
            vec![kept.pdf, format!("{kept_id}.json")]
        );
    }

    #[cfg(windows)]
    #[test]
    fn locked_json_does_not_fail_erase_or_leave_pdf() {
        let (root, store, recovery) = setup();
        enable(&store, &recovery);
        let sessions = Sessions::new();
        let doc = sessions
            .open(copy_original(&root, "redact_personal.pdf"), None, "main", |_| true)
            .unwrap()
            .0;
        recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap();
        let id = bound_id(&recovery, doc);
        let pdf = recovery.dir.join(recovery.read_info(&id).unwrap().pdf);
        let json = recovery.dir.join(format!("{id}.json"));
        let hold = hold_without_delete(&json);

        erase_draft(&sessions, doc);
        let erased = erase_inner(&sessions, &recovery, doc, false);
        assert!(erased.is_ok());
        assert!(!pdf.exists());
        assert!(Recovery::new(&root).list(now_ms()).unwrap().is_empty());
        assert!(json.exists());
        assert!(recovery.delete(&id).is_err());

        drop(hold);
        assert!(recovery.list(now_ms()).unwrap().is_empty());
        assert!(!json.exists());
    }

    #[cfg(windows)]
    #[test]
    fn close_succeeds_when_recovery_json_is_locked() {
        let (_, store, recovery) = setup();
        enable(&store, &recovery);
        let sessions = Sessions::new();
        let doc = sessions.open(fixture("small.pdf"), None, "main", |_| true).unwrap().0;
        recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap();
        let id = bound_id(&recovery, doc);
        let json = recovery.dir.join(format!("{id}.json"));
        let hold = hold_without_delete(&json);

        close_document_inner(&sessions, &recovery, doc).unwrap();
        assert!(sessions.get(doc).is_err());
        assert_eq!(entries(&recovery), vec![format!("{id}.json")]);

        drop(hold);
        assert!(recovery.list(now_ms()).unwrap().is_empty());
        assert!(!json.exists());
    }

    #[cfg(windows)]
    #[test]
    fn locked_stale_temp_does_not_hide_valid_pair() {
        let (_, _, recovery) = setup();
        let id = "0123456789abcdef0123456789abcdef";
        seed(&recovery, id, "small.pdf", NOW);
        let temp = recovery.dir.join("stale.tmp");
        fs::write(&temp, b"").unwrap();
        let hold = hold_without_delete(&temp);

        let list = recovery.list(NOW).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, id);
        assert!(!list[0].broken);

        drop(hold);
        recovery.sweep_startup();
        assert!(!temp.exists());
    }

    #[test]
    fn recovery_list_excludes_bound_id_and_keeps_deferred_pair() {
        let (_, _, recovery) = setup();
        let live = "0123456789abcdef0123456789abcdef";
        let deferred = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        seed(&recovery, live, "small.pdf", NOW);
        seed(&recovery, deferred, "report.pdf", NOW);
        let sessions = Sessions::new();
        recovery.open(&sessions, live, None, "main", |_| true).unwrap();

        let list = recovery.list(NOW).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, deferred);
        assert_eq!(entries(&recovery).len(), 4);
    }

    #[test]
    fn sweep_keeps_active_pdf_and_temp_until_publication() {
        let (root, store, recovery) = setup();
        enable(&store, &recovery);
        let sessions = Sessions::new();
        let doc = sessions.open(fixture("small.pdf"), None, "main", |_| true).unwrap().0;
        let wrote = recovery.write_with(&sessions, &store, doc, 1, NOW, 1, || {
            let pdf = lock(&recovery.inner).active.iter().next().unwrap().clone();
            let target = recovery.dir.join(&pdf);
            let temp = recovery
                .dir
                .join(format!(".{}.scratch.tmp", pdf.trim_end_matches(".pdf")));
            fs::write(&temp, b"").unwrap();
            assert!(recovery.list(now_ms()).unwrap().is_empty());
            assert!(target.exists());
            assert!(temp.exists());
            recovery.sweep_startup();
            assert!(target.exists());
            assert!(temp.exists());
        });
        assert_eq!(wrote.unwrap(), RecoveryWriteDto::Written);
        let list = Recovery::new(&root).list(now_ms()).unwrap();
        assert_eq!(list.len(), 1);
        assert!(!list[0].broken);
        assert_eq!(entries(&recovery).len(), 2);
    }

    #[test]
    fn recovery_expiration_and_future_time() {
        for (saved, remains) in [
            (NOW - WEEK, false),
            (NOW - WEEK + 1, true),
            (NOW + DAY, true),
            (NOW + DAY + 1, false),
        ] {
            let (_, _, recovery) = setup();
            seed(
                &recovery,
                "0123456789abcdef0123456789abcdef",
                "small.pdf",
                saved,
            );
            assert_eq!(!recovery.list(NOW).unwrap().is_empty(), remains);
            assert_eq!(entries(&recovery).len(), if remains { 2 } else { 0 });
        }
    }

    #[test]
    fn recovery_broken_json_and_pdf() {
        let (_, _, recovery) = setup();
        let id = "0123456789abcdef0123456789abcdef";
        let now = now_ms();
        let m = seed(&recovery, id, "small.pdf", now);
        fs::write(recovery.dir.join(&m.pdf), b"bad pdf").unwrap();
        let list = recovery.list(now).unwrap();
        assert!(list[0].broken);
        assert_eq!(list[0].file_name, "small.pdf");
        fs::write(recovery.dir.join(format!("{id}.json")), b"bad json").unwrap();
        let list = recovery.list(now).unwrap();
        assert!(list[0].broken);
        assert!(list[0].file_name.is_empty());
        assert_eq!(entries(&recovery).len(), 2);
        assert_eq!(
            recovery
                .open(&Sessions::new(), id, None, "main", |_| true)
                .err()
                .unwrap()
                .code,
            "corrupt"
        );
        assert!(recovery.list(now + WEEK + 1000).unwrap().is_empty());
        assert!(entries(&recovery).is_empty());
    }

    #[test]
    fn info_file_has_no_secret() {
        let (root, store, recovery) = setup();
        enable(&store, &recovery);
        let sessions = Sessions::new();
        let doc = sessions
            .open(fixture("encrypted.pdf"), Some(PASSWORD.into()), "main", |_| true)
            .unwrap()
            .0;
        recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap();
        let recovery = Recovery::new(&root);
        let list = recovery.list(now_ms()).unwrap();
        let item = &list[0];
        assert!(item.encrypted);
        assert!(!item.broken);
        let m = recovery.read_info(&item.id).unwrap();
        let json = fs::read(recovery.dir.join(format!("{}.json", item.id))).unwrap();
        let mut keys: Vec<_> = serde_json::from_slice::<serde_json::Value>(&json)
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "editedAt",
                "encrypted",
                "original",
                "page",
                "pdf",
                "rev",
                "savedAt",
                "stamp",
                "version"
            ]
        );
        for bytes in [json, fs::read(recovery.dir.join(m.pdf)).unwrap()] {
            assert!(!bytes
                .windows(PASSWORD.len())
                .any(|w| w == PASSWORD.as_bytes()));
        }
        let fresh = Sessions::new();
        assert_eq!(
            recovery.open(&fresh, &item.id, None, "main", |_| true).err().unwrap().code,
            "needs_password"
        );
        assert_eq!(
            recovery
                .open(&fresh, &item.id, Some("wrong".into()), "main", |_| true)
                .err()
                .unwrap()
                .code,
            "wrong_password"
        );
        assert!(recovery
            .open(&fresh, &item.id, Some(PASSWORD.into()), "main", |_| true)
            .is_ok());
    }

    #[test]
    fn stale_generation_dropped() {
        for action in [
            "save",
            "save_as",
            "discard_open",
            "reload",
            "close",
            "disable",
        ] {
            assert_write_is_invalidated(action);
        }
    }

    #[test]
    fn late_write_after_erase_dropped() {
        assert_write_is_invalidated("erase");
    }

    fn assert_write_is_invalidated(action: &str) {
        for before_publish in [true, false] {
            let (root, store, recovery) = setup();
            enable(&store, &recovery);
            let sessions = Sessions::new();
            let original = copy_original(&root, "redact_personal.pdf");
            let doc = sessions.open(original, None, "main", |_| true).unwrap().0;
            recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap();
            let invalidate = || match action {
                "save" => {
                    save_document_inner(&sessions, &store, &recovery, doc, None, false, None).unwrap();
                }
                "save_as" => {
                    save_document_inner(
                        &sessions,
                        &store,
                        &recovery,
                        doc,
                        Some(root.join("new.pdf")),
                        false,
                        None,
                    )
                    .unwrap();
                }
                "discard_open" => recovery.discard_docs(&sessions.docs_of("main")),
                "reload" => {
                    reload_document_inner(&sessions, &recovery, doc).unwrap();
                }
                "close" => close_document_inner(&sessions, &recovery, doc).unwrap(),
                "disable" => set_auto_recovery(&store, &recovery, false),
                "erase" => {
                    erase_draft(&sessions, doc);
                    erase_inner(&sessions, &recovery, doc, false).unwrap();
                }
                _ => unreachable!(),
            };
            if before_publish {
                let (ready, paused) = std::sync::mpsc::channel();
                let (resume, proceed) = std::sync::mpsc::channel();
                std::thread::scope(|scope| {
                    let write = scope.spawn(|| {
                        recovery.write_with(&sessions, &store, doc, 2, NOW, 1, move || {
                            ready.send(()).unwrap();
                            proceed
                                .recv_timeout(std::time::Duration::from_secs(10))
                                .unwrap();
                        })
                    });
                    paused
                        .recv_timeout(std::time::Duration::from_secs(10))
                        .unwrap();
                    invalidate();
                    resume.send(()).unwrap();
                    assert_eq!(
                        write.join().unwrap().unwrap(),
                        RecoveryWriteDto::Skipped,
                        "{action}"
                    );
                });
            } else {
                recovery.write(&sessions, &store, doc, 2, NOW, 1).unwrap();
                invalidate();
            }
            assert!(entries(&recovery).is_empty(), "{action}");
        }
    }

    #[test]
    fn erase_discards_copy_before_return() {
        let (root, store, recovery) = setup();
        enable(&store, &recovery);
        let sessions = Sessions::new();
        let doc = sessions
            .open(copy_original(&root, "redact_personal.pdf"), None, "main", |_| true)
            .unwrap()
            .0;
        recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap();
        erase_draft(&sessions, doc);
        erase_inner(&sessions, &recovery, doc, false).unwrap();
        assert!(entries(&recovery).is_empty());
    }

    #[test]
    fn save_skips_recovery_write() {
        let (_, store, recovery) = setup();
        enable(&store, &recovery);
        let sessions = Sessions::new();
        let doc = sessions.open(fixture("small.pdf"), None, "main", |_| true).unwrap().0;
        let (_, guard) = recovery.saving(&sessions, doc).unwrap();
        assert_eq!(
            recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap(),
            RecoveryWriteDto::Skipped
        );
        assert!(!recovery.dir.exists());
        drop(guard);
        assert_eq!(
            recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap(),
            RecoveryWriteDto::Written
        );
    }

    #[test]
    fn recovered_keeps_one_id() {
        for enabled in [true, false] {
            let (root, store, recovery) = setup();
            enable(&store, &recovery);
            let original = copy_original(&root, "small.pdf");
            {
                let first = Sessions::new();
                let doc = first.open(original.clone(), None, "main", |_| true).unwrap().0;
                recovery.write(&first, &store, doc, 1, NOW, 1).unwrap();
            }
            let recovery = Recovery::new(&root);
            let id = recovery.list(now_ms()).unwrap().remove(0).id;
            if !enabled {
                // Yeni süreçte ayar kapalıyken bulunan kopya da açılabilir.
                Store::load(root.clone())
                    .set_settings(Settings::default())
                    .unwrap();
            }
            let store = Store::load(root.clone());
            let sessions = Sessions::new();
            let opened = recovery.open(&sessions, &id, None, "main", |_| true).unwrap();
            let doc = opened.doc.doc_id;
            assert!(sessions.get(doc).unwrap().is_recovered());
            assert_eq!(opened.path, original);
            assert_eq!(opened.external, "same");
            if enabled {
                recovery.write(&sessions, &store, doc, 2, NOW, 1).unwrap();
                assert_eq!(entries(&recovery).len(), 2);
                assert_eq!(recovery.read_info(&id).unwrap().rev, 2);
                assert!(recovery.list(now_ms()).unwrap().is_empty());
            } else {
                save_document_inner(&sessions, &store, &recovery, doc, None, false, None).unwrap();
                assert!(entries(&recovery).is_empty());
            }
        }
    }

    #[test]
    fn recovery_opens_after_closing_the_original_session() {
        let (root, store, recovery) = setup();
        enable(&store, &recovery);
        let id = "0123456789abcdef0123456789abcdef";
        let mut metadata = seed(&recovery, id, "small.pdf", now_ms());
        metadata.original = copy_original(&root, "small.pdf");
        recovery.publish(id, &metadata).unwrap();
        let sessions = Sessions::new();
        let doc = sessions.open(metadata.original.clone(), None, "main", |_| true).unwrap().0;
        assert_eq!(
            recovery.open(&sessions, id, None, "main", |_| true).err().unwrap().code,
            "recovery_already_open"
        );

        recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap();
        let own_id = bound_id(&recovery, doc);
        assert_ne!(own_id, id);
        close_document_inner(&sessions, &recovery, doc).unwrap();
        assert!(recovery.read_info(&own_id).is_err());
        assert_eq!(recovery.list(now_ms()).unwrap().remove(0).id, id);

        let opened = recovery.open(&sessions, id, None, "main", |_| true).unwrap();
        assert_ne!(opened.doc.doc_id, doc);
        assert!(sessions.get(opened.doc.doc_id).unwrap().is_recovered());
        assert_eq!(bound_id(&recovery, opened.doc.doc_id), id);
    }

    #[cfg(windows)]
    #[test]
    fn already_open_by_alias() {
        let (root, _, recovery) = setup();
        let id = "0123456789abcdef0123456789abcdef";
        let mut m = seed(&recovery, id, "small.pdf", now_ms());
        let source = root.join("real");
        m.original = copy_original(&source, "small.pdf");
        recovery.publish(id, &m).unwrap();
        let alias = root.join("alias");
        let output = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&alias)
            .arg(&source)
            .output()
            .unwrap();
        assert!(output.status.success());
        let sessions = Sessions::new();
        sessions.open(alias.join("small.pdf"), None, "main", |_| true).unwrap();
        assert_eq!(
            recovery.open(&sessions, id, None, "main", |_| true).err().unwrap().code,
            "recovery_already_open"
        );
        assert_eq!(entries(&recovery).len(), 2);
        drop(sessions);
        let sessions = Sessions::new();
        let recovered = recovery.open(&sessions, id, None, "main", |_| true).unwrap();
        let (doc, worker, _) = sessions.open(alias.join("small.pdf"), None, "main", |_| true).unwrap();
        assert_eq!(doc, recovered.doc.doc_id);
        assert!(worker.is_recovered());
        drop(sessions);
        fs::remove_dir(alias).unwrap();
    }

    #[test]
    fn recovery_open_resume_page() {
        for (page, expected) in [(0, 1), (2, 2), (u32::MAX, 100)] {
            let (_, _, recovery) = setup();
            let id = "0123456789abcdef0123456789abcdef";
            let mut m = seed(&recovery, id, "report.pdf", now_ms());
            m.page = page;
            recovery.publish(id, &m).unwrap();
            let opened = recovery.open(&Sessions::new(), id, None, "main", |_| true).unwrap();
            assert_eq!(opened.doc.page_count, 100);
            assert_eq!(opened.resume_page, expected);
            assert_eq!(opened.external, "changed");
        }
    }

    #[test]
    fn recovery_lists_and_opens_copy_when_original_folder_is_missing() {
        let (root, _, recovery) = setup();
        let id = "0123456789abcdef0123456789abcdef";
        let now = now_ms();
        let mut metadata = seed(&recovery, id, "small.pdf", now);
        let folder = root.join("missing").join("projects");
        metadata.original = folder.join("lost.pdf");
        assert!(metadata.original.is_absolute());
        assert!(!folder.exists());
        recovery.publish(id, &metadata).unwrap();

        let items = recovery.list(now).unwrap();
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert!(!item.broken);
        assert_eq!(item.file_name, "lost.pdf");
        assert_eq!(item.folder, folder.to_string_lossy());

        let opened = recovery.open(&Sessions::new(), id, None, "main", |_| true).unwrap();
        assert_eq!(opened.path, metadata.original);
        assert_eq!(opened.external, "missing");
    }

    #[test]
    fn recovery_open_missing_original_and_corrupt_copy() {
        let (root, _, recovery) = setup();
        let id = "0123456789abcdef0123456789abcdef";
        let mut m = seed(&recovery, id, "small.pdf", now_ms());
        m.original = root.join("missing.pdf");
        recovery.publish(id, &m).unwrap();
        assert_eq!(
            recovery.open(&Sessions::new(), id, None, "main", |_| true).unwrap().external,
            "missing"
        );
        fs::write(recovery.dir.join(m.pdf), b"bad pdf").unwrap();
        assert_eq!(
            Recovery::new(&root)
                .open(&Sessions::new(), id, None, "main", |_| true)
                .err()
                .unwrap()
                .code,
            "corrupt"
        );
    }

    #[test]
    fn recovery_open_closes_session_if_copy_disappears_before_binding() {
        let (_, _, recovery) = setup();
        let id = "0123456789abcdef0123456789abcdef";
        let sessions = Sessions::new();
        for delete_pair in [false, true] {
            let info = seed(&recovery, id, "small.pdf", now_ms());
            let result = recovery.open_with(&sessions, id, None, ("main", |_| true), || {
                assert!(recovery.inner.try_lock().is_ok());
                if delete_pair {
                    recovery.delete(id).unwrap();
                } else {
                    fs::remove_file(recovery.dir.join(&info.pdf)).unwrap();
                }
            });
            let expected = if delete_pair { "not_found" } else { "corrupt" };
            assert_eq!(result.err().unwrap().code, expected);
            assert!(sessions.tab_workers_for(&info.original).is_empty());
        }
    }

    #[cfg(windows)]
    #[test]
    fn recovery_open_closes_session_if_failed_delete_invalidates_it() {
        let (_, _, recovery) = setup();
        let id = "0123456789abcdef0123456789abcdef";
        let info = seed(&recovery, id, "small.pdf", now_ms());
        let sessions = Sessions::new();
        let hold_json = hold_without_delete(&recovery.dir.join(format!("{id}.json")));
        let hold_pdf = hold_without_delete(&recovery.dir.join(&info.pdf));

        let result = recovery.open_with(&sessions, id, None, ("main", |_| true), || {
            assert!(recovery.inner.try_lock().is_ok());
            assert!(recovery.delete(id).is_err());
        });
        assert_eq!(result.err().unwrap().code, "not_found");
        assert!(sessions.tab_workers_for(&info.original).is_empty());
        assert_eq!(entries(&recovery).len(), 2);
        drop((hold_json, hold_pdf));
        recovery.delete(id).unwrap();
    }

    #[test]
    fn mixed_encryption_discards() {
        assert_mixed_encryption_discards(false);
    }

    #[cfg(windows)]
    #[test]
    fn mixed_encryption_keeps_outcome_when_json_is_locked() {
        assert_mixed_encryption_discards(true);
    }

    fn assert_mixed_encryption_discards(locked: bool) {
        let (_, store, recovery) = setup();
        enable(&store, &recovery);
        let sessions = Sessions::new();
        let (doc, w, _) = sessions.open(fixture("small.pdf"), None, "main", |_| true).unwrap();
        recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap();
        #[cfg(windows)]
        let hold = locked.then(|| {
            let id = bound_id(&recovery, doc);
            hold_without_delete(&recovery.dir.join(format!("{id}.json")))
        });
        w.add_source(fixture("encrypted.pdf"), Some(PASSWORD.into()))
            .unwrap();
        let mut pages = w.pages().unwrap();
        pages.push(pdf_core::PageRef {
            source: 1,
            page: 0,
            rotation: 0,
        });
        w.apply(pages).unwrap();
        assert_eq!(
            recovery.write(&sessions, &store, doc, 2, NOW, 1).unwrap(),
            RecoveryWriteDto::Mixed
        );
        if locked {
            assert!(recovery.list(now_ms()).unwrap().is_empty());
            #[cfg(windows)]
            drop(hold);
            assert!(recovery.list(now_ms()).unwrap().is_empty());
        }
        assert!(entries(&recovery).is_empty());
    }

    #[test]
    fn recovery_rejects_pdf_paths_outside_its_id() {
        let (root, _, recovery) = setup();
        let id = "0123456789abcdef0123456789abcdef";
        let other_id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let now = now_ms();
        let other = seed(&recovery, other_id, "report.pdf", now);
        fs::copy(fixture("small.pdf"), root.join("x.pdf")).unwrap();
        for pdf in [r"..\x.pdf".to_owned(), other.pdf.clone()] {
            let mut info = seed(&recovery, id, "small.pdf", now);
            info.pdf = pdf;
            recovery.publish(id, &info).unwrap();
            assert_eq!(
                recovery
                    .open(&Sessions::new(), id, None, "main", |_| true)
                    .err()
                    .unwrap()
                    .code,
                "corrupt"
            );
            let list = recovery.list(now).unwrap();
            assert_eq!(list.len(), 1);
            assert_eq!(list[0].id, other_id);
        }
        assert!(root.join("x.pdf").exists());
    }

    #[test]
    fn id_validation() {
        let (_, _, recovery) = setup();
        for bad in [
            "..",
            r"a\b",
            "",
            "0".repeat(31).as_str(),
            "A".repeat(32).as_str(),
        ] {
            assert!(!valid_id(bad));
            assert!(recovery.delete(bad).is_err());
            assert_eq!(
                recovery
                    .open(&Sessions::new(), bad, None, "main", |_| true)
                    .err()
                    .unwrap()
                    .code,
                "not_found"
            );
        }
        assert!(valid_id("0123456789abcdef0123456789abcdef"));
    }

    #[test]
    fn settings_auto_recovery_roundtrip() {
        let (root, _, recovery) = setup();
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("settings.json"), br#"{"openLinks":false}"#).unwrap();
        let old = Store::load(root.clone());
        assert!(!old.settings().auto_recovery);
        enable(&old, &recovery);
        assert!(Store::load(root).settings().auto_recovery);
    }

    #[test]
    fn setting_off_clears_all() {
        let (_, store, recovery) = setup();
        seed(
            &recovery,
            "0123456789abcdef0123456789abcdef",
            "small.pdf",
            now_ms(),
        );
        fs::write(recovery.dir.join("leftover.tmp"), b"").unwrap();
        enable(&store, &recovery);
        set_auto_recovery(&store, &recovery, false);
        assert!(entries(&recovery).is_empty());
        assert!(!store.settings().auto_recovery);
    }

    #[test]
    fn discard_open_keeps_deferred() {
        let (_, store, recovery) = setup();
        enable(&store, &recovery);
        let sessions = Sessions::new();
        let doc = sessions.open(fixture("small.pdf"), None, "main", |_| true).unwrap().0;
        recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap();
        let deferred = "0123456789abcdef0123456789abcdef";
        seed(&recovery, deferred, "report.pdf", now_ms());
        recovery.discard_docs(&sessions.docs_of("main"));
        let list = recovery.list(now_ms()).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, deferred);
    }

    #[test]
    fn no_recovery_dir_when_off() {
        let (_, store, recovery) = setup();
        let sessions = Sessions::new();
        let doc = sessions.open(fixture("small.pdf"), None, "main", |_| true).unwrap().0;
        assert_eq!(
            recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap(),
            RecoveryWriteDto::Skipped
        );
        assert!(recovery.list(now_ms()).unwrap().is_empty());
        assert!(!recovery.dir.exists());
        enable(&store, &recovery);
        let doc = sessions
            .open_workspace(fixture("small.pdf"), None, "main", |_| true)
            .unwrap()
            .0;
        assert_eq!(
            recovery.write(&sessions, &store, doc, 1, NOW, 1).unwrap(),
            RecoveryWriteDto::Skipped
        );
        assert!(!recovery.dir.exists());
    }

    #[test]
    fn recovery_error_does_not_serialize_path() {
        let (root, store, recovery) = setup();
        enable(&store, &recovery);
        fs::write(&recovery.dir, b"blocked").unwrap();
        let sessions = Sessions::new();
        let doc = sessions.open(fixture("small.pdf"), None, "main", |_| true).unwrap().0;
        let error = recovery
            .write(&sessions, &store, doc, 1, NOW, 1)
            .unwrap_err();
        let json = serde_json::to_value(error).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 1);
        assert!(!json
            .to_string()
            .contains(root.file_name().unwrap().to_str().unwrap()));
    }
}
