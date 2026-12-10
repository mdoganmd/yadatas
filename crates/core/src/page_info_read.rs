use crate::marks::{ImageId, MarkStore};
use crate::page_info::{Keep, PageInfo, PageUid, Scope, WatermarkContent};
use mupdf::pdf::{OptionalContentRef, PdfDocument, PdfObject};
use mupdf::{ColorParams, Colorspace, Device, Error, ImageFormat, Matrix, Pixmap};
use std::collections::HashSet;
use std::sync::Arc;

pub(crate) const SETTINGS: &str = "YadatasPageInfo";
pub(crate) const LAYER_NAME: &str = "Yadataş filigranı";
pub(crate) const LAYER_IMAGE: &str = "YadatasPageInfoImage";
pub(crate) const LAYER_IMAGE_SIZE: &str = "YadatasPageInfoImageSize";
pub(crate) const LAYER_IMAGE_EXTENT: &str = "YadatasPageInfoImageExtent";
pub(crate) const FORM_LAYER: &str = "YadatasPageInfoLayer";
pub(crate) const WRAP_LAYER: &str = "YadatasPageInfoWrap";

pub(crate) fn name_is(object: &PdfObject, key: &str, name: &[u8]) -> Result<bool, Error> {
    Ok(object
        .get_dict(key)?
        .is_some_and(|value| value.as_name().is_ok_and(|value| value == name)))
}

pub(crate) fn settings(object: &PdfObject) -> Option<String> {
    let value = layer_marker(object)?;
    if !value.is_string().ok()? {
        return None;
    }
    value.as_string().ok()
}

fn layer_marker(object: &PdfObject) -> Option<PdfObject> {
    if !name_is(object, "Type", b"OCG").ok()? {
        return None;
    }
    object.get_dict(SETTINGS).ok()?
}

pub(crate) fn layers(pdf: &PdfDocument) -> Result<Vec<(OptionalContentRef, PdfObject)>, Error> {
    let Some(groups) = pdf
        .catalog()?
        .get_dict("OCProperties")?
        .and_then(|props| props.get_dict("OCGs").ok().flatten())
        .filter(|groups| groups.is_array().unwrap_or(false))
    else {
        return Ok(Vec::new());
    };
    groups
        .array_iter()?
        .filter_map(|group| {
            let group = group.ok()?;
            let reference = OptionalContentRef::new(group.as_indirect().ok()?).ok()?;
            layer_marker(&group)?;
            Some(Ok((reference, group)))
        })
        .collect()
}

pub(crate) fn layer_with_settings(
    pdf: &PdfDocument,
    json: &str,
) -> Result<(OptionalContentRef, PdfObject), Error> {
    let mut candidates = layers(pdf)?
        .into_iter()
        .filter(|(_, group)| settings(group).as_deref() == Some(json));
    let layer = candidates
        .next()
        .ok_or_else(|| crate::render::marks_draw::invalid("missing watermark layer"))?;
    if candidates.next().is_some() {
        return Err(crate::render::marks_draw::invalid(
            "ambiguous watermark layer",
        ));
    }
    Ok(layer)
}

pub(crate) fn map_scopes(
    info: &mut PageInfo,
    mut map: impl FnMut(&mut Scope) -> Option<()>,
) -> Option<()> {
    if let Some(item) = &mut info.watermark {
        map(&mut item.scope)?;
    }
    if let Some(item) = &mut info.numbers {
        map(&mut item.scope)?;
    }
    if let Some(item) = &mut info.header_footer {
        map(&mut item.scope)?;
    }
    Some(())
}

pub(crate) fn removable(info: &PageInfo) -> PageInfo {
    let mut info = info.clone();
    info.watermark.take_if(|w| w.keep == Keep::Baked);
    info.numbers.take_if(|n| n.keep == Keep::Baked);
    info.header_footer.take_if(|h| h.keep == Keep::Baked);
    info.foreign_removal = false;
    info
}

