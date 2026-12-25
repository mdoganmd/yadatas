use super::detect::scan_regions;
use super::layer::{write_empty_ocr_layer, write_ocr_layer_in_regions};
use super::{finish_ocr_font, OcrFontHandle, OcrPage, OcrPageImage, PageScan};
use crate::produce::{open_fresh, stamp_of};
use crate::workspace::{backup_source, Secret, Source, Workspace};
use crate::{CoreError, PageRef, RectPt};
use mupdf::{pdf::{PdfDocument, PdfPage}, Colorspace, Device, DisplayList, Matrix, Pixmap, Rect};
use std::collections::{btree_map::Entry, BTreeMap};
use std::sync::Arc;

const OCR_DPI: f32 = 300.;

#[derive(Clone, Copy, Debug)]
pub struct OcrProgress {
    pub done: u32,
    pub total: u32,
}

#[derive(Debug, Default)]
pub struct OcrOutcome {
    pub recognized: u32,
    pub total: u32,
    pub failed: u32,
    pub cancelled: bool,
    pub dropped_history: bool,
}

pub(crate) struct OcrTarget {
    pub(crate) page: PageRef,
    pub(super) keep_out: Vec<RectPt>,
    pub(super) regions: Vec<Rect>,
}

pub(crate) struct OcrRaster {
    pub(crate) pixels: Vec<u8>,
    pub(crate) image: OcrPageImage,
}

/// Okuyucunun sayfası: çizim listesi işçide çıkar, pikselleştirme okuyucunun iş parçacığındadır.
pub(crate) struct OcrList {
    list: DisplayList,
    draw: Matrix,
    image: OcrPageImage,
}

impl OcrList {
    pub(crate) fn rasterise(self) -> Result<OcrRaster, CoreError> {
        let Self { list, draw, image } = self;
        let area = Rect::new(0., 0., image.width as f32, image.height as f32);
        let pixels = raster(&image, |device| list.run(device, &draw, area))?;
        Ok(OcrRaster { pixels, image })
    }
}

#[derive(Default)]
pub(crate) struct OcrJob {
    sources: BTreeMap<u32, OcrSource>,
    sealed: BTreeMap<u32, (u32, Result<Source, CoreError>)>,
}

struct OcrSource {
    doc: PdfDocument,
    font: Option<OcrFontHandle>,
    encrypted: bool,
    written: u32,
}

impl Workspace {
    pub(crate) fn ocr_target(&self, index: u32) -> Result<Option<OcrTarget>, CoreError> {
        let page = self.page_ref(index)?;
        let doc = &self.sources[page.source as usize].doc;
        let (scan, regions) = scan_regions(doc, page.page, page.rotation)?;
        Ok(match scan {
            PageScan::Scanned { keep_out } => Some(OcrTarget {
                page,
                keep_out,
                regions,
            }),
            PageScan::Text | PageScan::AlreadyOcr => None,
        })
    }

    pub(crate) fn render_for_ocr(
        &self,
        target: &OcrTarget,
        limit: u32,
    ) -> Result<OcrRaster, CoreError> {
        let (pdf_page, draw, image) = self.ocr_geometry(target, limit)?;
        let pixels = raster(&image, |device| pdf_page.run_contents(device, &draw))?;
        Ok(OcrRaster { pixels, image })
    }

    /// `render_for_ocr` ile aynı boyut ve dönüşüm; yalnız içerik, pikselsiz.
    pub(crate) fn ocr_list(&self, target: &OcrTarget, limit: u32) -> Result<OcrList, CoreError> {
        let (pdf_page, draw, image) = self.ocr_geometry(target, limit)?;
        let mut list = DisplayList::new(pdf_page.bounds().map_err(render_error)?).map_err(render_error)?;
        let device = Device::from_display_list(&mut list).map_err(render_error)?;
        pdf_page.run_contents(&device, &Matrix::IDENTITY).map_err(render_error)?;
        drop(device);
        Ok(OcrList { list, draw, image })
    }

    fn ocr_geometry(&self, target: &OcrTarget, limit: u32) -> Result<(PdfPage, Matrix, OcrPageImage), CoreError> {
        let page = target.page;
        let source = &self.sources[page.source as usize];
        let pdf = PdfDocument::try_from(source.doc.inner.clone()).map_err(render_error)?;
        let pdf_page = pdf.load_pdf_page(page.page as i32).map_err(render_error)?;
        let bounds = pdf_page.bounds().map_err(render_error)?;
        let longest = bounds.width().max(bounds.height());
        if limit == 0 || !longest.is_finite() || bounds.is_empty() {
            return Err(CoreError::ImageInvalid);
        }
        let scale = (OCR_DPI / 72.).min((limit as f32 - 0.01) / longest);
        let ctm = crate::render::rotated_ctm(bounds, scale, page.rotation);
        let device_bounds = bounds.transform(&ctm).round();
        let width = device_bounds.width().max(1) as u32;
        let height = device_bounds.height().max(1) as u32;
        if width > limit || height > limit {
            return Err(CoreError::ImageTooLarge);
        }
        let mut draw = ctm;
        draw.concat(Matrix::new_translate(
            -(device_bounds.x0 as f32),
            -(device_bounds.y0 as f32),
        ));
        let mut to_page = draw.invert().ok_or(CoreError::ImageInvalid)?;
        to_page.concat(
            pdf_page
                .ctm()
                .map_err(render_error)?
                .invert()
                .ok_or(CoreError::ImageInvalid)?,
        );
        Ok((pdf_page, draw, OcrPageImage { width, height, to_page }))
    }
}

