use crate::document::Document;
use crate::error::CoreError;
use crate::fields_write::{apply_values, FieldDraw, FieldNodes, Item};
use crate::marks::{Mark, MarkStore, Origin, PlacedMark};
use marks_draw::FontFaces;
use crate::page_info::{OnPage, PageInfo};
use crate::PageRef;
use mupdf::pdf::{PdfDocument, PdfGraftMap, PdfObject};
use mupdf::{Colorspace, DisplayList, InsertPdfOptions, Matrix, PageSelection};
use std::collections::HashMap;

#[path = "marks_draw.rs"]
pub(crate) mod marks_draw;

pub const MAX_PIXELS: u64 = 64_000_000;

/// Opak RGBA8, satır satır; `rgba.len() == width * height * 4`.
pub struct RenderedPage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub downscaled: bool,
    pub font_substituted: bool,
}

// Ölçeklenen sınırlar (0, 0)'dan başlar (bkz. `page_ctm`); boyut MuPDF'in 0.001 paylı dışa yuvarlamasıyla aynıdır.
// f64 olduğu için f32'nin en büyük ölçeğinde bile taşmaz.
fn pixel_dims(b: mupdf::Rect, s: f32) -> (f64, f64) {
    let s = f64::from(s);
    let d = |lo: f32, hi: f32| ((f64::from(hi - lo) * s) - 0.001).ceil().max(1.0);
    (d(b.x0, b.x1), d(b.y0, b.y1))
}

/// Ölçek, sonra sınırların başlangıcını (0, 0)'a taşır: başlangıcı kesirli (kırpılmış) sayfalar da tam `ceil(w·s) × ceil(h·s)` çıkar.
pub(crate) fn page_ctm(b: mupdf::Rect, s: f32) -> Matrix {
    Matrix::new(s, 0.0, 0.0, s, -b.x0 * s, -b.y0 * s)
}

/// `page_ctm` + saat yönünde `rotation` (0/90/180/270); sonuç yine (0, 0)'dan başlar.
pub(crate) fn rotated_ctm(b: mupdf::Rect, s: f32, rotation: u16) -> Matrix {
    let (tx, ty) = (-b.x0 * s, -b.y0 * s);
    let (w, h) = ((b.x1 - b.x0) * s, (b.y1 - b.y0) * s);
    match rotation {
        90 => Matrix::new(0.0, s, -s, 0.0, h - ty, tx),
        180 => Matrix::new(-s, 0.0, 0.0, -s, w - tx, h - ty),
        270 => Matrix::new(0.0, -s, s, 0.0, ty, w - tx),
        _ => page_ctm(b, s),
    }
}

/// (kullanılacak ölçek, downscaled): yuvarlama payı yüzünden sınırın altına inene kadar küçültür.
pub(crate) fn capped_scale(bounds: mupdf::Rect, scale: f32) -> (f32, bool) {
    let mut s = scale;
    let mut downscaled = false;
    loop {
        let (w, h) = pixel_dims(bounds, s);
        // NaN/sonsuz sonuç `<=` ile geçemez, yani sınır aşılmış sayılır.
        if w * h <= MAX_PIXELS as f64 {
            return (s, downscaled);
        }
        downscaled = true;
        s *= ((MAX_PIXELS as f64 / (w * h)).sqrt() * 0.9999) as f32;
    }
}

pub(crate) fn rgb_to_rgba(pix: &mupdf::Pixmap) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(pix.width() as usize * pix.height() as usize * 4);
    for px in pix.samples().chunks_exact(pix.n() as usize) {
        rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    rgba
}

impl Document {
    pub(crate) fn conversion_pixmap(&self, index: u32, dpi: u16) -> Result<mupdf::Pixmap, CoreError> {
        let (page, bounds, w, h) = self.conversion_page(index, dpi)?;
        let internal = |_| CoreError::Internal("render failed".into());
        let mut pix = mupdf::Pixmap::new_with_w_h(&Colorspace::device_rgb(), w, h, false).map_err(internal)?;
        pix.clear_with(255).map_err(internal)?;
        pix.set_resolution(i32::from(dpi), i32::from(dpi));
        let device = mupdf::Device::from_pixmap(&pix).map_err(internal)?;
        page.run(&device, &page_ctm(bounds, f32::from(dpi) / 72.)).map_err(internal)?;
        drop(device);
        // Dönüştürücünün yazı tipi bilgisi sonraki ekran çizimine taşınmasın.
        crate::fonts::take_missed();
        Ok(pix)
    }

