//! Kalıcı silme: taslaklar, Sil, Ara. Silinen içerik hata metnine ve günlüğe girmez.
use crate::dto::{DraftOpDto, DraftViewDto, DraftsDto, EraseDto, ErrorDto, FindQueryDto, FindResultDto};
use crate::edit_cmds::{blocking, dto};
use crate::recovery::Recovery;
use crate::sessions::Sessions;
use tauri::{AppHandle, Manager, State};

#[tauri::command]
pub async fn drafts(sessions: State<'_, Sessions>, doc_id: u32) -> Result<Vec<DraftViewDto>, ErrorDto> {
    let worker = sessions.get(doc_id)?;
    blocking(move || Ok(worker.drafts()?.into_iter().map(Into::into).collect())).await
}

#[tauri::command]
pub async fn apply_draft(sessions: State<'_, Sessions>, doc_id: u32, op: DraftOpDto) -> Result<DraftsDto, ErrorDto> {
    let worker = sessions.get_rw(doc_id)?;
    blocking(move || {
        let r = worker.apply_draft(op.into())?;
        Ok(DraftsDto { info: dto(doc_id, &worker, &r.info), drafts: r.drafts.into_iter().map(Into::into).collect() })
    }).await
}

#[tauri::command]
pub async fn erase(app: AppHandle, doc_id: u32, confirm_correction: Option<bool>) -> Result<EraseDto, ErrorDto> {
    blocking(move || erase_inner(&app.state::<Sessions>(), &app.state::<Recovery>(), doc_id, confirm_correction == Some(true))).await
}

pub(crate) fn erase_inner(sessions: &Sessions, recovery: &Recovery, doc_id: u32, confirm_correction: bool) -> Result<EraseDto, ErrorDto> {
    let worker = sessions.get_rw(doc_id)?;
    let r = worker.erase_with_confirmation(confirm_correction)?;
    let _ = recovery.discard(doc_id);
    Ok(EraseDto { info: dto(doc_id, &worker, &r.info), drafts: r.drafts.into_iter().map(Into::into).collect(), dropped_history: r.dropped_history })
}

#[tauri::command]
pub async fn find_text(sessions: State<'_, Sessions>, doc_id: u32, query: FindQueryDto, max_hits: Option<u32>) -> Result<FindResultDto, ErrorDto> {
    let worker = sessions.get(doc_id)?;
    blocking(move || {
        let max = max_hits.map_or(pdf_core::FIND_MAX_HITS, |m| (m as usize).min(pdf_core::FIND_MAX_HITS));
        Ok(worker.find(query.into(), max)?.into())
    }).await
}
