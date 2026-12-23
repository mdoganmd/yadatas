//! Markdown sekmesi komutları: açma, görünüm üretimi, güvenli kaydetme, dışarıda değişim denetimi, PDF'e kaydetme.
use crate::dto::{ErrorDto, FileStampDto};
use crate::sessions::Sessions;
use crate::store::{stamp, Lang, Store};
use pdf_core::md_pdf::{
    markdown_screen, markdown_text_to_pdf, md_image_bytes, read_md_text, resolve_md_link, write_md_text_guarded, FontSize, LineEnding,
    Margin, MdEncoding, MdFileOutcome, PageSetup, Paper,
};
use pdf_core::CoreError;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use tauri::{AppHandle, Manager};

const MAX_TEXT_BYTES: usize = 50 * 1024 * 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MdOpenDto {
    path: String,
    file_name: String,
    text: String,
    encoding: &'static str,
    line_ending: &'static str,
    stamp: FileStampDto,
}

#[derive(Serialize)]
pub(crate) struct MdHeadingDto {
    level: u8,
    text: String,
    id: String,
}

#[derive(Serialize)]
pub(crate) struct MdImageDto {
    name: String,
    key: String,
    mime: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MdScreenDto {
    html: String,
    headings: Vec<MdHeadingDto>,
    images: Vec<MdImageDto>,
    web_images: u32,
    failed_images: u32,
}

#[derive(Serialize)]
pub(crate) struct MdStatusDto {
    pub(crate) status: &'static str,
    stamp: Option<FileStampDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MdPdfDto {
    failed_images: u32,
    web_images: u32,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum LineEndingDto {
    Lf,
    Crlf,
}

fn md_dir(path: Option<&str>) -> Option<PathBuf> {
    let p = std::path::absolute(path?).ok()?;
    p.parent().map(Path::to_path_buf)
}

pub(crate) fn md_open_inner(store: &Store, path: &str, record: bool) -> Result<MdOpenDto, ErrorDto> {
    let p = std::path::absolute(path).map_err(|_| ErrorDto::code("not_found"))?;
    if !crate::args::is_markdown(&p) {
        return Err(ErrorDto::code("unsupported"));
    }
    // Damga okumadan önce alınır: okurken dosya değişirse sonraki denetim "değişti" der.
    let st = stamp(&p).ok_or_else(|| ErrorDto::code("not_found"))?;
    let t = read_md_text(&p)?;
    // Sessiz yeniden yükleme (dışarıda değişim) son belgeler sırasını değiştirmez.
    if record {
        store.opened(&p, st);
    }
    Ok(MdOpenDto {
        path: p.to_string_lossy().into_owned(),
        file_name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        text: t.text,
        encoding: match t.encoding {
            MdEncoding::Utf8 => "utf8",
            MdEncoding::Utf8Bom => "utf8bom",
            MdEncoding::Win1254 => "win1254",
            MdEncoding::Utf16Le => "utf16le",
            MdEncoding::Utf16Be => "utf16be",
        },
        line_ending: match t.line_ending {
            LineEnding::Lf => "lf",
            LineEnding::Crlf => "crlf",
        },
        stamp: st.into(),
    })
}

pub(crate) fn md_render_inner(text: &str, path: Option<&str>) -> Result<MdScreenDto, ErrorDto> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(CoreError::FileTooLarge.into());
    }
    let s = markdown_screen(text, md_dir(path).as_deref());
    Ok(MdScreenDto {
        html: s.html,
        headings: s.headings.into_iter().map(|h| MdHeadingDto { level: h.level, text: h.text, id: h.id }).collect(),
        images: s.images.into_iter().map(|i| MdImageDto { name: i.name, key: i.key, mime: i.mime }).collect(),
        web_images: s.web_images,
        failed_images: s.failed_images,
    })
}

pub(crate) fn md_save_inner(
    store: &Store,
    path: &str,
    text: &str,
    line_ending: LineEndingDto,
    bom: bool,
    expected: Option<FileStampDto>,
) -> Result<FileStampDto, ErrorDto> {
    let p = std::path::absolute(path).map_err(|_| ErrorDto::code("not_found"))?;
    if !crate::args::is_markdown(&p) {
        return Err(ErrorDto::code("unsupported"));
    }
    let le = match line_ending {
        LineEndingDto::Lf => LineEnding::Lf,
        LineEndingDto::Crlf => LineEnding::Crlf,
    };
    // Damga denetimi geçici dosya yazılıp eşitlendikten sonra, yer değiştirmeden hemen önce yapılır; dosya yoksa (silinmiş) yazılır.
    let changed = std::cell::Cell::new(false);
    let res = write_md_text_guarded(&p, text, le, bom, || {
        if let (Some(now), Some(exp)) = (stamp(&p), expected) {
            if FileStampDto::from(now) != exp {
                changed.set(true);
                return Err(CoreError::SourceChanged);
            }
        }
        Ok(())
    });
    if changed.get() {
        return Err(ErrorDto::code("changed_on_disk"));
    }
    res?;
    let st = stamp(&p).ok_or_else(|| ErrorDto::code("not_found"))?;
    store.opened(&p, st);
    Ok(st.into())
}

pub(crate) fn md_status_inner(path: &str, expected: FileStampDto) -> MdStatusDto {
    match std::path::absolute(path).ok().filter(|p| crate::args::is_markdown(p)).and_then(|p| stamp(&p)) {
        None => MdStatusDto { status: "missing", stamp: None },
        Some(now) => {
            let now: FileStampDto = now.into();
            MdStatusDto { status: if now == expected { "same" } else { "changed" }, stamp: Some(now) }
        }
    }
}

/// Kâğıt: `Settings.markdown.paper` varsa o; yoksa arayüzün gönderdiği `paper` ("a4"|"letter"); o da yoksa dil ayarı (İngilizce Letter, öbürü A4).
/// Ayarlara hiçbir şey yazılmaz.
fn page_setup(store: &Store, paper_arg: Option<&str>) -> PageSetup {
    let s = store.settings();
    let m = s.markdown.unwrap_or_default();
    PageSetup {
        paper: match m.paper.as_deref().or(paper_arg) {
            Some("a4") => Paper::A4,
            Some("letter") => Paper::Letter,
            _ if s.lang == Some(Lang::En) => Paper::Letter,
            _ => Paper::A4,
        },
        margin: match m.margin.as_deref() {
            Some("narrow") => Margin::Narrow,
            Some("wide") => Margin::Wide,
            _ => Margin::Normal,
        },
        size: match m.size.as_deref() {
            Some("small") => FontSize::Small,
            Some("large") => FontSize::Large,
            _ => FontSize::Normal,
        },
    }
}

pub(crate) fn md_save_pdf_inner(sessions: &Sessions, store: &Store, text: &str, md_path: Option<&str>, out: &str, paper: Option<&str>) -> Result<MdPdfDto, ErrorDto> {
    let target = std::path::absolute(out).map_err(|_| ErrorDto::code("not_found"))?;
    if !target.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        return Err(ErrorDto::code("invalid_name"));
    }
    if sessions.open_elsewhere(&target, u32::MAX) {
        return Err(ErrorDto::code("target_open"));
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err(CoreError::FileTooLarge.into());
    }
    let cancel = AtomicBool::new(false);
    match markdown_text_to_pdf(text, md_dir(md_path).as_deref(), page_setup(store, paper), &target, &cancel)? {
        MdFileOutcome::Written { failed_images, web_images, .. } => Ok(MdPdfDto { failed_images, web_images }),
        MdFileOutcome::Failed(e) => Err(e.into()),
    }
}

