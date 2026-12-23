//! Eklemeleri çıktı belgesine yazar: açıklamalar standart türleriyle ve görünüm bilgisiyle, görsel ve imza sayfa içeriğine.
//! Çizim kodu ekran çizimiyle ortaktır (`marks_draw`); böylece ekran ile kayıt aynı motordan çıkar.
use crate::error::CoreError;
use crate::marks::{ImageMap, Mark, Origin, PlacedMark};
use crate::render::marks_draw::{add_page_marks, append_annotation, transform_file_annotation, DrawState, FontCache, PageFrame};
use mupdf::pdf::{PdfAnnotationType as Kind, PdfDocument, PdfObject};
use std::collections::{HashMap, HashSet};

type PdfResult<T> = Result<T, mupdf::Error>;

fn pdf_err(_: mupdf::Error) -> CoreError {
    CoreError::Internal("pdf operation failed".into())
}

/// Bir çıktı sayfasında yazım sonrası beklenen sayılar (`verify_written` karşılaştırır).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Expected {
    /// Desteklenen (dolaylı) açıklama sayısı: anlık görüntüdeki görsel/imza olmayan eklemeler.
    pub annots: usize,
    /// Görsel/imza eklemelerinin çizildiği XObject adları: her biri kaydedilen sayfada bir görsele çözülmeli.
    pub images: Vec<String>,
}

fn kind_of(name: &[u8]) -> Option<Kind> {
    Some(match name {
        b"Highlight" => Kind::Highlight,
        b"Underline" => Kind::Underline,
        b"StrikeOut" => Kind::StrikeOut,
        b"Ink" => Kind::Ink,
        b"Text" => Kind::Text,
        b"FreeText" => Kind::FreeText,
        _ => return None,
    })
}

/// Sayfadaki desteklenen, dolaylı açıklamalar: (dizideki sıra, tür, nesne). Doğrudan (gömülü) açıklamalar okuyucuda da
/// görülmez; sayım ve silme onlara hiç dokunmaz.
pub(crate) fn supported_annots(page: &PdfObject) -> PdfResult<Vec<(i32, Kind, PdfObject)>> {
    let Some(annots) = page.get_dict("Annots")? else { return Ok(Vec::new()) };
    if !annots.is_array()? {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for (i, item) in annots.array_iter()?.enumerate() {
        let item = item?;
        if !item.is_indirect()? {
            continue;
        }
        let Some(subtype) = item.get_dict("Subtype")? else { continue };
        if !subtype.is_name()? {
            continue;
        }
        if let Some(kind) = kind_of(&subtype.as_name()?) {
            out.push((i as i32, kind, item));
        }
    }
    Ok(out)
}

/// Sayfa kaynaklarındaki görsel XObject sayısı.
#[cfg(test)]
pub(crate) fn count_images(page: &PdfObject) -> PdfResult<usize> {
    let Some(resources) = page.get_dict_inheritable("Resources")? else { return Ok(0) };
    let Some(xobjects) = resources.get_dict("XObject")? else { return Ok(0) };
    let mut count = 0;
    for i in 0..xobjects.dict_len()? {
        let Some(item) = xobjects.get_dict_val(i as i32)? else { continue };
        let is_image = item.get_dict("Subtype")?.is_some_and(|s| s.as_name().is_ok_and(|n| n == b"Image"));
        count += usize::from(is_image);
    }
    Ok(count)
}

fn is_layer(mark: &Mark) -> bool {
    matches!(mark, Mark::Image { .. } | Mark::Signature { .. })
}

pub(crate) fn is_bake_box(mark: &Mark) -> bool {
    matches!(mark, Mark::TextBox { bake: true, .. })
}

/// Çıktı belgesinin `index`. sayfasını anlık görüntüye göre yazar. `marks` sayfadaki desteklenen türlerin TAM kümesidir:
/// anlık görüntüde karşılığı olmayan, dosyadan başarıyla okunmuş açıklamalar kaldırılır. Okunamayan (bozuk, doğrudan)
/// ya da kaynakla eşlenemeyen açıklamalara dokunulmaz. Dokunulmamış dosya açıklaması nesnesiyle olduğu gibi kalır; yalnız
/// taşınan/boyutlanan görünümünü korur, rengi ya da metni değişen bizim kurallarımızla yeniden çizilir.
/// `originals`: dosyadan okunan eklemeler (kaynak nesne numarası → özgün). `mapping`: `None` ise sayfa tabandır (nesne
/// numaraları kaynakla aynı); aksi halde aktarılmış sayfadır ve kaynak nesne numarasını çıktıdaki nesneye eşler.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_page_marks(
    doc: &mut PdfDocument,
    index: i32,
    marks: &[PlacedMark],
    originals: &HashMap<i32, &Mark>,
    mapping: Option<&HashMap<i32, PdfObject>>,
    images: &ImageMap,
    fonts: &mut FontCache,
    state: &mut DrawState,
) -> Result<Expected, CoreError> {
    let mut target = doc.find_page(index).map_err(pdf_err)?;
    let present = supported_annots(&target).map_err(pdf_err)?;
    let by_source: HashMap<i32, PdfObject> = match mapping {
        None => present.iter().filter_map(|(_, _, annot)| annot.as_indirect().ok().map(|n| (n, annot.clone()))).collect(),
        Some(map) => map.iter().map(|(src, annot)| (*src, annot.clone())).collect(),
    };
    // Yalnız dosyadan okunabilmiş ve çıktı sayfasında gerçekten bulunan açıklamalar bizim yönetimimizdedir.
    let present_nums: HashSet<i32> = present.iter().filter_map(|(_, _, annot)| annot.as_indirect().ok()).collect();
    let owned: HashMap<i32, PdfObject> = by_source
        .into_iter()
        .filter(|(src, annot)| originals.contains_key(src) && annot.as_indirect().is_ok_and(|n| present_nums.contains(&n)))
        .collect();
    let owned_nums: HashSet<i32> = owned.values().filter_map(|annot| annot.as_indirect().ok()).collect();
    // Yalnız düzeltme ekleniyorsa dosyadaki açıklamalar bağlantı ve alanlarla aynı sırada kalır.
    let only_bake_added = marks.iter().any(|p| is_bake_box(&p.mark))
        && marks.iter().filter(|p| !is_bake_box(&p.mark)).map(|p| match p.origin {
            Origin::File { obj } if originals.get(&obj) == Some(&&p.mark) => owned.get(&obj).and_then(|a| a.as_indirect().ok()),
            _ => None,
        }).eq(present.iter().filter_map(|(_, _, a)| a.as_indirect().ok()).filter(|n| owned_nums.contains(n)).map(Some));
    let removed: HashSet<i32> =
        present.iter().filter(|(_, _, annot)| !only_bake_added && annot.as_indirect().is_ok_and(|n| owned_nums.contains(&n))).map(|(i, _, _)| *i).collect();
    let untouched = present.len() - removed.len();
    let popup_of: HashMap<i32, i32> = owned
        .values()
        .filter_map(|annot| {
            let popup = annot.get_dict("Popup").ok().flatten().filter(|p| p.is_indirect().unwrap_or(false))?;
            Some((annot.as_indirect().ok()?, popup.as_indirect().ok()?))
        })
        .collect();
    own_annots(&mut target).map_err(pdf_err)?;
    prune(&target, &removed, &HashSet::new()).map_err(pdf_err)?;
    if marks.iter().any(|placed| is_layer(&placed.mark)) {
        own_resources(doc, &mut target).map_err(pdf_err)?;
    }

    let mut page = doc.load_pdf_page(index).map_err(pdf_err)?;
    let frame = PageFrame::of(&page).map_err(pdf_err)?;
    let mut kept: HashSet<i32> = HashSet::new();
    for placed in crate::render::marks_draw::draw_order(marks).filter(|p| !only_bake_added || is_bake_box(&p.mark)) {
        if let (Origin::File { obj }, false) = (placed.origin, is_bake_box(&placed.mark)) {
            if let (Some(old), Some(annot)) = (originals.get(&obj), owned.get(&obj)) {
                let mut annot = annot.clone();
                let keep = *old == &placed.mark
                    || transform_file_annotation(doc, &frame, &mut annot, old, &placed.mark).unwrap_or(false);
                if keep {
                    if let Ok(n) = annot.as_indirect() {
                        kept.insert(n);
                    }
                    append_annotation(doc, &mut page.object(), annot).map_err(pdf_err)?;
                    continue;
                }
            }
        }
        add_page_marks(doc, &mut page, std::slice::from_ref(placed), images, fonts, state).map_err(pdf_err)?;
    }
    // Olduğu gibi saklanmayan açıklamanın açılır penceresi de gider (yetim `/Parent` kalmasın).
    let dead_popups: HashSet<i32> = popup_of.iter().filter(|(n, _)| !only_bake_added && !kept.contains(n)).map(|(_, p)| *p).collect();
    prune(&target, &HashSet::new(), &dead_popups).map_err(pdf_err)?;
    Ok(Expected {
        annots: untouched + marks.iter().filter(|p| !is_layer(&p.mark) && !is_bake_box(&p.mark) && !only_bake_added).count(),
        images: std::mem::take(&mut state.images),
    })
}

/// Sayfanın `/Annots` listesinden verilen sıradaki ve verilen nesne numaralı öğeleri çıkarır (nesneler yaşar).
fn prune(page: &PdfObject, indices: &HashSet<i32>, objects: &HashSet<i32>) -> PdfResult<()> {
    let Some(mut annots) = page.get_dict("Annots")? else { return Ok(()) };
    let mut i = annots.len()? as i32;
    while i > 0 {
        i -= 1;
        let dead = indices.contains(&i)
            || (!objects.is_empty() && annots.get_array(i)?.is_some_and(|item| item.as_indirect().is_ok_and(|n| objects.contains(&n))));
        if dead {
            annots.array_delete(i)?;
        }
    }
    Ok(())
}

/// Sayfanın `/Annots` dizisi dolaylı (başka sayfalarla paylaşılabilir) ise sayfaya özel kopya verir; yoksa bir sayfadaki
/// silme/ekleme öteki sayfayı da değiştirirdi.
fn own_annots(page: &mut PdfObject) -> PdfResult<()> {
    if let Some(annots) = page.get_dict("Annots")? {
        if annots.is_indirect()? && annots.is_array()? {
            page.dict_put("Annots", annots.copy_array()?)?;
        }
    }
    Ok(())
}

/// Sayfanın `/Resources` sözlüğü dolaylı (başka sayfalarla paylaşılabilir) ise sayfaya özel yüzeysel kopya verir;
/// alt sözlükler paylaşılmaya devam eder ama yazılan alt sözlük sayfaya özel olur.
fn own_resources(doc: &mut PdfDocument, page: &mut PdfObject) -> PdfResult<()> {
    if let Some(resources) = page.get_dict("Resources")? {
        if resources.is_indirect()? && resources.is_dict()? {
            let copy = doc.add_object(&resources.copy_dict()?)?;
            page.dict_put("Resources", copy)?;
        }
    }
    Ok(())
}