    pub(crate) fn conversion_page(&self, index: u32, dpi: u16) -> Result<(mupdf::Page, mupdf::Rect, i32, i32), CoreError> {
        self.checked(index, f32::from(dpi) / 72.)?;
        let internal = |_| CoreError::Internal("render failed".into());
        let page = self.inner.load_page(index as i32).map_err(internal)?;
        let bounds = page.bounds().map_err(internal)?;
        // Dışa yuvarlama yerine, DPI için en yakın tam pikseli kullan.
        let pixels = |points: f32| (f64::from(points) * f64::from(dpi) / 72.).round().max(1.);
        let (w, h) = (pixels(bounds.width()), pixels(bounds.height()));
        if ![bounds.x0, bounds.y0, bounds.x1, bounds.y1].iter().all(|v| v.is_finite())
            || w * h > crate::image_tools::MAX_PIXELS as f64
        {
            return Err(CoreError::PageTooLarge { page: index });
        }
        Ok((page, bounds, w as i32, h as i32))
    }

    fn checked(&self, index: u32, scale: f32) -> Result<(), CoreError> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(CoreError::Internal("invalid scale".into()));
        }
        if index >= self.pages {
            return Err(CoreError::PageOutOfRange);
        }
        Ok(())
    }

    /// Havuz yolu: sayfanın görüntü listesini (ucuz) çıkarır; piksele çevirme havuzda yapılır.
    pub(crate) fn display_list(&self, index: u32, scale: f32, rotation: u16) -> Result<(mupdf::DisplayList, Matrix, bool), CoreError> {
        self.checked(index, scale)?;
        let internal = |_| CoreError::Internal("render failed".into());
        let page = self.inner.load_page(index as i32).map_err(internal)?;
        let bounds = page.bounds().map_err(internal)?;
        let (s, downscaled) = capped_scale(bounds, scale);
        Ok((page.to_display_list(true).map_err(internal)?, rotated_ctm(bounds, s, rotation), downscaled))
    }

    /// (liste, matris, küçültüldü, çizilemeyen ekleme sayısı)
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn marked_display_list(
        &self,
        page: PageRef,
        scale: f32,
        originals: &HashMap<i32, &Mark>,
        marks: Option<&[PlacedMark]>,
        store: &MarkStore,
        faces: &mut FontFaces,
        screen: bool,
        preview: bool,
        fields: &mut FieldDraw,
        overlay: Option<(&PageInfo, OnPage)>,
        file_overlay: Option<&str>,
        foreign: bool,
    ) -> Result<(DisplayList, Matrix, bool, usize), CoreError> {
        self.checked(page.page, scale)?;
        marked_page_list(self, page, scale, originals, marks, store, faces, screen, preview, fields, overlay, file_overlay, foreign)
            .map_err(|_| CoreError::Internal("render failed".into()))
    }

    /// scale: 1.0 = 72 dpi.
    pub fn render_page(&self, index: u32, scale: f32) -> Result<RenderedPage, CoreError> {
        self.checked(index, scale)?;
        crate::fonts::take_missed();
        let internal = |_| CoreError::Internal("render failed".into());
        let page = self.inner.load_page(index as i32).map_err(internal)?;
        let bounds = page.bounds().map_err(internal)?;
        let (s, downscaled) = capped_scale(bounds, scale);
        let pix = page
            .to_pixmap(&page_ctm(bounds, s), &Colorspace::device_rgb(), false, true)
            .map_err(internal)?;
        Ok(RenderedPage { width: pix.width(), height: pix.height(), rgba: rgb_to_rgba(&pix), downscaled, font_substituted: crate::fonts::take_missed() })
    }
}