/// Beyaz zemine `paint` ile çizip BGRA baytlarını döndürür.
fn raster(image: &OcrPageImage, paint: impl FnOnce(&Device) -> Result<(), mupdf::Error>) -> Result<Vec<u8>, CoreError> {
    let mut pixmap =
        Pixmap::new_with_w_h(&Colorspace::device_bgr(), image.width as i32, image.height as i32, true)
            .map_err(render_error)?;
    pixmap.clear_with(255).map_err(render_error)?;
    let device = Device::from_pixmap(&pixmap).map_err(render_error)?;
    paint(&device).map_err(render_error)?;
    drop(device);
    // Kopyadan hemen sonra pixmap bırakılır: sonraki adımlar sırasında bellekte iki kopya birden tutulmaz.
    Ok(pixmap.samples().to_vec())
}

fn render_error(_: mupdf::Error) -> CoreError {
    CoreError::Internal("OCR render failed".into())
}

impl OcrSource {
    fn open(source: &Source) -> Result<Self, CoreError> {
        if source.bytes.is_none() && stamp_of(&source.path) != source.stamp {
            return Err(CoreError::SourceChanged);
        }
        let (doc, encrypted) = open_fresh(source)?;
        Ok(Self {
            doc,
            font: None,
            encrypted,
            written: 0,
        })
    }

    fn seal(self, source: &Source) -> Result<Source, CoreError> {
        let Self {
            mut doc,
            font,
            encrypted,
            ..
        } = self;
        // Alt kümeleme başarısız olursa tam yazı tipiyle devam et.
        if let Some(font) = font {
            let _ = finish_ocr_font(&mut doc, font);
        }
        let bytes = Arc::new(crate::redact::write_source_copy(&mut doc, encrypted)?);
        backup_source(
            bytes,
            source.path.clone(),
            source.password.as_ref().map(Secret::dup),
            Some(source.sizes.clone()),
            source.lineage,
            source.page_info_settings.clone(),
        )
    }
}

impl OcrJob {
    pub(crate) fn write(
        &mut self,
        ws: &Workspace,
        target: OcrTarget,
        image: OcrPageImage,
        words: &OcrPage,
    ) -> Result<(), CoreError> {
        let page = target.page;
        let source = match self.sources.entry(page.source) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                entry.insert(OcrSource::open(&ws.sources[page.source as usize])?)
            }
        };
        let count = if words.lines.iter().all(|line| line.words.is_empty()) {
            0
        } else {
            let font = match &mut source.font {
                Some(font) => font,
                slot @ None => slot.insert(OcrFontHandle::new(&source.doc)?),
            };
            write_ocr_layer_in_regions(
                &mut source.doc,
                font,
                page.page,
                &image,
                words,
                &target.keep_out,
                Some(&target.regions),
            )?
        };
        if count == 0 {
            write_empty_ocr_layer(&mut source.doc, page.page, page.rotation)?;
        }
        source.written += 1;
        Ok(())
    }

    pub(crate) fn seal_source(&mut self, ws: &Workspace, id: u32) {
        if let Some(staged) = self.sources.remove(&id).filter(|staged| staged.written > 0) {
            let source = &ws.sources[id as usize];
            let written = staged.written;
            let result = staged.seal(source).map(|mut copy| {
                copy.ocr_origin = Some(source.ocr_origin.unwrap_or(id));
                copy
            });
            self.sealed.insert(id, (written, result));
        }
    }

    pub(crate) fn finish(mut self, ws: &mut Workspace, outcome: &mut OcrOutcome) {
        // Bir geri çağırım yarıda kesilirse de yazılmış sayfalar kalır.
        while let Some((&id, _)) = self.sources.first_key_value() {
            self.seal_source(ws, id);
        }
        let mut started = false;
        for (id, (written, copy)) in self.sealed {
            let Ok(copy) = copy else {
                outcome.failed += written;
                continue;
            };
            if !started {
                ws.history.push(ws.state());
                started = true;
            }
            ws.replace_source(id, copy);
            outcome.recognized += written;
        }
        if started {
            outcome.dropped_history = ws.finish_source_edit();
        }
    }
}