pub(crate) fn image_number(info: &mut PageInfo, number: ImageId) {
    if let Some(WatermarkContent::Image { image, .. }) =
        info.watermark.as_mut().map(|item| &mut item.content)
    {
        *image = number;
    }
}

fn checked_size(width: i32, height: i32) -> Option<(i32, i32)> {
    (width > 0
        && height > 0
        && i64::from(width) * i64::from(height) <= crate::image_tools::MAX_PIXELS as i64)
        .then_some((width, height))
}

pub(crate) fn image_size(image: &PdfObject) -> Option<(i32, i32)> {
    checked_size(
        image.get_dict("Width").ok()??.as_int().ok()?,
        image.get_dict("Height").ok()??.as_int().ok()?,
    )
}

fn stored_size(value: &PdfObject) -> Option<(i32, i32)> {
    checked_size(
        value.get_array(0).ok()??.as_int().ok()?,
        value.get_array(1).ok()??.as_int().ok()?,
    )
}

fn image_bytes(pdf: &PdfDocument, image: &PdfObject, group: &PdfObject) -> Option<Vec<u8>> {
    if !image.is_stream().ok()? || !name_is(image, "Subtype", b"Image").ok()? {
        return None;
    }
    let size = image_size(image)?;
    if let Some(stored) = group.get_dict(LAYER_IMAGE_SIZE).ok()? {
        (stored_size(&stored)? == size).then_some(())?;
    }
    for key in ["SMask", "Mask"] {
        if let Some(mask) = image
            .get_dict(key)
            .ok()?
            .filter(|mask| mask.is_stream().unwrap_or(false))
        {
            image_size(&mask)?;
        }
    }
    let image = pdf.load_page_info_image(image).ok()?;
    let (width, height) = checked_size(
        i32::try_from(image.width()).ok()?,
        i32::try_from(image.height()).ok()?,
    )?;
    ((width, height) == size).then_some(())?;
    let mask = image.mask();
    if let Some(mask) = &mask {
        checked_size(
            i32::try_from(mask.width()).ok()?,
            i32::try_from(mask.height()).ok()?,
        )?;
    }
    let mut pix = Pixmap::new_with_w_h(&Colorspace::device_rgb(), width, height, true).ok()?;
    pix.clear().ok()?;
    let device = Device::from_pixmap(&pix).ok()?;
    let matrix = Matrix::new_scale(width as f32, height as f32);
    if let Some(mask) = &mask {
        device.clip_image_mask(mask, &matrix).ok()?;
    }
    let filled = device.fill_image(&image, &matrix, 1., ColorParams::default());
    if mask.is_some() {
        device.pop_clip().ok()?;
    }
    filled.ok()?;
    drop(device);
    let mut bytes = Vec::new();
    pix.write_to(&mut bytes, ImageFormat::PNG).ok()?;
    (bytes.len() <= 100 * 1024 * 1024).then_some(bytes)
}

struct ReadLayer {
    info: PageInfo,
    json: String,
    image: Option<PdfObject>,
}

fn read_layer(layer: &PdfObject, pages: &[PageUid]) -> Option<ReadLayer> {
    let json = settings(layer)?;
    if json.len() > 32_768usize.saturating_add(pages.len().saturating_mul(36)) {
        return None;
    }
    let mut info: PageInfo = serde_json::from_str(&json).ok()?;
    if info != removable(&info) || !info.has_overlay() {
        return None;
    }
    map_scopes(&mut info, |scope| {
        if let Scope::Pages(indexes) = scope {
            for index in indexes {
                *index = *pages.get(usize::try_from(index.0).ok()?)?;
            }
        }
        Some(())
    })?;
    let image_xref = info.image();
    let image = match image_xref {
        Some(ImageId(number)) => {
            let object = layer.get_dict(LAYER_IMAGE).ok()??;
            if u64::try_from(object.as_indirect().ok()?).ok()? != number {
                return None;
            }
            Some(object)
        }
        None => None,
    };
    info.validate(pages, |id| Some(id) == image_xref && image.is_some())
        .ok()?;
    Some(ReadLayer { info, json, image })
}