#[tauri::command]
pub async fn md_open(app: AppHandle, path: String, record: bool) -> Result<MdOpenDto, ErrorDto> {
    crate::edit_cmds::blocking(move || md_open_inner(&app.state::<Store>(), &path, record)).await
}

#[tauri::command]
pub async fn md_render(text: String, path: Option<String>) -> Result<MdScreenDto, ErrorDto> {
    crate::edit_cmds::blocking(move || md_render_inner(&text, path.as_deref())).await
}

#[tauri::command]
pub async fn md_image(key: String) -> Result<tauri::ipc::Response, ErrorDto> {
    crate::edit_cmds::blocking(move || md_image_bytes(&key).map(|(bytes, _)| tauri::ipc::Response::new(bytes)).ok_or_else(|| ErrorDto::code("not_found"))).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn md_save(
    app: AppHandle,
    path: String,
    text: String,
    line_ending: LineEndingDto,
    bom: bool,
    expected: Option<FileStampDto>,
) -> Result<FileStampDto, ErrorDto> {
    crate::edit_cmds::blocking(move || md_save_inner(&app.state::<Store>(), &path, &text, line_ending, bom, expected)).await
}

#[tauri::command]
pub async fn md_status(path: String, stamp: FileStampDto) -> Result<MdStatusDto, ErrorDto> {
    crate::edit_cmds::blocking(move || Ok(md_status_inner(&path, stamp))).await
}

#[tauri::command]
pub async fn md_save_pdf(app: AppHandle, text: String, md_path: Option<String>, out: String, paper: Option<String>) -> Result<MdPdfDto, ErrorDto> {
    crate::edit_cmds::blocking(move || md_save_pdf_inner(&app.state::<Sessions>(), &app.state::<Store>(), &text, md_path.as_deref(), &out, paper.as_deref())).await
}

#[tauri::command]
pub async fn md_resolve_link(from: Option<String>, href: String) -> Result<Option<String>, ErrorDto> {
    crate::edit_cmds::blocking(move || Ok(resolve_md_link(md_dir(from.as_deref()).as_deref(), &href).map(|p| p.to_string_lossy().into_owned()))).await
}

#[cfg(test)]
#[path = "md_tab_tests.rs"]
mod tests;