#[cfg(test)]
thread_local! {
    /// Yalnız testler: geçici sayfa kurulumunu başarısız kılar (eklemesiz çizime düşmeyi denemek için).
    pub(crate) static FAIL_TEMP_PAGE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    /// Yalnız testler: bu kaynak açıklamasının aktarımını başarısız kılar (hata yalıtımını denemek için).
    pub(crate) static FAIL_GRAFT: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
    /// Yalnız testler: kurulan geçici sayfa sayısı (değişmemiş sayfa doğrudan çizilir, hiç kurulmaz).
    pub(crate) static TEMP_PAGES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Tek sayfalık geçici belge: sayfa, `/Group`, katmanlar ve alanların belge düzeyi varsayılanları. `/NeedAppearances` kopyalanmaz:
/// MuPDF her yüklemede bütün alan görünümlerini yeniden üretip bizimkilerin üzerine yazardı (Task 1 bulgusu).
pub(crate) fn temp_base(source: &PdfDocument, page: u32) -> Result<(PdfDocument, PdfGraftMap), mupdf::Error> {
    #[cfg(test)]
    TEMP_PAGES.with(|c| c.set(c.get() + 1));
    let mut doc = PdfDocument::new();
    doc.insert_pdf(source, InsertPdfOptions {
        source_pages: PageSelection::Pages(vec![page as usize]),
        ..Default::default()
    })?;
    let source_page = source.find_page(page as i32)?;
    let catalog = source.catalog()?;
    let mut graft = doc.new_graft_map()?;
    let mut target_page = doc.find_page(0)?;
    if let Some(group) = source_page.get_dict("Group")? {
        target_page.dict_put("Group", graft.graft_object(&group)?)?;
    }
    if let Some(layers) = catalog.get_dict("OCProperties")? {
        // Katman sözlüğü ve sayfa kaynakları aynı graft haritasıyla aynı nesnelere başvurur.
        doc.catalog()?.dict_put("OCProperties", graft.graft_object(&layers)?)?;
        if let Some(resources) = source_page.get_dict_inheritable("Resources")? {
            target_page.dict_put("Resources", graft.graft_object(&resources)?)?;
        }
    }
    if let Some(form) = catalog.get_dict("AcroForm")? {
        let mut defaults = doc.new_dict()?;
        for key in ["DA", "DR", "Q"] {
            if let Some(value) = form.get_dict(key)? {
                defaults.dict_put(key, graft.graft_object(&value)?)?;
            }
        }
        doc.catalog()?.dict_put("AcroForm", defaults)?;
    }
    Ok((doc, graft))
}

#[allow(clippy::too_many_arguments)]
fn marked_page_list(
    source: &Document,
    page: PageRef,
    scale: f32,
    originals: &HashMap<i32, &Mark>,
    marks: Option<&[PlacedMark]>,
    store: &MarkStore,
    faces: &mut FontFaces,
    screen: bool,
    preview: bool,
    fields: &mut FieldDraw,
    overlay: Option<(&PageInfo, OnPage)>,
    file_overlay: Option<&str>,
    foreign: bool,
) -> Result<(DisplayList, Matrix, bool, usize), mupdf::Error> {
    #[cfg(test)]
    if FAIL_TEMP_PAGE.with(std::cell::Cell::get) {
        return Err(mupdf::Error::InvalidArgument("forced failure".into()));
    }
    if let Some(overlay) = overlay.filter(|_| marks.is_none() && fields.shown.items.is_empty() && file_overlay.is_none() && !foreign) {
        let target = source.inner.load_page(page.page as i32)?;
        let (list, bounds) = crate::page_info_draw::compose(&target, page.rotation, overlay, store, faces, preview)?;
        let (s, downscaled) = capped_scale(bounds, scale);
        return Ok((list, page_ctm(bounds, s), downscaled, 0));
    }
    let marks = marks.unwrap_or_default();
    let source = PdfDocument::try_from(source.inner.clone())?;
    let index = page.page as i32;
    let (mut doc, mut graft) = temp_base(&source, page.page)?;
    let source_page = source.find_page(index)?;
    let mut page_object = doc.find_page(0)?;
    if let Some(settings) = file_overlay {
        crate::page_info_read::remove_file_page(&mut doc, &mut page_object, settings)?;
    }
    let foreign = foreign && doc.filter_foreign_watermark_blocks(&page_object, true)?.is_some();

    let mut slots = Vec::new();
    if let Some(annots) = source_page.get_dict("Annots")? {
        if annots.is_array()? {
            for item in annots.array_iter()?.filter_map(Result::ok) {
                if foreign && crate::page_info_read::foreign_annotation(&item) {
                    continue;
                }
                let tracked = item.as_indirect().ok().filter(|obj| originals.contains_key(obj));
                slots.push((tracked, item));
            }
        }
    }
    let retained: std::collections::HashSet<i32> = marks.iter().filter_map(|p| match p.origin {
        Origin::File { obj } => Some(obj),
        Origin::New => None,
    }).collect();
    let mut target = doc.load_pdf_page(0)?;
    // shortcut: NoRotate widgets/stamps on app-rotated pages draw differently on the direct and temp paths (the direct path rotates by matrix); unify when the direct path renders with the total /Rotate.
    let rotation = ((target.rotation()?.rem_euclid(360) + 45) / 90 * 90 + i32::from(page.rotation)) % 360;
    target.set_rotation(rotation)?;
    let frame = marks_draw::PageFrame::of(&target)?;

    let known: HashMap<_, _> = slots.iter().filter_map(|(obj, item)| obj.map(|obj| (obj, item))).collect();
    let mut pending = marks.iter();
    enum Entry<'a> {
        File(&'a PdfObject),
        Mark(&'a PlacedMark),
    }
    let mut entries: Vec<_> = slots.iter().filter_map(|(obj, item)| match obj {
        None => Some(Entry::File(item)),
        Some(obj) if retained.contains(obj) => pending.next().map(Entry::Mark),
        _ => None,
    }).collect();
    entries.extend(pending.map(Entry::Mark));
    // Arkadaki görseller içeriğin başına eklenir: önce öndekiler, sonra arkadakiler ters sırayla.
    let behind = |e: &Entry| matches!(e, Entry::Mark(p) if p.behind);
    let (back, mut entries): (Vec<_>, Vec<_>) = entries.into_iter().partition(behind);
    entries.extend(back.into_iter().rev());

    let mut fonts = marks_draw::FontCache::new(faces, &doc);
    let mut state = marks_draw::DrawState::default();
    let mut failed = 0;
    let mut widget_failed = 0usize;
    // Değeri değişmiş alanlar: kaynak açıklama nesnesi → `fields.shown.items` içindeki sıra; kopyaların nesne numarası çizimden sonra yazılır.
    let wanted: HashMap<i32, usize> = fields.shown.items.iter().enumerate().map(|(n, (view, _))| (view.obj, n)).collect();
    let mut targets: Vec<(i32, i32, usize)> = Vec::new();
    let mut nodes = FieldNodes::new();
    for entry in entries {
        // Bir ekleme ya da açıklama çizilemezse yalnız o atlanır.
        let placed = (|| -> Result<(), mupdf::Error> {
            let mark = match entry {
                Entry::File(item) => {
                    // Ekran çiziminde not simgesi çizilmez: arayüz sabit boyda rozet koyar.
                    if screen && item.get_dict("Subtype")?.and_then(|s| s.as_name().ok()).as_deref() == Some(b"Text") {
                        return Ok(());
                    }
                    // Alan kutusunun (`Widget`) aktarımı bozuksa ekleme hatası değil alan hatasıdır.
                    let grafted = match graft_item(&mut doc, &mut graft, &mut nodes, item) {
                        Err(_) if item.get_dict("Subtype").ok().flatten().and_then(|s| s.as_name().ok()).as_deref() == Some(b"Widget") => {
                            widget_failed += 1;
                            return Ok(());
                        }
                        other => other?,
                    };
                    if let Some(grafted) = grafted {
                        let wanted_at = item.as_indirect().ok().and_then(|x| wanted.get(&x).copied());
                        if let (Some(n), Ok(copy)) = (wanted_at, grafted.as_indirect()) {
                            targets.push((copy, crate::fields_write::field_of(&grafted, copy), n));
                        }
                        marks_draw::append_annotation(&doc, &mut target.object(), grafted)?;
                    }
                    return Ok(());
                }
                Entry::Mark(mark) => mark,
            };
            if screen && matches!(mark.mark, Mark::Note { .. }) {
                return Ok(());
            }
            if let Origin::File { obj } = mark.origin {
                if let (Some(old), Some(item)) = (originals.get(&obj).copied(), known.get(&obj)) {
                    // Dosyadaki açıklama olduğu gibi ya da yalnız taşınmış/boyutlanmışsa kendi görünümüyle kalır.
                    if let Some(mut grafted) = graft_item(&mut doc, &mut graft, &mut nodes, item)? {
                        if old == &mark.mark
                            || marks_draw::transform_file_annotation(&doc, &frame, &mut grafted, old, &mark.mark)?
                        {
                            marks_draw::append_annotation(&doc, &mut target.object(), grafted)?;
                            return Ok(());
                        }
                    }
                }
            }
            marks_draw::add_page_marks(&mut doc, &mut target, std::slice::from_ref(mark), &store.images, &mut fonts, &mut state)
        })();
        if placed.is_err() {
            failed += 1;
        }
    }
    // Alan değerleri çizimden sayılır: yazılamayan alan ekleme hatası (`failed`) sayılmaz, ayrı bildirilir.
    let items: Vec<Item> = targets.iter().map(|&(widget, field, n)| Item { source: fields.source, field, widget, view: &fields.shown.items[n].0, value: &fields.shown.items[n].1 }).collect();
    let outcomes = apply_values(&mut doc, &items, fields.shown, &mut fonts, fields.aps, None);
    // Karşılığı çizilemeyen (aktarılamamış) kutular da alan hatasıdır.
    fields.failed = outcomes.iter().filter(|o| o.is_err()).count() + widget_failed.max(fields.shown.items.len().saturating_sub(items.len()));
    state.missing_glyphs |= outcomes.iter().any(|o| matches!(o, Ok(true)));
    // Doğrudan eklenen görünüm sözlükleri, yeni PdfPage yüklenince MuPDF'in listesine girer.
    drop(target);
    let target = doc.load_pdf_page(0)?;
    if let Some((list, bounds)) = overlay.and_then(|overlay| crate::page_info_draw::compose(&target, 0, overlay, store, faces, preview).ok()) {
        let (s, downscaled) = capped_scale(bounds, scale);
        return Ok((list, page_ctm(bounds, s), downscaled, failed + state.failed));
    }
    let bounds = target.bounds()?;
    let (s, downscaled) = capped_scale(bounds, scale);
    Ok((target.to_display_list(true)?, page_ctm(bounds, s), downscaled, failed + state.failed))
}

/// Özgün açıklamanın çizim için temiz bir kopyasını yeni belgeye aktarır; Popup ve Link atlanır.
pub(crate) fn graft_item(
    doc: &mut PdfDocument,
    graft: &mut PdfGraftMap,
    nodes: &mut FieldNodes,
    original: &PdfObject,
) -> Result<Option<PdfObject>, mupdf::Error> {
    #[cfg(test)]
    if original.as_indirect().is_ok_and(|x| x == FAIL_GRAFT.with(std::cell::Cell::get)) {
        return Err(mupdf::Error::InvalidArgument("forced failure".into()));
    }
    if !original.is_dict()? {
        return Ok(None);
    }
    let subtype = original.get_dict("Subtype")?.and_then(|s| s.as_name().ok());
    if matches!(subtype.as_deref(), Some(b"Popup" | b"Link")) {
        return Ok(None);
    }
    let mut copy = original.copy_dict()?;
    let mut field_node = None;
    if subtype.as_deref() == Some(b"Widget") {
        const INHERITED: [&str; 9] = ["FT", "Ff", "V", "DA", "Q", "Opt", "MaxLen", "TI", "I"];
        // Kalıtımlı anahtarlar kopyada alanın kendisine taşınır; `Parent` silindiği için tam ad `/T` olarak durur.
        let flatten = |from: &PdfObject, into: &mut PdfObject| -> Result<(), mupdf::Error> {
            for key in INHERITED {
                if let Some(value) = from.get_dict_inheritable(key)? {
                    into.dict_put(key, value)?;
                }
            }
            if let Some(name) = crate::fields_write::full_name(from)? {
                into.dict_put("T", PdfObject::new_string(&name)?)?;
            }
            Ok(())
        };
        // Alt kutular (kendi `/T`'si yok): alan düğümünün tek kopyası paylaşılır; `/V` ve `/I` yalnız orada durur.
        match crate::fields_write::terminal_parent(original)?.and_then(|node| node.as_indirect().ok().map(|x| (x, node))) {
            Some((x, node)) => {
                if let std::collections::hash_map::Entry::Vacant(slot) = nodes.entry(x) {
                    let mut field = node.copy_dict()?;
                    flatten(&node, &mut field)?;
                    for key in ["Parent", "Kids", "P", "Popup", "IRT", "StructParent", "A", "AA", "Dest"] {
                        field.dict_delete(key)?;
                    }
                    let grafted = graft.graft_object(&field)?;
                    slot.insert(doc.add_object(&grafted)?.as_indirect()?);
                }
                field_node = Some(nodes[&x]);
            }
            None => flatten(original, &mut copy)?,
        }
    }
    for key in ["P", "Parent", "Popup", "IRT", "StructParent", "A", "AA", "Dest"] {
        copy.dict_delete(key)?;
    }
    let grafted = graft.graft_object(&copy)?;
    let mut added = doc.add_object(&grafted)?;
    if let Some(field) = field_node {
        added.dict_put("Parent", doc.new_indirect(field, 0)?)?;
    }
    Ok(Some(added))
}

#[cfg(test)]
#[path = "render_marks_tests.rs"]
mod marks_tests;

#[cfg(test)]
#[path = "render_fields_tests.rs"]
mod fields_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::SizePt;
    use crate::text::{rotate_rect, RectPt};
    use crate::{DocWorker, FontName, Mark, MarkOp, MarkupKind, PointPt, QuadPt, Rgb};
    use mupdf::color::AnnotationColor;
    use mupdf::pdf::{PdfAnnotationType, PdfDocument};
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    struct RenderFixture(PathBuf);

    impl RenderFixture {
        fn new(name: &str, rotation: i32) -> Self {
            let path = std::env::temp_dir().join(format!("pdf-render-{name}-{}.pdf", std::process::id()));
            let mut doc = PdfDocument::new();
            let mut page = doc.new_page((200., 150.)).unwrap();
            if name == "file" || name.starts_with("unknown") {
                let mut note = page.add_text_annotation(mupdf::Rect::new(30., 30., 50., 50.), "Note").unwrap();
                note.update().unwrap();
                let mut square = page.create_annotation(PdfAnnotationType::Square).unwrap();
                square.set_rect(mupdf::Rect::new(80., 80., 110., 110.)).unwrap();
                square.set_interior_color(AnnotationColor::Rgb { red: 0., green: 0., blue: 1. }).unwrap();
                square.update().unwrap();
            }
            page.set_rotation(rotation).unwrap();
            doc.save(path.to_str().unwrap()).unwrap();
            Self(path)
        }

        fn open(&self) -> DocWorker {
            DocWorker::spawn(self.0.clone(), None).unwrap()
        }
    }

    impl Drop for RenderFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn highlight() -> Mark {
        Mark::TextMarkup {
            kind: MarkupKind::Highlight,
            quads: vec![QuadPt {
                ul: PointPt { x: 20., y: 20. }, ur: PointPt { x: 120., y: 20. },
                ll: PointPt { x: 20., y: 40. }, lr: PointPt { x: 120., y: 40. },
            }],
            color: Rgb(255, 255, 0),
        }
    }

    fn pixel(page: &RenderedPage, x: usize, y: usize) -> &[u8] {
        let i = (y * page.width as usize + x) * 4;
        &page.rgba[i..i + 4]
    }

    #[test]
    fn render_includes_new_highlight() {
        let fixture = RenderFixture::new("highlight", 0);
        let worker = fixture.open();
        worker.apply_mark(0, MarkOp::Add(highlight())).unwrap();
        let page = worker.render(0, 1., u64::MAX).unwrap();
        let sample = pixel(&page, 70, 30);
        assert!(sample[0] > 245 && sample[1] > 245 && sample[2] < 200, "{sample:?}");
    }

    #[test]
    fn render_hides_deleted_file_annot() {
        let fixture = RenderFixture::new("file", 0);
        let bytes = std::fs::read(&fixture.0).unwrap();
        let worker = fixture.open();
        let before = worker.render(0, 1., u64::MAX).unwrap();
        assert_ne!(pixel(&before, 40, 40), [255; 4]);
        let note = worker.marks(0).unwrap().marks.remove(0);
        worker.apply_mark(0, MarkOp::Delete(note.id)).unwrap();
        let after = worker.render(0, 1., u64::MAX).unwrap();
        assert_eq!(pixel(&after, 40, 40), [255; 4]);
        assert_eq!(pixel(&after, 95, 95), pixel(&before, 95, 95));
        worker.undo().unwrap();
        assert_eq!(worker.render(0, 1., u64::MAX).unwrap().rgba, before.rgba);
        drop(worker);
        assert_eq!(std::fs::read(&fixture.0).unwrap(), bytes);
    }

    #[test]
    fn screen_render_omits_note_icons_but_other_renders_keep_them() {
        // Dosyadaki not (eklemesiz sayfa) ve yeni eklenen not: ekran çizimi ikisini de çizmez.
        let fixture = RenderFixture::new("unknown-screen", 0); // render_keeps_unknown_annots ile aynı geçici dosyaya yazmasın
        let worker = fixture.open();
        let full = worker.render(0, 1., u64::MAX).unwrap();
        assert_ne!(pixel(&full, 40, 40), [255; 4]);
        let screen = worker.render_screen(0, 1., u64::MAX).unwrap();
        assert_eq!(pixel(&screen, 40, 40), [255; 4]);
        assert_eq!(pixel(&screen, 95, 95), pixel(&full, 95, 95), "other annots stay");
        worker.apply_mark(0, MarkOp::Add(Mark::Note { at: PointPt { x: 120., y: 20. }, text: "n".into(), created: String::new() })).unwrap();
        let full = worker.render(0, 1., u64::MAX).unwrap();
        let screen = worker.render_screen(0, 1., u64::MAX).unwrap();
        assert!(full.rgba.chunks_exact(4).enumerate().any(|(i, px)| px != [255; 4] && i % (full.width as usize) >= 120 && i / full.width as usize <= 45), "thumbnail/print keep the new note");
        assert!(screen.rgba.chunks_exact(4).enumerate().all(|(i, px)| px == [255; 4] || i % (screen.width as usize) < 120 || i / screen.width as usize > 45), "screen omits the new note");
        assert_eq!(pixel(&screen, 95, 95), pixel(&full, 95, 95));
    }

    #[test]
    fn render_keeps_unknown_annots() {
        let fixture = RenderFixture::new("unknown", 0);
        let worker = fixture.open();
        let before = worker.render(0, 1., u64::MAX).unwrap();
        assert_eq!(pixel(&before, 95, 95), [0, 0, 255, 255]);
        worker.apply_mark(0, MarkOp::Add(highlight())).unwrap();
        let after = worker.render(0, 1., u64::MAX).unwrap();
        assert_ne!(pixel(&after, 70, 25), pixel(&before, 70, 25));
        assert_eq!(pixel(&after, 40, 40), pixel(&before, 40, 40));
        assert_eq!(pixel(&after, 95, 95), pixel(&before, 95, 95));
    }

    #[test]
    fn render_note_frame_on_rotated_source() {
        let fixture = RenderFixture::new("rotated-note", 90);
        let worker = fixture.open();
        worker.apply_mark(0, MarkOp::Add(Mark::Note {
            at: PointPt { x: 30., y: 40. }, text: "Note".into(), created: String::new(),
        })).unwrap();
        let note_pixels = |page: &RenderedPage, x: usize, y: usize| {
            let mut icon = Vec::new();
            for (i, px) in page.rgba.chunks_exact(4).enumerate() {
                if px != [255; 4] {
                    let (px_x, px_y) = (i % page.width as usize, i / page.width as usize);
                    assert!((x..x + 20).contains(&px_x) && (y..y + 20).contains(&px_y), "({px_x}, {px_y}) outside ({x}, {y})");
                    icon.push((px_x - x, px_y - y, px.to_vec()));
                }
            }
            assert!(!icon.is_empty());
            icon
        };
        let page = worker.render(0, 1., u64::MAX).unwrap();
        let icon = note_pixels(&page, 30, 40);
        let rotated = worker.render_ref(crate::PageRef { source: 0, page: 0, rotation: 90 }, 1.).unwrap();
        assert_eq!(note_pixels(&rotated, 140, 30), icon);
    }

    #[test]
    fn render_rejects_text_box_over_character_limit() {
        let fixture = RenderFixture::new("text-limit", 0);
        let worker = fixture.open();
        let text_box = |count| Mark::TextBox {
            rect: RectPt { x: 10., y: 10., w: 100., h: 40. },
            text: "ğ".repeat(count), font: FontName::Arial, original: None, bake: false, size: 12.,
            bold: false, italic: false, color: Rgb(0, 0, 0), upright: 0,
        };
        worker.apply_mark(0, MarkOp::Add(text_box(10_000))).unwrap();
        assert!(matches!(worker.apply_mark(0, MarkOp::Add(text_box(10_001))), Err(CoreError::InvalidMark)));
    }

    #[test]
    #[ignore = "sürüm derlemesinde çizim süresini ölçer"]
    fn render_mark_overhead_under_100ms() {
        let report = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/report.pdf");
        let ink = |n: usize| Mark::Ink {
            strokes: vec![(0..20).map(|i| PointPt { x: 20. + (n % 20) as f32 * 8. + i as f32, y: 100. + (n / 20) as f32 * 9. + (i % 3) as f32 }).collect()],
            color: Rgb(0, 0, 255), width: 2., highlighter: n.is_multiple_of(2), stamp: false,
        };
        let text_box = |y: f32, text: &str| Mark::TextBox {
            rect: RectPt { x: 20., y, w: 200., h: 40. }, text: text.into(), font: FontName::Arial, original: None, bake: false, size: 16.,
            bold: false, italic: false, color: Rgb(0, 0, 0), upright: 0,
        };
        let note = |x: f32| Mark::Note { at: PointPt { x, y: 20. }, text: "Not".into(), created: String::new() };
        let basic = || vec![
            highlight(),
            ink(1),
            note(150.),
            text_box(70., "ğüşıöç İ"),
        ];
        // Arial'da bulunmayan, Segoe UI'de bulunan harfler: yedek yazı tipi yolu.
        let segoe = || vec![highlight(), ink(1), note(150.), text_box(70., "Merhaba \u{10d0}\u{10d1}\u{10d2} ğüş")];
        let many = || {
            let mut marks = Vec::new();
            for n in 0..200 {
                marks.push(match n % 4 {
                    0 => highlight(),
                    1 => ink(n),
                    2 => note(20. + (n % 20) as f32 * 20.),
                    _ => text_box(150. + (n % 10) as f32 * 3., "ğüşıöç İ"),
                });
            }
            marks
        };
        let scan = std::env::temp_dir().join(format!("pdf-scan-{}.pdf", std::process::id()));
        {
            // Taranmış sayfa: A4 üzerinde 300 dpi gri görüntü.
            let (w, h) = (2480u32, 3508u32);
            let mut seed = 12345u32;
            let img = image::GrayImage::from_fn(w, h, |x, y| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                image::Luma([(200 + ((x / 40 + y / 40) % 3) * 15) as u8 - (seed >> 29) as u8])
            });
            let mut png = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageLuma8(img).write_to(&mut png, image::ImageFormat::Png).unwrap();
            let mut doc = PdfDocument::new();
            let mut page = doc.new_page((595., 842.)).unwrap();
            page.insert_image(&mut doc, mupdf::Rect::new(0., 0., 595., 842.), mupdf::pdf::PageImageSource::Bytes { data: png.get_ref(), format_hint: None }, Default::default()).unwrap();
            doc.save(scan.to_str().unwrap()).unwrap();
        }
        let mut worst = 0f64;
        for (label, path, marks) in [("arial", report.clone(), basic()), ("segoe fallback", report.clone(), segoe()), ("scanned", scan.clone(), basic()), ("200 marks", report.clone(), many())] {
            let plain = DocWorker::spawn(path.clone(), None).unwrap();
            let marked = DocWorker::spawn(path, None).unwrap();
            for mark in marks {
                marked.apply_mark(0, MarkOp::Add(mark)).unwrap();
            }
            let measure = |doc: &DocWorker| {
                let start = Instant::now();
                let image = doc.render(0, 1.5, u64::MAX).unwrap();
                (start.elapsed().as_secs_f64() * 1000., image)
            };
            let cold = measure(&marked).0;
            assert_ne!(measure(&plain).1.rgba, measure(&marked).1.rgba, "{label}");
            let mut baseline = Vec::new();
            let mut combined = Vec::new();
            let mut overhead = Vec::new();
            for _ in 0..15 {
                let a = measure(&plain).0;
                let b = measure(&marked).0;
                baseline.push(a);
                combined.push(b);
                overhead.push(b - a);
            }
            for samples in [&mut baseline, &mut combined, &mut overhead] {
                samples.sort_by(f64::total_cmp);
            }
            println!("{label}: first marked render {cold:.1} ms; baseline median {:.2}, combined median {:.2}, paired overhead median {:.2}, max {:.2}",
                baseline[7], combined[7], overhead[7], overhead[14]);
            worst = worst.max(overhead[14]);
        }
        let _ = std::fs::remove_file(scan);
        assert!(worst < 100., "worst paired overhead {worst:.1} ms");
    }

    // rotated_ctm ile rotate_rect aynı dönüşümü anlatmalı (90 ile 270'in karışması burada yakalanır).
    #[test]
    fn rotated_ctm_agrees_with_rotate_rect() {
        let size = SizePt { width: 200.0, height: 100.0 };
        let b = mupdf::Rect { x0: 0.0, y0: 0.0, x1: size.width, y1: size.height };
        let r = RectPt { x: 10.0, y: 20.0, w: 30.0, h: 5.0 };
        for rot in [0u16, 90, 180, 270] {
            let m = rotated_ctm(b, 1.0, rot);
            let pts = [(r.x, r.y), (r.x + r.w, r.y), (r.x, r.y + r.h), (r.x + r.w, r.y + r.h)]
                .map(|(x, y)| (m.a * x + m.c * y + m.e, m.b * x + m.d * y + m.f));
            let min = |f: fn(&(f32, f32)) -> f32| pts.iter().map(f).fold(f32::MAX, f32::min);
            let max = |f: fn(&(f32, f32)) -> f32| pts.iter().map(f).fold(f32::MIN, f32::max);
            let want = rotate_rect(r, size, rot);
            let got = RectPt { x: min(|p| p.0), y: min(|p| p.1), w: max(|p| p.0) - min(|p| p.0), h: max(|p| p.1) - min(|p| p.1) };
            for (g, w) in [(got.x, want.x), (got.y, want.y), (got.w, want.w), (got.h, want.h)] {
                assert!((g - w).abs() < 1e-3, "rot {rot}: {got:?} vs {want:?}");
            }
        }
    }
}
