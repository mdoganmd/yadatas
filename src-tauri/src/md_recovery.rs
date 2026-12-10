//! Markdown kurtarma deposu: `<veri>/recovery/md/<32-hex id>.json`. PDF kurtarmasıyla aynı iç kilidi ve kuralları kullanır.
use crate::dto::{ErrorDto, FileStampDto, RecoveryItemDto};
use crate::md_tab::{md_status_inner, LineEndingDto};
use crate::recovery::{expired, io_error, lock, remove, valid_id, Recovery};
use crate::store::Store;
use pdf_core::CoreError;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use tauri::{AppHandle, Manager};

static TMP_COUNTER: AtomicU32 = AtomicU32::new(0);

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MdRecord {
    pub version: u32,
    pub original: Option<String>,
    pub file_name: String,
    pub text: String,
    pub line_ending: LineEndingDto,
    pub bom: bool,
    pub edited_at: u64,
    pub stamp: Option<FileStampDto>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MdRecoveryOpenDto {
    pub original: Option<String>,
    pub file_name: String,
    pub text: String,
    pub line_ending: LineEndingDto,
    pub bom: bool,
    pub stamp: Option<FileStampDto>,
    pub external: Option<&'static str>,
}

fn not_found() -> ErrorDto {
    CoreError::NotFound.into()
}

impl Recovery {
    fn md_dir(&self) -> PathBuf {
        self.dir.join("md")
    }

    fn md_file(&self, id: &str) -> PathBuf {
        self.md_dir().join(format!("{id}.json"))
    }

    fn md_read(&self, id: &str) -> Result<MdRecord, ErrorDto> {
        let bytes = fs::read(self.md_file(id)).map_err(io_error)?;
        let r: MdRecord = serde_json::from_slice(&bytes).map_err(|_| ErrorDto::from(CoreError::Corrupt))?;
        if r.version != 1 || r.original.as_deref().is_some_and(|o| !Path::new(o).is_absolute()) {
            return Err(CoreError::Corrupt.into());
        }
        Ok(r)
    }

    /// Kimlik verilmezse yenisi üretilir. Ayar kapalıysa hiçbir şey yazılmaz (kimlik yine döner). Yazılan kayıt bu süreçte "bağlı" olur.
    pub(crate) fn md_write(&self, store: &Store, id: Option<String>, record: MdRecord) -> Result<String, ErrorDto> {
        if id.as_deref().is_some_and(|i| !valid_id(i)) {
            return Err(not_found());
        }
        if record.original.as_deref().is_some_and(|o| !Path::new(o).is_absolute()) {
            return Err(CoreError::InvalidName.into());
        }
        let data = serde_json::to_vec(&record).map_err(|e| io_error(io::Error::other(e)))?;
        let mut inner = lock(&self.inner);
        let id = match id {
            Some(id) => id,
            None => self.new_id(&inner).map_err(io_error)?,
        };
        if !store.auto_recovery() || inner.md_discarded.contains(&id) {
            return Ok(id);
        }
        let dir = self.md_dir();
        fs::create_dir_all(&dir).map_err(io_error)?;
        // Eşsiz geçici ad + eşitleme + yer değiştirme; iç kilit tutulduğu için süpürme yarım dosyayı görmez.
        let temp = dir.join(format!(".{id}.{}.tmp", TMP_COUNTER.fetch_add(1, Ordering::Relaxed)));
        let res = (|| {
            let mut f = fs::File::options().create_new(true).write(true).open(&temp)?;
            f.write_all(&data)?;
            f.sync_all()?;
            drop(f);
            fs::rename(&temp, self.md_file(&id))
        })();
        if let Err(e) = res {
            let _ = remove(&temp);
            return Err(io_error(e));
        }
        inner.md_bound.insert(id.clone());
        Ok(id)
    }

    #[cfg(test)]
    pub(crate) fn md_unbind(&self, id: &str) {
        lock(&self.inner).md_bound.remove(id);
    }

    /// Kaydı siler ve bağını kaldırır; kayıt yoksa sorun değil.
    pub(crate) fn md_discard(&self, id: &str) -> Result<(), ErrorDto> {
        if !valid_id(id) {
            return Err(not_found());
        }
        let mut inner = lock(&self.inner);
        inner.md_bound.remove(id);
        inner.md_discarded.insert(id.to_owned());
        self.md_remove(id).map_err(io_error)
    }

    /// İç kilit çağıran tarafından tutulur.
    pub(crate) fn md_remove(&self, id: &str) -> io::Result<()> {
        remove(&self.md_file(id))
    }

    /// Ayar kapatılırken: bağlı olsun olmasın bütün kayıtlar gider. İç kilit çağıran tarafından tutulur.
    pub(crate) fn md_clear(&self) -> io::Result<()> {
        let entries = match fs::read_dir(self.md_dir()) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            r => r?,
        };
        let mut first = None;
        for e in entries.flatten() {
            if e.file_type().is_ok_and(|t| t.is_file()) {
                if let Err(e) = remove(&e.path()) {
                    first.get_or_insert(e);
                }
            }
        }
        first.map_or(Ok(()), Err)
    }

    /// Bir haftayı geçen kayıtları ve artık geçici dosyaları siler; bağlı olmayan kayıtları döndürür.
    pub(crate) fn md_sweep(&self, now: u64) -> Result<Vec<RecoveryItemDto>, ErrorDto> {
        let inner = lock(&self.inner);
        let entries = match fs::read_dir(self.md_dir()) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            r => r.map_err(io_error)?,
        };
        let mut items = Vec::new();
        for e in entries.flatten() {
            let path = e.path();
            let Some(name) = e.file_name().into_string().ok().filter(|_| e.file_type().is_ok_and(|t| t.is_file())) else { continue };
            if name.ends_with(".tmp") {
                let _ = remove(&path);
                continue;
            }
            let Some(id) = name.strip_suffix(".json").filter(|i| valid_id(i)) else { continue };
            if inner.md_bound.contains(id) {
                continue;
            }
            let rec = self.md_read(id).ok();
            // Okunamayan kayıt dosyanın tarihine göre yaşlanır; tarih de okunamazsa dokunulmaz.
            let Some(at) = rec.as_ref().map(|r| r.edited_at).or_else(|| {
                fs::metadata(&path).and_then(|m| m.modified()).ok().map(|t| t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64)
            }) else {
                continue;
            };
            if expired(at, now) {
                let _ = remove(&path);
                continue;
            }
            items.push(match rec {
                Some(r) => RecoveryItemDto::md(id, r.file_name, r.original.map(PathBuf::from), r.edited_at, false),
                None => RecoveryItemDto::md(id, String::new(), None, at, true),
            });
        }
        Ok(items)
    }

    /// Kaydı okur ve bağlar (kurtarma kartından sekmeye açılış).
    pub(crate) fn md_open(&self, id: &str) -> Result<MdRecoveryOpenDto, ErrorDto> {
        if !valid_id(id) {
            return Err(not_found());
        }
        let mut inner = lock(&self.inner);
        if inner.md_bound.contains(id) {
            return Err(ErrorDto::code("recovery_already_open"));
        }
        let r = self.md_read(id)?;
        let external = match (&r.original, r.stamp) {
            (Some(o), Some(st)) => Some(md_status_inner(o, st).status),
            _ => None,
        };
        inner.md_bound.insert(id.to_owned());
        Ok(MdRecoveryOpenDto { original: r.original, file_name: r.file_name, text: r.text, line_ending: r.line_ending, bom: r.bom, stamp: r.stamp, external })
    }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn md_recovery_write(
    app: AppHandle,
    id: Option<String>,
    original: Option<String>,
    file_name: String,
    text: String,
    line_ending: LineEndingDto,
    bom: bool,
    edited_at: u64,
    stamp: Option<FileStampDto>,
) -> Result<String, ErrorDto> {
    let record = MdRecord { version: 1, original, file_name, text, line_ending, bom, edited_at, stamp };
    crate::edit_cmds::blocking(move || app.state::<Recovery>().md_write(&app.state::<Store>(), id, record)).await
}

#[tauri::command]
pub async fn md_recovery_discard(app: AppHandle, id: String) -> Result<(), ErrorDto> {
    crate::edit_cmds::blocking(move || app.state::<Recovery>().md_discard(&id)).await
}

#[tauri::command]
pub async fn md_recovery_open(app: AppHandle, id: String) -> Result<MdRecoveryOpenDto, ErrorDto> {
    crate::edit_cmds::blocking(move || app.state::<Recovery>().md_open(&id)).await
}

#[cfg(test)]
use crate::recovery::{DAY, WEEK};
#[cfg(test)]
#[path = "md_recovery_tests.rs"]
mod tests;
