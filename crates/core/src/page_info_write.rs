use crate::marks::ImageMap;
use crate::page_info::{
    header_text, number_text, Keep, Layout, OnPage, PageInfo, PageUid, Placement, Scope, TextStyle,
    WatermarkContent,
};
use crate::page_info_draw::{
    glyph_positions, image_matrix, slot_position, watermark_position, Position,
};
use crate::page_info_read::{
    image_number, image_size, layer_with_settings, map_scopes, removable, FORM_LAYER, LAYER_IMAGE,
    LAYER_IMAGE_EXTENT, LAYER_IMAGE_SIZE, LAYER_NAME, SETTINGS, WRAP_LAYER,
};
use crate::render::marks_draw::{self, FontCache};
use crate::ImageId;
use mupdf::pdf::{OptionalContentRef, PdfDocument, PdfObject, PdfPage};
use mupdf::{Buffer, Error, Image, Matrix, Rect};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

#[derive(Clone)]
pub struct PageInfoOutput {
    info: PageInfo,
    pages: Vec<OnPage>,
    settings: PageInfo,
}

impl PageInfoOutput {
    pub(crate) fn new(
        info: &PageInfo,
        uids: &[PageUid],
        indexes: &[Option<usize>],
        freeze: bool,
    ) -> Self {
        let layout = Layout::new(info, uids);
        let pages = indexes
            .iter()
            .map(|index| {
                index
                    .and_then(|i| Some(layout.at(i, *uids.get(i)?)))
                    .unwrap_or_default()
            })
            .collect();
        let mut info = info.clone();
        if freeze {
            if let Some(numbers) = &mut info.numbers {
                numbers.keep = Keep::Baked;
            }
            if let Some(header) = &mut info.header_footer {
                if header
                    .cells
                    .iter()
                    .any(|text| text.contains("{page}") || text.contains("{total}"))
                {
                    header.keep = Keep::Baked;
                }
            }
        }
        let mut settings = removable(&info);
        let mut outputs: HashMap<_, Vec<_>> = HashMap::new();
        for (index, from) in indexes.iter().enumerate() {
            if let Some(uid) = from.and_then(|i| uids.get(i)) {
                outputs.entry(*uid).or_default().push(PageUid(index as u64));
            }
        }
        map_scopes(&mut settings, |scope| {
            match scope {
                Scope::Pages(ids) => {
                    *ids = ids
                        .iter()
                        .flat_map(|uid| outputs.get(uid).into_iter().flatten().copied())
                        .collect();
                }
                Scope::All if indexes.iter().any(Option::is_none) => {
                    *scope = Scope::Pages(
                        indexes
                            .iter()
                            .enumerate()
                            .filter_map(|(i, at)| at.map(|_| PageUid(i as u64)))
                            .collect(),
                    );
                }
                Scope::All => {}
            }
            Some(())
        });
        settings.retain_pages(
            &(0..indexes.len() as u64)
                .map(PageUid)
                .collect::<HashSet<_>>(),
        );
        Self {
            info,
            pages,
            settings,
        }
    }

    pub(crate) fn foreign(&self) -> bool {
        self.info.foreign_removal
    }

    pub(crate) fn has_overlay(&self) -> bool {
        self.info.has_overlay()
    }

    pub(crate) fn has_removable_image(&self) -> bool {
        self.settings.image().is_some()
    }

    pub(crate) fn verify_settings(&self, layer: &PdfObject) -> Result<bool, Error> {
        let Some(json) = crate::page_info_read::settings(layer) else {
            return Ok(false);
        };
        let Ok(info) = serde_json::from_str::<PageInfo>(&json) else {
            return Ok(false);
        };
        let mut expected = self.settings.clone();
        if self.has_removable_image() {
            let Some(image) = layer.get_dict(LAYER_IMAGE)? else {
                return Ok(false);
            };
            if !crate::produce::is_image_stream(&image)? {
                return Ok(false);
            }
            image_number(&mut expected, ImageId(image.as_indirect()? as u64));
        }
        Ok(info == expected)
    }

    pub(crate) fn truncate(&mut self, len: usize) {
        self.pages.truncate(len);
        self.settings
            .retain_pages(&(0..len as u64).map(PageUid).collect());
    }
}

#[derive(Default)]
pub(crate) struct ExpectedPage {
    pub(crate) blocks: usize,
    pub(crate) forms: Vec<ExpectedForm>,
    pub(crate) rendered_text: Option<String>,
}

impl ExpectedPage {
    pub(crate) fn has_text(&self) -> bool {
        self.forms.iter().any(|form| form.text)
    }
}

