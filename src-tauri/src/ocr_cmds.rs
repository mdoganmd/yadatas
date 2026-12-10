use crate::{
    dto::{ErrorDto, OcrLanguagesDto},
    sessions::Sessions,
};
use pdf_core::DocWorker;
use std::sync::Arc;
use tauri::{AppHandle, Manager, WebviewWindow};

pub(crate) fn worker(
    app: &AppHandle,
    window: &str,
    session: u32,
) -> Result<Arc<DocWorker>, ErrorDto> {
    let sessions = app.state::<Sessions>();
    if sessions.owner(session).as_deref() != Some(window) {
        return Err(ErrorDto::code("unknown_document"));
    }
    sessions.get(session)
}

#[tauri::command]
pub(crate) async fn ocr_languages() -> Result<OcrLanguagesDto, ErrorDto> {
    tauri::async_runtime::spawn_blocking(|| Ok(pdf_core::ocr::ocr_languages()?.into()))
        .await
        .map_err(|_| ErrorDto::code("internal"))?
}

#[tauri::command]
pub(crate) async fn has_scanned_pages(
    app: AppHandle,
    window: WebviewWindow,
    session: u32,
) -> Result<bool, ErrorDto> {
    let worker = worker(&app, window.label(), session)?;
    tauri::async_runtime::spawn_blocking(move || worker.has_scanned_pages().map_err(Into::into))
        .await
        .map_err(|_| ErrorDto::code("internal"))?
}
