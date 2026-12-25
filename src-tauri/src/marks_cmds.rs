use crate::dto::{AddedImageDto, ApplyMarkDto, CropDto, ErrorDto, MarkOpDto, PageMarksDto, TextCharDto, TextLineDto};
use crate::edit_cmds::{blocking, dto};
use crate::sessions::Sessions;
use crate::store::{decode_signature, encode_base64, read_image, SavedSignature, Store, IMAGE_LIMIT};
use pdf_core::{ImageId, SizePt};
use tauri::{AppHandle, Manager, State};

#[tauri::command]
pub async fn page_text(sessions: State<'_, Sessions>, doc_id: u32, index: u32, include_ocr: Option<bool>) -> Result<Vec<TextLineDto>, ErrorDto> {
    let worker = sessions.get(doc_id)?;
    blocking(move || {
        Ok(worker.page_text_with(index, include_ocr.unwrap_or(false))?.into_iter().map(|line| TextLineDto {
            chars: line.chars.into_iter().map(|ch| TextCharDto { c: ch.c, quad: ch.quad.into() }).collect(),
        }).collect())
    }).await
}

#[tauri::command]
pub async fn page_marks(sessions: State<'_, Sessions>, doc_id: u32, index: u32) -> Result<PageMarksDto, ErrorDto> {
    let worker = sessions.get(doc_id)?;
    blocking(move || {
        let result = worker.marks(index)?;
        Ok(PageMarksDto { marks: result.marks.into_iter().map(Into::into).collect(), skipped: result.skipped })
    }).await
}

#[tauri::command]
pub async fn apply_mark(
    app: tauri::AppHandle,
    doc_id: u32,
    index: u32,
    op: MarkOpDto,
) -> Result<ApplyMarkDto, ErrorDto> {
    use tauri::Manager;
    blocking(move || apply_mark_inner(&app.state::<Sessions>(), doc_id, index, op)).await
}

pub(crate) fn apply_mark_inner(sessions: &Sessions, doc_id: u32, index: u32, op: MarkOpDto) -> Result<ApplyMarkDto, ErrorDto> {
    let worker = sessions.get_rw(doc_id)?;
    let result = worker.apply_mark(index, op.into())?;
    Ok(ApplyMarkDto {
        info: dto(doc_id, &worker, &result.info),
        marks: result.marks.into_iter().map(Into::into).collect(),
        dropped_history: result.dropped_history,
        behind_hidden: result.behind_hidden,
        font_warning: result.font_warning,
    })
}

fn added_image((id, size): (ImageId, SizePt)) -> AddedImageDto {
    AddedImageDto { image_id: id.0, width_pt: size.width, height_pt: size.height }
}

#[tauri::command]
pub async fn add_image(sessions: State<'_, Sessions>, doc_id: u32, path: String, crop: Option<CropDto>) -> Result<AddedImageDto, ErrorDto> {
    let worker = sessions.get_rw(doc_id)?;
    blocking(move || {
        let bytes = read_image(&path, IMAGE_LIMIT)?;
        // Kırpılmış görsel tam çözünürlükte kesilir; en uzun kenar 1024 px ile sınırlanır (saklanan kopyayla aynı; PDF şişmez).
        let bytes = match crop {
            Some(crop) => pdf_core::crop_png(&bytes, crop.into(), 1024)?,
            None => bytes,
        };
        Ok(added_image(worker.add_image(bytes)?))
    }).await
}

#[tauri::command]
pub async fn add_image_bytes(
    sessions: State<'_, Sessions>,
    doc_id: u32,
    png_base64: String,
) -> Result<AddedImageDto, ErrorDto> {
    let worker = sessions.get_rw(doc_id)?;
    blocking(move || Ok(added_image(worker.add_image(decode_signature(&png_base64)?)?))).await
}

#[tauri::command]
pub async fn list_signatures(app: AppHandle) -> Result<Vec<SavedSignature>, ErrorDto> {
    blocking(move || app.state::<Store>().list_signatures()).await
}

#[tauri::command]
pub async fn save_signature(app: AppHandle, png_base64: String) -> Result<String, ErrorDto> {
    blocking(move || app.state::<Store>().save_signature(&png_base64)).await
}

#[tauri::command]
pub async fn save_signature_from_path(app: AppHandle, path: String, crop: Option<CropDto>) -> Result<String, ErrorDto> {
    blocking(move || app.state::<Store>().save_signature_from_path(&path, crop.map(Into::into))).await
}

/// En çok 512 px'lik PNG önizleme (base64).
#[tauri::command]
pub async fn image_preview(path: String) -> Result<String, ErrorDto> {
    blocking(move || Ok(encode_base64(&pdf_core::preview_png(&read_image(&path, IMAGE_LIMIT)?, 512)?))).await
}

#[tauri::command]
pub async fn delete_signature(app: AppHandle, id: String) -> Result<(), ErrorDto> {
    blocking(move || app.state::<Store>().delete_signature(&id)).await
}

#[tauri::command]
pub async fn rename_signature(app: AppHandle, id: String, name: String) -> Result<(), ErrorDto> {
    blocking(move || app.state::<Store>().rename_signature(&id, &name)).await
}