/// Yalnız test kancası (`Hooks::drop_annot`): son desteklenen açıklamayı sayfadan düşürür.
#[cfg(test)]
pub(crate) fn drop_last_supported(doc: &PdfDocument, index: i32) -> PdfResult<()> {
    let page = doc.find_page(index)?;
    if let (Some((i, _, _)), Some(mut annots)) = (supported_annots(&page)?.pop(), page.get_dict("Annots")?) {
        annots.array_delete(i)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::marks::{FontName, MarkOp, MarkupKind, PointPt, QuadPt, Rgb};
    use crate::produce::{Hooks, WriteWarning};
    use crate::render::marks_draw::FontFaces;
    use crate::workspace::{SaveTarget, Workspace, BACKUP_LIMIT_BYTES};
    use crate::{CoreError, PageRef, RectPt};
    use mupdf::pdf::PdfPage;
    use std::path::{Path, PathBuf};

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
    }

    /// Geçici klasör; düşünce silinir (önce bildirilen, sonra düşer: çalışma alanları klasörden önce kapanır).
    struct TmpDir(PathBuf);

    impl std::ops::Deref for TmpDir {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TmpDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn dir(name: &str) -> TmpDir {
        let dir = std::env::temp_dir().join(format!("pdf-marks-write-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TmpDir(dir)
    }

    /// 200x150 boş sayfa, kaynak `/Rotate` değeriyle.
    fn blank(path: &Path, rotation: i32) {
        let mut doc = PdfDocument::new();
        let mut page = doc.new_page((200., 150.)).unwrap();
        page.set_rotation(rotation).unwrap();
        doc.save(path.to_str().unwrap()).unwrap();
    }

    fn save_as(ws: &mut Workspace, path: &Path) -> crate::SaveOutcome {
        ws.save(SaveTarget::As(path.to_path_buf()), BACKUP_LIMIT_BYTES, &Hooks::default(), false, Default::default()).unwrap()
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> RectPt {
        RectPt { x, y, w, h }
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() <= 0.5
    }

    fn same_rect(a: &RectPt, b: &RectPt) -> bool {
        near(a.x, b.x) && near(a.y, b.y) && near(a.w, b.w) && near(a.h, b.h)
    }

    fn same_point(a: &PointPt, b: &PointPt) -> bool {
        near(a.x, b.x) && near(a.y, b.y)
    }

    fn same_color(a: Rgb, b: Rgb) -> bool {
        a.0.abs_diff(b.0) <= 1 && a.1.abs_diff(b.1) <= 1 && a.2.abs_diff(b.2) <= 1
    }

    fn quad(x: f32, y: f32) -> QuadPt {
        QuadPt {
            ul: PointPt { x, y },
            ur: PointPt { x: x + 80., y },
            ll: PointPt { x, y: y + 12. },
            lr: PointPt { x: x + 80., y: y + 12. },
        }
    }

    fn text_box(text: &str) -> Mark {
        Mark::TextBox {
            rect: rect(20., 30., 120., 40.),
            text: text.into(),
            font: FontName::Arial,
            original: None,
            bake: false,
            size: 14.,
            bold: false,
            italic: false,
            color: Rgb(0, 0, 200),
            upright: 0,
        }
    }

    fn note(text: &str) -> Mark {
        Mark::Note { at: PointPt { x: 10., y: 20. }, text: text.into(), created: String::new() }
    }

    fn add_bake(ws: &mut Workspace, text: &str, original: Option<&str>) {
        let mut mark = text_box(text);
        let Mark::TextBox { bake, original: face, .. } = &mut mark else { unreachable!() };
        *bake = true;
        *face = original.map(str::to_owned);
        let page = ws.page_ref(0).unwrap();
        let mut marks = ws.marks(0).unwrap().marks;
        marks.push(PlacedMark { id: crate::marks::MarkId(1000), origin: Origin::New, mark, font_replaced: None, correction_font: None, view_rotation: 0, behind: false });
        let mut snapshot = (*ws.mark_snapshot).clone();
        snapshot.insert((page.source, page.page), std::sync::Arc::new(marks));
        ws.set_snapshot(std::sync::Arc::new(snapshot));
    }

    fn content_text(doc: &PdfDocument, page: i32) -> String {
        doc.load_page(page).unwrap().to_display_list(false).unwrap().to_text_page(mupdf::TextPageFlags::empty()).unwrap().to_text().unwrap()
    }

    #[test]
    fn bake_marked_only_marked_box_becomes_text() {
        let d = dir("bake-only");
        let (src, out) = (d.join("src.pdf"), d.join("out.pdf"));
        blank(&src, 0);
        let mut ws = Workspace::open(src, None).unwrap();
        ws.apply_mark(0, MarkOp::Add(text_box("Kalan kutu"))).unwrap();
        add_bake(&mut ws, "Yeni metin", Some("Cambria"));
        assert!(save_as(&mut ws, &out).warnings.is_empty());
        let pdf = PdfDocument::open(out.to_str().unwrap()).unwrap();
        assert_eq!(content_text(&pdf, 0).trim(), "Yeni metin");
        assert_eq!(all_subtypes(&out), ["FreeText"]);
        assert!(page_text_of(&out).contains("Kalan kutu"));
    }

    #[test]
    fn bake_keeps_links_notes_widgets_popup_order() {
        let d = dir("bake-annots");
        let (src, out) = (d.join("src.pdf"), d.join("out.pdf"));
        let mut pdf = PdfDocument::open(fixture("forms.pdf").to_str().unwrap()).unwrap();
        let mut page = pdf.find_page(0).unwrap();
        let existing = page.get_dict("Annots").unwrap().unwrap();
        let mut ordered = pdf.new_array().unwrap();
        let link = pdf.new_object_from_str("<< /Type /Annot /Subtype /Link /Rect [20 300 40 320] /A << /S /URI /URI (https://example.com) >> >>").unwrap();
        let mut note = pdf.add_object(&pdf.new_object_from_str("<< /Type /Annot /Subtype /Text /Rect [10 300 28 318] /Contents (Kalsin) >>").unwrap()).unwrap();
        let mut popup = pdf.add_object(&pdf.new_object_from_str("<< /Type /Annot /Subtype /Popup /Rect [10 300 80 400] >>").unwrap()).unwrap();
        popup.dict_put("Parent", note.clone()).unwrap();
        note.dict_put("Popup", popup.clone()).unwrap();
        ordered.array_push(pdf.add_object(&link).unwrap()).unwrap();
        ordered.array_push(note).unwrap();
        for item in existing.array_iter().unwrap() {
            ordered.array_push(item.unwrap()).unwrap();
        }
        ordered.array_push(popup).unwrap();
        page.dict_put("Annots", ordered).unwrap();
        pdf.save(src.to_str().unwrap()).unwrap();
        drop(pdf);
        let before = all_subtypes(&src);
        assert!(before.iter().any(|s| s == "Widget"));
        let mut ws = Workspace::open(src, None).unwrap();
        let fields = ws.fields(0).unwrap().fields;
        assert!(!fields.is_empty());
        let links = ws.sources[0].doc.links(0).unwrap();
        add_bake(&mut ws, "Yeni metin", None);
        save_as(&mut ws, &out);
        assert_eq!(all_subtypes(&out), before);
        let mut reopened = Workspace::open(out, None).unwrap();
        assert_eq!(reopened.sources[0].doc.links(0).unwrap(), links);
        assert!(reopened.marks(0).unwrap().marks.iter().any(|m| matches!(&m.mark, Mark::Note { text, .. } if text == "Kalsin")));
        let got = reopened.fields(0).unwrap().fields;
        assert_eq!(got.iter().map(|f| &f.value).collect::<Vec<_>>(), fields.iter().map(|f| &f.value).collect::<Vec<_>>());
    }

    #[test]
    fn bake_rotated_page() {
        let d = dir("bake-rotated");
        for rotation in [90, 180, 270] {
            let (src, out) = (d.join(format!("src-{rotation}.pdf")), d.join(format!("out-{rotation}.pdf")));
            blank(&src, rotation);
            let mut ws = Workspace::open(src, None).unwrap();
            let text = "DönükUzunMetinSınaması";
            add_bake(&mut ws, text, None);
            save_as(&mut ws, &out);
            let pdf = PdfDocument::open(out.to_str().unwrap()).unwrap();
            assert_eq!(i32::from(crate::marks_read::page_rotation(&pdf.load_pdf_page(0).unwrap()).unwrap()), rotation);
            assert_eq!(content_text(&pdf, 0).split_whitespace().collect::<String>(), text);
        }
    }

    #[test]
    fn bake_shared_xobject_not_reachable_from_other_page() {
        let d = dir("bake-shared");
        let out = d.join("out.pdf");
        let mut ws = Workspace::open(fixture("edit_shared_xobject.pdf"), None).unwrap();
        add_bake(&mut ws, "Yeni metin", None);
        let split = ws.split(vec![vec![0]], &d, "bol", None);
        assert!(split.failed.is_none());
        assert!(content_text(&PdfDocument::open(split.written[0].to_str().unwrap()).unwrap(), 0).contains("Yeni metin"));
        let (edited, _) = ws.extract(vec![ws.page_ref(0).unwrap()], &d, "duzenlenen").unwrap();
        assert!(content_text(&PdfDocument::open(edited.to_str().unwrap()).unwrap(), 0).contains("Yeni metin"));
        save_as(&mut ws, &out);
        let (only, _) = ws.extract(vec![ws.page_ref(1).unwrap()], &d, "ayir").unwrap();
        let pdf = PdfDocument::open(only.to_str().unwrap()).unwrap();
        let xobjects = pdf.find_page(0).unwrap().get_dict("Resources").unwrap().unwrap().get_dict("XObject").unwrap().unwrap();
        assert_eq!(xobjects.dict_len().unwrap(), 1);
        assert!(xobjects.get_dict("Ortak").unwrap().is_some());
        assert_eq!(content_text(&pdf, 0).trim(), "Ortak satir");
    }

    #[test]
    fn bake_appearance_name_collision_preserves_both_forms() {
        let d = dir("bake-name-collision");
        let (src, out) = (d.join("src.pdf"), d.join("out.pdf"));
        let pdf = PdfDocument::open(fixture("edit_shared_xobject.pdf").to_str().unwrap()).unwrap();
        let page = pdf.find_page(0).unwrap();
        let mut xobjects = page.get_dict("Resources").unwrap().unwrap().get_dict("XObject").unwrap().unwrap();
        let old_form = xobjects.get_dict("Ortak").unwrap().unwrap();
        let occupied = 11..=64;
        // Arka arkaya gelen nesne numaraları da dolu olabilir.
        for n in occupied.clone() {
            xobjects.dict_put(format!("Annot{n}"), old_form.clone()).unwrap();
        }
        page.get_dict("Contents").unwrap().unwrap().write_stream_string("/Annot11 Do\n").unwrap();
        pdf.save(src.to_str().unwrap()).unwrap();
        drop(pdf);

        let mut ws = Workspace::open(src, None).unwrap();
        add_bake(&mut ws, "Yeni metin", None);
        save_as(&mut ws, &out);
        let pdf = PdfDocument::open(out.to_str().unwrap()).unwrap();
        let text = content_text(&pdf, 0);
        assert!(text.contains("Ortak satir") && text.contains("Yeni metin"));
        let xobjects = pdf.find_page(0).unwrap().get_dict("Resources").unwrap().unwrap().get_dict("XObject").unwrap().unwrap();
        let old_number = xobjects.get_dict("Ortak").unwrap().unwrap().as_indirect().unwrap();
        for n in occupied {
            assert_eq!(xobjects.get_dict(format!("Annot{n}").as_str()).unwrap().unwrap().as_indirect().unwrap(), old_number);
        }
    }

    #[test]
    fn bake_verifies_ligatures() {
        let d = dir("bake-ligatures");
        let (src, out) = (d.join("src.pdf"), d.join("out.pdf"));
        blank(&src, 0);
        let mut ws = Workspace::open(src, None).unwrap();
        add_bake(&mut ws, "ﬁnal ﬂow", None);
        save_as(&mut ws, &out);
        let pdf = PdfDocument::open(out.to_str().unwrap()).unwrap();
        assert_eq!(content_text(&pdf, 0).trim(), "final flow");
    }

    #[test]
    fn bake_verifies_text_with_controls() {
        let d = dir("bake-controls");
        let (src, out) = (d.join("src.pdf"), d.join("out.pdf"));
        blank(&src, 0);
        let mut ws = Workspace::open(src, None).unwrap();
        add_bake(&mut ws, "Bir\tik\u{0007}i", None);
        save_as(&mut ws, &out);
        let pdf = PdfDocument::open(out.to_str().unwrap()).unwrap();
        assert_eq!(content_text(&pdf, 0).trim(), "Bir iki");
    }

    #[test]
    fn bake_original_embed_failure_uses_standard_font() {
        let d = dir("bake-font-fallback");
        let (src, out) = (d.join("src.pdf"), d.join("out.pdf"));
        blank(&src, 0);
        let mut ws = Workspace::open(src, None).unwrap();
        add_bake(&mut ws, "Ada Yılmaz", Some("Cambria"));
        let hooks = Hooks { force_original_embed_fail: true, ..Default::default() };
        let saved = ws.save(SaveTarget::As(out.clone()), BACKUP_LIMIT_BYTES, &hooks, false, Default::default()).unwrap();
        assert_eq!(saved.warnings, [WriteWarning::FontFallback]);
        let pdf = PdfDocument::open(out.to_str().unwrap()).unwrap();
        let text = pdf.load_page(0).unwrap().to_display_list(false).unwrap().to_text_page(mupdf::TextPageFlags::COLLECT_STYLES).unwrap();
        for block in text.blocks() {
            for line in block.lines() {
                for ch in line.chars() {
                    assert!(ch.font().unwrap().name().contains("Arial"));
                }
            }
        }
        assert_eq!(content_text(&pdf, 0).trim(), "Ada Yılmaz");
    }

    #[test]
    fn original_font_roundtrip_turkish() {
        let dir = dir("original-font");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        blank(&src, 0);
        let mut ws = Workspace::open(src, None).unwrap();
        let text = "ğüşıöçİ";
        assert_eq!(crate::resolve_original("Cambria", false, false).unwrap().index, 0);
        let mut mark = text_box(text);
        let Mark::TextBox { original, bake, .. } = &mut mark else { unreachable!() };
        *original = Some("Cambria".into());
        *bake = true;
        let added = ws.apply_mark(0, MarkOp::Add(mark)).unwrap();
        assert!(matches!(added.marks[0].mark, Mark::TextBox { bake: false, .. }));
        let mut math = text_box("123+");
        let Mark::TextBox { original, rect, .. } = &mut math else { unreachable!() };
        *original = Some("Cambria Math".into());
        rect.y += 50.;
        ws.apply_mark(0, MarkOp::Add(math)).unwrap();
        save_as(&mut ws, &out);
        let mut disk = Workspace::open(out.clone(), None).unwrap();
        assert!(matches!(disk.marks(0).unwrap().marks[0].mark, Mark::TextBox { original: None, bake: false, .. }));
        let doc = PdfDocument::open(out.to_str().unwrap()).unwrap();
        let original = crate::resolve_original("Cambria", false, false).unwrap();
        let full = std::fs::metadata(original.path).unwrap().len() as usize;
        let embedded = font_file_bytes(&doc);
        assert!(embedded > 0 && embedded * 5 < full);
        let page = doc.load_pdf_page(0).unwrap();
        let text_page = page.to_display_list(true).unwrap().to_text_page(mupdf::TextPageFlags::COLLECT_STYLES).unwrap();
        let mut lines = Vec::new();
        for block in text_page.blocks() {
            for line in block.lines() {
                let mut got = String::new();
                let mut names = std::collections::BTreeSet::new();
                for ch in line.chars() {
                    names.insert(ch.font().unwrap().name().into_owned());
                    got.push(ch.char().unwrap());
                }
                assert_eq!(names.len(), 1);
                lines.push((got, names.into_iter().next().unwrap()));
            }
        }
        assert_eq!([lines[0].0.as_str(), lines[1].0.as_str()], [text, "123+"]);
        assert!(lines[0].1.ends_with("Cambria"));
        assert!(lines[1].1.ends_with("Cambria Math"));
    }

    /// Ekler, kaydeder, yeniden açar: (eklenen görünüm, dosyadan okunan görünüm).
    fn roundtrip(name: &str, rotation: i32, mark: Mark) -> (Mark, Mark) {
        let dir = dir(name);
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        blank(&src, rotation);
        let mut ws = Workspace::open(src, None).unwrap();
        let added = ws.apply_mark(0, MarkOp::Add(mark)).unwrap();
        save_as(&mut ws, &out);
        let mut disk = Workspace::open(out, None).unwrap();
        let read = disk.marks(0).unwrap();
        assert!(!read.skipped);
        assert_eq!(read.marks.len(), 1, "{:?}", read.marks);
        let result = (added.marks[0].mark.clone(), read.marks[0].mark.clone());
        drop((ws, disk));
        result
    }

    fn assert_markup_roundtrip(kind: MarkupKind, rotation: i32) {
        let mark = Mark::TextMarkup { kind, quads: vec![quad(20., 30.), quad(20., 50.)], color: Rgb(255, 200, 0) };
        let (Mark::TextMarkup { quads: a, color: c1, kind: k1 }, Mark::TextMarkup { quads: b, color: c2, kind: k2 }) =
            roundtrip(&format!("markup-{kind:?}-{rotation}"), rotation, mark)
        else {
            panic!("kind changed")
        };
        assert_eq!((k1, a.len()), (k2, b.len()));
        assert!(same_color(c1, c2));
        let all = |q: &QuadPt| [q.ul, q.ur, q.ll, q.lr];
        assert!(a.iter().zip(&b).all(|(x, y)| all(x).iter().zip(all(y)).all(|(p, q)| same_point(p, &q))), "{a:?} {b:?}");
    }

    #[test]
    fn roundtrip_highlight() {
        assert_markup_roundtrip(MarkupKind::Highlight, 0);
    }

    #[test]
    fn roundtrip_underline() {
        assert_markup_roundtrip(MarkupKind::Underline, 0);
    }

    #[test]
    fn roundtrip_strikeout() {
        assert_markup_roundtrip(MarkupKind::StrikeOut, 0);
    }

    #[test]
    fn roundtrip_ink() {
        for (highlighter, stamp) in [(false, false), (true, false), (false, true)] {
            let strokes = vec![
                vec![PointPt { x: 20., y: 20. }, PointPt { x: 60., y: 50. }, PointPt { x: 90., y: 30. }],
                vec![PointPt { x: 100., y: 100. }, PointPt { x: 120., y: 110. }],
            ];
            let mark = Mark::Ink { strokes, color: Rgb(200, 0, 0), width: 3., highlighter, stamp };
            let (Mark::Ink { strokes: a, color: c1, width: w1, highlighter: h1, stamp: s1 }, Mark::Ink { strokes: b, color: c2, width: w2, highlighter: h2, stamp: s2 }) =
                roundtrip(&format!("ink-{highlighter}-{stamp}"), 0, mark)
            else {
                panic!("kind changed")
            };
            assert!(same_color(c1, c2) && near(w1, w2) && h1 == h2 && s1 == stamp && s2 == stamp);
            assert_eq!(a.len(), b.len());
            assert!(a.iter().flatten().zip(b.iter().flatten()).all(|(p, q)| same_point(p, q)));
        }
    }

    #[test]
    fn roundtrip_note() {
        let (Mark::Note { at: a, text: t1, .. }, Mark::Note { at: b, text: t2, .. }) = roundtrip("note", 0, note("Merhaba dünya")) else {
            panic!("kind changed")
        };
        assert!(same_point(&a, &b));
        assert_eq!(t1, t2);
    }

    #[test]
    fn roundtrip_textbox() {
        let (Mark::TextBox { rect: a, text: t1, size: s1, color: c1, font: f1, .. }, Mark::TextBox { rect: b, text: t2, size: s2, color: c2, font: f2, .. }) =
            roundtrip("textbox", 0, text_box("Merhaba"))
        else {
            panic!("kind changed")
        };
        assert!(same_rect(&a, &b), "{a:?} {b:?}");
        assert_eq!((t1, f1), (t2, f2));
        assert!(near(s1, s2) && same_color(c1, c2));
    }

    #[test]
    fn rotated_page_roundtrip_position() {
        for rotation in [90, 270] {
            let marks = [
                note("n"),
                text_box("döndür"),
                Mark::TextMarkup { kind: MarkupKind::Highlight, quads: vec![quad(10., 20.)], color: Rgb(255, 255, 0) },
            ];
            for mark in marks {
                let (added, read) = roundtrip(&format!("rot-{rotation}"), rotation, mark);
                match (added, read) {
                    (Mark::Note { at: a, .. }, Mark::Note { at: b, .. }) => assert!(same_point(&a, &b), "{rotation}: {a:?} {b:?}"),
                    (Mark::TextBox { rect: a, .. }, Mark::TextBox { rect: b, .. }) => assert!(same_rect(&a, &b), "{rotation}: {a:?} {b:?}"),
                    (Mark::TextMarkup { quads: a, .. }, Mark::TextMarkup { quads: b, .. }) => assert!(same_point(&a[0].ul, &b[0].ul), "{rotation}: {a:?} {b:?}"),
                    other => panic!("kind changed: {other:?}"),
                }
            }
        }
    }

    #[test]
    fn rotated_source_with_page_rotation_roundtrip() {
        let dir = dir("rot-page");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        blank(&src, 90);
        let mut ws = Workspace::open(src, None).unwrap();
        let page = ws.list[0];
        ws.apply(vec![PageRef { rotation: 90, ..page }]).unwrap();
        let added = ws.apply_mark(0, MarkOp::Add(note("n"))).unwrap().marks.remove(0).mark;
        save_as(&mut ws, &out);
        let mut disk = Workspace::open(out, None).unwrap();
        let Mark::Note { at: a, .. } = added else { unreachable!() };
        let Mark::Note { at: b, .. } = disk.marks(0).unwrap().marks[0].mark.clone() else { unreachable!() };
        assert!(same_point(&a, &b), "{a:?} {b:?}");
    }

    fn page_text_of(path: &Path) -> String {
        let doc = PdfDocument::open(path.to_str().unwrap()).unwrap();
        // Açıklama görünümleri yalnız görüntü listesi (annots=true) yoluyla metne girer.
        doc.load_page(0).unwrap().to_display_list(true).unwrap().to_text_page(mupdf::TextPageFlags::empty()).unwrap().to_text().unwrap()
    }

    /// Gömülü TrueType yazı tipi akışlarının (sıkıştırılmış) toplam boyutu.
    fn font_file_bytes(doc: &PdfDocument) -> usize {
        (1..doc.xref_len().unwrap() as i32)
            .filter_map(|x| doc.xref_object(x).ok().flatten())
            .filter_map(|o| o.get_dict("FontFile2").ok().flatten())
            .map(|file| file.read_raw_stream().unwrap().len())
            .sum()
    }

    fn save_text_box(name: &str, text: &str) -> (TmpDir, PathBuf, crate::SaveOutcome) {
        let dir = dir(name);
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        blank(&src, 0);
        let mut ws = Workspace::open(src, None).unwrap();
        ws.apply_mark(0, MarkOp::Add(text_box(text))).unwrap();
        let outcome = save_as(&mut ws, &out);
        (dir, out, outcome)
    }

    #[test]
    fn textbox_turkish_glyphs_extract() {
        let (_dir, out, outcome) = save_text_box("turkish", "ğüşıöç İ");
        assert!(page_text_of(&out).contains("ğüşıöç İ"), "{:?}", page_text_of(&out));
        assert!(outcome.warnings.is_empty());
    }

    #[test]
    fn textbox_space_maps_to_normal_space_in_to_unicode() {
        let (_dir, out, _) = save_text_box("space", "a b");
        let doc = PdfDocument::open(out.to_str().unwrap()).unwrap();
        let maps: Vec<String> = (1..doc.xref_len().unwrap() as i32)
            .filter_map(|x| doc.xref_object(x).ok().flatten())
            .filter_map(|o| o.get_dict("ToUnicode").ok().flatten())
            .map(|m| String::from_utf8_lossy(&m.read_stream().unwrap()).to_lowercase())
            .collect();
        assert!(!maps.is_empty());
        for map in &maps {
            assert!(!map.contains("> <00a0>"), "NBSP in ToUnicode: {map}");
            assert!(map.contains("<0020>"), "no space in ToUnicode: {map}");
        }
    }

    #[test]
    fn textbox_font_subset_embedded() {
        let (_dir, out, _) = save_text_box("subset", "Merhaba");
        let doc = PdfDocument::open(out.to_str().unwrap()).unwrap();
        let embedded = font_file_bytes(&doc);
        let windows = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        let full = std::fs::metadata(windows.join("Fonts").join("arial.ttf")).unwrap().len() as usize;
        assert!(embedded > 0, "font is embedded");
        assert!(embedded * 5 < full, "subset {embedded} vs full {full}");
        drop(doc);
    }

    #[test]
    fn textbox_missing_glyph_falls_back_to_segoe() {
        // Gürcüce harf Arial'da yok, Segoe UI'da var: harf görünür, uyarı yok.
        let (_dir, out, outcome) = save_text_box("segoe", "a\u{10d0}b");
        assert!(page_text_of(&out).contains('\u{10d0}'));
        assert!(!outcome.warnings.contains(&WriteWarning::FontFallback));
        // İki yazı tipinde de olmayan harf: uyarı.
        let (_dir2, _out, outcome) = save_text_box("segoe-none", "a\u{4e2d}b");
        assert!(outcome.warnings.contains(&WriteWarning::FontFallback));
    }

    fn png() -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(10, 20).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn signature_is_page_content_not_annot() {
        let dir = dir("signature");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        blank(&src, 0);
        let mut ws = Workspace::open(src, None).unwrap();
        let (image, _) = ws.add_image(png()).unwrap();
        ws.apply_mark(0, MarkOp::Add(Mark::Signature { rect: rect(10., 10., 40., 20.), image, upright: 0 })).unwrap();
        let (image, _) = ws.add_image(png()).unwrap();
        ws.apply_mark(0, MarkOp::Add(Mark::Image { rect: rect(60., 10., 40., 20.), image, upright: 0 })).unwrap();
        let outcome = save_as(&mut ws, &out);
        assert!(!outcome.info.has_marks);
        let doc = PdfDocument::open(out.to_str().unwrap()).unwrap();
        let page = doc.find_page(0).unwrap();
        assert!(supported_annots(&page).unwrap().is_empty());
        // Aynı görsel tek XObject'tir (MuPDF 1.28); iki ekleme de sayfa içeriğinde kendi yerinde çizilir.
        assert_eq!(count_images(&page).unwrap(), 1);
        let shown = doc.load_page(0).unwrap().to_display_list(false).unwrap().to_text_page(mupdf::TextPageFlags::PRESERVE_IMAGES).unwrap();
        let mut places: Vec<_> = shown.blocks().filter(|b| b.r#type() == mupdf::text_page::TextBlockType::Image)
            .map(|b| { let r = b.bounds(); [r.x0, r.y0, r.x1, r.y1].map(f32::round) }).collect();
        places.sort_by(|a, b| a[0].total_cmp(&b[0]));
        assert_eq!(places, [[10., 10., 50., 30.], [60., 10., 100., 30.]]);
        let contents = doc.load_pdf_page(0).unwrap().contents().unwrap().unwrap();
        let bytes: Vec<u8> = if contents.is_array().unwrap() {
            contents.array_iter().unwrap().flat_map(|part| part.unwrap().read_stream().unwrap()).collect()
        } else {
            contents.read_stream().unwrap()
        };
        let text = String::from_utf8_lossy(&bytes);
        let words: Vec<_> = text.split_whitespace().collect();
        let calls: Vec<_> = words.windows(2).filter(|w| w[1] == "Do").map(|w| w[0]).collect();
        assert!(calls.len() == 2 && calls[0] == calls[1], "{calls:?}");
        // Gömülen görsel yeniden okunduğunda ekleme değildir.
        assert!(Workspace::open(out, None).unwrap().marks(0).unwrap().marks.is_empty());
        drop(doc);
    }

    fn annotated(path: &Path) {
        let doc = PdfDocument::open(fixture("small.pdf").to_str().unwrap()).unwrap();
        let mut page = doc.load_pdf_page(0).unwrap();
        let rect = mupdf::Rect::new(20., 30., 40., 50.);
        page.add_text_annotation(rect, "existing note").unwrap();
        page.add_highlight_annotation(mupdf::Quad::from(rect)).unwrap();
        let mut free_text = page.create_annotation(mupdf::pdf::PdfAnnotationType::FreeText).unwrap();
        free_text.set_rect(mupdf::Rect::new(60., 30., 140., 50.)).unwrap();
        free_text.set_contents("text box").unwrap();
        free_text.set_default_appearance("Helv", 12., None).unwrap();
        free_text.update().unwrap();
        let mut square = page.create_annotation(mupdf::pdf::PdfAnnotationType::Square).unwrap();
        square.set_rect(rect).unwrap();
        let mut annots = page.object().get_dict("Annots").unwrap().unwrap();
        for kind in ["Link", "Widget"] {
            let mut obj = doc.new_dict().unwrap();
            obj.dict_put("Type", PdfObject::new_name("Annot").unwrap()).unwrap();
            obj.dict_put("Subtype", PdfObject::new_name(kind).unwrap()).unwrap();
            obj.dict_put("Rect", square.object().get_dict("Rect").unwrap().unwrap()).unwrap();
            annots.array_push(obj).unwrap();
        }
        doc.save(path.to_str().unwrap()).unwrap();
    }

    #[test]
    fn foreign_free_text_font_replaced_with_notice() {
        let path = std::env::temp_dir().join(format!("pdf-font-replaced-{}.pdf", std::process::id()));
        let doc = PdfDocument::open(fixture("small.pdf").to_str().unwrap()).unwrap();
        let mut page = doc.load_pdf_page(0).unwrap();
        for (i, font) in ["Verdana", "Arial", "Helv", "ABCDEF+Calibri-Bold"].into_iter().enumerate() {
            let mut annot = page.create_annotation(mupdf::pdf::PdfAnnotationType::FreeText).unwrap();
            annot.set_rect(mupdf::Rect::new(20., 20. + 30. * i as f32, 140., 40. + 30. * i as f32)).unwrap();
            annot.set_contents(font).unwrap();
            annot.set_default_appearance(font, 12., None).unwrap();
            annot.update().unwrap();
        }
        doc.save(path.to_str().unwrap()).unwrap();
        let mut ws = Workspace::open(path.clone(), None).unwrap();
        let views = ws.marks(0).unwrap().marks;
        let replaced: Vec<_> = views.iter().map(|v| (match &v.mark { Mark::TextBox { text, .. } => text.clone(), _ => String::new() }, v.font_replaced.clone())).collect();
        assert_eq!(replaced, vec![("Verdana".into(), Some("Verdana".into())), ("Arial".into(), None), ("Helv".into(), None), ("ABCDEF+Calibri-Bold".into(), None)]);
        drop(ws);
        let _ = std::fs::remove_file(path);
    }

    fn subtypes(path: &Path) -> Vec<String> {
        let doc = PdfDocument::open(path.to_str().unwrap()).unwrap();
        let annots = doc.find_page(0).unwrap().get_dict("Annots").unwrap().unwrap();
        let mut names: Vec<String> = annots
            .array_iter()
            .unwrap()
            .map(|a| String::from_utf8(a.unwrap().get_dict("Subtype").unwrap().unwrap().as_name().unwrap()).unwrap())
            .collect();
        names.sort();
        names
    }

    fn only(ws: &mut Workspace, pick: impl Fn(&Mark) -> bool) -> crate::PlacedMark {
        ws.marks(0).unwrap().marks.into_iter().find(|m| pick(&m.mark)).unwrap()
    }

    #[test]
    fn deleted_file_annot_removed_on_save() {
        let dir = dir("deleted");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        annotated(&src);
        let mut expected = subtypes(&src);
        let at = expected.iter().position(|n| n == "Highlight").unwrap();
        expected.remove(at);
        let mut ws = Workspace::open(src, None).unwrap();
        let highlight = only(&mut ws, |m| matches!(m, Mark::TextMarkup { .. }));
        ws.apply_mark(0, MarkOp::Delete(highlight.id)).unwrap();
        save_as(&mut ws, &out);
        // Silinen kalkar; bilinmeyen türler (Square, Link, Widget) olduğu gibi kalır.
        assert_eq!(subtypes(&out), expected);
    }

    #[test]
    fn unknown_annots_survive_save() {
        let dir = dir("unknown");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        annotated(&src);
        let mut ws = Workspace::open(src, None).unwrap();
        let existing = only(&mut ws, |m| matches!(m, Mark::Note { .. }));
        ws.apply_mark(0, MarkOp::Delete(existing.id)).unwrap();
        ws.apply_mark(0, MarkOp::Add(text_box("yeni"))).unwrap();
        save_as(&mut ws, &out);
        let names = subtypes(&out);
        for kind in ["Square", "Link", "Widget"] {
            assert!(names.iter().any(|n| n == kind), "{kind} lost: {names:?}");
        }
        assert_eq!(names.iter().filter(|n| *n == "FreeText").count(), 2);
        assert!(!names.iter().any(|n| n == "Text"));
    }

    /// Anahtar değerleri ve görünüm akışı baytları.
    fn signature_of(path: &Path, subtype: &str) -> Vec<String> {
        let doc = PdfDocument::open(path.to_str().unwrap()).unwrap();
        let page = doc.find_page(0).unwrap();
        let (_, _, annot) = supported_annots(&page)
            .unwrap()
            .into_iter()
            .find(|(_, _, a)| a.get_dict("Subtype").unwrap().unwrap().as_name().unwrap() == subtype.as_bytes())
            .unwrap();
        let mut out: Vec<String> = ["Subtype", "Rect", "Contents", "QuadPoints", "F", "C", "CreationDate"]
            .iter()
            .map(|key| annot.get_dict(*key).unwrap().map(|v| v.to_string()).unwrap_or_default())
            .collect();
        let normal = annot.get_dict("AP").unwrap().unwrap().get_dict("N").unwrap().unwrap();
        out.push(String::from_utf8_lossy(&normal.read_stream().unwrap()).into_owned());
        out
    }

    #[test]
    fn untouched_file_annot_bytes_preserved() {
        let dir = dir("preserved");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        annotated(&src);
        let mut ws = Workspace::open(src.clone(), None).unwrap();
        let highlight = only(&mut ws, |m| matches!(m, Mark::TextMarkup { .. }));
        ws.apply_mark(0, MarkOp::Delete(highlight.id)).unwrap();
        save_as(&mut ws, &out);
        for subtype in ["Text", "FreeText"] {
            assert_eq!(signature_of(&src, subtype), signature_of(&out, subtype), "{subtype}");
        }
    }

    #[test]
    fn moved_file_annot_keeps_its_own_appearance() {
        let dir = dir("moved");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        annotated(&src);
        let mut ws = Workspace::open(src.clone(), None).unwrap();
        let free = only(&mut ws, |m| matches!(m, Mark::TextBox { .. }));
        let Mark::TextBox { rect: r, .. } = &free.mark else { unreachable!() };
        let r = *r;
        let mut moved = free.mark.clone();
        if let Mark::TextBox { rect, .. } = &mut moved {
            rect.x += 30.;
            rect.y += 40.;
        }
        ws.apply_mark(0, MarkOp::Update(free.id, moved)).unwrap();
        save_as(&mut ws, &out);
        let mut disk = Workspace::open(out.clone(), None).unwrap();
        let Mark::TextBox { rect: after, text, .. } = only(&mut disk, |m| matches!(m, Mark::TextBox { .. })).mark else { unreachable!() };
        assert!(same_rect(&after, &rect(r.x + 30., r.y + 40., r.w, r.h)), "{after:?}");
        assert_eq!(text, "text box");
        // Görünüm akışı yeniden yazılmadı (yalnız /Matrix değişir): içerik baytları özgünle aynı.
        assert_eq!(signature_of(&src, "FreeText").last(), signature_of(&out, "FreeText").last());
    }

    #[test]
    fn encrypted_doc_keeps_password_with_marks() {
        let dir = dir("encrypted");
        let out = dir.join("out.pdf");
        let mut ws = Workspace::open(fixture("encrypted_outline.pdf"), Some("test123".into())).unwrap();
        ws.apply_mark(0, MarkOp::Add(note("gizli"))).unwrap();
        save_as(&mut ws, &out);
        assert_eq!(Workspace::open(out.clone(), None).err(), Some(CoreError::NeedsPassword));
        assert_eq!(Workspace::open(out.clone(), Some("yanlis".into())).err(), Some(CoreError::WrongPassword));
        let mut disk = Workspace::open(out, Some("test123".into())).unwrap();
        assert!(matches!(&disk.marks(0).unwrap().marks[0].mark, Mark::Note { text, .. } if text == "gizli"));
    }

    #[test]
    fn pages_sharing_one_indirect_annots_array_stay_independent() {
        let dir = dir("shared-annots");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        let mut doc = PdfDocument::new();
        doc.new_page((200., 150.)).unwrap();
        doc.new_page((200., 150.)).unwrap();
        let shared = doc.add_object(&doc.new_array().unwrap()).unwrap();
        for i in 0..2 {
            doc.find_page(i).unwrap().dict_put("Annots", shared.clone()).unwrap();
        }
        doc.save(src.to_str().unwrap()).unwrap();
        let mut ws = Workspace::open(src, None).unwrap();
        ws.apply_mark(0, MarkOp::Add(note("yalnız ilk"))).unwrap();
        save_as(&mut ws, &out);
        let mut disk = Workspace::open(out, None).unwrap();
        assert_eq!(disk.marks(0).unwrap().marks.len(), 1);
        assert!(disk.marks(1).unwrap().marks.is_empty());
    }

    #[test]
    fn overwrite_save_of_encrypted_doc_keeps_password_permissions_and_owner() {
        let dir = dir("enc-over");
        let path = dir.join("doc.pdf");
        std::fs::copy(fixture("encrypted_outline.pdf"), &path).unwrap();
        let open = |p: &Path| PdfDocument::open(p.to_str().unwrap()).unwrap();
        let mut orig = open(&path);
        assert!(orig.authenticate("sahip456").unwrap());
        drop(orig);
        let mut orig = open(&path);
        orig.authenticate("test123").unwrap();
        let bits = orig.permissions().bits();
        drop(orig);
        let mut ws = Workspace::open(path.clone(), Some("test123".into())).unwrap();
        ws.apply_mark(0, MarkOp::Add(note("üzerine"))).unwrap();
        ws.save(SaveTarget::Overwrite, BACKUP_LIMIT_BYTES, &Hooks::default(), false, Default::default()).unwrap();
        let mut new = open(&path);
        assert!(new.needs_password().unwrap());
        assert!(!new.authenticate("yanlis").unwrap());
        assert!(new.authenticate("sahip456").unwrap(), "owner password lost");
        let mut new = open(&path);
        assert!(new.authenticate("test123").unwrap());
        assert_eq!(new.permissions().bits(), bits);
        drop((ws, new));
        let mut disk = Workspace::open(path, Some("test123".into())).unwrap();
        assert!(matches!(&disk.marks(0).unwrap().marks[0].mark, Mark::Note { text, .. } if text == "üzerine"));
    }

    /// Ham JPEG + Exif yönü 6 (saat yönünde çeyrek tur): kaydedilen dosya başka bir MuPDF örneğiyle çizilince fotoğraf dik durur.
    #[test]
    fn saved_exif_jpeg_renders_upright_with_orientation_one() {
        let dir = dir("exif-save");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        blank(&src, 0);
        let jpeg = std::fs::read(fixture("quadrants.jpg")).unwrap();
        let mut bytes = jpeg[..2].to_vec();
        bytes.extend_from_slice(&[0xff, 0xe1, 0x00, 0x22, b'E', b'x', b'i', b'f', 0, 0, b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0]);
        bytes.extend_from_slice(&jpeg[2..]);
        let mut ws = Workspace::open(src, None).unwrap();
        let (image, size) = ws.add_image(bytes.clone()).unwrap();
        assert_eq!((size.width, size.height), (16., 32.));
        ws.apply_mark(0, MarkOp::Add(Mark::Image { rect: rect(20., 30., 32., 64.), image, upright: 0 })).unwrap();
        save_as(&mut ws, &out);
        let doc = PdfDocument::open(out.to_str().unwrap()).unwrap();
        let pixmap = doc.load_page(0).unwrap().to_pixmap(&mupdf::Matrix::IDENTITY, &mupdf::Colorspace::device_rgb(), false, true).unwrap();
        let at = |x: usize, y: usize| { let i = y * pixmap.stride() as usize + x * 3; let s = pixmap.samples(); [s[i], s[i + 1], s[i + 2]] };
        // 6: sol üst mavi, sağ üst kırmızı, sol alt sarı, sağ alt yeşil
        let want = [([0, 0, 255], (28, 40)), ([255, 0, 0], (44, 40)), ([255, 255, 0], (28, 80)), ([0, 255, 0], (44, 80))];
        for (rgb, (x, y)) in want {
            assert!(at(x, y).iter().zip(rgb).all(|(a, b)| a.abs_diff(b) < 70), "{:?} at ({x},{y}) want {rgb:?}", at(x, y));
        }
        // Yalnız yön etiketi değişir, JPEG yeniden kodlanmaz.
        let page = doc.find_page(0).unwrap();
        let xobjects = page.get_dict_inheritable("Resources").unwrap().unwrap().get_dict("XObject").unwrap().unwrap();
        let image = xobjects.get_dict_val(0).unwrap().unwrap();
        assert_eq!(image.get_dict("Filter").unwrap().unwrap().as_name().unwrap(), b"DCTDecode");
        let embedded = image.read_raw_stream().unwrap();
        assert_eq!(embedded[31], 1);
        bytes[31] = 1;
        assert_eq!(embedded, bytes);
    }

    #[test]
    fn extract_and_split_include_unsaved_marks() {
        let dir = dir("extract");
        let mut ws = Workspace::open(fixture("report.pdf"), None).unwrap();
        ws.apply_mark(1, MarkOp::Add(note("bölüm"))).unwrap();
        let page = ws.list[1];
        let (path, _) = ws.extract(vec![page], &dir, "report").unwrap();
        let mut part = Workspace::open(path, None).unwrap();
        assert!(matches!(&part.marks(0).unwrap().marks[0].mark, Mark::Note { text, .. } if text == "bölüm"));
        // Çalışma alanında hâlâ bekliyor (kaydedilmedi).
        assert!(ws.info().has_marks);
        let report = ws.split(vec![vec![0], vec![1]], &dir, "split", None);
        assert!(report.failed.is_none());
        let mut with = Workspace::open(report.written[1].clone(), None).unwrap();
        assert_eq!(with.marks(0).unwrap().marks.len(), 1);
        let mut without = Workspace::open(report.written[0].clone(), None).unwrap();
        assert!(without.marks(0).unwrap().marks.is_empty());
    }

    #[test]
    fn verify_catches_missing_annot() {
        let dir = dir("verify");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        blank(&src, 0);
        let mut ws = Workspace::open(src, None).unwrap();
        ws.apply_mark(0, MarkOp::Add(text_box("kaybolur"))).unwrap();
        let hooks = Hooks { drop_annot: true, ..Default::default() };
        let err = ws.save(SaveTarget::As(out.clone()), BACKUP_LIMIT_BYTES, &hooks, false, Default::default()).unwrap_err();
        assert_eq!(err, CoreError::MarksVerifyFailed);
        // Hedef yazılmadı, geçici dosya kalmadı, eklemeler bellekte duruyor.
        assert!(!out.exists());
        assert_eq!(std::fs::read_dir(&*dir).unwrap().count(), 1);
        assert!(ws.info().has_marks);
        save_as(&mut ws, &out);
    }

    #[test]
    fn save_makes_the_saved_file_the_source() {
        let dir = dir("source");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        blank(&src, 0);
        let mut ws = Workspace::open(src, None).unwrap();
        ws.apply_mark(0, MarkOp::Add(text_box("kalıcı"))).unwrap();
        assert!(ws.info().has_marks);
        let outcome = save_as(&mut ws, &out);
        assert!(!outcome.info.has_marks && !ws.info().has_marks);
        let read = ws.marks(0).unwrap().marks;
        assert!(matches!(&read[0].mark, Mark::TextBox { text, .. } if text == "kalıcı"));
        assert!(read[0].origin != Origin::New);
        // Geçmiş sayfa kaydetmelerindeki gibi korunur: geri alma ekleme öncesine döner, yinele kaydedilmişe.
        assert!(ws.undo().is_some() && !ws.info().has_marks);
        assert!(ws.redo().is_some() && !ws.info().has_marks);
        assert_eq!(ws.marks(0).unwrap().marks.len(), 1);
    }

    #[test]
    fn subset_fonts_shrinks_embedded_font() {
        let mut doc = PdfDocument::new();
        doc.new_page((200., 150.)).unwrap();
        let mut page: PdfPage = doc.load_pdf_page(0).unwrap();
        let mut faces = FontFaces::default();
        let mut fonts = FontCache::new(&mut faces, &doc);
        let mut state = DrawState::default();
        let placed = PlacedMark { id: crate::MarkId(1), origin: Origin::New, mark: text_box("Merhaba"), font_replaced: None, correction_font: None, view_rotation: 0, behind: false };
        add_page_marks(&mut doc, &mut page, &[placed], &ImageMap::new(), &mut fonts, &mut state).unwrap();
        drop(page);
        let before = font_file_bytes(&doc);
        assert!(before > 100_000, "full font embedded: {before}");
        let ours = fonts.font_file_objects().unwrap();
        assert_eq!(ours.len(), 1);
        doc.subset_fonts(&[0], &ours).unwrap();
        let after = font_file_bytes(&doc);
        assert!(after * 5 < before, "{after} vs {before}");
        // Boş sayfa dizisi tüm belge demektir; ikinci kez çalışması zararsızdır.
        doc.subset_fonts(&[], &ours).unwrap();
        // Boş izin listesi hiçbir yazı tipine dokunmaz.
        let mut other = PdfDocument::new();
        other.new_page((200., 150.)).unwrap();
        other.subset_fonts(&[], &[]).unwrap();
    }

    /// Kaynak PDF'ine `edit` uygular ve `dst` olarak kaydeder.
    fn rewrite(src: &Path, dst: &Path, edit: impl FnOnce(&mut PdfDocument)) {
        let mut doc = PdfDocument::open(src.to_str().unwrap()).unwrap();
        edit(&mut doc);
        doc.save(dst.to_str().unwrap()).unwrap();
    }

    fn page_annots(doc: &PdfDocument, page: i32) -> Vec<PdfObject> {
        doc.find_page(page).unwrap().get_dict("Annots").unwrap().unwrap().array_iter().unwrap().map(|a| a.unwrap()).collect()
    }

    fn subtype_of(annot: &PdfObject) -> String {
        String::from_utf8(annot.get_dict("Subtype").unwrap().unwrap().as_name().unwrap()).unwrap()
    }

    #[test]
    fn unreadable_supported_annot_survives_save() {
        let dir = dir("unreadable");
        let (base, src, out) = (dir.join("base.pdf"), dir.join("src.pdf"), dir.join("out.pdf"));
        annotated(&base);
        // Desteklenen tür, ama zorunlu geometrisi (QuadPoints) yok: okuyucu atlar.
        rewrite(&base, &src, |doc| {
            doc.load_pdf_page(0).unwrap().create_annotation(Kind::Highlight).unwrap();
        });
        assert_eq!(subtypes(&src).iter().filter(|n| *n == "Highlight").count(), 2);
        let mut ws = Workspace::open(src, None).unwrap();
        ws.apply_mark(0, MarkOp::Add(note("yeni"))).unwrap();
        save_as(&mut ws, &out);
        assert_eq!(subtypes(&out).iter().filter(|n| *n == "Highlight").count(), 2, "{:?}", subtypes(&out));
    }

    #[test]
    fn copied_page_keeps_file_annots_and_direct_annot() {
        let dir = dir("copied");
        let (base, src, out) = (dir.join("base.pdf"), dir.join("src.pdf"), dir.join("out.pdf"));
        annotated(&base);
        rewrite(&base, &src, |doc| {
            let page = doc.find_page(0).unwrap();
            let mut annots = page.get_dict("Annots").unwrap().unwrap();
            let mut note = annots.array_iter().unwrap().map(|a| a.unwrap()).find(|a| subtype_of(a) == "Text").unwrap();
            note.dict_put("T", PdfObject::new_string("Ayse").unwrap()).unwrap();
            // Doğrudan (gömülü) desteklenen açıklama.
            let mut direct = doc.new_dict().unwrap();
            direct.dict_put("Type", PdfObject::new_name("Annot").unwrap()).unwrap();
            direct.dict_put("Subtype", PdfObject::new_name("Highlight").unwrap()).unwrap();
            let mut rect = doc.new_array().unwrap();
            for v in [100., 100., 140., 112.] {
                rect.array_push(PdfObject::new_real(v).unwrap()).unwrap();
            }
            direct.dict_put("Rect", rect).unwrap();
            let mut quad = doc.new_array().unwrap();
            for v in [100., 112., 140., 112., 100., 100., 140., 100.] {
                quad.array_push(PdfObject::new_real(v).unwrap()).unwrap();
            }
            direct.dict_put("QuadPoints", quad).unwrap();
            annots.array_push(direct).unwrap();
        });
        let mut ws = Workspace::open(src, None).unwrap();
        let page = ws.list[0];
        ws.apply(vec![page, page]).unwrap();
        ws.apply_mark(1, MarkOp::Add(text_box("kopya"))).unwrap();
        save_as(&mut ws, &out);
        let doc = PdfDocument::open(out.to_str().unwrap()).unwrap();
        for index in 0..2 {
            let annots = page_annots(&doc, index);
            let of = |kind: &str| annots.iter().filter(|a| subtype_of(a) == kind).count();
            assert_eq!(of("Highlight"), 2, "page {index}: the file highlight and the formerly direct one");
            assert_eq!(of("Text"), 1, "page {index}");
            assert_eq!(of("FreeText"), 2, "page {index}: file text box and the new one");
            let note = annots.iter().find(|a| subtype_of(a) == "Text").unwrap();
            assert_eq!(note.get_dict("T").unwrap().unwrap().to_string(), "(Ayse)", "page {index}: untouched note keeps /T");
        }
    }

    #[test]
    fn dropped_popup_leaves_no_orphan() {
        let dir = dir("popup");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        // MuPDF metin notuna kendi açılır penceresini ekler.
        annotated(&src);
        assert_eq!(subtypes(&src).iter().filter(|n| *n == "Popup").count(), 1, "{:?}", subtypes(&src));
        let mut ws = Workspace::open(src, None).unwrap();
        let existing = only(&mut ws, |m| matches!(m, Mark::Note { .. }));
        // Metin değişince not yeniden çizilir; eski açılır penceresi sayfada kalmamalı.
        ws.apply_mark(0, MarkOp::Update(existing.id, note("değişti"))).unwrap();
        save_as(&mut ws, &out);
        assert!(!subtypes(&out).iter().any(|n| n == "Popup"), "{:?}", subtypes(&out));
    }

    /// Gömülü TrueType yazı tipi akışlarının açılmış baytları.
    fn font_streams(path: &Path) -> Vec<Vec<u8>> {
        let doc = PdfDocument::open(path.to_str().unwrap()).unwrap();
        (1..doc.xref_len().unwrap() as i32)
            .filter_map(|x| doc.xref_object(x).ok().flatten())
            .filter_map(|o| o.get_dict("FontFile2").ok().flatten())
            .map(|file| file.read_stream().unwrap())
            .collect()
    }

    #[test]
    fn documents_own_fonts_are_not_subset() {
        let dir = dir("own-font");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        let windows = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        let times = std::fs::read(windows.join("Fonts").join("times.ttf")).unwrap();
        {
            let mut doc = PdfDocument::new();
            doc.new_page((200., 150.)).unwrap();
            let mut page = doc.load_pdf_page(0).unwrap();
            let font = mupdf::Font::from_bytes("Times", &times).unwrap();
            let font = doc.add_simple_font(&font, mupdf::font::SimpleFontEncoding::Latin).unwrap();
            let mut fonts = doc.new_dict().unwrap();
            fonts.dict_put("F9", font).unwrap();
            page.resources().unwrap().dict_put("Font", fonts).unwrap();
            page.insert_contents(&mut doc, b"BT /F9 12 Tf 20 100 Td (Hello) Tj ET", true).unwrap();
            drop(page);
            doc.save(src.to_str().unwrap()).unwrap();
        }
        let own = font_streams(&src);
        assert_eq!(own.len(), 1);
        let mut ws = Workspace::open(src, None).unwrap();
        ws.apply_mark(0, MarkOp::Add(text_box("Merhaba"))).unwrap();
        save_as(&mut ws, &out);
        let after = font_streams(&out);
        assert_eq!(after.len(), 2);
        assert!(after.contains(&own[0]), "the document's own font stream is untouched");
        let ours = after.iter().find(|bytes| **bytes != own[0]).unwrap();
        assert!(ours.len() * 5 < own[0].len(), "our font is subset: {} vs {}", ours.len(), own[0].len());
    }

    #[test]
    fn identical_document_font_is_not_deduplicated_into_ours() {
        let dir = dir("dedup-font");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        let windows = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        let arial = std::fs::read(windows.join("Fonts").join("arial.ttf")).unwrap();
        {
            // Belgenin kendi yazı tipi, bizim gömdüğümüzle aynı yüz (aynı özet, aynı tür); ikinci sayfada kullanılır.
            let mut doc = PdfDocument::new();
            doc.new_page((200., 150.)).unwrap();
            doc.new_page((200., 150.)).unwrap();
            let mut page = doc.load_pdf_page(1).unwrap();
            let font = doc.add_font(&mupdf::Font::from_bytes("Arial", &arial).unwrap()).unwrap();
            let mut fonts = doc.new_dict().unwrap();
            fonts.dict_put("F9", font).unwrap();
            page.resources().unwrap().dict_put("Font", fonts).unwrap();
            page.insert_contents(&mut doc, b"BT /F9 12 Tf 20 100 Td <0044004500460047> Tj ET", true).unwrap();
            drop(page);
            doc.save(src.to_str().unwrap()).unwrap();
        }
        let own = font_streams(&src);
        assert_eq!(own.len(), 1);
        let base_fonts = |path: &Path| -> Vec<String> {
            let doc = PdfDocument::open(path.to_str().unwrap()).unwrap();
            (1..doc.xref_len().unwrap() as i32)
                .filter_map(|x| doc.xref_object(x).ok().flatten())
                .filter_map(|o| o.get_dict("BaseFont").ok().flatten())
                .map(|n| String::from_utf8(n.as_name().unwrap()).unwrap())
                .collect()
        };
        let own_names = base_fonts(&src);
        let mut ws = Workspace::open(src, None).unwrap();
        ws.apply_mark(0, MarkOp::Add(text_box("Merhaba"))).unwrap();
        save_as(&mut ws, &out);
        let after = font_streams(&out);
        assert!(after.contains(&own[0]), "the document's own font stream is untouched");
        let names = base_fonts(&out);
        for name in &own_names {
            assert!(names.contains(name), "document font keeps its name {name}: {names:?}");
        }
        let ours = after.iter().find(|bytes| **bytes != own[0]).expect("our font is a separate stream");
        assert!(ours.len() * 5 < own[0].len(), "our font is subset: {} vs {}", ours.len(), own[0].len());
    }

    #[test]
    fn pages_sharing_resources_each_get_their_image() {
        let dir = dir("shared-res");
        let (base, src, out) = (dir.join("base.pdf"), dir.join("src.pdf"), dir.join("out.pdf"));
        blank(&base, 0);
        rewrite(&base, &src, |doc| {
            doc.new_page((200., 150.)).unwrap();
            let resources = doc.new_dict().unwrap();
            let resources = doc.add_object(&resources).unwrap();
            for index in 0..2 {
                doc.find_page(index).unwrap().dict_put("Resources", resources.clone()).unwrap();
            }
        });
        let mut ws = Workspace::open(src, None).unwrap();
        for index in 0..2 {
            let (image, _) = ws.add_image(png()).unwrap();
            ws.apply_mark(index, MarkOp::Add(Mark::Signature { rect: rect(10., 10., 40., 20.), image, upright: 0 })).unwrap();
        }
        save_as(&mut ws, &out);
        let doc = PdfDocument::open(out.to_str().unwrap()).unwrap();
        for index in 0..2 {
            assert_eq!(count_images(&doc.find_page(index).unwrap()).unwrap(), 1, "page {index}");
        }
    }

    fn red_png() -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(20, 10, image::Rgba([255, 0, 0, 255])))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    /// Kaydedilen sayfayı 72 dpi çizip kırmızı piksellerin sınırlayıcı kutusunu verir: (x0, y0, x1, y1).
    fn red_bounds(path: &Path) -> (f32, f32, f32, f32) {
        let doc = PdfDocument::open(path.to_str().unwrap()).unwrap();
        let pixmap = doc.load_page(0).unwrap().to_pixmap(&mupdf::Matrix::new_scale(1., 1.), &mupdf::Colorspace::device_rgb(), false, true).unwrap();
        let (w, h, n, stride) = (pixmap.width() as usize, pixmap.height() as usize, pixmap.n() as usize, pixmap.stride() as usize);
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for y in 0..h {
            for x in 0..w {
                let px = &pixmap.samples()[y * stride + x * n..][..3];
                if px[0] > 200 && px[1] < 60 && px[2] < 60 {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
                }
            }
        }
        assert!(x0 != usize::MAX, "no red pixels");
        (x0 as f32, y0 as f32, x1 as f32, y1 as f32)
    }

    #[test]
    fn image_and_signature_land_where_placed_keeping_aspect() {
        for rotation in [0, 90, 270] {
            for signature in [false, true] {
                let dir = dir(&format!("layer-{rotation}-{signature}"));
                let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
                blank(&src, rotation);
                let mut ws = Workspace::open(src, None).unwrap();
                let (image, _) = ws.add_image(red_png()).unwrap();
                let at = rect(30., 40., 60., 30.);
                let mark = if signature { Mark::Signature { rect: at, image, upright: 0 } } else { Mark::Image { rect: at, image, upright: 0 } };
                ws.apply_mark(0, MarkOp::Add(mark)).unwrap();
                save_as(&mut ws, &out);
                let (x0, y0, x1, y1) = red_bounds(&out);
                let ctx = format!("rotation {rotation}, signature {signature}: {:?}", (x0, y0, x1, y1));
                assert!(near(x0, at.x) && near(y0, at.y) && near(x1, at.x + at.w) && near(y1, at.y + at.h), "{ctx}");
                assert!(((x1 - x0) / (y1 - y0) - 2.).abs() < 0.1, "{ctx}");
            }
        }
    }

    #[test]
    fn undrawable_mark_fails_save_with_its_page() {
        let dir = dir("undrawable");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        blank(&src, 0);
        let mut ws = Workspace::open(src, None).unwrap();
        let (image, _) = ws.add_image(png()).unwrap();
        ws.apply_mark(0, MarkOp::Add(Mark::Image { rect: rect(10., 10., 40., 20.), image, upright: 0 })).unwrap();
        ws.mark_store.images.clear();
        let err = ws.save(SaveTarget::As(out.clone()), BACKUP_LIMIT_BYTES, &Hooks::default(), false, Default::default()).unwrap_err();
        assert_eq!(err, CoreError::MarkWriteFailed(0));
        assert!(!out.exists());
    }

    #[test]
    fn page_without_snapshot_is_left_alone() {
        let dir = dir("alone");
        let out = dir.join("out.pdf");
        let mut ws = Workspace::open(fixture("report.pdf"), None).unwrap();
        ws.apply_mark(0, MarkOp::Add(text_box("yalnız ilk"))).unwrap();
        save_as(&mut ws, &out);
        let mut disk = Workspace::open(out, None).unwrap();
        assert_eq!(disk.marks(0).unwrap().marks.len(), 1);
        assert!(disk.marks(1).unwrap().marks.is_empty());
    }

    #[test]
    fn scaled_file_annot_keeps_appearance_stream() {
        let dir = dir("scaled");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        annotated(&src);
        let mut ws = Workspace::open(src.clone(), None).unwrap();
        let free = only(&mut ws, |m| matches!(m, Mark::TextBox { .. }));
        let mut wide = free.mark.clone();
        let Mark::TextBox { rect: before, .. } = &free.mark else { unreachable!() };
        let before = *before;
        if let Mark::TextBox { rect, .. } = &mut wide {
            rect.w *= 2.;
        }
        ws.apply_mark(0, MarkOp::Update(free.id, wide)).unwrap();
        save_as(&mut ws, &out);
        let mut disk = Workspace::open(out.clone(), None).unwrap();
        let Mark::TextBox { rect: after, .. } = only(&mut disk, |m| matches!(m, Mark::TextBox { .. })).mark else { unreachable!() };
        assert!(near(after.w, before.w * 2.) && near(after.x, before.x), "{after:?}");
        assert_eq!(signature_of(&src, "FreeText").last(), signature_of(&out, "FreeText").last());
        let doc = PdfDocument::open(out.to_str().unwrap()).unwrap();
        let (_, _, annot) = supported_annots(&doc.find_page(0).unwrap()).unwrap().into_iter().find(|(_, k, _)| *k == Kind::FreeText).unwrap();
        let matrix = annot.get_dict("AP").unwrap().unwrap().get_dict("N").unwrap().unwrap().get_dict("Matrix").unwrap();
        assert!(matrix.is_some(), "appearance matrix carries the scale");
    }

    #[test]
    fn free_text_rotate_key_is_read_as_upright() {
        let dir = dir("rotate-key");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        annotated(&src);
        let doc = PdfDocument::open(src.to_str().unwrap()).unwrap();
        let (_, _, mut annot) = supported_annots(&doc.find_page(0).unwrap()).unwrap().into_iter().find(|(_, k, _)| *k == Kind::FreeText).unwrap();
        annot.dict_put("Rotate", PdfObject::new_int(90).unwrap()).unwrap();
        doc.save(out.to_str().unwrap()).unwrap();
        drop(doc);
        let mut ws = Workspace::open(out, None).unwrap();
        assert!(matches!(only(&mut ws, |m| matches!(m, Mark::TextBox { .. })).mark, Mark::TextBox { upright: 90, .. }));
    }

    fn page_content(path: &Path) -> String {
        let doc = PdfDocument::open(path.to_str().unwrap()).unwrap();
        let contents = doc.load_pdf_page(0).unwrap().contents().unwrap().unwrap();
        let bytes: Vec<u8> = if contents.is_array().unwrap() {
            contents.array_iter().unwrap().flat_map(|part| part.unwrap().read_stream().unwrap()).collect()
        } else {
            contents.read_stream().unwrap()
        };
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// (kırmızı piksel sayısı, koyu piksel sayısı) 72 dpi.
    fn red_and_dark(path: &Path) -> (usize, usize) {
        let doc = PdfDocument::open(path.to_str().unwrap()).unwrap();
        let pix = doc.load_page(0).unwrap().to_pixmap(&mupdf::Matrix::new_scale(1., 1.), &mupdf::Colorspace::device_rgb(), false, true).unwrap();
        let n = pix.n() as usize;
        let px = pix.samples().chunks_exact(n);
        let red = px.clone().filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60).count();
        (red, px.filter(|p| p[0] < 90 && p[1] < 90 && p[2] < 90).count())
    }

    #[test]
    fn behind_flag_roundtrips_through_history() {
        let dir = dir("behind-history");
        let src = dir.join("src.pdf");
        blank(&src, 0);
        let mut ws = Workspace::open(src, None).unwrap();
        let (image, _) = ws.add_image(red_png()).unwrap();
        let added = ws.apply_mark(0, MarkOp::Add(Mark::Image { rect: rect(10., 10., 40., 20.), image, upright: 0 })).unwrap();
        let id = added.marks[0].id;
        assert!(!added.marks[0].behind);
        assert!(ws.apply_mark(0, MarkOp::Lower(id)).unwrap().marks[0].behind);
        ws.undo().unwrap();
        assert!(!ws.marks(0).unwrap().marks[0].behind);
        ws.redo().unwrap();
        assert!(ws.marks(0).unwrap().marks[0].behind);
        // Öne getirmek arkadan çıkarır.
        assert!(!ws.apply_mark(0, MarkOp::Raise(id)).unwrap().marks[0].behind);
    }

    #[test]
    fn behind_image_is_written_before_page_content_and_text_stays_on_top() {
        let dir = dir("behind-save");
        let out = dir.join("out.pdf");
        let mut ws = Workspace::open(fixture("report.pdf"), None).unwrap();
        let (image, _) = ws.add_image(red_png()).unwrap();
        let added = ws.apply_mark(0, MarkOp::Add(Mark::Image { rect: rect(0., 0., 600., 800.), image, upright: 0 })).unwrap();
        ws.apply_mark(0, MarkOp::Lower(added.marks[0].id)).unwrap();
        save_as(&mut ws, &out);
        let content = page_content(&out);
        assert!(content.find(" Do").unwrap() < content.find("BT").unwrap(), "image drawn first");
        let (red, dark) = red_and_dark(&out);
        assert!(red > 1000, "image visible: {red}");
        assert!(dark > 20, "page text visible over the image: {dark}");
        // Önde bıraktığımızda metin görselin altında kalır: koyu piksel azalır.
        let mut ws = Workspace::open(fixture("report.pdf"), None).unwrap();
        let (image, _) = ws.add_image(red_png()).unwrap();
        ws.apply_mark(0, MarkOp::Add(Mark::Image { rect: rect(0., 0., 600., 800.), image, upright: 0 })).unwrap();
        let front = dir.join("front.pdf");
        save_as(&mut ws, &front);
        assert!(red_and_dark(&front).1 < dark);
    }

    #[test]
    fn verify_catches_missing_image_xobject() {
        let dir = dir("verify-image");
        let out = dir.join("out.pdf");
        let mut ws = Workspace::open(fixture("report.pdf"), None).unwrap();
        let (image, _) = ws.add_image(red_png()).unwrap();
        ws.apply_mark(0, MarkOp::Add(Mark::Image { rect: rect(10., 10., 50., 50.), image, upright: 0 })).unwrap();
        let hooks = Hooks { drop_image_xobject: true, ..Default::default() };
        let err = ws.save(SaveTarget::As(out.clone()), BACKUP_LIMIT_BYTES, &hooks, false, Default::default()).unwrap_err();
        assert_eq!(err, CoreError::MarksVerifyFailed);
        assert!(!out.exists());
        save_as(&mut ws, &out);
    }

    #[test]
    fn hidden_detection_needs_an_opaque_page_background() {
        let dir = dir("behind-hidden");
        let (plain, covered) = (dir.join("plain.pdf"), dir.join("covered.pdf"));
        blank(&plain, 0);
        let mut doc = PdfDocument::new();
        let mut page = doc.new_page((200., 150.)).unwrap();
        page.insert_contents(&mut doc, b"1 1 1 rg 0 0 200 150 re f
", true).unwrap();
        doc.save(covered.to_str().unwrap()).unwrap();
        for (path, hidden) in [(plain, false), (covered, true)] {
            let mut ws = Workspace::open(path, None).unwrap();
            let (image, _) = ws.add_image(red_png()).unwrap();
            let added = ws.apply_mark(0, MarkOp::Add(Mark::Image { rect: rect(10., 10., 80., 40.), image, upright: 0 })).unwrap();
            assert!(!added.behind_hidden);
            assert_eq!(ws.apply_mark(0, MarkOp::Lower(added.marks[0].id)).unwrap().behind_hidden, hidden);
        }
    }

    #[test]
    fn unsaved_behind_image_renders_under_page_text() {
        let mut ws = Workspace::open(fixture("report.pdf"), None).unwrap();
        let (image, _) = ws.add_image(red_png()).unwrap();
        let added = ws.apply_mark(0, MarkOp::Add(Mark::Image { rect: rect(0., 0., 600., 800.), image, upright: 0 })).unwrap();
        let count = |ws: &Workspace| {
            let (list, ctm, _) = ws.display_list(ws.page_ref(0).unwrap(), 1., true).unwrap();
            let pix = list.to_pixmap(&ctm, &mupdf::Colorspace::device_rgb(), false).unwrap();
            let px = pix.samples().chunks_exact(pix.n() as usize);
            (px.clone().filter(|p| p[0] > 200 && p[1] < 60).count(), px.filter(|p| p[0] < 90 && p[1] < 90 && p[2] < 90).count())
        };
        let front = count(&ws);
        ws.apply_mark(0, MarkOp::Lower(added.marks[0].id)).unwrap();
        let back = count(&ws);
        assert!(back.0 > 1000 && back.1 > front.1 + 20, "front {front:?}, behind {back:?}");
    }

    /// 2480x3508 (A4, 300 dpi) taramaya benzeyen, kolay sıkışmayan tam sayfa görsel.
    fn scan_pdf(path: &Path) {
        let mut img = image::RgbaImage::new(2480, 3508);
        for (x, y, px) in img.enumerate_pixels_mut() {
            let n = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) >> 24;
            *px = image::Rgba([(200 + n % 40) as u8, (190 + n % 50) as u8, (180 + n % 60) as u8, 255]);
        }
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let mut doc = PdfDocument::new();
        let mut page = doc.new_page((595., 842.)).unwrap();
        page.insert_image(&mut doc, mupdf::Rect::new(0., 0., 595., 842.), mupdf::pdf::PageImageSource::Bytes { data: &bytes.into_inner(), format_hint: None }, Default::default()).unwrap();
        doc.save(path.to_str().unwrap()).unwrap();
    }

    #[test]
    fn behind_check_on_a_full_page_scan_is_hidden_and_quick() {
        let dir = dir("behind-scan");
        let src = dir.join("scan.pdf");
        scan_pdf(&src);
        let mut ws = Workspace::open(src, None).unwrap();
        let (image, _) = ws.add_image(red_png()).unwrap();
        let added = ws.apply_mark(0, MarkOp::Add(Mark::Image { rect: rect(100., 100., 80., 40.), image, upright: 0 })).unwrap();
        let start = std::time::Instant::now();
        let lowered = ws.apply_mark(0, MarkOp::Lower(added.marks[0].id)).unwrap();
        eprintln!("behind check on a scan page: {:?}", start.elapsed());
        assert!(lowered.behind_hidden);
    }

    #[test]
    fn cropped_12mp_photo_keeps_the_saved_pdf_small() {
        let dir = dir("crop-size");
        let (src, out) = (dir.join("src.pdf"), dir.join("out.pdf"));
        blank(&src, 0);
        // 4000x3000: "gerçekçi" (yumuşak degrade + hafif gürültü) ve en kötü durum (tam gürültü).
        let sizes: Vec<u64> = [false, true].iter().map(|&noise| {
            let mut img = image::RgbaImage::new(4000, 3000);
            for (x, y, px) in img.enumerate_pixels_mut() {
                let n = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) >> 24;
                let v = if noise { [(n % 256) as u8, ((n * 7) % 256) as u8, ((n * 13) % 256) as u8] } else { [(x / 20) as u8, (y / 14) as u8, (200 + n % 6) as u8] };
                *px = image::Rgba([v[0], v[1], v[2], 255]);
            }
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(img).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
            let cropped = crate::crop_png(&bytes.into_inner(), crate::CropRect { x: 0.1, y: 0.2, w: 0.8, h: 0.6 }, 1024).unwrap();
            let mut ws = Workspace::open(src.clone(), None).unwrap();
            let (image, _) = ws.add_image(cropped).unwrap();
            ws.apply_mark(0, MarkOp::Add(Mark::Signature { rect: rect(10., 10., 160., 40.), image, upright: 0 })).unwrap();
            save_as(&mut ws, &out);
            std::fs::metadata(&out).unwrap().len()
        }).collect();
        eprintln!("saved pdf size, smooth / worst-case noise: {sizes:?}");
        assert!(sizes[1] < 3 * 1024 * 1024, "{sizes:?}");
    }

    fn all_subtypes(path: &Path) -> Vec<String> {
        let doc = PdfDocument::open(path.to_str().unwrap()).unwrap();
        let mut out = Vec::new();
        for p in 0..doc.page_count().unwrap() {
            let Some(annots) = doc.find_page(p).unwrap().get_dict("Annots").unwrap() else { continue };
            for a in annots.array_iter().unwrap().filter_map(Result::ok) {
                out.push(String::from_utf8(a.get_dict("Subtype").unwrap().unwrap().as_name().unwrap()).unwrap());
            }
        }
        out
    }

    /// Sayfa 0'ın açıklamasız (yalnız sayfa içeriği) çizimi.
    fn content_pixels(path: &Path) -> Vec<u8> {
        let doc = mupdf::Document::open(path.to_str().unwrap()).unwrap();
        let list = doc.load_page(0).unwrap().to_display_list(false).unwrap();
        list.to_pixmap(&mupdf::Matrix::IDENTITY, &mupdf::Colorspace::device_rgb(), false).unwrap().samples().to_vec()
    }

    #[test]
    fn flatten_bakes_pending_marks_but_keeps_sticky_notes() {
        let d = dir("flat-marks");
        let (plain, marked) = (d.join("plain.pdf"), d.join("marked.pdf"));
        let mut ws = Workspace::open(fixture("plain_form.pdf"), None).unwrap();
        ws.save_flattened(plain.clone(), false).unwrap();
        let ink = Mark::Ink { strokes: vec![vec![PointPt { x: 100., y: 100. }, PointPt { x: 120., y: 130. }, PointPt { x: 150., y: 90. }]], color: Rgb(200, 0, 0), width: 4., highlighter: false, stamp: true };
        ws.apply_mark(0, MarkOp::Add(ink)).unwrap();
        ws.apply_mark(0, MarkOp::Add(text_box("27.11.2026"))).unwrap();
        ws.apply_mark(0, MarkOp::Add(note("kalsın"))).unwrap();
        ws.save_flattened(marked.clone(), false).unwrap();
        assert_eq!(all_subtypes(&marked).iter().filter(|s| !["Text", "Popup", "Link"].contains(&s.as_str())).count(), 0, "{:?}", all_subtypes(&marked));
        assert!(all_subtypes(&marked).contains(&"Text".to_string()), "the sticky note stays an annotation");
        assert_ne!(content_pixels(&plain), content_pixels(&marked), "ink and text box are painted into the page");
        let mut disk = Workspace::open(marked, None).unwrap();
        let read = disk.marks(0).unwrap();
        assert!(read.marks.iter().all(|m| matches!(m.mark, Mark::Note { .. })), "only the note is editable: {:?}", read.marks);
    }

    #[test]
    fn flatten_bakes_existing_markup_and_keeps_links() {
        let d = dir("flat-existing");
        let (hl, out) = (d.join("hl.pdf"), d.join("out.pdf"));
        let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
        ws.apply_mark(0, MarkOp::Add(Mark::TextMarkup { kind: MarkupKind::Highlight, quads: vec![quad(20., 30.)], color: Rgb(255, 200, 0) })).unwrap();
        save_as(&mut ws, &hl);
        assert!(all_subtypes(&hl).contains(&"Highlight".to_string()));
        let mut ws = Workspace::open(hl, None).unwrap();
        ws.save_flattened(out.clone(), false).unwrap();
        assert!(!all_subtypes(&out).contains(&"Highlight".to_string()) && !all_subtypes(&out).contains(&"Widget".to_string()), "{:?}", all_subtypes(&out));
        let links = d.join("links.pdf");
        let before = all_subtypes(&fixture("links.pdf")).iter().filter(|s| *s == "Link").count();
        assert!(before > 0);
        Workspace::open(fixture("links.pdf"), None).unwrap().save_flattened(links.clone(), false).unwrap();
        assert_eq!(all_subtypes(&links).iter().filter(|s| *s == "Link").count(), before);
    }

    #[test]
    fn flatten_drops_popups_of_baked_annotations() {
        let d = dir("flat-popup");
        let (hl, hlp, out) = (d.join("hl.pdf"), d.join("hlp.pdf"), d.join("out.pdf"));
        let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
        ws.apply_mark(0, MarkOp::Add(Mark::TextMarkup { kind: MarkupKind::Highlight, quads: vec![quad(20., 30.)], color: Rgb(255, 200, 0) })).unwrap();
        save_as(&mut ws, &hl);
        let mut doc = PdfDocument::open(hl.to_str().unwrap()).unwrap();
        let page = doc.find_page(0).unwrap();
        let mut annots = page.get_dict("Annots").unwrap().unwrap();
        let mut h = annots.array_iter().unwrap().map(Result::unwrap).find(|a| a.get_dict("Subtype").unwrap().is_some_and(|s| s.as_name().unwrap() == b"Highlight")).unwrap();
        let popup = doc.new_object_from_str("<< /Type /Annot /Subtype /Popup /Rect [0 0 50 50] >>").unwrap();
        let mut popup = doc.add_object(&popup).unwrap();
        popup.dict_put("Parent", h.clone()).unwrap();
        h.dict_put("Popup", popup.clone()).unwrap();
        annots.array_push(popup).unwrap();
        doc.save(hlp.to_str().unwrap()).unwrap();
        drop(doc);
        Workspace::open(hlp, None).unwrap().save_flattened(out.clone(), false).unwrap();
        assert!(!all_subtypes(&out).contains(&"Popup".to_string()), "{:?}", all_subtypes(&out));
    }

    #[test]
    fn flatten_word_check_survives_a_box_placed_next_to_a_word() {
        assert!(crate::produce::words_contained_for_test("Total Amount", "TotalDue Amount"));
        assert!(!crate::produce::words_contained_for_test("Missing Amount", "TotalDue Amount"));
        // Aynı yazı iki kez sayılmaz: iki "Total" etiketinden biri kaybolmuşsa, "SubTotal" içindeki "Total" onu kurtarmaz.
        assert!(!crate::produce::words_contained_for_test("Total Total", "TotalDue"));
        assert!(!crate::produce::words_contained_for_test("Total SubTotal", "SubTotal"));
        assert!(crate::produce::words_contained_for_test("Total Total", "TotalDue Total"));
    }

    #[test]
    fn verify_flattened_needs_the_popup_parent_in_the_same_annots() {
        let mut doc = PdfDocument::new();
        let page = doc.new_page((200., 150.)).unwrap();
        let note = doc.new_object_from_str("<< /Type /Annot /Subtype /Text /Rect [0 0 20 20] >>").unwrap();
        let note = doc.add_object(&note).unwrap();
        let mut popup = doc.new_object_from_str("<< /Type /Annot /Subtype /Popup /Rect [0 0 50 50] >>").unwrap();
        popup.dict_put("Parent", note).unwrap();
        let popup = doc.add_object(&popup).unwrap();
        let mut annots = doc.new_array().unwrap();
        annots.array_push(popup).unwrap();
        page.object().dict_put("Annots", annots).unwrap();
        assert!(crate::fields_write::verify_flattened(&doc, 1).is_err(), "the note is not in the page's /Annots");
    }

    #[test]
    fn flatten_keeps_invisible_annotations() {
        let d = dir("flat-noview");
        let (hl, hlf, out) = (d.join("hl.pdf"), d.join("hlf.pdf"), d.join("out.pdf"));
        let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
        ws.apply_mark(0, MarkOp::Add(Mark::TextMarkup { kind: MarkupKind::Highlight, quads: vec![quad(20., 30.)], color: Rgb(255, 200, 0) })).unwrap();
        save_as(&mut ws, &hl);
        let doc = PdfDocument::open(hl.to_str().unwrap()).unwrap();
        let annots = doc.find_page(0).unwrap().get_dict("Annots").unwrap().unwrap();
        let mut h = annots.array_iter().unwrap().map(Result::unwrap).find(|a| a.get_dict("Subtype").unwrap().is_some_and(|s| s.as_name().unwrap() == b"Highlight")).unwrap();
        h.dict_put("F", PdfObject::new_int(4 | 32).unwrap()).unwrap();
        doc.save(hlf.to_str().unwrap()).unwrap();
        drop(doc);
        Workspace::open(hlf, None).unwrap().save_flattened(out.clone(), false).unwrap();
        assert!(all_subtypes(&out).contains(&"Highlight".to_string()), "print-only annotation stays an annotation: {:?}", all_subtypes(&out));
    }
}