pub(crate) struct ExpectedForm {
    slot: i32,
    text: bool,
    image: bool,
}

const FORM_SLOT: &str = "YadatasPageInfoForm";

fn matrix_args(matrix: &Matrix) -> String {
    let Matrix { a, b, c, d, e, f } = *matrix;
    format!("{a:.6} {b:.6} {c:.6} {d:.6} {e:.6} {f:.6}")
}

struct Form {
    text: String,
    resources: PdfObject,
    has_text: bool,
    has_image: bool,
    missing: bool,
}

impl Form {
    fn new(doc: &PdfDocument) -> Result<Self, Error> {
        Ok(Self {
            text: String::new(),
            resources: doc.new_dict()?,
            has_text: false,
            has_image: false,
            missing: false,
        })
    }

    fn alpha(&mut self, doc: &PdfDocument, opacity: f32) -> Result<(), Error> {
        if opacity != 1. {
            let mut alpha = doc.new_dict()?;
            alpha.dict_put("ca", PdfObject::new_real(opacity)?)?;
            let mut states = doc.new_dict()?;
            states.dict_put("wm", alpha)?;
            self.resources.dict_put("ExtGState", states)?;
            self.text.push_str("/wm gs\n");
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        doc: &mut PdfDocument,
        fonts: &mut FontCache<'_>,
        bounds: Rect,
        content: &str,
        style: TextStyle,
        position: Position,
        opacity: f32,
    ) -> Result<(), Error> {
        if content.trim().is_empty() || opacity == 0. {
            return Ok(());
        }
        let mut glyphs = Vec::new();
        self.missing |= glyph_positions(
            bounds,
            fonts.faces,
            content,
            style,
            position,
            |face, glyph, matrix, _| {
                glyphs.push((face, glyph.code, matrix));
                Ok(())
            },
        )?;
        if glyphs.is_empty() {
            return Ok(());
        }
        let mut resources = self.resources.get_dict("Font")?.unwrap_or(doc.new_dict()?);
        let [r, g, b] = style.color.map(|value| f32::from(value) / 255.);
        self.text.push_str("q\n");
        self.alpha(doc, opacity)?;
        writeln!(self.text, "{r:.6} {g:.6} {b:.6} rg\nBT").expect("String");
        let mut current = None;
        for (face, code, matrix) in glyphs {
            if current != Some(face) {
                let object = fonts.object(doc, face)?;
                let name = format!("F{}", object.as_indirect()?);
                resources.dict_put(name.as_str(), object)?;
                writeln!(self.text, "/{name} 1 Tf").expect("String");
                current = Some(face);
            }
            writeln!(self.text, "{} Tm <{code:04X}> Tj", matrix_args(&matrix)).expect("String");
        }
        self.text.push_str("ET\nQ\n");
        self.resources.dict_put("Font", resources)?;
        self.has_text = true;
        Ok(())
    }

    fn image(
        &mut self,
        doc: &PdfDocument,
        reference: &PdfObject,
        matrix: Matrix,
        opacity: f32,
    ) -> Result<(), Error> {
        let mut objects = doc.new_dict()?;
        objects.dict_put("Im", reference.clone())?;
        self.resources.dict_put("XObject", objects)?;
        let mut flip = Matrix::new(1., 0., 0., -1., 0., 1.);
        flip.concat(matrix);
        self.text.push_str("q\n");
        self.alpha(doc, opacity)?;
        writeln!(self.text, "{} cm /Im Do\nQ", matrix_args(&flip)).expect("String");
        self.has_image = true;
        Ok(())
    }

    fn append(
        self,
        doc: &mut PdfDocument,
        page: &mut PdfPage,
        bounds: Rect,
        overlay: bool,
        layer: Option<OptionalContentRef>,
    ) -> Result<Option<ExpectedForm>, Error> {
        if self.text.is_empty() && layer.is_none() {
            return Ok(None);
        }
        let mut form = doc.new_dict()?;
        form.dict_put("Type", PdfObject::new_name("XObject")?)?;
        form.dict_put("Subtype", PdfObject::new_name("Form")?)?;
        form.dict_put(
            "BBox",
            marks_draw::array(doc, &[bounds.x0, bounds.y0, bounds.x1, bounds.y1])?,
        )?;
        form.dict_put("Resources", self.resources)?;
        if let Some(group) = layer {
            form.dict_put(FORM_LAYER, doc.new_indirect(group.xref(), 0)?)?;
        }
        let mut object = page.object();
        let mut resources = object
            .get_dict_inheritable("Resources")?
            .map(|resources| resources.copy_dict())
            .transpose()?
            .unwrap_or(doc.new_dict()?);
        // Paylaşılan kaynak sözlüğüne başka sayfanın katman başvurusu girmesin.
        let property = if let Some(layer) = layer {
            object.dict_put("Resources", resources)?;
            let property = page.register_optional_content_ref(doc, layer)?;
            resources = page.resources()?;
            Some(property)
        } else {
            None
        };
        let mut xobjects = resources
            .get_dict("XObject")?
            .map(|objects| objects.copy_dict())
            .transpose()?
            .unwrap_or(doc.new_dict()?);
        let used = xobjects
            .dict_iter()?
            .filter_map(|entry| entry.ok()?.1.get_dict(FORM_SLOT).ok()??.as_int().ok())
            .collect::<HashSet<_>>();
        let mut slot = xobjects.dict_len()? as i32;
        let name = loop {
            let candidate = format!("YadatasPageInfo{slot}");
            if !used.contains(&slot) && xobjects.get_dict(candidate.as_str())?.is_none() {
                break candidate;
            }
            slot += 1;
        };
        form.dict_put(FORM_SLOT, PdfObject::new_int(slot)?)?;
        let stream = doc.add_stream(
            &Buffer::from_bytes(self.text.as_bytes())?,
            Some(&form),
            false,
        )?;
        xobjects.dict_put(name.as_str(), stream)?;
        resources.dict_put("XObject", xobjects)?;
        object.dict_put("Resources", resources)?;
        let to_pdf = page
            .ctm()?
            .invert()
            .ok_or_else(|| marks_draw::invalid("invalid page transform"))?;
        let mut invocation = String::new();
        if let Some(property) = property {
            writeln!(invocation, "/OC {property} BDC").expect("String");
        }
        writeln!(invocation, "q\n{} cm /{name} Do\nQ", matrix_args(&to_pdf)).expect("String");
        if layer.is_some() {
            invocation.push_str("EMC\n");
        }
        page.insert_contents(doc, invocation.as_bytes(), overlay)?;
        Ok(Some(ExpectedForm {
            slot,
            text: self.has_text,
            image: self.has_image,
        }))
    }
}

fn settings_error(_: serde_json::Error) -> Error {
    marks_draw::invalid("invalid page info settings")
}

pub(crate) fn fix_image_number(pdf: &PdfDocument, json: &str) -> Result<String, Error> {
    let (_, mut group) = layer_with_settings(pdf, json)?;
    let image = group
        .get_dict(LAYER_IMAGE)?
        .ok_or_else(|| marks_draw::invalid("missing watermark image"))?;
    let mut info: PageInfo = serde_json::from_str(json).map_err(settings_error)?;
    image_number(&mut info, ImageId(image.as_indirect()? as u64));
    write_settings(&mut group, &info)
}

fn write_settings(group: &mut PdfObject, info: &PageInfo) -> Result<String, Error> {
    let json = serde_json::to_string(info).map_err(settings_error)?;
    group.dict_put(SETTINGS, PdfObject::new_string(&json)?)?;
    Ok(json)
}

fn size_array(doc: &PdfDocument, (width, height): (i32, i32)) -> Result<PdfObject, Error> {
    let mut size = doc.new_array()?;
    size.array_push(PdfObject::new_int(width)?)?;
    size.array_push(PdfObject::new_int(height)?)?;
    Ok(size)
}

#[derive(Default)]
pub(crate) struct Written {
    pub(crate) pages: Vec<ExpectedPage>,
    pub(crate) settings: Option<String>,
    pub(crate) missing: bool,
}

pub(crate) fn write(
    doc: &mut PdfDocument,
    fonts: &mut FontCache<'_>,
    images: &ImageMap,
    output: &PageInfoOutput,
) -> Result<Written, Error> {
    let mut info = output.settings.clone();
    let image = if let Some(id) = output.info.image() {
        let source = images
            .get(&id)
            .ok_or_else(|| marks_draw::invalid("image unavailable"))?;
        let bytes = &source.bytes;
        let invalid = |_| marks_draw::invalid("invalid watermark image");
        let original = if !source.reencode_for_pdf && (bytes.starts_with(b"\xff\xd8\xff") || bytes.starts_with(b"\x89PNG\r\n\x1a\n")) {
            let image = Image::from_bytes(bytes)
                .map_err(|_| marks_draw::invalid("invalid watermark image"))?;
            (crate::image_tools::image_exif_orientation(&image) == 1).then_some(image)
        } else {
            None
        };
        let image = match original {
            Some(image) => image,
            None => Image::from_bytes(&crate::image_tools::to_png(bytes).map_err(invalid)?)?,
        };
        let reference = doc.add_image(&image)?;
        Some((image, reference, source.watermark_extent))
    } else {
        None
    };
    let mut written = Written::default();
    let layer = if info.has_overlay() {
        let reference = doc.add_optional_content_group(LAYER_NAME)?;
        let mut group = doc.new_indirect(reference.xref(), 0)?;
        if let Some((image, object, extent)) = image.as_ref().filter(|_| info.image().is_some()) {
            image_number(&mut info, ImageId(object.as_indirect()? as u64));
            group.dict_put(LAYER_IMAGE, object.clone())?;
            group.dict_put(
                LAYER_IMAGE_SIZE,
                size_array(doc, (image.width() as i32, image.height() as i32))?,
            )?;
            if let Some(extent) = extent {
                group.dict_put(LAYER_IMAGE_EXTENT, size_array(doc, *extent)?)?;
            }
        }
        written.settings = Some(write_settings(&mut group, &info)?);
        Some(reference)
    } else {
        None
    };

    written.pages.reserve(output.pages.len());
    for (i, shown) in output.pages.iter().enumerate() {
        let mut expected = ExpectedPage::default();
        if !shown.is_empty() {
            let mut page = doc.load_pdf_page(i as i32)?;
            let bounds = page.bounds()?;
            let front = output
                .info
                .watermark
                .as_ref()
                .filter(|w| shown.watermark && w.placement == Placement::Front);
            let needs_front =
                front.is_some() || shown.numbers.is_some() || shown.header_footer.is_some();
            if needs_front {
                let baked_front = front.is_some_and(|w| w.keep == Keep::Baked)
                    || shown
                        .numbers
                        .zip(output.info.numbers.as_ref())
                        .is_some_and(|(_, n)| n.keep == Keep::Baked)
                    || shown
                        .header_footer
                        .zip(output.info.header_footer.as_ref())
                        .is_some_and(|(_, h)| h.keep == Keep::Baked);
                if let Some(layer) = layer.filter(|_| !baked_front) {
                    for (bytes, overlay) in [(b"q\n", false), (b"Q\n", true)] {
                        let xref = page.insert_contents(doc, bytes, overlay)?;
                        doc.new_indirect(xref, 0)?
                            .dict_put(WRAP_LAYER, doc.new_indirect(layer.xref(), 0)?)?;
                    }
                } else {
                    // Sayfaya işlenen ön öğeler de grafik durumunun yalıtımını kullanır.
                    page.wrap_contents(doc)?;
                }
            }
            for placement in [Placement::Back, Placement::Front] {
                let watermark = output
                    .info
                    .watermark
                    .as_ref()
                    .filter(|w| shown.watermark && w.placement == placement);
                let keeps = if watermark.is_some_and(|w| w.keep == Keep::Removable) {
                    [Keep::Removable, Keep::Baked]
                } else {
                    [Keep::Baked, Keep::Removable]
                };
                for keep in keeps {
                    let mut form = Form::new(doc)?;
                    let mut applies = false;
                    if let Some(w) = watermark.filter(|w| w.keep == keep) {
                        applies = true;
                        match &w.content {
                            WatermarkContent::Text {
                                text,
                                style,
                                opacity,
                                angle_deg,
                            } => {
                                form.text(
                                    doc,
                                    fonts,
                                    bounds,
                                    text,
                                    *style,
                                    watermark_position(bounds, w.anchor, *angle_deg),
                                    *opacity,
                                )?;
                            }
                            WatermarkContent::Image { scale, opacity, .. } => {
                                let (image, reference, extent) = image
                                    .as_ref()
                                    .ok_or_else(|| marks_draw::invalid("image unavailable"))?;
                                form.image(
                                    doc,
                                    reference,
                                    image_matrix(bounds, image, *extent, *scale, w.anchor),
                                    *opacity,
                                )?;
                            }
                        }
                    }
                    if placement == Placement::Front {
                        if let Some((n, count)) = output
                            .info
                            .numbers
                            .as_ref()
                            .filter(|n| n.keep == keep)
                            .zip(shown.numbers)
                        {
                            applies = true;
                            form.text(
                                doc,
                                fonts,
                                bounds,
                                &number_text(n, count),
                                n.style,
                                slot_position(n.slot.index()),
                                1.,
                            )?;
                        }
                        if let Some((h, count)) = output
                            .info
                            .header_footer
                            .as_ref()
                            .filter(|h| h.keep == keep)
                            .zip(shown.header_footer)
                        {
                            applies = true;
                            for (slot, text) in h.cells.iter().enumerate() {
                                form.text(
                                    doc,
                                    fonts,
                                    bounds,
                                    &header_text(text, &h.date, count),
                                    h.style,
                                    slot_position(slot),
                                    1.,
                                )?;
                            }
                        }
                    }
                    written.missing |= form.missing;
                    let group = layer.filter(|_| applies && keep == Keep::Removable);
                    expected.blocks += usize::from(group.is_some());
                    if let Some(form) =
                        form.append(doc, &mut page, bounds, placement == Placement::Front, group)?
                    {
                        expected.forms.push(form);
                    }
                }
            }
        }
        written.pages.push(expected);
    }
    Ok(written)
}

pub(crate) fn verify_forms(
    pdf: &PdfDocument,
    page: &PdfObject,
    expected: &ExpectedPage,
) -> Result<bool, Error> {
    let Some(objects) = xobjects(page)? else {
        return Ok(false);
    };
    for form in &expected.forms {
        let Some(object) = objects
            .dict_iter()?
            .filter_map(Result::ok)
            .map(|(_, object)| object)
            .find(|object| {
                object
                    .get_dict(FORM_SLOT)
                    .ok()
                    .flatten()
                    .and_then(|slot| slot.as_int().ok())
                    == Some(form.slot)
            })
        else {
            return Ok(false);
        };
        if pdf.filter_page_info_form(page, &object, true)? != 1 {
            return Ok(false);
        }
        let content = object.read_stream()?;
        let operators = |name: &[u8]| {
            content
                .split(|byte| byte.is_ascii_whitespace() || *byte == b'>')
                .any(|token| token == name)
        };
        if (form.text && !(operators(b"Tj") || operators(b"TJ")))
            || (form.image && !operators(b"Do"))
        {
            return Ok(false);
        }
        if form.image {
            let Some(images) = object
                .get_dict("Resources")?
                .and_then(|resources| resources.get_dict("XObject").ok().flatten())
            else {
                return Ok(false);
            };
            let linked = object
                .get_dict(FORM_LAYER)?
                .map(|owner| owner.get_dict(LAYER_IMAGE))
                .transpose()?
                .flatten()
                .map(|image| image.as_indirect())
                .transpose()?;
            if !images.dict_iter()?.any(|entry| {
                entry.is_ok_and(|(_, object)| {
                    crate::produce::is_image_stream(&object).unwrap_or(false)
                        && linked.is_none_or(|xref| object.as_indirect().ok() == Some(xref))
                })
            }) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn xobjects(page: &PdfObject) -> Result<Option<PdfObject>, Error> {
    page.get_dict_inheritable("Resources")?
        .map(|resources| resources.get_dict("XObject"))
        .transpose()
        .map(Option::flatten)
}

pub(crate) fn link_rewritten_image(pdf: &PdfDocument, json: &str) -> Result<(), Error> {
    let (layer, mut group) = layer_with_settings(pdf, json)?;
    let mut shared: Option<PdfObject> = None;
    for index in 0..pdf.page_count()? {
        let Some(forms) = xobjects(&pdf.find_page(index)?)? else {
            continue;
        };
        for form in forms.dict_iter()? {
            let (_, form) = form?;
            let owner = form
                .get_dict(FORM_LAYER)?
                .and_then(|group| group.as_indirect().ok());
            if owner != Some(layer.xref()) {
                continue;
            }
            let Some(mut objects) = xobjects(&form)? else {
                continue;
            };
            let mut image = None;
            for item in objects.dict_iter()? {
                let (name, item) = item?;
                if crate::produce::is_image_stream(&item)? {
                    image = Some((name, item));
                    break;
                }
            }
            let Some((name, image)) = image else { continue };
            if let Some(shared) = &shared {
                if shared.as_indirect()? != image.as_indirect()? {
                    objects.dict_put(name, shared.clone())?;
                }
            } else {
                shared = Some(image);
            }
        }
    }
    let image = shared.ok_or_else(|| marks_draw::invalid("missing watermark image"))?;
    let size = image_size(&image).ok_or_else(|| marks_draw::invalid("invalid watermark size"))?;
    let previous = group.get_dict(LAYER_IMAGE)?.as_ref().and_then(image_size);
    if let Some(extent) = previous.filter(|&previous| previous != size) {
        // Altörnekleme görselin sayfadaki ölçüsünü değiştirmesin.
        if group.get_dict(LAYER_IMAGE_EXTENT)?.is_none() {
            group.dict_put(LAYER_IMAGE_EXTENT, size_array(pdf, extent)?)?;
        }
    }
    group.dict_put(LAYER_IMAGE_SIZE, size_array(pdf, size)?)?;
    group.dict_put(LAYER_IMAGE, image)
}