pub(crate) fn read(
    doc: &crate::Document,
    pages: &[PageUid],
    marks: &mut MarkStore,
) -> Option<(PageInfo, Arc<str>)> {
    let pdf = PdfDocument::try_from(doc.inner.clone()).ok()?;
    let mut candidates = layers(&pdf).ok()?.into_iter().filter_map(|(_, layer)| {
        let settings = read_layer(&layer, pages)?;
        Some((layer, settings))
    });
    let (
        layer,
        ReadLayer {
            mut info,
            json,
            image,
        },
    ) = candidates.next()?;
    // Birden çok geçerli aday varsa katalog sırası sahipliği belirlemesin.
    if candidates.next().is_some() {
        return None;
    }
    if let Some(object) = image {
        let bytes = image_bytes(&pdf, &object, &layer)?;
        let (_, reencode_for_pdf) = crate::image_tools::check_image_embedding(&bytes).ok()?;
        let extent = layer
            .get_dict(LAYER_IMAGE_EXTENT)
            .ok()?
            .as_ref()
            .and_then(stored_size);
        image_number(&mut info, marks.store_image(bytes, extent, reencode_for_pdf));
    }
    Some((info, Arc::from(json)))
}

fn watermark_annotation(object: &PdfObject) -> Result<bool, Error> {
    Ok(name_is(object, "Subtype", b"Watermark")?
        && (object.get_dict("Type")?.is_none() || name_is(object, "Type", b"Annot")?))
}

pub(crate) fn foreign_annotation(object: &PdfObject) -> bool {
    watermark_annotation(object).unwrap_or(false)
}

// Paylaşılan Form XObject'ler etkilenmesin diye yalnız sayfa akışları taranır.
pub(crate) fn has_foreign(pdf: &PdfDocument, page: &PdfObject) -> Result<bool, Error> {
    let Some(count) = pdf.filter_foreign_watermark_blocks(page, false)? else {
        return Ok(false);
    };
    Ok(count > 0 || crate::produce::annots(page)?.iter().any(foreign_annotation))
}

pub(crate) fn remove_foreign(pdf: &PdfDocument, page: &mut PdfObject) -> Result<bool, Error> {
    let Some(count) = pdf.filter_foreign_watermark_blocks(page, true)? else {
        return Ok(false);
    };
    let mut removed = count > 0;
    let annots = crate::produce::annots(page)?;
    if annots.iter().any(foreign_annotation) {
        let mut retained = pdf.new_array()?;
        for annot in annots
            .into_iter()
            .filter(|annot| !foreign_annotation(annot))
        {
            retained.array_push(annot)?;
        }
        if retained.len()? == 0 {
            page.dict_delete("Annots")?;
        } else {
            page.dict_put("Annots", retained)?;
        }
        removed = true;
    }
    Ok(removed)
}

fn belongs(object: &PdfObject, layers: &HashSet<i32>) -> bool {
    object
        .as_indirect()
        .is_ok_and(|xref| layers.contains(&xref))
}

fn remove_wrap(
    pdf: &mut PdfDocument,
    page: &mut PdfObject,
    layers: &HashSet<i32>,
) -> Result<(), Error> {
    let Some(contents) = page.get_dict("Contents")? else {
        return Ok(());
    };
    if !contents.is_array()? {
        return Ok(());
    }
    let mut pair = Vec::new();
    for (index, stream) in contents.array_iter()?.enumerate() {
        let stream = stream?;
        if stream
            .get_dict(WRAP_LAYER)?
            .is_some_and(|group| belongs(&group, layers))
        {
            pair.push((index as i32, stream));
        }
    }
    let [(start, open), (end, close)] = pair.as_slice() else {
        return Ok(());
    };
    if open.read_stream()? != b"q\n" || close.read_stream()? != b"Q\n" {
        return Ok(());
    }
    let mut retained = pdf.new_array()?;
    for (index, stream) in contents.array_iter()?.enumerate() {
        if index as i32 == *end {
            // Kapanış Q'su özgün akıştan artan yazmaçları temizliyordu.
            let boundary = mupdf::Buffer::from_bytes(b"/YadatasPageInfoWrap MP\n")?;
            retained.array_push(pdf.add_stream(&boundary, None, false)?)?;
        } else if index as i32 != *start {
            retained.array_push(stream?)?;
        }
    }
    page.dict_put("Contents", retained)
}

