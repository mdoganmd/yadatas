//! UDF sekmesi: `.udf` geçici bir PDF'e çevrilir, işçi yalnız o PDF'i bilir; sekme `.udf` kimliğini korur.
//! Oturumu geri getirme (tasarım §5): uygulamada başlangıçta sekmeleri geri getiren bir düzen yok, bu yüzden uygulanmaz.
use crate::dto::{DocInfoDto, ErrorDto, UdfInfoDto, UdfSignerDto};
use crate::sessions::Sessions;
use crate::store::{stamp, Resume};
use pdf_core::udf::sign::{read_signers, udf_meta, UdfSigner};
use pdf_core::udf::{read_package, render_udf};
use pdf_core::{DocInfo, DocWorker};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub(crate) struct UdfEntry {
    pub source: PathBuf,
    pub temp: PathBuf,
    /// `Err(())`: `sign.sgn` var ama okunamadı.
    pub signers: Result<Vec<UdfSigner>, ()>,
    pub verify_code: Option<String>,
    /// `sign.sgn` var mı.
    pub signed: bool,
    /// Metnin bir kısmı PDF'e çıkmadı.
    pub incomplete: bool,
}

pub(crate) fn is_udf(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("udf"))
}

pub(crate) fn remove_temp(temp: &Path) {
    let _ = std::fs::remove_file(temp);
}

fn tmp_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("udf-tmp")
}

/// `.udf` dosyasını `<veri>/udf-tmp/<16 hex>.pdf` olarak çevirir. UDF dosyasına yazılmaz.
pub(crate) fn open_udf(data_dir: &Path, source: &Path) -> Result<(PathBuf, UdfEntry), ErrorDto> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let package = read_package(source)?;
    // İmza okunamazsa PDF yine yazılır; yalnız imza bilgisi düşer.
    let (signers, meta) = match package.sign.as_deref().map(read_signers) {
        Some(Ok(s)) => {
            let meta = udf_meta(&s, package.verify_code.as_deref());
            (Ok(s), meta)
        }
        Some(Err(_)) => (Err(()), udf_meta(&[], package.verify_code.as_deref())),
        None => (Ok(Vec::new()), udf_meta(&[], package.verify_code.as_deref())),
    };
    let dir = tmp_dir(data_dir);
    std::fs::create_dir_all(&dir).map_err(|_| ErrorDto::code("internal"))?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() as u64;
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(format!("{:016x}.pdf", nanos.rotate_left(17) ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ u64::from(std::process::id())));
    let title = source.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let incomplete = match render_udf(&package.content, &meta, &temp, &title, &AtomicBool::new(false), None) {
        Ok(stats) => stats.incomplete,
        Err(e) => {
            remove_temp(&temp);
            return Err(e.into());
        }
    };
    let entry = UdfEntry { source: source.to_path_buf(), temp: temp.clone(), signers, verify_code: package.verify_code, signed: package.sign.is_some(), incomplete };
    Ok((temp, entry))
}

/// Uygulama açılırken `udf-tmp/` boşaltılır (önceki oturumdan kalanlar).
pub(crate) fn sweep_udf_tmp(data_dir: &Path) {
    if let Ok(entries) = std::fs::read_dir(tmp_dir(data_dir)) {
        for entry in entries.flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn info_dto(u: &UdfEntry) -> UdfInfoDto {
    let signers = u.signers.as_ref().map(|s| s.as_slice()).unwrap_or_default();
    UdfInfoDto {
        signed: u.signed,
        sign_read: u.signers.is_ok(),
        signers: signers.iter().map(|s| UdfSignerDto { name: s.name.clone(), issuer: s.issuer.clone(), signed_at: s.signed_at.clone() }).collect(),
        verify_code: u.verify_code.clone(),
        incomplete: u.incomplete,
    }
}

/// Belge bilgisi: UDF sekmesinde ad `.udf` kaynağından gelir ve `udf` alanı dolar.
pub(crate) fn doc_dto(sessions: &Sessions, id: u32, worker: &DocWorker, info: &DocInfo, resume: Option<Resume>) -> DocInfoDto {
    doc_dto_with(sessions.udf(id), id, worker, info, resume)
}

/// `udf`: `Sessions::udf(id)` önceden alınmış (kilitsiz/`'static` kapanışlar için).
pub(crate) fn doc_dto_with(udf: Option<UdfEntry>, id: u32, worker: &DocWorker, info: &DocInfo, resume: Option<Resume>) -> DocInfoDto {
    let path = udf.as_ref().map_or_else(|| worker.path(), |u| u.source.clone());
    let mut dto = DocInfoDto::new(id, info, path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), resume);
    dto.udf = udf.as_ref().map(info_dto);
    dto
}

/// Kaynak `.udf` damgasına göre durum; UDF sekmesi değilse `None`.
pub(crate) fn source_status(sessions: &Sessions, doc_id: u32) -> Option<&'static str> {
    let udf = sessions.udf(doc_id)?;
    let (_, opened) = sessions.file(doc_id)?;
    Some(match stamp(&udf.source) {
        None => "missing",
        Some(now) if now == opened => "same",
        Some(_) => "changed",
    })
}

/// "Yeniden yükle": UDF yeniden çevrilir, yeni işçi açılır, eski geçici dosya silinir.
pub(crate) fn reload_udf(sessions: &Sessions, doc_id: u32, udf: UdfEntry) -> Result<DocInfoDto, ErrorDto> {
    let (temp, entry) = open_udf(&sessions.udf_dir()?, &udf.source)?;
    let worker = match DocWorker::spawn(temp.clone(), None) {
        Ok(w) => Arc::new(w),
        Err(e) => {
            remove_temp(&temp);
            return Err(e.into());
        }
    };
    sessions.replace_worker(doc_id, worker.clone(), entry)?;
    Ok(doc_dto(sessions, doc_id, &worker, &worker.info(), None))
}

/// Geçici PDF'i `.pdf` hedefine kopyalar; sekme ve işçi değişmez.
pub(crate) fn save_udf_pdf_inner(sessions: &Sessions, doc_id: u32, path: PathBuf) -> Result<(), ErrorDto> {
    let udf = sessions.udf(doc_id).ok_or_else(|| ErrorDto::code("unknown_document"))?;
    let target = std::path::absolute(&path).map_err(|_| ErrorDto::code("not_found"))?;
    if !target.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        return Err(ErrorDto::code("invalid_name"));
    }
    if sessions.open_elsewhere(&target, doc_id) {
        return Err(ErrorDto::code("target_open"));
    }
    let dir = target.parent().ok_or_else(|| ErrorDto::code("not_found"))?;
    let part = dir.join(format!(".{}.part", udf.temp.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    let result = std::fs::copy(&udf.temp, &part).and_then(|_| std::fs::rename(&part, &target));
    if let Err(e) = result {
        let _ = std::fs::remove_file(&part);
        return Err(match e.raw_os_error() {
            Some(112) => ErrorDto::code("disk_full"),
            Some(5 | 32) => ErrorDto::code("locked"),
            _ => ErrorDto::code("internal"),
        });
    }
    Ok(())
}

#[tauri::command]
pub async fn save_udf_pdf(app: tauri::AppHandle, doc_id: u32, path: String) -> Result<(), ErrorDto> {
    use tauri::Manager;
    crate::edit_cmds::blocking(move || save_udf_pdf_inner(&app.state::<Sessions>(), doc_id, PathBuf::from(path))).await
}

#[cfg(test)]
#[path = "udf_tab_tests.rs"]
mod tests;
