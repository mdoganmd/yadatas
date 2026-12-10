use crate::dto::{DocInfoDto, ErrorDto};
use crate::edit_cmds::{blocking, dto};
use crate::prefetch::Prefetch;
use crate::sessions::Sessions;
use pdf_core::PageInfo;
use tauri::State;

fn checked_info(info: serde_json::Value) -> Result<PageInfo, ErrorDto> {
    serde_json::from_value(info).map_err(|_| pdf_core::CoreError::PageInfoInvalid.into())
}

#[tauri::command]
pub async fn get_page_info(
    sessions: State<'_, Sessions>,
    doc_id: u32,
) -> Result<PageInfo, ErrorDto> {
    let worker = sessions.get(doc_id)?;
    blocking(move || Ok(worker.page_info()?)).await
}

#[tauri::command]
pub async fn set_page_info(
    sessions: State<'_, Sessions>,
    prefetch: State<'_, Prefetch>,
    doc_id: u32,
    info: serde_json::Value,
    generation: u64,
) -> Result<DocInfoDto, ErrorDto> {
    let worker = sessions.get_rw(doc_id)?;
    let result = blocking(move || {
        Ok(dto(
            doc_id,
            &worker,
            &worker.set_page_info_at(checked_info(info)?, Some(generation))?,
        ))
    })
    .await?;
    prefetch.discard_pages(doc_id);
    Ok(result)
}

#[tauri::command]
pub async fn preview_page_info(
    sessions: State<'_, Sessions>,
    prefetch: State<'_, Prefetch>,
    doc_id: u32,
    info: serde_json::Value,
    generation: u64,
) -> Result<DocInfoDto, ErrorDto> {
    let worker = sessions.get_rw(doc_id)?;
    let result = blocking(move || {
        Ok(dto(
            doc_id,
            &worker,
            &worker.set_page_info_preview(checked_info(info)?, generation)?,
        ))
    })
    .await?;
    prefetch.discard_pages(doc_id);
    Ok(result)
}

#[tauri::command]
pub async fn clear_page_info_preview(
    sessions: State<'_, Sessions>,
    doc_id: u32,
    generation: u64,
) -> Result<DocInfoDto, ErrorDto> {
    let worker = sessions.get(doc_id)?;
    let udf = sessions.udf(doc_id);
    blocking(move || {
        Ok(crate::udf_tab::doc_dto_with(
            udf,
            doc_id,
            &worker,
            &worker.clear_page_info_preview(generation)?,
            None,
        ))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdf_core::{
        Anchor, FontName, HeaderFooter, ImageId, Keep, NumberFormat, PageNumbers, PageUid,
        Placement, Scope, Slot, TextStyle, Watermark, WatermarkContent,
    };
    use serde_json::json;

    #[test]
    fn page_info_ipc_json_shape() {
        let style = TextStyle {
            font: FontName::Arial,
            size_pt: 24.,
            color: [1, 2, 3],
        };
        let style_json = json!({ "font": "arial", "sizePt": 24.0, "color": [1, 2, 3] });
        let cases = [
            (
                WatermarkContent::Text {
                    text: "Örnek".into(),
                    style,
                    opacity: 0.5,
                    angle_deg: 30.,
                },
                Anchor::Grid(4),
                NumberFormat::Word {
                    word: "Sayfa".into(),
                },
                json!({ "kind": "text", "text": "Örnek", "style": style_json, "opacity": 0.5, "angleDeg": 30.0 }),
                json!({ "kind": "grid", "index": 4 }),
                json!({ "kind": "word", "word": "Sayfa" }),
            ),
            (
                WatermarkContent::Image {
                    image: ImageId(7),
                    scale: 2.,
                    opacity: 0.75,
                },
                Anchor::Diagonal,
                NumberFormat::OfTotal,
                json!({ "kind": "image", "image": 7, "scale": 2.0, "opacity": 0.75 }),
                json!({ "kind": "diagonal" }),
                json!({ "kind": "ofTotal" }),
            ),
            (
                WatermarkContent::Image {
                    image: ImageId(7),
                    scale: 2.,
                    opacity: 0.75,
                },
                Anchor::Diagonal,
                NumberFormat::Plain,
                json!({ "kind": "image", "image": 7, "scale": 2.0, "opacity": 0.75 }),
                json!({ "kind": "diagonal" }),
                json!({ "kind": "plain" }),
            ),
        ];
        for (content, anchor, format, content_json, anchor_json, format_json) in cases {
            let cells = ["Sayfa {page}", "", "", "", "", ""];
            let model = PageInfo {
                watermark: Some(Watermark {
                    content,
                    anchor,
                    placement: Placement::Back,
                    scope: Scope::Pages(vec![PageUid(3)]),
                    keep: Keep::Removable,
                }),
                numbers: Some(PageNumbers {
                    format,
                    slot: Slot::BottomRight,
                    start: 1,
                    style,
                    scope: Scope::All,
                    keep: Keep::Baked,
                }),
                header_footer: Some(HeaderFooter {
                    cells: cells.map(str::to_owned),
                    style,
                    date: "01.12.2026".into(),
                    scope: Scope::All,
                    keep: Keep::Removable,
                }),
                foreign_removal: true,
            };
            let expected = json!({
                "watermark": { "content": content_json, "anchor": anchor_json, "placement": "back",
                    "scope": { "kind": "pages", "pages": [3] }, "keep": "removable" },
                "numbers": { "format": format_json, "slot": "bottomRight", "start": 1,
                    "style": style_json, "scope": { "kind": "all" }, "keep": "baked" },
                "headerFooter": { "cells": cells, "style": style_json, "date": "01.12.2026",
                    "scope": { "kind": "all" }, "keep": "removable" },
                "foreignRemoval": true,
            });
            assert_eq!(serde_json::to_value(&model).unwrap(), expected);
            assert_eq!(checked_info(expected).unwrap(), model);
        }
        assert_eq!(
            serde_json::to_value(PageInfo::default()).unwrap(),
            json!({
                "watermark": null, "numbers": null, "headerFooter": null, "foreignRemoval": false,
            })
        );
    }
}