pub(crate) fn remove_file_page(
    pdf: &mut PdfDocument,
    page: &mut PdfObject,
    json: &str,
) -> Result<bool, Error> {
    let Some(resources) = page.get_dict_inheritable("Resources")? else {
        return Ok(false);
    };
    let Some(properties) = resources.get_dict("Properties")? else {
        return Ok(false);
    };
    let mut entries = Vec::new();
    let mut layers = HashSet::new();
    for pair in properties.dict_iter()? {
        let (key, object) = pair?;
        if settings(&object).as_deref() == Some(json) {
            if let Ok(xref) = object.as_indirect() {
                entries.push(key);
                layers.insert(xref);
            }
        }
    }
    if layers.is_empty() {
        return Ok(false);
    }
    remove_wrap(pdf, page, &layers)?;
    let mut removed = false;
    for &xref in &layers {
        removed |= pdf.filter_watermark_blocks(page, OptionalContentRef::new(xref)?, true)? > 0;
    }
    let mut resources = resources.copy_dict()?;
    let mut properties = properties.copy_dict()?;
    for key in entries {
        properties.dict_delete(key)?;
    }
    if properties.dict_len()? == 0 {
        resources.dict_delete("Properties")?;
    } else {
        resources.dict_put("Properties", properties)?;
    }
    if let Some(objects) = resources.get_dict("XObject")? {
        let mut objects = objects.copy_dict()?;
        let mut keys = Vec::new();
        for entry in objects.dict_iter()? {
            let (key, object) = entry?;
            if object
                .get_dict(FORM_LAYER)?
                .is_some_and(|layer| belongs(&layer, &layers))
            {
                keys.push(key);
            }
        }
        for key in keys {
            objects.dict_delete(key)?;
        }
        if objects.dict_len()? == 0 {
            resources.dict_delete("XObject")?;
        } else {
            resources.dict_put("XObject", objects)?;
        }
    }
    page.dict_put("Resources", resources)?;
    Ok(removed)
}

fn strip_array(array: &mut PdfObject, layers: &HashSet<i32>, depth: u8) -> Result<(), Error> {
    if depth == 0 {
        return Err(crate::render::marks_draw::invalid(
            "optional content order is too deep",
        ));
    }
    for i in (0..array.len()? as i32).rev() {
        let Some(mut item) = array.get_array(i)? else {
            continue;
        };
        if belongs(&item, layers) {
            array.array_delete(i)?;
        } else if item.is_array()? {
            strip_array(&mut item, layers, depth - 1)?;
        }
    }
    Ok(())
}

fn strip_config(config: &PdfObject, layers: &HashSet<i32>) -> Result<(), Error> {
    for key in ["Order", "ON", "OFF", "RBGroups", "Locked"] {
        if let Some(mut list) = config
            .get_dict(key)?
            .filter(|object| object.is_array().unwrap_or(false))
        {
            strip_array(&mut list, layers, 32)?;
        }
    }
    if let Some(usages) = config
        .get_dict("AS")?
        .filter(|object| object.is_array().unwrap_or(false))
    {
        for usage in usages.array_iter()? {
            if let Some(mut groups) = usage?
                .get_dict("OCGs")?
                .filter(|object| object.is_array().unwrap_or(false))
            {
                strip_array(&mut groups, layers, 32)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn remove_file_catalog(pdf: &PdfDocument, json: &str) -> Result<(), Error> {
    let layers: HashSet<_> = layers(pdf)?
        .into_iter()
        .filter(|(_, group)| settings(group).as_deref() == Some(json))
        .map(|(reference, _)| reference.xref())
        .collect();
    strip_catalog(pdf, &layers)
}

pub(crate) fn bake_file_layers(pdf: &PdfDocument) -> Result<(), Error> {
    let groups = layers(pdf)?;
    if groups.is_empty() {
        return Ok(());
    }
    let layers = groups
        .iter()
        .map(|(reference, _)| reference.xref())
        .collect();
    for index in 0..pdf.page_count()? {
        let mut page = pdf.find_page(index)?;
        if let Some(contents) = page.get_dict("Contents")? {
            let strip_wrap = |mut stream: PdfObject| -> Result<(), Error> {
                if stream
                    .get_dict(WRAP_LAYER)?
                    .is_some_and(|group| belongs(&group, &layers))
                {
                    stream.dict_delete(WRAP_LAYER)?;
                }
                Ok(())
            };
            if contents.is_array()? {
                for stream in contents.array_iter()? {
                    strip_wrap(stream?)?;
                }
            } else {
                strip_wrap(contents)?;
            }
        }
        let Some(resources) = page.get_dict_inheritable("Resources")? else {
            continue;
        };
        if let Some(properties) = resources.get_dict("Properties")? {
            let mut entries = Vec::new();
            let mut page_layers = HashSet::new();
            for entry in properties.dict_iter()? {
                let (key, object) = entry?;
                if belongs(&object, &layers) {
                    entries.push(key);
                    page_layers.insert(object.as_indirect()?);
                }
            }
            if !entries.is_empty() {
                for xref in page_layers {
                    pdf.bake_page_info_layer(&page, OptionalContentRef::new(xref)?)?;
                }
                let mut properties = properties.copy_dict()?;
                for key in entries {
                    properties.dict_delete(key)?;
                }
                let mut resources = resources.copy_dict()?;
                if properties.dict_len()? == 0 {
                    resources.dict_delete("Properties")?;
                } else {
                    resources.dict_put("Properties", properties)?;
                }
                page.dict_put("Resources", resources)?;
            }
        }
        if let Some(forms) = resources.get_dict("XObject")? {
            for entry in forms.dict_iter()? {
                let (_, mut form) = entry?;
                if form
                    .get_dict(FORM_LAYER)?
                    .is_some_and(|group| belongs(&group, &layers))
                {
                    form.dict_delete(FORM_LAYER)?;
                }
            }
        }
    }
    strip_catalog(pdf, &layers)?;
    for (_, mut group) in groups {
        for key in [SETTINGS, LAYER_IMAGE, LAYER_IMAGE_SIZE, LAYER_IMAGE_EXTENT] {
            group.dict_delete(key)?;
        }
    }
    Ok(())
}

fn strip_catalog(pdf: &PdfDocument, layers: &HashSet<i32>) -> Result<(), Error> {
    if layers.is_empty() {
        return Ok(());
    }
    let mut catalog = pdf.catalog()?;
    let Some(properties) = catalog.get_dict("OCProperties")? else {
        return Ok(());
    };
    if let Some(mut groups) = properties.get_dict("OCGs")? {
        strip_array(&mut groups, layers, 32)?;
        if groups.len()? == 0 {
            return catalog.dict_delete("OCProperties");
        }
    }
    if let Some(config) = properties.get_dict("D")? {
        strip_config(&config, layers)?;
    }
    if let Some(configs) = properties
        .get_dict("Configs")?
        .filter(|object| object.is_array().unwrap_or(false))
    {
        for config in configs.array_iter()? {
            strip_config(&config?, layers)?;
        }
    }
    Ok(())
}
