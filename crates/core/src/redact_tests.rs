//! Silme taslakları ve geçmiş testleri (çalışma alanı düzeyi).
use crate::drafts::{DraftOp, Fill};
use crate::workspace::Workspace;
use crate::{CoreError, FieldValue, Mark, MarkOp, PageRef, PointPt, RectPt};
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}

fn workspace() -> Workspace {
    Workspace::open(fixture("report.pdf"), None).unwrap()
}

fn r(x: f32, y: f32, w: f32, h: f32) -> RectPt {
    RectPt { x, y, w, h }
}

fn near(a: RectPt, b: RectPt) -> bool {
    [(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)].iter().all(|(p, q)| (p - q).abs() <= 0.01)
}

fn add(ws: &mut Workspace, page: u32, rect: RectPt) -> crate::DraftResult {
    ws.apply_draft(DraftOp::Add(vec![(page, rect, Fill::White)])).unwrap()
}

fn note() -> Mark {
    Mark::Note { at: PointPt { x: 10., y: 20. }, text: "n".into(), created: "D:20261118".into() }
}

#[test]
fn draft_add_is_one_history_step() {
    let mut ws = workspace();
    assert!(!ws.info().can_undo);
    let result = add(&mut ws, 0, r(10., 20., 50., 30.));
    assert!(result.info.can_undo);
    assert_eq!(result.drafts.len(), 1);
    assert!(near(result.drafts[0].rect, r(10., 20., 50., 30.)));
    assert_eq!(result.drafts[0].fill, Fill::White);
    ws.undo().unwrap();
    assert!(ws.drafts().is_empty());
    assert!(!ws.info().can_undo);
}

#[test]
fn multi_add_is_one_step() {
    let mut ws = workspace();
    let items = vec![(0, r(1., 1., 10., 10.), Fill::White), (0, r(20., 20., 10., 10.), Fill::Black), (1, r(5., 5., 10., 10.), Fill::White)];
    let result = ws.apply_draft(DraftOp::Add(items)).unwrap();
    assert_eq!(result.drafts.len(), 3);
    assert_eq!(result.info.drafts, 3);
    ws.undo().unwrap();
    assert!(ws.drafts().is_empty());
    assert!(!ws.info().can_undo);
    ws.redo().unwrap();
    assert_eq!(ws.drafts().len(), 3);
}

#[test]
fn delete_many_is_one_step() {
    let mut ws = workspace();
    let items = vec![(0, r(1., 1., 10., 10.), Fill::White), (0, r(20., 20., 10., 10.), Fill::White), (1, r(5., 5., 10., 10.), Fill::White)];
    let added = ws.apply_draft(DraftOp::Add(items)).unwrap();
    let ids: Vec<_> = added.drafts.iter().map(|d| d.id).collect();
    let removed = ws.apply_draft(DraftOp::Delete(vec![ids[0], ids[1], ids[2]])).unwrap();
    assert!(removed.drafts.is_empty());
    assert_eq!(removed.info.drafts, 0);
    ws.undo().unwrap();
    assert_eq!(ws.drafts().len(), 3);
    ws.undo().unwrap();
    assert!(ws.drafts().is_empty());
}

#[test]
fn update_fill_preserves_drafts_and_uses_one_history_step() {
    let mut ws = workspace();
    ws.apply_draft(DraftOp::UpdateFill(Fill::Black)).unwrap();
    assert!(!ws.info().can_undo);
    let items = vec![(0, r(-9.5, 20., 10., 30.), Fill::White), (1, r(10., 20., 50., 30.), Fill::White)];
    let before = ws.apply_draft(DraftOp::Add(items)).unwrap().drafts;
    let updated = ws.apply_draft(DraftOp::UpdateFill(Fill::Black)).unwrap().drafts;
    assert_eq!(updated.len(), before.len());
    for (old, new) in before.iter().zip(&updated) {
        assert_eq!((new.page, new.id, new.rect, new.fill), (old.page, old.id, old.rect, Fill::Black));
    }
    ws.apply_draft(DraftOp::UpdateFill(Fill::Black)).unwrap();
    ws.undo().unwrap();
    assert!(ws.drafts().iter().all(|d| d.fill == Fill::White));
    ws.redo().unwrap();
    assert!(ws.drafts().iter().all(|d| d.fill == Fill::Black));
}

#[test]
fn undo_redo_drafts_marks_fields_pages_together() {
    let mut ws = Workspace::open(fixture("forms.pdf"), None).unwrap();
    let page = ws.list[0];
    let name = ws.fields(0).unwrap().fields.into_iter().find(|f| f.name == "adsoyad").unwrap();
    ws.set_field(0, name.obj, FieldValue::Text("Ayşe".into())).unwrap();
    ws.apply_mark(0, MarkOp::Add(note())).unwrap();
    add(&mut ws, 0, r(10., 20., 50., 30.));
    ws.apply(vec![PageRef { rotation: 90, ..page }]).unwrap();
    let value = |ws: &mut Workspace| ws.fields(0).unwrap().fields.into_iter().find(|f| f.name == "adsoyad").unwrap().value;
    // Dört adımı geri al: sayfa, taslak, ekleme, alan.
    ws.undo().unwrap();
    assert_eq!((ws.list[0].rotation, ws.drafts().len(), ws.marks(0).unwrap().marks.len()), (0, 1, 1));
    ws.undo().unwrap();
    assert_eq!((ws.drafts().len(), ws.marks(0).unwrap().marks.len()), (0, 1));
    ws.undo().unwrap();
    assert_eq!(ws.marks(0).unwrap().marks.len(), 0);
    assert_eq!(value(&mut ws), FieldValue::Text("Ayşe".into()));
    ws.undo().unwrap();
    assert_ne!(value(&mut ws), FieldValue::Text("Ayşe".into()));
    for _ in 0..4 {
        ws.redo().unwrap();
    }
    assert_eq!((ws.list[0].rotation, ws.drafts().len(), ws.marks(0).unwrap().marks.len()), (90, 1, 1));
    assert_eq!(value(&mut ws), FieldValue::Text("Ayşe".into()));
}

#[test]
fn draft_follows_page_rotation() {
    let mut ws = workspace();
    let page = ws.list[0];
    let size = ws.info().pages[0];
    let screen = r(10., 20., 50., 30.);
    for (rotation, expected) in [
        // Saat yönünde döndürme: ekranın (sx, sy) noktası sayfada (sy, H - sx) olur.
        (90, r(20., size.height - 60., 30., 50.)),
        (180, r(size.width - 60., size.height - 50., 50., 30.)),
        (270, r(size.width - 50., 10., 30., 50.)),
    ] {
        ws.apply(vec![PageRef { rotation, ..page }]).unwrap();
        // Dönük sayfada ekranın boyutu değişir: dikdörtgen ekranda verilir, ekrana geri döner.
        let added = add(&mut ws, 0, screen);
        assert!(near(added.drafts[0].rect, screen), "{rotation}");
        assert!(near(ws.drafts()[0].rect, screen));
        ws.apply(vec![page]).unwrap();
        assert!(near(ws.drafts()[0].rect, expected), "{rotation}: {:?}", ws.drafts()[0].rect);
        ws.undo().unwrap();
        ws.undo().unwrap();
        ws.undo().unwrap();
    }
    // Kaynağın kendi /Rotate değeri ve görünüm dönüşü birlikte.
    let mut ws = Workspace::open(fixture("rotated.pdf"), None).unwrap();
    let page = ws.list[0];
    for rotation in [0, 90, 180, 270] {
        ws.apply(vec![PageRef { rotation, ..page }]).unwrap();
        let screen = r(12., 34., 56., 21.);
        let added = add(&mut ws, 0, screen);
        assert!(near(added.drafts[0].rect, screen), "{rotation}");
        ws.undo().unwrap();
        ws.undo().unwrap();
    }
}

#[test]
fn draft_follows_reorder_and_delete_then_undo() {
    let mut ws = workspace();
    let (p0, p1) = (ws.list[0], ws.list[1]);
    add(&mut ws, 0, r(10., 20., 50., 30.));
    ws.apply(vec![p1, p0]).unwrap();
    let views = ws.drafts();
    assert_eq!((views.len(), views[0].page), (1, 1));
    ws.apply(vec![p1]).unwrap();
    assert!(ws.drafts().is_empty());
    assert_eq!(ws.info().drafts, 0);
    ws.undo().unwrap();
    assert_eq!(ws.drafts().len(), 1);
}

#[test]
fn duplicate_page_refs_share_drafts() {
    let mut ws = workspace();
    let p0 = ws.list[0];
    ws.apply(vec![p0, p0]).unwrap();
    let added = add(&mut ws, 0, r(10., 20., 50., 30.));
    let views = ws.drafts();
    assert_eq!(views.len(), 2);
    assert_eq!((views[0].page, views[1].page, views[0].id), (0, 1, views[1].id));
    assert_eq!(added.info.drafts, 1);
    let id = views[0].id;
    let updated = ws.apply_draft(DraftOp::Update(0, id, r(11., 21., 50., 30.), Fill::Black)).unwrap();
    assert!(updated.drafts.iter().all(|d| near(d.rect, r(11., 21., 50., 30.)) && d.fill == Fill::Black));
}

#[test]
fn invalid_draft_rejected() {
    let mut ws = workspace();
    let size = ws.info().pages[0];
    let bad = [
        r(f32::NAN, 0., 10., 10.),
        r(0., f32::INFINITY, 10., 10.),
        r(0., 0., f32::INFINITY, 10.),
        r(0., 0., 0., 10.),
        r(0., 0., 10., 0.5),
        r(size.width + 5., 0., 10., 10.),
        r(-30., 0., 10., 10.),
    ];
    for rect in bad {
        let err = ws.apply_draft(DraftOp::Add(vec![(0, rect, Fill::White)])).unwrap_err();
        assert_eq!(err, CoreError::InvalidDraft, "{rect:?}");
    }
    // Bir geçersiz öğe bütün isteği reddeder.
    let mixed = vec![(0, r(1., 1., 10., 10.), Fill::White), (0, r(0., 0., 0., 0.), Fill::White)];
    assert_eq!(ws.apply_draft(DraftOp::Add(mixed)).unwrap_err(), CoreError::InvalidDraft);
    let too_many = vec![(0, r(1., 1., 10., 10.), Fill::White); 10_001];
    assert_eq!(ws.apply_draft(DraftOp::Add(too_many)).unwrap_err(), CoreError::InvalidDraft);
    assert_eq!(ws.apply_draft(DraftOp::Add(vec![(9999, r(1., 1., 10., 10.), Fill::White)])).unwrap_err(), CoreError::PageOutOfRange);
    assert!(ws.drafts().is_empty());
    assert!(!ws.info().can_undo);
    let ok = vec![(0, r(1., 1., 10., 10.), Fill::White); 10_000];
    assert_eq!(ws.apply_draft(DraftOp::Add(ok)).unwrap().drafts.len(), 10_000);
}

#[test]
fn draft_clipped_to_page() {
    let mut ws = workspace();
    let size = ws.info().pages[0];
    let result = add(&mut ws, 0, r(-10., size.height - 20., 50., 50.));
    assert!(near(result.drafts[0].rect, r(0., size.height - 20., 40., 20.)), "{:?}", result.drafts[0].rect);
}

#[test]
fn unknown_draft_is_not_found() {
    let mut ws = workspace();
    let id = add(&mut ws, 0, r(1., 1., 10., 10.)).drafts[0].id;
    let missing = crate::DraftId(id.0 + 100);
    assert_eq!(ws.apply_draft(DraftOp::Update(0, missing, r(1., 1., 10., 10.), Fill::White)).unwrap_err(), CoreError::DraftNotFound);
    assert_eq!(ws.apply_draft(DraftOp::Delete(vec![id, missing])).unwrap_err(), CoreError::DraftNotFound);
    assert_eq!(ws.drafts().len(), 1);
}

#[test]
fn update_same_rect_adds_no_step() {
    let mut ws = workspace();
    let view = add(&mut ws, 0, r(10., 20., 50., 30.)).drafts[0];
    ws.undo().unwrap();
    ws.redo().unwrap();
    ws.apply_draft(DraftOp::Update(0, view.id, view.rect, view.fill)).unwrap();
    // Tek adım var: bir geri alma taslağı da kaldırır.
    ws.undo().unwrap();
    assert!(ws.drafts().is_empty());
    assert!(!ws.info().can_undo);
    // Gerçek değişiklik adım ekler.
    let view = add(&mut ws, 0, r(10., 20., 50., 30.)).drafts[0];
    ws.apply_draft(DraftOp::Update(0, view.id, view.rect, Fill::Black)).unwrap();
    ws.undo().unwrap();
    assert_eq!(ws.drafts()[0].fill, Fill::White);
}

#[test]
fn drafts_do_not_change_page_keys() {
    let mut ws = workspace();
    let before = ws.info().keys;
    let added = add(&mut ws, 0, r(10., 20., 50., 30.));
    assert_eq!(added.info.keys, before);
    ws.undo().unwrap();
    assert_eq!(ws.info().keys, before);
    assert!(!ws.info().has_marks);
}

#[test]
fn doc_info_counts_drafts() {
    let mut ws = workspace();
    let info = ws.info();
    assert_eq!((info.drafts, info.redacted, info.redacted_objects), (0, 0, 0));
    let items = vec![(0, r(1., 1., 10., 10.), Fill::White), (0, r(20., 20., 10., 10.), Fill::White), (1, r(5., 5., 10., 10.), Fill::White)];
    assert_eq!(ws.apply_draft(DraftOp::Add(items)).unwrap().info.drafts, 3);
    assert_eq!(ws.info().drafts, 3);
}

#[test]
fn history_limit_100_includes_draft_steps() {
    let mut ws = workspace();
    ws.apply(vec![ws.list[0]]).unwrap();
    for _ in 0..100 {
        add(&mut ws, 0, r(1., 1., 10., 10.));
    }
    assert_eq!(ws.drafts().len(), 100);
    for _ in 0..100 {
        assert!(ws.undo().is_some());
    }
    assert!(ws.undo().is_none());
    // En eski adım (sayfa listesi) düştü; kalan 100 taslağın tamamı geri alındı.
    assert!(ws.drafts().is_empty());
}

#[test]
fn update_on_duplicate_with_different_rotation_uses_given_page() {
    let mut ws = workspace();
    let p0 = ws.list[0];
    ws.apply(vec![p0, PageRef { rotation: 90, ..p0 }]).unwrap();
    let id = add(&mut ws, 0, r(10., 20., 50., 30.)).drafts[0].id;
    let screen = r(15., 25., 40., 20.);
    let result = ws.apply_draft(DraftOp::Update(1, id, screen, Fill::Black)).unwrap();
    let (first, second) = (result.drafts[0], result.drafts[1]);
    assert!(near(second.rect, screen), "{:?}", second.rect);
    // Aynı sayfa çerçevesi: ilk kopyada (dönüş 0) 90 derece geri çevrilmiş hali.
    let h = ws.info().pages[0].height;
    assert!(near(first.rect, r(25., h - 55., 20., 40.)), "{:?}", first.rect);
    assert_eq!((first.fill, second.fill), (Fill::Black, Fill::Black));
    assert_eq!(ws.apply_draft(DraftOp::Update(5, id, screen, Fill::White)).unwrap_err(), CoreError::PageOutOfRange);
    let other = ws.apply(vec![ws.list[0], PageRef { page: 1, ..p0 }]).unwrap();
    assert_eq!(other.drafts, 1);
    assert_eq!(ws.apply_draft(DraftOp::Update(1, id, screen, Fill::White)).unwrap_err(), CoreError::DraftNotFound);
}

#[test]
fn delete_cap_enforced_before_anything_changes() {
    let mut ws = workspace();
    add(&mut ws, 0, r(1., 1., 10., 10.));
    let ids = vec![crate::DraftId(1); 10_001];
    assert_eq!(ws.apply_draft(DraftOp::Delete(ids)).unwrap_err(), CoreError::InvalidDraft);
    assert_eq!(ws.drafts().len(), 1);
    // Yinelenen kimlik tek sayılır.
    let id = ws.drafts()[0].id;
    assert!(ws.apply_draft(DraftOp::Delete(vec![id, id])).unwrap().drafts.is_empty());
}

#[test]
fn huge_rect_clips_in_screen_space_on_rotated_page() {
    let mut ws = workspace();
    let page = ws.list[0];
    let size = ws.info().pages[0];
    ws.apply(vec![PageRef { rotation: 180, ..page }]).unwrap();
    let added = add(&mut ws, 0, r(10., 20., 1e20, 30.));
    assert!(near(added.drafts[0].rect, r(10., 20., size.width - 10., 30.)), "{:?}", added.drafts[0].rect);
    // Sayfa çerçevesinde: 180 derece, x = 0'dan başlar.
    assert!(near(ws.drafts[&(page.source, page.page)][0].rect, r(0., size.height - 50., size.width - 10., 30.)));
}

#[test]
fn rejected_add_leaves_mark_state_untouched() {
    let mut ws = workspace();
    let batch = vec![(0, r(1., 1., 10., 10.), Fill::White), (1, r(0., 0., 0., 0.), Fill::White)];
    assert_eq!(ws.apply_draft(DraftOp::Add(batch)).unwrap_err(), CoreError::InvalidDraft);
    assert!(ws.mark_store.loaded.is_empty() && ws.mark_store.file.is_empty() && ws.mark_store.rotations.is_empty());
    assert_eq!(ws.next_draft, 0);
    assert!(ws.drafts().is_empty());
}

#[test]
fn stored_frame_on_rotated_sources() {
    let mut ws = Workspace::open(fixture("redact_rotated.pdf"), None).unwrap();
    assert!(ws.list.len() >= 2);
    let screen = r(30., 40., 50., 20.);
    let mut seen = Vec::new();
    for index in 0..2u32 {
        let info = ws.info().pages[index as usize];
        add(&mut ws, index, screen);
        let page = ws.list[index as usize];
        let rotation = ws.mark_store.rotations[&(page.source, page.page)];
        seen.push(rotation);
        // Ekran boyutu (info.width x info.height): 90'da (Hp, Wp), 270'te (Hp, Wp); dik sayfa Wp = info.height, Hp = info.width.
        let expected = match rotation {
            90 => r(40., info.width - 80., 20., 50.),
            270 => r(info.height - 60., 30., 20., 50.),
            other => panic!("unexpected /Rotate {other}"),
        };
        let stored = ws.drafts[&(page.source, page.page)][0].rect;
        assert!(near(stored, expected), "page {index} rot {rotation}: {stored:?} vs {expected:?}");
        assert!(near(ws.drafts().iter().find(|d| d.page == index).unwrap().rect, screen));
    }
    seen.sort();
    assert_eq!(seen, [90, 270]);
}

#[test]
fn stored_frame_with_shifted_crop_box() {
    let dir = std::env::temp_dir().join(format!("pdf-drafts-crop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("cropped.pdf");
    let doc = mupdf::pdf::PdfDocument::open(fixture("small.pdf").to_str().unwrap()).unwrap();
    doc.load_pdf_page(0).unwrap().set_crop_box(mupdf::Rect::new(50., 60., 350., 460.)).unwrap();
    doc.save(path.to_str().unwrap()).unwrap();
    let mut ws = Workspace::open(path, None).unwrap();
    let page = ws.list[0];
    // Taslak çerçevesinin başlangıcı CropBox köşesidir; boyut 300 x 400.
    let added = add(&mut ws, 0, r(10., 20., 50., 30.));
    assert!(near(ws.drafts[&(page.source, page.page)][0].rect, r(10., 20., 50., 30.)));
    assert!(near(added.drafts[0].rect, r(10., 20., 50., 30.)));
    let clipped = add(&mut ws, 0, r(280., 380., 100., 100.));
    assert!(near(clipped.drafts[1].rect, r(280., 380., 20., 20.)));
    ws.apply(vec![PageRef { rotation: 90, ..page }]).unwrap();
    // 90 derece: ekran (sx, sy) → sayfa (sy, 400 - sx).
    assert!(near(ws.drafts()[0].rect, r(400. - 30. - 20., 10., 30., 50.)), "{:?}", ws.drafts()[0].rect);
    let _ = std::fs::remove_dir_all(&dir);
}

// ======================================================================== Task 4: Sil

use crate::drafts::Applied;
use crate::produce::Hooks;
use crate::text::TextChar;
use crate::Document;
use mupdf::pdf::{PdfDocument, PdfObject};
use std::sync::Arc;

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Fixture'ın değiştirilmiş geçici kopyası.
fn modified(tag: &str, fixture_name: &str, edit: impl FnOnce(&mut PdfDocument)) -> Temp {
    let path = std::env::temp_dir().join(format!("pdf-erase-{tag}-{}.pdf", std::process::id()));
    let mut doc = PdfDocument::open(fixture(fixture_name).to_str().unwrap()).unwrap();
    edit(&mut doc);
    doc.save(path.to_str().unwrap()).unwrap();
    Temp(path)
}

fn pdf_of(ws: &Workspace, source: u32) -> PdfDocument {
    PdfDocument::try_from(ws.sources[source as usize].doc.inner.clone()).unwrap()
}

fn hits(ws: &mut Workspace, needle: &str) -> Vec<(u32, RectPt)> {
    let count = ws.info().page_count;
    ws.search(needle, 0, count, 1000).unwrap().into_iter().flat_map(|h| h.rects.into_iter().map(move |r| (h.page, r))).collect()
}

fn mark(ws: &mut Workspace, needle: &str, fill: Fill) -> usize {
    let items: Vec<_> = hits(ws, needle).into_iter().map(|(page, rect)| (page, rect, fill)).collect();
    let n = items.len();
    ws.apply_draft(DraftOp::Add(items)).unwrap();
    n
}

fn found(ws: &mut Workspace, needle: &str) -> bool {
    !hits(ws, needle).is_empty()
}

fn page_string(ws: &Workspace, index: u32) -> String {
    ws.page_text(index).unwrap().iter().map(|l| l.chars.iter().map(|c| c.c).collect::<String>()).collect::<Vec<_>>().join("\n")
}

/// Bütün nesneler ve çözülmüş akışlar arasında düz metin arar.
pub(super) fn contains_anywhere(pdf: &PdfDocument, needle: &str) -> bool {
    (1..pdf.xref_len().unwrap() as i32).any(|x| {
        let Ok(Some(obj)) = pdf.xref_object(x) else { return false };
        if obj.to_string().contains(needle) {
            return true;
        }
        let Ok(ind) = pdf.new_indirect(x, 0) else { return false };
        ind.is_stream().unwrap_or(false) && ind.read_stream().is_ok_and(|b| String::from_utf8_lossy(&b).contains(needle))
    })
}

type Shot = (usize, usize, usize, Vec<u8>);

fn render(ws: &Workspace, index: u32) -> Shot {
    let page = ws.page_ref(index).unwrap();
    let (list, ctm, _) = ws.display_list(page, 1.0, false).unwrap();
    let pix = list.to_pixmap(&ctm, &mupdf::Colorspace::device_rgb(), false).unwrap();
    (pix.width() as usize, pix.height() as usize, pix.n() as usize, pix.samples().to_vec())
}

/// Dikdörtgenin (1 px içeri çekilmiş) içindeki en küçük ve en büyük kanal değeri.
fn inner_range(shot: &Shot, rect: RectPt) -> (u8, u8) {
    let (w, _, n, px) = shot;
    let (mut lo, mut hi) = (255u8, 0u8);
    for y in rect.y.ceil() as usize + 1..(rect.y + rect.h).floor() as usize - 1 {
        for x in rect.x.ceil() as usize + 1..(rect.x + rect.w).floor() as usize - 1 {
            for c in 0..3 {
                let v = px[(y * w + x) * n + c];
                (lo, hi) = (lo.min(v), hi.max(v));
            }
        }
    }
    (lo, hi)
}

/// Dikdörtgenlerin (2 px genişletilmiş) dışında iki görüntü aynı mı.
fn same_outside(a: &Shot, b: &Shot, rects: &[RectPt]) -> bool {
    assert_eq!((a.0, a.1), (b.0, b.1));
    (0..a.1).all(|y| {
        (0..a.0).all(|x| {
            let near = rects.iter().any(|r| (x as f32) >= r.x - 2. && (x as f32) <= r.x + r.w + 2. && (y as f32) >= r.y - 2. && (y as f32) <= r.y + r.h + 2.);
            near || (0..3).all(|c| a.3[(y * a.0 + x) * a.2 + c] == b.3[(y * b.0 + x) * b.2 + c])
        })
    })
}

pub(super) fn flat(lines: &[crate::text::TextLine]) -> Vec<TextChar> {
    lines.iter().flat_map(|l| l.chars.clone()).collect()
}

fn dev(a: &crate::QuadPt, b: &crate::QuadPt) -> f32 {
    [(a.ul.x, b.ul.x), (a.ul.y, b.ul.y), (a.ur.x, b.ur.x), (a.ur.y, b.ur.y), (a.ll.x, b.ll.x), (a.ll.y, b.ll.y), (a.lr.x, b.lr.x), (a.lr.y, b.lr.y)]
        .iter()
        .map(|(p, q)| (p - q).abs())
        .fold(0., f32::max)
}

/// Silinmeyen her harf (ekran uzayında) ±0,01 pt aynı yerde mi; döndürülen: karşılaştırılan harf sayısı.
pub(super) fn assert_kept(before: &[TextChar], after: &[TextChar], areas: &[RectPt]) -> usize {
    let inside = |q: &crate::QuadPt| {
        let (cx, cy) = ((q.ul.x + q.ur.x + q.ll.x + q.lr.x) / 4., (q.ul.y + q.ur.y + q.ll.y + q.lr.y) / 4.);
        areas.iter().any(|r| cx >= r.x - 0.3 && cx <= r.x + r.w + 0.3 && cy >= r.y - 0.3 && cy <= r.y + r.h + 0.3)
    };
    let mut compared = 0;
    for c in before.iter().filter(|c| !c.c.is_whitespace() && !inside(&c.quad)) {
        assert!(after.iter().any(|a| a.c == c.c && dev(&a.quad, &c.quad) <= 0.01), "letter {:?} moved or lost", c.c);
        compared += 1;
    }
    compared
}

#[test]
fn erase_is_one_history_step() {
    let mut ws = Workspace::open(fixture("redact_personal.pdf"), None).unwrap();
    assert!(!ws.info().can_undo);
    let n = mark(&mut ws, "28491057310", Fill::White);
    assert!(n >= 1);
    let result = ws.erase().unwrap();
    assert!(!result.dropped_history);
    assert!(result.drafts.is_empty());
    assert_eq!(result.info.drafts, 0);
    assert_eq!(result.info.redacted, n as u32);
    // Adımlar: taslak ekleme + Sil; ikisi de geri alınır, başka adım yok.
    assert!(ws.undo().is_some());
    assert_eq!(ws.drafts().len(), n);
    assert!(ws.undo().is_some());
    assert!(ws.drafts().is_empty());
    assert!(!ws.info().can_undo);
}

#[test]
fn erase_without_drafts_is_noop() {
    let mut ws = workspace();
    let result = ws.erase().unwrap();
    assert!(!result.info.can_undo);
    assert_eq!((ws.sources.len(), result.info.redacted), (1, 0));
}

#[test]
fn undo_erase_restores_original_pages_and_drafts() {
    let mut ws = Workspace::open(fixture("redact_personal.pdf"), None).unwrap();
    let before = ws.info().keys;
    let n = mark(&mut ws, "Mehmet Demir", Fill::White);
    ws.erase().unwrap();
    assert_eq!(ws.list[0].source, 1);
    assert!(!hits(&mut ws, "Mehmet Demir").iter().any(|(p, _)| *p == 0));
    let info = ws.undo().unwrap();
    assert_eq!((ws.list[0].source, info.redacted, info.drafts), (0, 0, n as u32));
    assert_eq!(ws.drafts().len(), n);
    assert_eq!(ws.info().keys, before);
    assert!(hits(&mut ws, "Mehmet Demir").iter().any(|(p, _)| *p == 0));
}

#[test]
fn redo_erase_reuses_same_copy() {
    let mut ws = Workspace::open(fixture("redact_personal.pdf"), None).unwrap();
    mark(&mut ws, "Mehmet Demir", Fill::Black);
    ws.erase().unwrap();
    let (copy, sources, keys) = (ws.list[0].source, ws.sources.len(), ws.info().keys);
    ws.undo().unwrap();
    let info = ws.redo().unwrap();
    assert_eq!((ws.list[0].source, ws.sources.len(), ws.info().keys), (copy, sources, keys));
    assert!(info.redacted > 0 && info.drafts == 0);
}

#[test]
fn erased_text_not_found_in_copy() {
    let mut ws = Workspace::open(fixture("redact_personal.pdf"), None).unwrap();
    assert!(found(&mut ws, "28491057310"));
    let items: Vec<_> = ["Mehmet Demir", "28491057310", "284 910 573 10"].iter().flat_map(|n| hits(&mut ws, n)).filter(|h| h.0 == 0).map(|(p, r)| (p, r, Fill::White)).collect();
    ws.apply_draft(DraftOp::Add(items)).unwrap();
    ws.erase().unwrap();
    let text = page_string(&ws, 0);
    assert!(!text.contains("28491057310") && !text.contains("284 910 573 10"), "{text}");
    assert!(!hits(&mut ws, "Mehmet Demir").iter().any(|(p, _)| *p == 0));
    assert!(!hits(&mut ws, "28491057310").iter().any(|(p, _)| *p == 0));
    // Silinmeyen satırlar yerinde.
    assert!(text.contains("28491057311") && text.contains("Telefon"));
    // İşaretlenmeyen 2. sayfadaki aynı ad durur; Sil kaydında `left` olarak tutulur.
    assert!(hits(&mut ws, "Mehmet Demir").iter().any(|(p, _)| *p == 1));
    let record = ws.applied.iter().find(|a| a.page.1 == 0).unwrap();
    assert!(record.left.iter().any(|(t, n)| t.contains("Mehmet") && *n >= 1), "{:?}", record.left);
    assert!(record.removed.iter().any(|t| t.contains("28491057310")));
    assert!(!record.kept.is_empty());
}

fn kept_case(name: &str, needles: &[&str], view_rotation: Option<u16>) {
    let mut ws = Workspace::open(fixture(name), None).unwrap();
    if let Some(rotation) = view_rotation {
        ws.apply(ws.list.iter().map(|r| PageRef { rotation, ..*r }).collect()).unwrap();
    }
    let pages = ws.info().page_count;
    let before: Vec<_> = (0..pages).map(|i| flat(&ws.page_text(i).unwrap())).collect();
    let mut areas: Vec<Vec<RectPt>> = vec![Vec::new(); pages as usize];
    for needle in needles {
        for (page, rect) in hits(&mut ws, needle) {
            areas[page as usize].push(rect);
        }
        mark(&mut ws, needle, Fill::White);
    }
    let rotations: Vec<u16> = ws.list.iter().map(|r| r.rotation).collect();
    ws.erase().unwrap();
    // Sayfa döndürmesi korunur.
    assert_eq!(ws.list.iter().map(|r| r.rotation).collect::<Vec<_>>(), rotations);
    let mut compared = 0;
    for i in 0..pages {
        let after = flat(&ws.page_text(i).unwrap());
        compared += assert_kept(&before[i as usize], &after, &areas[i as usize]);
        assert!(after.len() < before[i as usize].len() || areas[i as usize].is_empty());
    }
    assert!(compared > 20, "{name}: only {compared} letters compared");
}

#[test]
fn kept_glyphs_unchanged_after_erase() {
    // Sıradan, çok satırlı ("ben Mehmet" / "Demir,"), 90 ve 270 kaynak /Rotate, ek görünüm dönüşleri.
    kept_case("redact_personal.pdf", &["Mehmet Demir", "28491057310", "284 910 573 10"], None);
    kept_case("redact_personal.pdf", &["Mehmet", "Demir"], Some(90));
    kept_case("redact_rotated.pdf", &["Mehmet Demir", "28491057310"], None);
    kept_case("redact_rotated.pdf", &["Mehmet Demir", "28491057310"], Some(90));
    kept_case("redact_rotated.pdf", &["TC:"], Some(270));
    kept_case("redact_100.pdf", &["Mehmet Demir"], Some(180));
}

#[test]
fn erase_on_shifted_crop_box_with_rotation() {
    for rotation in [0, 90, 270] {
        let tmp = modified(&format!("crop{rotation}"), "redact_personal.pdf", |doc| {
            let mut page = doc.load_pdf_page(0).unwrap();
            page.set_crop_box(mupdf::Rect::new(50., 100., 500., 800.)).unwrap();
            page.set_rotation(rotation).unwrap();
        });
        let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
        let before = flat(&ws.page_text(0).unwrap());
        let areas: Vec<RectPt> = hits(&mut ws, "28491057310").into_iter().filter(|h| h.0 == 0).map(|h| h.1).collect();
        assert!(!areas.is_empty(), "{rotation}");
        ws.apply_draft(DraftOp::Add(areas.iter().map(|r| (0, *r, Fill::Black)).collect())).unwrap();
        ws.erase().unwrap();
        assert!(!page_string(&ws, 0).contains("28491057310"), "{rotation}");
        assert!(assert_kept(&before, &flat(&ws.page_text(0).unwrap()), &areas) > 0);
        // Kaplama doğru yerde: alan siyah.
        let shot = render(&ws, 0);
        assert!(inner_range(&shot, areas[0]).1 <= 8, "{rotation}: cover not over the area");
    }
}

#[test]
fn white_and_black_fill_render() {
    for (fill, ok) in [(Fill::White, (250u8, 255u8)), (Fill::Black, (0, 5))] {
        let mut ws = Workspace::open(fixture("redact_personal.pdf"), None).unwrap();
        let before = render(&ws, 0);
        let areas: Vec<RectPt> = hits(&mut ws, "28491057310").into_iter().filter(|h| h.0 == 0).map(|h| h.1).collect();
        mark(&mut ws, "28491057310", fill);
        ws.erase().unwrap();
        let after = render(&ws, 0);
        for area in &areas {
            let (lo, hi) = inner_range(&after, *area);
            assert!(lo >= ok.0 && hi <= ok.1, "{fill:?}: {lo}..{hi}");
        }
        assert!(same_outside(&before, &after, &areas));
    }
}

#[test]
fn white_and_black_on_same_page() {
    let mut ws = Workspace::open(fixture("redact_personal.pdf"), None).unwrap();
    let before = render(&ws, 0);
    let names: Vec<RectPt> = hits(&mut ws, "Ad Soyad: Mehmet Demir").into_iter().filter(|h| h.0 == 0).map(|h| h.1).collect();
    let numbers: Vec<RectPt> = hits(&mut ws, "28491057310").into_iter().filter(|h| h.0 == 0).map(|h| h.1).collect();
    let items = names.iter().map(|r| (0, *r, Fill::White)).chain(numbers.iter().map(|r| (0, *r, Fill::Black))).collect();
    ws.apply_draft(DraftOp::Add(items)).unwrap();
    ws.erase().unwrap();
    let after = render(&ws, 0);
    for r in &names {
        let (lo, _) = inner_range(&after, *r);
        assert!(lo >= 250, "white area is {lo}");
    }
    for r in &numbers {
        let (_, hi) = inner_range(&after, *r);
        assert!(hi <= 5, "black area is {hi}");
    }
    let all: Vec<_> = names.iter().chain(&numbers).copied().collect();
    assert!(same_outside(&before, &after, &all));
    let text = page_string(&ws, 0);
    assert!(!text.contains("28491057310") && !text.contains("Ad Soyad: Mehmet"));
}

/// Görsel akışının çözülmüş örnekleri.
fn image_samples(pdf: &PdfDocument, page: i32) -> (u32, u32, String, Vec<u8>) {
    let page = pdf.load_pdf_page(page).unwrap();
    let info = page.images().unwrap().remove(0);
    let samples = pdf.new_indirect(info.xref, 0).unwrap().read_stream().unwrap();
    (info.width, info.height, info.filter.unwrap_or_default(), samples)
}

#[test]
fn image_pixels_only_inside_area() {
    let mut ws = Workspace::open(fixture("redact_image_text.pdf"), None).unwrap();
    let (w, h, _, before) = image_samples(&pdf_of(&ws, 0), 0);
    assert_eq!(before.len(), (w * h * 3) as usize);
    // Görsel (72, 100)-(292, 140); sol yarısı (110 pt) alanda.
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 100., 110., 40.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    let (w2, h2, filter, after) = image_samples(&pdf_of(&ws, 1), 0);
    assert_eq!((w2, h2, after.len()), (w, h, before.len()));
    assert!(filter.contains("Flate"), "{filter}");
    let (mut inside_changed, mut inside_white) = (0, 0);
    for y in 0..h as usize {
        for x in 0..w as usize {
            let (a, b) = (&after[(y * w as usize + x) * 3..][..3], &before[(y * w as usize + x) * 3..][..3]);
            if x < w as usize / 2 {
                inside_white += (a == [255, 255, 255]) as u32;
                inside_changed += (a != b) as u32;
            } else {
                assert_eq!(a, b, "pixel outside the area changed at {x},{y}");
            }
        }
    }
    assert_eq!(inside_white, (w / 2) * h);
    assert!(inside_changed > 100);
}

#[test]
fn jpeg_image_pixels_only_inside_area() {
    let jpeg = std::fs::read(fixture("quadrants.jpg")).unwrap();
    let path = std::env::temp_dir().join(format!("pdf-erase-jpeg-{}.pdf", std::process::id()));
    let tmp = Temp(path.clone());
    {
        let mut doc = PdfDocument::new();
        let mut page = doc.new_page((200., 150.)).unwrap();
        let source = mupdf::pdf::PageImageSource::Bytes { data: &jpeg, format_hint: Some("jpeg") };
        page.insert_image(&mut doc, mupdf::Rect::new(20., 20., 180., 130.), source, Default::default()).unwrap();
        doc.save(path.to_str().unwrap()).unwrap();
    }
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    let (w, h, filter, _) = image_samples(&pdf_of(&ws, 0), 0);
    assert!(filter.contains("DCT"), "{filter}");
    let before = render(&ws, 0);
    // Görsel x: 20..180 pt; alan sol yarı (10..100 pt).
    let area = r(10., 10., 90., 130.);
    ws.apply_draft(DraftOp::Add(vec![(0, area, Fill::White)])).unwrap();
    ws.erase().unwrap();
    let (w2, h2, filter, after) = image_samples(&pdf_of(&ws, 1), 0);
    assert_eq!((w2, h2), (w, h));
    assert!(filter.contains("Flate"), "{filter}");
    assert_eq!(after.len(), (w * h * 3) as usize);
    let boundary = w as usize / 2;
    for y in 0..h as usize {
        for x in 0..w as usize {
            if x + 1 < boundary {
                assert_eq!(&after[(y * w as usize + x) * 3..][..3], [255, 255, 255], "inside pixel {x},{y}");
            }
        }
    }
    // Çizim: alan dışı aynı (yalnız beyaz kaplama alanın içinde), alan içi beyaz.
    let shot = render(&ws, 0);
    assert!(same_outside(&before, &shot, &[area]));
    assert!(inner_range(&shot, area).0 >= 250);
}

#[test]
fn invisible_ocr_text_removed() {
    let mut ws = Workspace::open(fixture("redact_scan_ocr.pdf"), None).unwrap();
    assert!(found(&mut ws, "28491057310"));
    mark(&mut ws, "28491057310", Fill::White);
    ws.erase().unwrap();
    assert!(!found(&mut ws, "28491057310"));
    assert!(!page_string(&ws, 0).contains("28491057310"));
    // Alan dışındaki görünmez metin yerinde.
    assert!(found(&mut ws, "28491057311") && found(&mut ws, "Gizli Ad"));
    assert!(ws.applied[0].removed.iter().any(|t| t.contains("28491057310")));
}

const NOTE_AREA: RectPt = RectPt { x: 70., y: 86., w: 250., h: 22. };

fn annot_types(pdf: &PdfDocument) -> Vec<(mupdf::pdf::PdfAnnotationType, Option<String>)> {
    let page = pdf.load_pdf_page(0).unwrap();
    page.annotations().map(|a| (a.r#type().unwrap(), a.contents().unwrap().map(str::to_owned))).collect()
}

fn field_names(pdf: &PdfDocument) -> Vec<String> {
    fn walk(node: &PdfObject, out: &mut Vec<String>) {
        if let Some(t) = node.get_dict("T").unwrap() {
            out.push(t.as_string().unwrap());
        }
        if let Some(kids) = node.get_dict("Kids").unwrap() {
            for i in 0..kids.len().unwrap() as i32 {
                walk(&kids.get_array(i).unwrap().unwrap().resolve().unwrap().unwrap(), out);
            }
        }
    }
    let mut out = Vec::new();
    let form = pdf.catalog().unwrap().get_dict("AcroForm").unwrap().unwrap();
    let fields = form.get_dict("Fields").unwrap().unwrap();
    for i in 0..fields.len().unwrap() as i32 {
        walk(&fields.get_array(i).unwrap().unwrap().resolve().unwrap().unwrap(), &mut out);
    }
    out
}

fn annot_ws() -> Workspace {
    let mut ws = Workspace::open(fixture("redact_annot_field.pdf"), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, NOTE_AREA, Fill::White)])).unwrap();
    ws
}

#[test]
fn touching_annot_and_widget_removed() {
    use mupdf::pdf::PdfAnnotationType as T;
    let mut ws = annot_ws();
    let before = annot_types(&pdf_of(&ws, 0));
    assert_eq!(before.iter().filter(|(t, _)| *t == T::FreeText).count(), 2);
    assert_eq!(pdf_of(&ws, 0).load_pdf_page(0).unwrap().widgets().count(), 3);
    ws.erase().unwrap();
    let copy = pdf_of(&ws, 1);
    let after = annot_types(&copy);
    // Dokunan FreeText ve Text (ve açılır notu) gitti; ilgisiz FreeText kaldı.
    assert_eq!(after.iter().map(|(t, _)| *t).collect::<Vec<_>>(), [T::FreeText]);
    assert_eq!(after[0].1.as_deref(), Some("Bagimsiz not"));
    assert_eq!(copy.load_pdf_page(0).unwrap().widgets().count(), 1);
    assert!(!contains_anywhere(&copy, "Not: Mehmet Demir"));
    assert!(!contains_anywhere(&copy, "/Popup"));
    assert!(contains_anywhere(&copy, "Bagimsiz not"));
    assert_eq!(ws.info().redacted_objects, 4);
}

#[test]
fn untouched_annot_kept() {
    let mut ws = Workspace::open(fixture("redact_annot_field.pdf"), None).unwrap();
    // Hiçbir açıklamaya ve kutuya değmeyen alan.
    ws.apply_draft(DraftOp::Add(vec![(0, r(300., 600., 100., 40.), Fill::White)])).unwrap();
    let before = annot_types(&pdf_of(&ws, 0));
    ws.erase().unwrap();
    assert_eq!(annot_types(&pdf_of(&ws, 1)), before);
    assert_eq!(pdf_of(&ws, 1).load_pdf_page(0).unwrap().widgets().count(), 3);
    assert_eq!(ws.info().redacted_objects, 0);
}

#[test]
fn field_value_gone_from_field_tree() {
    let mut ws = annot_ws();
    assert!(field_names(&pdf_of(&ws, 0)).contains(&"adsoyad".to_string()));
    ws.erase().unwrap();
    let copy = pdf_of(&ws, 1);
    let names = field_names(&copy);
    assert!(!names.contains(&"adsoyad".to_string()), "{names:?}");
    assert!(names.contains(&"telefon".to_string()));
    assert!(!contains_anywhere(&copy, "Mehmet Demir"));
    assert!(!contains_anywhere(&copy, "0532 418 72 90"), "phone value must leave the field tree too");
}

#[test]
fn two_widget_field_keeps_outer_widget_without_value() {
    let mut ws = annot_ws();
    ws.erase().unwrap();
    let copy = pdf_of(&ws, 1);
    let page = copy.load_pdf_page(0).unwrap();
    let widgets: Vec<_> = page.widgets().collect();
    // Alanın alana değen kutusu gitti, dışarıdaki kutu kaldı ve değeri yok.
    assert_eq!(widgets.len(), 1);
    assert_eq!(widgets[0].name().unwrap().as_deref(), Some("telefon"));
    assert!(widgets[0].value().unwrap().unwrap_or_default().is_empty());
    assert!(widgets[0].annotation().rect().unwrap().y0 > 290.);
}

fn forms_ws() -> Workspace {
    Workspace::open(fixture("forms.pdf"), None).unwrap()
}

fn field(ws: &mut Workspace, page: u32, name: &str) -> crate::FieldView {
    ws.fields(page).unwrap().fields.into_iter().find(|f| f.name == name).unwrap()
}

#[test]
fn two_widget_field_pending_value_dropped() {
    let mut ws = forms_ws();
    let (name, other) = (field(&mut ws, 0, "adsoyad"), field(&mut ws, 0, "aciklama"));
    ws.set_field(0, name.obj, FieldValue::Text("Ayse Yilmaz".into())).unwrap();
    ws.set_field(0, other.obj, FieldValue::Text("kalan not".into())).unwrap();
    assert_eq!(field(&mut ws, 1, "adsoyad").value, FieldValue::Text("Ayse Yilmaz".into()));
    // Alan 0. sayfadaki kutusundan etkilenir; 1. sayfadaki kutusu kalsa bile bekleyen değeri düşer.
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 80., 228., 20.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert_eq!(field(&mut ws, 1, "adsoyad").value, FieldValue::Text(String::new()));
    assert_eq!(field(&mut ws, 0, "aciklama").value, FieldValue::Text("kalan not".into()));
    assert!(ws.field_snapshot.keys().all(|k| k.1 != "adsoyad"));
    assert_eq!(ws.field_snapshot.len(), 1);
    assert!(ws.fields(0).unwrap().fields.iter().all(|f| f.name != "adsoyad"));
}

#[test]
fn unrelated_fields_keep_value_dv_and_appearance() {
    let tmp = modified("dv", "forms.pdf", |doc| {
        let mut field = doc.xref_object(42).unwrap().unwrap();
        field.dict_put("DV", doc.new_string("BSV-DV-1").unwrap()).unwrap();
        let mut name = doc.xref_object(9).unwrap().unwrap();
        name.dict_put("DV", doc.new_string("ADSOYAD-DV").unwrap()).unwrap();
        name.dict_put("V", doc.new_string("ADSOYAD-DEGER").unwrap()).unwrap();
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    let snapshot = |ws: &Workspace, source: u32| {
        let pdf = pdf_of(ws, source);
        let field = pdf.xref_object(42).unwrap().unwrap();
        let ap = pdf.new_indirect(41, 0).unwrap().read_stream().unwrap();
        (field.get_dict("V").unwrap().unwrap().as_string().unwrap(), field.get_dict("DV").unwrap().unwrap().as_string().unwrap(), ap)
    };
    let before = snapshot(&ws, 0);
    assert_eq!(before.0, "BSV-2026-0418");
    assert!(!before.2.is_empty());
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 80., 228., 20.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert_eq!(snapshot(&ws, 1), before);
    let copy = pdf_of(&ws, 1);
    assert!(!contains_anywhere(&copy, "ADSOYAD-DEGER") && !contains_anywhere(&copy, "ADSOYAD-DV"));
}

#[test]
fn freetext_contents_ap_rc_removed() {
    let tmp = modified("freetext", "redact_annot_field.pdf", |doc| {
        let mut annot = doc.xref_object(7).unwrap().unwrap();
        annot.dict_put("Contents", doc.new_string("FTCONTENT-GIZLI").unwrap()).unwrap();
        annot.dict_put("RC", doc.new_string("<body>FTRC-GIZLI</body>").unwrap()).unwrap();
        doc.new_indirect(8, 0).unwrap().write_stream_string("% FTAP-GIZLI\n").unwrap();
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    let before = pdf_of(&ws, 0);
    for marker in ["FTCONTENT-GIZLI", "FTRC-GIZLI", "FTAP-GIZLI"] {
        assert!(contains_anywhere(&before, marker), "{marker} missing before");
    }
    ws.apply_draft(DraftOp::Add(vec![(0, NOTE_AREA, Fill::Black)])).unwrap();
    ws.erase().unwrap();
    let copy = pdf_of(&ws, 1);
    for marker in ["FTCONTENT-GIZLI", "FTRC-GIZLI", "FTAP-GIZLI"] {
        assert!(!contains_anywhere(&copy, marker), "{marker} left behind");
    }
    assert!(ws.applied[0].removed.iter().any(|t| t == "FTCONTENT-GIZLI"));
}

#[test]
fn shared_xobject_other_page_kept() {
    let mut ws = Workspace::open(fixture("redact_xobject.pdf"), None).unwrap();
    let xobjects = |pdf: &PdfDocument, page: i32| -> Vec<(i32, Vec<u8>)> {
        let page = pdf.find_page(page).unwrap();
        let mut out = Vec::new();
        let resources = page.get_dict_inheritable("Resources").unwrap().unwrap();
        let dict = resources.get_dict("XObject").unwrap().unwrap();
        for i in 0..dict.dict_len().unwrap() as i32 {
            let x = dict.get_dict_val(i).unwrap().unwrap().as_indirect().unwrap();
            out.push((x, pdf.new_indirect(x, 0).unwrap().read_stream().unwrap_or_default()));
        }
        out
    };
    let page1_before = xobjects(&pdf_of(&ws, 0), 1);
    assert!(!page1_before.is_empty());
    let items: Vec<_> = hits(&mut ws, "Ortak Metin").into_iter().filter(|h| h.0 == 0).map(|(p, r)| (p, r, Fill::White)).collect();
    assert!(!items.is_empty());
    ws.apply_draft(DraftOp::Add(items)).unwrap();
    ws.erase().unwrap();
    assert!(!hits(&mut ws, "Ortak Metin").iter().any(|h| h.0 == 0));
    assert!(hits(&mut ws, "Ortak Metin").iter().any(|h| h.0 == 1), "other page lost its shared text");
    assert!(page_string(&ws, 1).contains("Ortak"));
    assert_eq!(xobjects(&pdf_of(&ws, 1), 1), page1_before);
}

#[test]
fn erase_failure_changes_nothing() {
    let mut ws = Workspace::open(fixture("redact_personal.pdf"), None).unwrap();
    ws.apply_mark(0, MarkOp::Add(note())).unwrap();
    mark(&mut ws, "Mehmet Demir", Fill::White);
    assert!(hits(&mut ws, "Mehmet Demir").iter().any(|h| h.0 == 1));
    let list = ws.list.clone();
    let (drafts, marks, fields) = (ws.drafts(), Arc::clone(&ws.mark_snapshot), Arc::clone(&ws.field_snapshot));
    let (draft_map, applied) = (Arc::clone(&ws.drafts), Arc::clone(&ws.applied));
    let steps = ws.history.steps().count();
    let hooks = Hooks { fail_redact_page: Some(1), ..Default::default() };
    assert_eq!(ws.erase_with(&hooks).unwrap_err(), CoreError::RedactFailed(1));
    assert_eq!((ws.list.clone(), ws.sources.len(), ws.history.steps().count()), (list, 1, steps));
    assert_eq!(ws.drafts(), drafts);
    assert!(Arc::ptr_eq(&ws.mark_snapshot, &marks) && Arc::ptr_eq(&ws.field_snapshot, &fields));
    assert!(Arc::ptr_eq(&ws.drafts, &draft_map) && Arc::ptr_eq(&ws.applied, &applied));
    assert_eq!((ws.info().redacted, ws.info().drafts), (0, drafts.len() as u32));
    // Sonra gerçek Sil yine çalışır.
    ws.erase().unwrap();
    assert!(!hits(&mut ws, "Mehmet Demir").iter().any(|h| h.0 == 0));
}

#[test]
fn pending_marks_and_fields_follow_copy() {
    let mut ws = forms_ws();
    let other = field(&mut ws, 0, "aciklama");
    ws.set_field(0, other.obj, FieldValue::Text("kalan not".into())).unwrap();
    let keep = Mark::Note { at: PointPt { x: 400., y: 500. }, text: "kalir".into(), created: "D:20261118".into() };
    let touching = Mark::Note { at: PointPt { x: 80., y: 85. }, text: "duser".into(), created: "D:20261118".into() };
    ws.apply_mark(0, MarkOp::Add(keep)).unwrap();
    ws.apply_mark(0, MarkOp::Add(touching)).unwrap();
    assert_eq!(ws.marks(0).unwrap().marks.len(), 2);
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 80., 228., 20.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    let marks = ws.marks(0).unwrap().marks;
    assert_eq!(marks.len(), 1);
    assert!(matches!(&marks[0].mark, Mark::Note { text, .. } if text == "kalir"));
    assert!(ws.info().has_marks);
    assert_eq!(field(&mut ws, 0, "aciklama").value, FieldValue::Text("kalan not".into()));
    assert!(ws.field_snapshot.keys().all(|k| k.0 == ws.list[0].source));
}

#[test]
fn erase_on_added_foreign_page_keeps_lineage_false() {
    let mut ws = Workspace::open(fixture("redact_personal.pdf"), None).unwrap();
    let foreign = ws.add_source(fixture("report.pdf"), None).unwrap().source;
    ws.apply(vec![ws.list[0], PageRef { source: foreign, page: 0, rotation: 0 }]).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(1, r(50., 50., 100., 30.), Fill::White), (0, r(70., 70., 100., 30.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    let (own, other) = (ws.list[0].source as usize, ws.list[1].source as usize);
    assert!(own != 0 && other != foreign as usize && own != other);
    assert!(ws.sources[own].lineage, "own document copy keeps the lineage");
    assert!(!ws.sources[other].lineage, "foreign copy must not become part of the document");
    assert_eq!(ws.info().redacted, 2);
}

#[test]
fn encrypted_without_modify_can_erase() {
    let mut ws = Workspace::open(fixture("redact_encrypted.pdf"), Some("test123".into())).unwrap();
    assert!(!crate::props::properties(&ws).unwrap().can_modify);
    mark(&mut ws, "28491057310", Fill::White);
    ws.erase().unwrap();
    assert!(!page_string(&ws, 0).contains("28491057310"));
    // Kopya şifreli kalır ve parolayla açılır; izinler korunur.
    let copy = &ws.sources[ws.list[0].source as usize];
    let bytes = copy.bytes.clone().unwrap();
    assert_eq!(Document::open_bytes(&bytes, None).err(), Some(CoreError::NeedsPassword));
    assert_eq!(Document::open_bytes(&bytes, Some("yanlis")).err(), Some(CoreError::WrongPassword));
    assert!(Document::open_bytes(&bytes, Some("test123")).is_ok());
    assert!(copy.password.is_some());
    assert!(!crate::props::properties(&ws).unwrap().can_modify);
}

#[test]
fn deleted_page_drafts_left_untouched() {
    let mut ws = Workspace::open(fixture("redact_personal.pdf"), None).unwrap();
    let p1_before = hits(&mut ws, "Mehmet Demir").iter().filter(|h| h.0 == 1).count();
    let total = mark(&mut ws, "Mehmet Demir", Fill::White);
    let on_first = total - p1_before;
    ws.apply(vec![ws.list[0]]).unwrap();
    assert_eq!(ws.info().drafts as usize, on_first);
    let info = ws.erase().unwrap().info;
    assert_eq!(info.redacted as usize, on_first);
    // Listede olmayan 2. sayfanın taslakları kopyaya dokunulmadan kaldı.
    assert_eq!(ws.drafts.get(&(0, 1)).map(|d| d.len()), Some(p1_before));
    ws.undo().unwrap();
    ws.undo().unwrap();
    assert_eq!(ws.drafts().len(), total);
}

#[test]
fn erase_counts_places_and_objects() {
    let mut ws = Workspace::open(fixture("redact_annot_field.pdf"), None).unwrap();
    let items = vec![(0, NOTE_AREA, Fill::White), (0, r(300., 700., 50., 20.), Fill::Black)];
    ws.apply_draft(DraftOp::Add(items)).unwrap();
    let info = ws.erase().unwrap().info;
    // İki yer; FreeText + Text + iki form kutusu = 4 nesne.
    assert_eq!((info.redacted, info.redacted_objects, info.drafts), (2, 4, 0));
    assert_eq!(ws.applied.len(), 1);
    assert_eq!(ws.applied[0].rects.len(), 2);
    // İkinci Sil aynı sayfayı bir kez daha siler: kayıtlar birleşir ve sayılar toplanır.
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 395., 228., 30.), Fill::White)])).unwrap();
    let info = ws.erase().unwrap().info;
    assert_eq!((info.redacted, info.redacted_objects), (3, 5));
    assert_eq!(ws.applied.len(), 1);
    // Alanlar ikinci silmede birikir; geri alma son silmenin alanını geri verir, yinelemek yeniden getirir.
    assert_eq!(ws.applied[0].rects.len(), 3);
    assert_eq!(ws.applied[0].page.0, ws.list[0].source);
    ws.undo().unwrap();
    assert_eq!(ws.info().redacted, 2);
    assert_eq!(ws.applied[0].rects.len(), 2);
    ws.redo().unwrap();
    assert_eq!(ws.applied[0].rects.len(), 3);
}

#[test]
fn erase_drops_stale_temp_pages() {
    let mut ws = forms_ws();
    let tckn = field(&mut ws, 0, "tckn");
    ws.set_field(0, tckn.obj, FieldValue::Text("12345678901".into())).unwrap();
    let (list, _, _) = ws.display_list(ws.list[0], 1.0, true).unwrap();
    drop(list);
    assert!(ws.field_store.temp.borrow().keys().any(|k| k.0 == 0), "temp page was not built");
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 80., 228., 20.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert!(ws.field_store.temp.borrow().keys().all(|k| k.0 != 0), "stale temp page of the old source left behind");
    // Kopyada alan değeri hâlâ çiziliyor.
    assert!(ws.display_list(ws.list[0], 1.0, true).is_ok());
    assert_eq!(field(&mut ws, 0, "tckn").value, FieldValue::Text("12345678901".into()));
}

#[test]
fn stored_frame_on_rotated_sources_with_view_rotation() {
    let mut ws = Workspace::open(fixture("redact_rotated.pdf"), None).unwrap();
    // Ek 90 derece görünüm dönüşü: sayfa 0 (/Rotate 90) toplam 180, sayfa 1 (/Rotate 270) toplam 0.
    ws.apply(ws.list.iter().map(|p| PageRef { rotation: 90, ..*p }).collect()).unwrap();
    let screen = r(30., 40., 50., 20.);
    add(&mut ws, 0, screen);
    add(&mut ws, 1, screen);
    let (p0, p1) = (ws.list[0], ws.list[1]);
    // Çerçeve 595 x 842 (döndürülmemiş kaynak sayfa).
    assert!(near(ws.drafts[&(p0.source, p0.page)][0].rect, r(595. - 80., 842. - 60., 50., 20.)), "{:?}", ws.drafts[&(p0.source, p0.page)][0].rect);
    assert!(near(ws.drafts[&(p1.source, p1.page)][0].rect, screen), "{:?}", ws.drafts[&(p1.source, p1.page)][0].rect);
    assert!(near(ws.drafts()[0].rect, screen) && near(ws.drafts()[1].rect, screen));
}

fn annot_numbers(ws: &Workspace) -> Vec<i32> {
    pdf_of(ws, ws.list[0].source).load_pdf_page(0).unwrap().annotations().filter_map(|a| a.xref().ok()).collect()
}

#[test]
fn memory_copy_via_open_bytes_repeated() {
    for round in 0..12 {
        let (name, password) = if round % 2 == 0 { ("redact_personal.pdf", None) } else { ("redact_encrypted.pdf", Some("test123".to_string())) };
        let mut ws = Workspace::open(fixture(name), password).unwrap();
        let originals = annot_numbers(&ws);
        mark(&mut ws, "28491057310", Fill::White);
        ws.erase().unwrap();
        // Kopya çekirdeğin `Document::open_bytes` sarmalayıcısıyla açılmış bellek kaynağıdır.
        let copy = &ws.sources[ws.list[0].source as usize];
        assert!(copy.bytes.is_some() && copy.stamp.is_none());
        assert!(!page_string(&ws, 0).contains("28491057310") && page_string(&ws, 1).contains("Ikinci sayfa"));
        assert_eq!(annot_numbers(&ws), originals);
        // Kopyadan ikinci Sil (kopya zinciri) de çalışır.
        mark(&mut ws, "Mehmet Demir", Fill::Black);
        ws.erase().unwrap();
        assert!(!hits(&mut ws, "Mehmet Demir").iter().any(|h| h.0 == 0));
    }
}

#[test]
fn applied_record_has_expected_shape() {
    let mut ws = Workspace::open(fixture("redact_personal.pdf"), None).unwrap();
    mark(&mut ws, "28491057310", Fill::White);
    ws.erase().unwrap();
    let Applied { page, places, removed, objects, kept, left, .. } = ws.applied[0].clone();
    assert_eq!((page, places, objects), ((1, 0), 1, 0));
    assert_eq!(removed, ["28491057310"]);
    assert!(kept.len() > 300 && left.iter().all(|(t, _)| t == "28491057310"));
    assert!(kept.iter().all(|(c, q)| !c.is_whitespace() && q.ul.x.is_finite()));
}

#[test]
#[ignore = "ölçüm: cargo test -p pdf-core erase_100 -j 2 --release -- --ignored --nocapture"]
fn erase_100_pages_timing() {
    use std::time::Instant;
    let mut ws = Workspace::open(fixture("redact_100.pdf"), None).unwrap();
    let t = Instant::now();
    let items: Vec<_> = hits(&mut ws, "Mehmet Demir").into_iter().map(|(p, r)| (p, r, Fill::White)).collect();
    assert_eq!(items.len(), 100);
    let found = t.elapsed();
    let t = Instant::now();
    ws.apply_draft(DraftOp::Add(items)).unwrap();
    let added = t.elapsed();
    let t = Instant::now();
    let result = ws.erase().unwrap();
    let erased = t.elapsed();
    assert_eq!((result.info.redacted, result.info.drafts), (100, 0));
    assert!(hits(&mut ws, "Mehmet Demir").is_empty());
    println!("erase_100: search {found:?}, add drafts {added:?}, erase (copy+redact+write+reopen+check) {erased:?}");
}

#[test]
fn fields_editable_after_erase() {
    let mut ws = forms_ws();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 80., 228., 20.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert_ne!(ws.list[0].source, ws.primary as u32);
    let tckn = field(&mut ws, 0, "tckn");
    assert!(!tckn.readonly);
    ws.set_field(0, tckn.obj, FieldValue::Text("12345678901".into())).unwrap();
    assert_eq!(field(&mut ws, 0, "tckn").value, FieldValue::Text("12345678901".into()));
    ws.undo().unwrap();
    assert_eq!(field(&mut ws, 0, "tckn").value, FieldValue::Text(String::new()));
    ws.redo().unwrap();
    assert_eq!(field(&mut ws, 0, "tckn").value, FieldValue::Text("12345678901".into()));
}

#[test]
fn shared_ap_stream_of_unrelated_field_kept() {
    let tmp = modified("sharedap", "forms.pdf", |doc| {
        doc.new_indirect(70, 0).unwrap().write_stream_string("% SHARED-AP\n").unwrap();
        let mut ap = doc.new_dict().unwrap();
        ap.dict_put("N", doc.new_indirect(70, 0).unwrap()).unwrap();
        doc.xref_object(40).unwrap().unwrap().dict_put("AP", ap).unwrap();
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 80., 228., 20.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    let copy = pdf_of(&ws, 1);
    let normal = |x: i32| {
        let n = copy.xref_object(x).unwrap().unwrap().get_dict("AP").unwrap().unwrap().get_dict("N").unwrap().unwrap();
        copy.new_indirect(n.as_indirect().unwrap(), 0).unwrap().read_stream().unwrap()
    };
    // İlgisiz alan paylaşılan akışı korur; etkilenen alanın kalan kutusu boş yeni akış alır.
    assert!(String::from_utf8_lossy(&normal(40)).contains("SHARED-AP"));
    assert!(normal(69).is_empty());
}

#[test]
fn preexisting_redact_annot_not_applied() {
    use mupdf::pdf::PdfAnnotationType as T;
    let tmp = modified("preredact", "redact_personal.pdf", |doc| {
        let rect = |needle: &str| mupdf::Rect::from(doc.load_page(0).unwrap().search(needle, 1).unwrap()[0].clone());
        let (outside, inside) = (rect("Telefon:"), rect("28491057310"));
        let mut page = doc.load_pdf_page(0).unwrap();
        page.add_redact_annotation(outside).unwrap();
        page.add_redact_annotation(inside).unwrap();
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    let area: Vec<_> = hits(&mut ws, "28491057310").into_iter().filter(|h| h.0 == 0).map(|(p, r)| (p, r, Fill::White)).collect();
    ws.apply_draft(DraftOp::Add(area)).unwrap();
    let before = pdf_of(&ws, 0).load_pdf_page(0).unwrap().annotations().filter(|a| a.r#type().unwrap() == T::Redact).count();
    assert_eq!(before, 2);
    let info = ws.erase().unwrap().info;
    // Alana değen eski silme açıklaması sayılıp kaldırılır; dışındaki olduğu gibi kalır ve uygulanmaz.
    assert_eq!(info.redacted_objects, 1);
    let left = pdf_of(&ws, 1).load_pdf_page(0).unwrap().annotations().filter(|a| a.r#type().unwrap() == T::Redact).count();
    assert_eq!(left, 1);
    assert!(page_string(&ws, 0).contains("Telefon:"));
    assert!(!page_string(&ws, 0).contains("28491057310"));
}

fn any_stream_equals(pdf: &PdfDocument, bytes: &[u8]) -> bool {
    (1..pdf.xref_len().unwrap() as i32).any(|x| {
        let Ok(ind) = pdf.new_indirect(x, 0) else { return false };
        ind.is_stream().unwrap_or(false) && ind.read_stream().is_ok_and(|b| b == bytes)
    })
}

/// Sayfa 0'ın `/Resources`'unu Pages düğümüne taşır; bütün sayfalar onu miras alır.
fn inherit_resources(doc: &mut PdfDocument) {
    let mut root = doc.catalog().unwrap().get_dict("Pages").unwrap().unwrap().resolve().unwrap().unwrap();
    for i in 0..doc.page_count().unwrap() {
        let mut page = doc.find_page(i).unwrap();
        let resources = page.get_dict("Resources").unwrap().unwrap();
        if i == 0 {
            root.dict_put("Resources", resources).unwrap();
        }
        page.dict_delete("Resources").unwrap();
    }
}

#[test]
fn inherited_resources_original_stream_gone() {
    let original = image_samples(&PdfDocument::open(fixture("redact_image_text.pdf").to_str().unwrap()).unwrap(), 0).3;
    let tmp = modified("inherit1", "redact_image_text.pdf", inherit_resources);
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    assert!(any_stream_equals(&pdf_of(&ws, 0), &original), "fixture must still hold the image");
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 100., 110., 40.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert!(!any_stream_equals(&pdf_of(&ws, 1), &original), "original image stream is still reachable");
}

#[test]
fn inherited_resources_kept_for_other_page() {
    let tmp = modified("inherit2", "redact_xobject.pdf", inherit_resources);
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    let items: Vec<_> = hits(&mut ws, "Ortak Metin").into_iter().filter(|h| h.0 == 0).map(|(p, r)| (p, r, Fill::White)).collect();
    assert!(!items.is_empty());
    ws.apply_draft(DraftOp::Add(items)).unwrap();
    ws.erase().unwrap();
    assert!(!hits(&mut ws, "Ortak Metin").iter().any(|h| h.0 == 0));
    assert!(hits(&mut ws, "Ortak Metin").iter().any(|h| h.0 == 1), "other page lost the inherited resources");
    assert!(page_string(&ws, 1).contains("Ortak"));
}

#[test]
fn reply_keeps_but_drops_irt_of_deleted_note() {
    let tmp = modified("irt", "redact_annot_field.pdf", |doc| {
        let obj = doc.new_object_from_str("<< /Type /Annot /Subtype /Text /Rect [400 300 416 316] /Contents (REPLY-KEPT) /IRT 9 0 R /RT /R /F 4 >>").unwrap();
        let reply = doc.add_object(&obj).unwrap();
        doc.find_page(0).unwrap().get_dict("Annots").unwrap().unwrap().array_push(reply).unwrap();
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, NOTE_AREA, Fill::White)])).unwrap();
    let info = ws.erase().unwrap().info;
    assert_eq!(info.redacted_objects, 4, "the reply is kept and not counted");
    let copy = pdf_of(&ws, 1);
    assert!(!contains_anywhere(&copy, "Not: Mehmet Demir"), "deleted note still reachable");
    assert!(!contains_anywhere(&copy, "/Popup"));
    let page = copy.load_pdf_page(0).unwrap();
    let reply = page.annotations().find(|a| a.contents().ok().flatten() == Some("REPLY-KEPT")).expect("reply was removed");
    assert!(reply.object().get_dict("IRT").unwrap().is_none() && reply.object().get_dict("RT").unwrap().is_none());
}

fn group_field(doc: &mut PdfDocument, kids: &str, move_42: bool) {
    let obj = doc.new_object_from_str(&format!("<< /T (grp) /V (INHERIT-SECRET) /Kids [{kids}] >>")).unwrap();
    let parent = doc.add_object(&obj).unwrap();
    let pn = parent.as_indirect().unwrap();
    doc.xref_object(9).unwrap().unwrap().dict_put("Parent", doc.new_indirect(pn, 0).unwrap()).unwrap();
    if move_42 {
        doc.xref_object(42).unwrap().unwrap().dict_put("Parent", doc.new_indirect(pn, 0).unwrap()).unwrap();
    }
    let mut fields = doc.catalog().unwrap().get_dict("AcroForm").unwrap().unwrap().get_dict("Fields").unwrap().unwrap();
    for i in (0..fields.len().unwrap() as i32).rev() {
        let x = fields.get_array(i).unwrap().unwrap().as_indirect().unwrap();
        if x == 9 {
            fields.array_put(i, doc.new_indirect(pn, 0).unwrap()).unwrap();
        } else if x == 42 && move_42 {
            fields.array_delete(i).unwrap();
        }
    }
}

fn erase_adsoyad(tmp: &Temp) -> Workspace {
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 80., 228., 20.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    ws
}

#[test]
fn field_value_representations_all_cleared() {
    let tmp = modified("rv", "forms.pdf", |doc| {
        let mut name = doc.xref_object(9).unwrap().unwrap();
        name.dict_put("V", doc.new_string("ADSOYAD-DEGER").unwrap()).unwrap();
        name.dict_put("RV", doc.new_string("<body>RV-SECRET</body>").unwrap()).unwrap();
    });
    let mut ws = erase_adsoyad(&tmp);
    let copy = pdf_of(&ws, 1);
    assert!(!contains_anywhere(&copy, "ADSOYAD-DEGER") && !contains_anywhere(&copy, "RV-SECRET"));
    assert_eq!(field(&mut ws, 1, "adsoyad").value, FieldValue::Text(String::new()));
}

#[test]
fn inherited_field_value_cleared_when_parent_only_has_affected_fields() {
    let tmp = modified("inh-sole", "forms.pdf", |doc| group_field(doc, "9 0 R", false));
    let mut ws = erase_adsoyad(&tmp);
    assert!(!contains_anywhere(&pdf_of(&ws, 1), "INHERIT-SECRET"), "inherited value left on the parent");
    assert_eq!(field(&mut ws, 1, "grp.adsoyad").value, FieldValue::Text(String::new()));
}

#[test]
fn erase_edit_save_reopen_keeps_field_value() {
    let mut ws = forms_ws();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 80., 228., 20.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    let tckn = field(&mut ws, 0, "tckn");
    ws.set_field(0, tckn.obj, FieldValue::Text("12345678901".into())).unwrap();
    let out = Temp(std::env::temp_dir().join(format!("pdf-erase-save-{}.pdf", std::process::id())));
    ws.save(crate::SaveTarget::As(out.0.clone()), crate::BACKUP_LIMIT_BYTES, &Hooks::default(), false, Default::default()).unwrap();
    let mut reopened = Workspace::open(out.0.clone(), None).unwrap();
    assert_eq!(field(&mut reopened, 0, "tckn").value, FieldValue::Text("12345678901".into()));
}

#[test]
fn fields_editable_in_mixed_source_list_after_erase() {
    // Karışık listede kayıt tabanı silinmiş kopyadır (Task 6): kopyanın alanları kayıtta korunur, düzenlenebilir.
    let mut ws = forms_ws();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 80., 228., 20.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    let foreign = ws.add_source(fixture("report.pdf"), None).unwrap().source;
    let mut list = ws.list.clone();
    list.push(PageRef { source: foreign, page: 0, rotation: 0 });
    ws.apply(list).unwrap();
    assert_eq!(ws.base_source(&ws.list), 1);
    let tckn = field(&mut ws, 0, "tckn");
    assert!(!tckn.readonly);
    ws.set_field(0, tckn.obj, FieldValue::Text("1".into())).unwrap();
}

#[test]
fn moved_file_note_inside_draft_removes_original_object() {
    let mut ws = Workspace::open(fixture("redact_annot_field.pdf"), None).unwrap();
    let note = ws.marks(0).unwrap().marks.into_iter().find(|m| matches!(&m.mark, Mark::Note { text, .. } if text.contains("Not: Mehmet"))).unwrap();
    let Mark::Note { text, created, .. } = note.mark.clone() else { unreachable!() };
    ws.apply_mark(0, MarkOp::Update(note.id, Mark::Note { at: PointPt { x: 360., y: 510. }, text, created })).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(350., 500., 100., 40.), Fill::White)])).unwrap();
    let info = ws.erase().unwrap().info;
    assert_eq!(info.redacted_objects, 1);
    let copy = pdf_of(&ws, 1);
    assert!(!contains_anywhere(&copy, "Not: Mehmet Demir"), "original note object left in the copy");
    assert!(ws.applied[0].removed.iter().any(|t| t.contains("Not: Mehmet Demir")));
    assert!(ws.marks(0).unwrap().marks.iter().all(|m| !matches!(&m.mark, Mark::Note { .. })));
}

#[test]
fn left_is_recounted_exactly_after_second_erase() {
    let mut ws = Workspace::open(fixture("redact_personal.pdf"), None).unwrap();
    // Eşleşme sayısı (çok satırlı eşleşme tek sayılır) ve tek dikdörtgenli eşleşmeler.
    let matches = |ws: &Workspace| ws.search("Mehmet Demir", 0, 1, 1000).unwrap().len();
    let singles = |ws: &Workspace| {
        let mut h: Vec<RectPt> = ws.search("Mehmet Demir", 0, 1, 1000).unwrap().into_iter().filter(|h| h.rects.len() == 1).map(|h| h.rects[0]).collect();
        h.sort_by(|a, b| a.y.total_cmp(&b.y));
        h
    };
    let total = matches(&ws);
    ws.apply_draft(DraftOp::Add(vec![(0, singles(&ws)[0], Fill::White)])).unwrap();
    ws.erase().unwrap();
    let count = |ws: &Workspace| ws.applied[0].left.iter().find(|(t, _)| t == "Mehmet Demir").map(|e| e.1).unwrap();
    assert_eq!(count(&ws) as usize, total - 1);
    // İkinci Sil kalanlardan birinin yalnız ilk harfini siler: sayım bir azalır.
    let letter = RectPt { w: 5., ..singles(&ws)[0] };
    ws.apply_draft(DraftOp::Add(vec![(0, letter, Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert_eq!(count(&ws) as usize, matches(&ws));
    assert_eq!(count(&ws) as usize, total - 2);
}

#[test]
fn blank_area_erases_without_failure() {
    let mut ws = Workspace::open(fixture("redact_personal.pdf"), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(300., 700., 100., 50.), Fill::Black)])).unwrap();
    assert_eq!(ws.erase().unwrap().info.redacted, 1);
}

#[test]
fn erase_failure_keeps_pending_field_value() {
    let mut ws = forms_ws();
    let other = field(&mut ws, 0, "aciklama");
    ws.set_field(0, other.obj, FieldValue::Text("bekleyen".into())).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 80., 228., 20.), Fill::White), (1, r(72., 80., 228., 20.), Fill::White)])).unwrap();
    let fields = Arc::clone(&ws.field_snapshot);
    let hooks = Hooks { fail_redact_page: Some(1), ..Default::default() };
    assert_eq!(ws.erase_with(&hooks).unwrap_err(), CoreError::RedactFailed(1));
    assert!(Arc::ptr_eq(&ws.field_snapshot, &fields));
    assert_eq!((ws.sources.len(), ws.drafts().len()), (1, 2));
    assert_eq!(field(&mut ws, 0, "aciklama").value, FieldValue::Text("bekleyen".into()));
}

// ======================================================================== Codex tur 2

/// `modified` düzenlemesi için: nesneyi belgeye ekler, numarasını döndürür.
fn add_obj(doc: &mut PdfDocument, source: &str) -> i32 {
    let obj = doc.new_object_from_str(source).unwrap();
    doc.add_object(&obj).unwrap().as_indirect().unwrap()
}

fn add_stream(doc: &mut PdfDocument, dict: &str, data: &[u8]) -> i32 {
    let dict = doc.new_object_from_str(dict).unwrap();
    doc.add_stream(&mupdf::Buffer::from_bytes(data).unwrap(), Some(&dict), false).unwrap().as_indirect().unwrap()
}

fn tu_marker(doc: &PdfDocument, marker: &str) {
    doc.xref_object(7).unwrap().unwrap().dict_put("TU", doc.new_string(marker).unwrap()).unwrap();
}

fn erase_forms_box(tmp: &Temp) -> (Workspace, PdfDocument) {
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 80., 228., 20.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    let copy = pdf_of(&ws, 1);
    (ws, copy)
}

#[test]
fn tagged_widget_objr_reference_removed() {
    let tmp = modified("objr", "forms.pdf", |doc| {
        tu_marker(doc, "OBJR-WIDGET-SECRET");
        let elem = add_obj(doc, "<< /Type /StructElem /S /Form /K << /Type /OBJR /Obj 7 0 R >> >>");
        let root = add_obj(doc, &format!("<< /Type /StructTreeRoot /K [{elem} 0 R] >>"));
        doc.catalog().unwrap().dict_put("StructTreeRoot", doc.new_indirect(root, 0).unwrap()).unwrap();
    });
    let (_, copy) = erase_forms_box(&tmp);
    assert!(!contains_anywhere(&copy, "OBJR-WIDGET-SECRET"), "deleted widget still reachable through /OBJR");
    assert!(!contains_anywhere(&copy, "OBJR"));
}

#[test]
fn cross_page_popup_parent_removed() {
    let tmp = modified("popup", "forms.pdf", |doc| {
        let note = add_obj(doc, "<< /Type /Annot /Subtype /Text /Rect [80 745 100 760] /Contents (NOTE-SECRET) /F 4 >>");
        let popup = add_obj(doc, &format!("<< /Type /Annot /Subtype /Popup /Rect [300 300 400 400] /Parent {note} 0 R /Contents (POPUP-SECRET) >>"));
        for (page, x) in [(0, note), (1, popup)] {
            let mut annots = match doc.find_page(page).unwrap().get_dict("Annots").unwrap() {
                Some(a) => a,
                None => {
                    let fresh = doc.new_array().unwrap();
                    doc.find_page(page).unwrap().dict_put("Annots", fresh).unwrap();
                    doc.find_page(page).unwrap().get_dict("Annots").unwrap().unwrap()
                }
            };
            annots.array_push(doc.new_indirect(x, 0).unwrap()).unwrap();
        }
    });
    let (_, copy) = erase_forms_box(&tmp);
    assert!(!contains_anywhere(&copy, "NOTE-SECRET"));
    assert!(!contains_anywhere(&copy, "POPUP-SECRET"), "popup with a deleted /Parent is still reachable");
}

#[test]
fn outline_hide_action_target_removed() {
    let tmp = modified("hide", "forms.pdf", |doc| {
        tu_marker(doc, "HIDE-WIDGET-SECRET");
        let item = add_obj(doc, "<< /Title (gizle) /A << /S /Hide /T 7 0 R /H true >> >>");
        let outlines = add_obj(doc, &format!("<< /Type /Outlines /First {item} 0 R /Last {item} 0 R /Count 1 >>"));
        doc.xref_object(item).unwrap().unwrap().dict_put("Parent", doc.new_indirect(outlines, 0).unwrap()).unwrap();
        doc.catalog().unwrap().dict_put("Outlines", doc.new_indirect(outlines, 0).unwrap()).unwrap();
    });
    let (_, copy) = erase_forms_box(&tmp);
    assert!(!contains_anywhere(&copy, "HIDE-WIDGET-SECRET"), "deleted widget still reachable through an outline action");
}

#[test]
fn unused_inherited_alias_does_not_keep_original_image() {
    let original = image_samples(&PdfDocument::open(fixture("redact_image_text.pdf").to_str().unwrap()).unwrap(), 0).3;
    let tmp = modified("alias", "redact_image_text.pdf", |doc| {
        let page1 = doc.new_page((200., 200.)).unwrap();
        let mut root = doc.catalog().unwrap().get_dict("Pages").unwrap().unwrap().resolve().unwrap().unwrap();
        let mut page0 = doc.find_page(0).unwrap();
        root.dict_put("Resources", page0.get_dict("Resources").unwrap().unwrap()).unwrap();
        page0.dict_delete("Resources").unwrap();
        let mut page1 = page1.object();
        page1.dict_delete("Resources").unwrap();
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    assert!(any_stream_equals(&pdf_of(&ws, 0), &original));
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 100., 110., 40.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert!(!any_stream_equals(&pdf_of(&ws, 1), &original), "page 2 keeps the erased image alive without painting it");
    assert_eq!(ws.info().page_count, 2);
}

#[test]
fn thumbnail_removed_from_erased_page() {
    let tmp = modified("thumb", "redact_personal.pdf", |doc| {
        let thumb = add_stream(doc, "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 >>", b"THUMB-SECRET");
        doc.find_page(0).unwrap().dict_put("Thumb", doc.new_indirect(thumb, 0).unwrap()).unwrap();
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    assert!(contains_anywhere(&pdf_of(&ws, 0), "THUMB-SECRET"));
    mark(&mut ws, "28491057310", Fill::White);
    ws.erase().unwrap();
    assert!(!contains_anywhere(&pdf_of(&ws, 1), "THUMB-SECRET"));
}

fn resources_of(doc: &PdfDocument) -> PdfObject {
    let page = doc.find_page(0).unwrap();
    match page.get_dict("Resources").unwrap() {
        Some(r) => r,
        None => unreachable!(),
    }
}

/// Sayfa 0'a `/GS1` yumuşak maskeli grafik durumu ekler (`group` maske grubu); `used`: içerik `/GS1 gs` kullanır.
fn add_smask(doc: &mut PdfDocument, group_dict: &str, group_content: &[u8], used: bool) {
    let group = add_stream(doc, group_dict, group_content);
    let gs = add_obj(doc, &format!("<< /Type /ExtGState /SMask << /Type /Mask /S /Luminosity /G {group} 0 R >> >>"));
    let mut egs = doc.new_dict().unwrap();
    egs.dict_put("GS1", doc.new_indirect(gs, 0).unwrap()).unwrap();
    resources_of(doc).dict_put("ExtGState", egs).unwrap();
    if used {
        doc.load_pdf_page(0).unwrap().insert_contents(doc, b"q /GS1 gs Q", true).unwrap();
    }
}

fn smask_image_group(doc: &mut PdfDocument) -> (String, &'static [u8]) {
    let image = add_stream(doc, "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 >>", &[128]);
    (format!("<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << /Im {image} 0 R >> >> >>"), b"q 10 0 0 10 0 0 cm /Im Do Q")
}

#[test]
fn smask_with_image_refuses_erase_all_or_nothing() {
    let tmp = modified("smask", "redact_personal.pdf", |doc| {
        let (dict, content) = smask_image_group(doc);
        add_smask(doc, &dict, content, true);
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    mark(&mut ws, "28491057310", Fill::White);
    let drafts = ws.drafts();
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactUnsupportedContent(0));
    assert_eq!((ws.sources.len(), ws.drafts(), ws.info().redacted), (1, drafts, 0));
}

#[test]
fn vector_smask_does_not_refuse_erase() {
    let tmp = modified("smaskvec", "redact_personal.pdf", |doc| {
        add_smask(doc, "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] >>", b"0.5 g 0 0 10 10 re f", true);
    });
    assert!(erase_personal(&tmp).is_ok(), "a vector-only soft mask must be allowed");
}

#[test]
fn unused_smask_with_image_in_resources_does_not_refuse_erase() {
    let tmp = modified("smaskunused", "redact_personal.pdf", |doc| {
        let (dict, content) = smask_image_group(doc);
        add_smask(doc, &dict, content, false);
    });
    assert!(erase_personal(&tmp).is_ok(), "an unused soft mask must not block the erase");
}

#[test]
fn pattern_image_refuses_erase() {
    let tmp = modified("pattern", "redact_personal.pdf", |doc| {
        let image = add_stream(doc, "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 >>", &[128]);
        let pattern = add_stream(
            doc,
            &format!("<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 /Resources << /XObject << /Im {image} 0 R >> >> >>"),
            b"q 10 0 0 10 0 0 cm /Im Do Q",
        );
        let mut patterns = doc.new_dict().unwrap();
        patterns.dict_put("P1", doc.new_indirect(pattern, 0).unwrap()).unwrap();
        resources_of(doc).dict_put("Pattern", patterns).unwrap();
        doc.load_pdf_page(0).unwrap().insert_contents(doc, b"/Pattern cs /P1 scn 0 0 10 10 re f", true).unwrap();
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    // Yalnız 2. sayfada taslak: sayfa 1'deki desen sorun çıkarmaz.
    mark(&mut ws, "28491057310", Fill::White);
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactUnsupportedContent(0));
}

#[test]
fn plain_page_is_not_refused_as_unsupported() {
    let mut ws = Workspace::open(fixture("redact_personal.pdf"), None).unwrap();
    mark(&mut ws, "28491057310", Fill::White);
    assert!(ws.erase().is_ok());
}

#[test]
fn choice_selection_index_cleared() {
    let tmp = modified("choice", "forms.pdf", |doc| {
        let mut field = doc.xref_object(9).unwrap().unwrap();
        field.dict_put("I", doc.new_object_from_str("[1 2]").unwrap()).unwrap();
        field.dict_put("V", doc.new_string("ADSOYAD-SECRET").unwrap()).unwrap();
    });
    let (_, copy) = erase_forms_box(&tmp);
    assert!(copy.xref_object(9).unwrap().unwrap().get_dict("I").unwrap().is_none(), "choice /I left on the field");
    assert!(!contains_anywhere(&copy, "ADSOYAD-SECRET"));
}

#[test]
fn surviving_radio_stays_readable_and_editable() {
    let mut ws = forms_ws();
    // İki seçenek düğmesinden soldakini sil; sağdaki kalır.
    let radios: Vec<_> = ws.fields(0).unwrap().fields.into_iter().filter(|f| f.name == "cinsiyet").collect();
    assert_eq!(radios.len(), 2);
    let (gone, kept) = if radios[0].rect.x < radios[1].rect.x { (radios[0].rect, radios[1].clone()) } else { (radios[1].rect, radios[0].clone()) };
    ws.apply_draft(DraftOp::Add(vec![(0, gone, Fill::White)])).unwrap();
    ws.erase().unwrap();
    let survivor = field(&mut ws, 0, "cinsiyet");
    let crate::FieldKind::Radio { on, .. } = survivor.kind.clone() else { panic!("surviving radio lost its kind: {:?}", survivor.kind) };
    assert_eq!(survivor.rect.x, kept.rect.x);
    ws.set_field(0, survivor.obj, FieldValue::Toggle(Some(on.clone()))).unwrap();
    let out = Temp(std::env::temp_dir().join(format!("pdf-erase-radio-{}.pdf", std::process::id())));
    ws.save(crate::SaveTarget::As(out.0.clone()), crate::BACKUP_LIMIT_BYTES, &Hooks::default(), false, Default::default()).unwrap();
    let mut reopened = Workspace::open(out.0.clone(), None).unwrap();
    let again = field(&mut reopened, 0, "cinsiyet");
    assert!(matches!(again.kind, crate::FieldKind::Radio { .. }));
    assert_eq!(again.value, FieldValue::Toggle(Some(on)));
}

#[test]
fn new_pending_note_inside_draft_is_counted_and_recorded() {
    let mut ws = Workspace::open(fixture("redact_annot_field.pdf"), None).unwrap();
    let note = Mark::Note { at: PointPt { x: 360., y: 510. }, text: "YENI-BEKLEYEN-NOT".into(), created: "D:20261118".into() };
    ws.apply_mark(0, MarkOp::Add(note)).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(350., 500., 100., 40.), Fill::White)])).unwrap();
    let info = ws.erase().unwrap().info;
    assert_eq!(info.redacted_objects, 1);
    assert!(ws.applied[0].removed.iter().any(|t| t == "YENI-BEKLEYEN-NOT"));
}

#[test]
fn moved_and_edited_file_note_records_pending_text_once() {
    let mut ws = Workspace::open(fixture("redact_annot_field.pdf"), None).unwrap();
    let note = ws.marks(0).unwrap().marks.into_iter().find(|m| matches!(&m.mark, Mark::Note { text, .. } if text.contains("Not: Mehmet"))).unwrap();
    let Mark::Note { created, .. } = note.mark.clone() else { unreachable!() };
    ws.apply_mark(0, MarkOp::Update(note.id, Mark::Note { at: PointPt { x: 360., y: 510. }, text: "DUZENLENMIS-NOT".into(), created })).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(350., 500., 100., 40.), Fill::White)])).unwrap();
    let info = ws.erase().unwrap().info;
    assert_eq!(info.redacted_objects, 1, "counted once");
    let removed = &ws.applied[0].removed;
    assert!(removed.iter().any(|t| t == "DUZENLENMIS-NOT") && removed.iter().any(|t| t.contains("Not: Mehmet Demir")), "{removed:?}");
}

#[test]
fn direct_annotations_deleted_by_position() {
    let tmp = modified("direct", "redact_personal.pdf", |doc| {
        let mut annots = doc.new_array().unwrap();
        annots.array_push(doc.new_object_from_str("<< /Type /Annot /Subtype /Text /Rect [300 100 316 116] /Contents (DIRECT-OUT) /F 4 >>").unwrap()).unwrap();
        annots.array_push(doc.new_object_from_str("<< /Type /Annot /Subtype /Text /Rect [310 420 326 436] /Contents (DIRECT-IN-SECRET) /F 4 >>").unwrap()).unwrap();
        doc.find_page(0).unwrap().dict_put("Annots", annots).unwrap();
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(300., 400., 100., 30.), Fill::White)])).unwrap();
    let info = ws.erase().unwrap().info;
    assert_eq!(info.redacted_objects, 1);
    let copy = pdf_of(&ws, 1);
    let left: Vec<_> = annot_types(&copy).into_iter().filter_map(|(_, c)| c).collect();
    assert_eq!(left, ["DIRECT-OUT"]);
    assert!(!contains_anywhere(&copy, "DIRECT-IN-SECRET"));
}

// ======================================================================== Codex tur 3

fn first_image_xref(doc: &PdfDocument) -> i32 {
    doc.load_pdf_page(0).unwrap().images().unwrap()[0].xref
}

fn second_page_with(doc: &mut PdfDocument, resources: &str, content: &[u8]) {
    let page = doc.new_page((200., 200.)).unwrap();
    let mut object = page.object();
    object.dict_put("Resources", doc.new_object_from_str(resources).unwrap()).unwrap();
    let mut page = page;
    page.insert_contents(doc, content, true).unwrap();
}

#[test]
fn resourceless_form_on_other_page_refuses() {
    let tmp = modified("rlform", "redact_image_text.pdf", |doc| {
        let form = add_stream(doc, "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] >>", b"0 g 0 0 5 5 re f");
        let image = first_image_xref(doc);
        second_page_with(doc, &format!("<< /XObject << /ImX {image} 0 R /Fm0 {form} 0 R >> >>"), b"/Fm0 Do");
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 100., 110., 40.), Fill::White)])).unwrap();
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactUnsupportedContent(0));
    assert_eq!(ws.sources.len(), 1);
}

#[test]
fn same_image_other_resource_dict_painted_is_kept_and_unpainted_is_pruned() {
    let original = image_samples(&PdfDocument::open(fixture("redact_image_text.pdf").to_str().unwrap()).unwrap(), 0).3;
    for painted in [true, false] {
        let tmp = modified(&format!("otherdict{painted}"), "redact_image_text.pdf", |doc| {
            let image = first_image_xref(doc);
            let content: &[u8] = if painted { b"q 10 0 0 10 0 0 cm /ImX Do Q" } else { b"0 g 0 0 5 5 re f" };
            second_page_with(doc, &format!("<< /XObject << /ImX {image} 0 R >> >>"), content);
        });
        let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
        ws.apply_draft(DraftOp::Add(vec![(0, r(72., 100., 110., 40.), Fill::White)])).unwrap();
        ws.erase().unwrap();
        assert_eq!(any_stream_equals(&pdf_of(&ws, 1), &original), painted, "painted: {painted}");
    }
}

fn tagged_form_fixture(doc: &mut PdfDocument) {
    let form = add_stream(doc, "<< /Type /XObject /Subtype /Form /BBox [0 0 842 842] >>", b"0 g 300 412 100 30 re f");
    let page = doc.find_page(0).unwrap();
    let mut resources = page.get_dict("Resources").unwrap().unwrap();
    match resources.get_dict("XObject").unwrap() {
        Some(mut xo) => xo.dict_put("FmTag", doc.new_indirect(form, 0).unwrap()).unwrap(),
        None => {
            let mut xo = doc.new_dict().unwrap();
            xo.dict_put("FmTag", doc.new_indirect(form, 0).unwrap()).unwrap();
            resources.dict_put("XObject", xo).unwrap();
        }
    }
    doc.load_pdf_page(0).unwrap().insert_contents(doc, b"/FmTag Do", true).unwrap();
    let elem = add_obj(doc, &format!("<< /Type /StructElem /S /Figure /K << /Type /MCR /Stm {form} 0 R /MCID 0 >> >>"));
    let root = add_obj(doc, &format!("<< /Type /StructTreeRoot /K [{elem} 0 R] >>"));
    doc.catalog().unwrap().dict_put("StructTreeRoot", doc.new_indirect(root, 0).unwrap()).unwrap();
}

#[test]
fn tagged_mcr_stm_to_replaced_form_refuses() {
    let tmp = modified("mcr", "redact_personal.pdf", tagged_form_fixture);
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(300., 400., 100., 30.), Fill::White)])).unwrap();
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactUnsupportedContent(0));
}

fn page0_resources(doc: &PdfDocument) -> PdfObject {
    doc.find_page(0).unwrap().get_dict("Resources").unwrap().unwrap()
}

fn add_font_to_page0(doc: &mut PdfDocument, font: i32) {
    let mut resources = page0_resources(doc);
    match resources.get_dict("Font").unwrap() {
        Some(mut fonts) => fonts.dict_put("F3x", doc.new_indirect(font, 0).unwrap()).unwrap(),
        None => {
            let mut fonts = doc.new_dict().unwrap();
            fonts.dict_put("F3x", doc.new_indirect(font, 0).unwrap()).unwrap();
            resources.dict_put("Font", fonts).unwrap();
        }
    }
    // Yalnız içerikte kullanılan yazı tipi sayılır.
    doc.load_pdf_page(0).unwrap().insert_contents(doc, b"BT /F3x 10 Tf 0 0 Td (a) Tj ET", true).unwrap();
}

fn type3_font(doc: &mut PdfDocument, glyph: &[u8], resources: &str) -> i32 {
    let procs = add_stream(doc, "<< >>", glyph);
    add_obj(
        doc,
        &format!("<< /Type /Font /Subtype /Type3 /FontBBox [0 0 10 10] /FontMatrix [0.1 0 0 0.1 0 0] /CharProcs << /a {procs} 0 R >> /Encoding << /Type /Encoding /Differences [97 /a] >> /FirstChar 97 /LastChar 97 /Widths [10] {resources} >>"),
    )
}

fn erase_personal(tmp: &Temp) -> Result<Workspace, CoreError> {
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    mark(&mut ws, "28491057310", Fill::White);
    ws.erase().map(|_| ws)
}

#[test]
fn type3_font_with_image_refuses_but_vector_type3_is_allowed() {
    let image_xobject = "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 >>";
    let tmp = modified("t3img", "redact_personal.pdf", |doc| {
        let image = add_stream(doc, image_xobject, &[128]);
        let font = type3_font(doc, b"10 0 d0 q 10 0 0 10 0 0 cm /Im Do Q", &format!("/Resources << /XObject << /Im {image} 0 R >> >>"));
        add_font_to_page0(doc, font);
    });
    assert_eq!(erase_personal(&tmp).err(), Some(CoreError::RedactUnsupportedContent(0)));
    let tmp = modified("t3inline", "redact_personal.pdf", |doc| {
        let font = type3_font(doc, b"10 0 d0 q 10 0 0 10 0 0 cm\nBI /W 1 /H 1 /CS /G /BPC 8 ID \x80 EI Q", "");
        add_font_to_page0(doc, font);
    });
    assert_eq!(erase_personal(&tmp).err(), Some(CoreError::RedactUnsupportedContent(0)));
    let tmp = modified("t3vector", "redact_personal.pdf", |doc| {
        let font = type3_font(doc, b"10 0 d0 0 0 10 10 re f", "");
        add_font_to_page0(doc, font);
    });
    assert!(erase_personal(&tmp).is_ok(), "vector-only Type3 must be allowed");
}

fn add_pattern_to_page0(doc: &mut PdfDocument, pattern: i32) {
    let mut resources = page0_resources(doc);
    let mut patterns = doc.new_dict().unwrap();
    patterns.dict_put("PX", doc.new_indirect(pattern, 0).unwrap()).unwrap();
    resources.dict_put("Pattern", patterns).unwrap();
    doc.load_pdf_page(0).unwrap().insert_contents(doc, b"/Pattern cs /PX scn 0 0 10 10 re f", true).unwrap();
}

#[test]
fn pattern_inline_image_at_stream_start_or_inside_form_refuses() {
    let tmp = modified("patbi", "redact_personal.pdf", |doc| {
        let pattern = add_stream(
            doc,
            "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 /Resources << >> >>",
            b"BI /W 1 /H 1 /CS /G /BPC 8 ID \x80 EI",
        );
        add_pattern_to_page0(doc, pattern);
    });
    assert_eq!(erase_personal(&tmp).err(), Some(CoreError::RedactUnsupportedContent(0)));
    let tmp = modified("patform", "redact_personal.pdf", |doc| {
        let form = add_stream(doc, "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] >>", b"q 1 0 0 1 0 0 cm\nBI /W 1 /H 1 /CS /G /BPC 8 ID \x80 EI Q");
        let pattern = add_stream(
            doc,
            &format!("<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 /Resources << /XObject << /Fx {form} 0 R >> >> >>"),
            b"/Fx Do",
        );
        add_pattern_to_page0(doc, pattern);
    });
    assert_eq!(erase_personal(&tmp).err(), Some(CoreError::RedactUnsupportedContent(0)));
}

#[test]
fn xfa_form_with_affected_field_refuses() {
    let tmp = modified("xfa", "forms.pdf", |doc| {
        doc.catalog().unwrap().get_dict("AcroForm").unwrap().unwrap().dict_put("XFA", doc.new_object_from_str("[(datasets) (<xfa:datasets/>)]").unwrap()).unwrap();
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 80., 228., 20.), Fill::White)])).unwrap();
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactUnsupportedContent(0));
    // Alana değen alan yoksa XFA engel olmaz.
    ws.apply_draft(DraftOp::Delete(ws.drafts().iter().map(|d| d.id).collect())).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(400., 600., 50., 20.), Fill::White)])).unwrap();
    assert!(ws.erase().is_ok());
}

fn shared_parent(doc: &mut PdfDocument, parent_keys: &str, edit: impl FnOnce(&mut PdfDocument)) {
    let obj = doc.new_object_from_str(&format!("<< /T (grp) {parent_keys} /Kids [9 0 R 42 0 R] >>")).unwrap();
    let pn = doc.add_object(&obj).unwrap().as_indirect().unwrap();
    for x in [9, 42] {
        doc.xref_object(x).unwrap().unwrap().dict_put("Parent", doc.new_indirect(pn, 0).unwrap()).unwrap();
    }
    let mut fields = doc.catalog().unwrap().get_dict("AcroForm").unwrap().unwrap().get_dict("Fields").unwrap().unwrap();
    for i in (0..fields.len().unwrap() as i32).rev() {
        let x = fields.get_array(i).unwrap().unwrap().as_indirect().unwrap();
        if x == 9 {
            fields.array_put(i, doc.new_indirect(pn, 0).unwrap()).unwrap();
        } else if x == 42 {
            fields.array_delete(i).unwrap();
        }
    }
    edit(doc);
}

#[test]
fn ancestor_value_removed_when_no_surviving_consumer() {
    // Kardeş kendi `/V`sini taşıyor: üst düğümün `/V`sini kimse kullanmıyor, bayt dosyadan gitmeli.
    let tmp = modified("noconsumer", "forms.pdf", |doc| shared_parent(doc, "/V (INHERIT-SECRET)", |_| {}));
    let mut ws = erase_adsoyad(&tmp);
    assert!(!contains_anywhere(&pdf_of(&ws, 1), "INHERIT-SECRET"));
    assert_eq!(field(&mut ws, 0, "grp.basvuruno").value, FieldValue::Text("BSV-2026-0418".into()));
    assert_eq!(field(&mut ws, 1, "grp.adsoyad").value, FieldValue::Text(String::new()));
}

#[test]
fn ancestor_value_needed_by_unaffected_field_refuses() {
    // Kardeş değeri üst düğümden miras alıyor ve etkilenen alanın etkin değeri de oradan geliyordu.
    let tmp = modified("consumer", "forms.pdf", |doc| {
        shared_parent(doc, "/DV (PARENT-DV-SECRET) /RV (PARENT-RV-SECRET)", |_| {});
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 80., 228., 20.), Fill::White)])).unwrap();
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactUnsupportedContent(0));
}

#[test]
fn own_value_masking_a_kept_ancestor_value_is_shadowed_with_the_right_type() {
    for (flags, multi) in [(0, false), (2_097_152, true)] {
        let tmp = modified(&format!("shadowtype{flags}"), "forms.pdf", |doc| {
            shared_parent(doc, "/V (PARENT-V-KEPT)", |doc| {
                let mut field = doc.xref_object(9).unwrap().unwrap();
                field.dict_put("FT", doc.new_name("Ch").unwrap()).unwrap();
                field.dict_put("Ff", doc.new_int(flags).unwrap()).unwrap();
                field.dict_put("V", doc.new_string("OWN-V-SECRET").unwrap()).unwrap();
                doc.xref_object(42).unwrap().unwrap().dict_delete("V").unwrap();
            });
        });
        let (_, copy) = erase_forms_box(&tmp);
        assert!(!contains_anywhere(&copy, "OWN-V-SECRET"));
        assert!(contains_anywhere(&copy, "PARENT-V-KEPT"), "the unaffected sibling still inherits it");
        let value = copy.xref_object(9).unwrap().unwrap().get_dict("V").unwrap().unwrap();
        assert_eq!((value.is_array().unwrap(), value.is_string().unwrap()), (multi, !multi), "flags {flags}");
    }
}

#[test]
fn deleting_a_radio_widget_keeps_the_remaining_export_values() {
    let tmp = modified("opt", "forms.pdf", |doc| {
        let page = doc.load_pdf_page(0).unwrap();
        let radios: Vec<i32> = page.widgets().filter(|w| w.name().unwrap().as_deref() == Some("cinsiyet")).map(|w| w.xref().unwrap()).collect();
        let field = doc.xref_object(radios[0]).unwrap().unwrap().get_dict("Parent").unwrap().unwrap().as_indirect().unwrap();
        doc.xref_object(field).unwrap().unwrap().dict_put("Opt", doc.new_object_from_str("[(Kadin) (Erkek)]").unwrap()).unwrap();
        for x in radios {
            let mut w = doc.xref_object(x).unwrap().unwrap();
            w.dict_delete("AP").unwrap();
            w.dict_delete("AS").unwrap();
        }
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    let mut radios: Vec<_> = ws.fields(0).unwrap().fields.into_iter().filter(|f| f.name == "cinsiyet").collect();
    radios.sort_by(|a, b| a.rect.x.total_cmp(&b.rect.x));
    let on = |f: &crate::FieldView| match &f.kind {
        crate::FieldKind::Radio { on, .. } => on.clone(),
        other => panic!("not a radio: {other:?}"),
    };
    assert_eq!((on(&radios[0]), on(&radios[1])), ("Kadin".to_string(), "Erkek".to_string()));
    ws.apply_draft(DraftOp::Add(vec![(0, radios[0].rect, Fill::White)])).unwrap();
    ws.erase().unwrap();
    let survivor = field(&mut ws, 0, "cinsiyet");
    assert_eq!(on(&survivor), "Erkek", "the surviving widget took the deleted widget's export value");
}

#[test]
#[ignore = "ölçüm: cargo test -p pdf-core erase_large -j 2 --release -- --ignored --nocapture"]
fn erase_large_document_timing() {
    use std::time::Instant;
    let tmp = modified("large", "redact_personal.pdf", |doc| {
        for _ in 0..999 {
            doc.new_page((595., 842.)).unwrap();
        }
        let mut annots = doc.new_array().unwrap();
        for i in 0..1000 {
            let (x, y) = (20 + (i % 25) * 20, 20 + (i / 25) * 16);
            let annot = add_obj(doc, &format!("<< /Type /Annot /Subtype /Text /Rect [{x} {y} {} {}] /Contents (n{i}) /F 4 >>", x + 10, y + 10));
            annots.array_push(doc.new_indirect(annot, 0).unwrap()).unwrap();
        }
        doc.find_page(0).unwrap().dict_put("Annots", annots).unwrap();
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    assert_eq!(ws.info().page_count, 1001);
    // Çok sayıda açıklamaya değen bir alan.
    ws.apply_draft(DraftOp::Add(vec![(0, r(20., 400., 500., 150.), Fill::White)])).unwrap();
    let t = Instant::now();
    let info = ws.erase().unwrap().info;
    println!("erase_large: 1001 pages, 1000 annotations, {} objects removed: {:?}", info.redacted_objects, t.elapsed());
}

// ======================================================================== Codex tur 4

/// Sayfanın `/Annots` dizisine (yoksa kurarak) bir açıklama ekler.
fn push_annot(doc: &mut PdfDocument, page: i32, annot: i32) {
    let mut object = doc.find_page(page).unwrap();
    if object.get_dict("Annots").unwrap().is_none() {
        object.dict_put("Annots", doc.new_array().unwrap()).unwrap();
    }
    object.get_dict("Annots").unwrap().unwrap().array_push(doc.new_indirect(annot, 0).unwrap()).unwrap();
}

fn page_resources_xref(doc: &PdfDocument, page: i32) -> i32 {
    doc.find_page(page).unwrap().get_dict("Resources").unwrap().unwrap().as_indirect().unwrap()
}

#[test]
fn ap_stream_with_document_wide_resources_does_not_keep_the_erased_image() {
    let original = image_samples(&PdfDocument::open(fixture("redact_image_text.pdf").to_str().unwrap()).unwrap(), 0).3;
    let tmp = modified("apres", "redact_image_text.pdf", |doc| {
        let resources = page_resources_xref(doc, 0);
        let ap = add_stream(doc, &format!("<< /Type /XObject /Subtype /Form /BBox [0 0 50 20] /Resources {resources} 0 R >>"), b"0 g 0 0 5 5 re f");
        let annot = add_obj(doc, &format!("<< /Type /Annot /Subtype /Stamp /Rect [400 700 450 720] /F 4 /AP << /N {ap} 0 R >> >>"));
        push_annot(doc, 0, annot);
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 100., 110., 40.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert!(!any_stream_equals(&pdf_of(&ws, 1), &original), "a retained appearance stream keeps the erased image alive without painting it");
}

fn image_page_with_logo_user(doc: &mut PdfDocument, contents_as_single_stream: bool, legacy_ap: bool) {
    let image = first_image_xref(doc);
    let page = doc.new_page((200., 200.)).unwrap();
    page.object().dict_put("Resources", doc.new_object_from_str(&format!("<< /XObject << /ImX {image} 0 R >> >>")).unwrap()).unwrap();
    let paint: &[u8] = b"q 10 0 0 10 0 0 cm /ImX Do Q";
    let (page_content, ap_content): (&[u8], &[u8]) = if legacy_ap { (b"0 g 0 0 5 5 re f", paint) } else { (paint, b"") };
    let stream = add_stream(doc, "<< >>", page_content);
    let mut object = doc.find_page(1).unwrap();
    if contents_as_single_stream {
        object.dict_put("Contents", doc.new_indirect(stream, 0).unwrap()).unwrap();
    }
    if legacy_ap {
        let ap = add_stream(doc, "<< /Type /XObject /Subtype /Form /BBox [0 0 50 50] >>", ap_content);
        let annot = add_obj(doc, &format!("<< /Type /Annot /Subtype /Stamp /Rect [10 10 60 60] /F 4 /AP << /N {ap} 0 R >> >>"));
        push_annot(doc, 1, annot);
    }
}

#[test]
fn single_stream_page_sharing_a_logo_does_not_block_the_erase() {
    let original = image_samples(&PdfDocument::open(fixture("redact_image_text.pdf").to_str().unwrap()).unwrap(), 0).3;
    let tmp = modified("single", "redact_image_text.pdf", |doc| image_page_with_logo_user(doc, true, false));
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 100., 110., 40.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert!(any_stream_equals(&pdf_of(&ws, 1), &original), "the other page lost the logo it paints");
}

#[test]
fn legacy_appearance_inheriting_page_resources_keeps_its_xobject() {
    let original = image_samples(&PdfDocument::open(fixture("redact_image_text.pdf").to_str().unwrap()).unwrap(), 0).3;
    let tmp = modified("legacyap", "redact_image_text.pdf", |doc| image_page_with_logo_user(doc, true, true));
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 100., 110., 40.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert!(any_stream_equals(&pdf_of(&ws, 1), &original), "pruning removed an XObject that the legacy appearance stream paints");
}

fn erase_basvuruno(tmp: &Temp) -> Result<Workspace, CoreError> {
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 430., 228., 20.), Fill::White)])).unwrap();
    ws.erase().map(|_| ws)
}

#[test]
fn last_widget_erased_inherited_value_removed_when_sibling_has_its_own() {
    let tmp = modified("lastwidget1", "forms.pdf", |doc| {
        shared_parent(doc, "/V (LAST-PARENT-SECRET)", |doc| {
            doc.xref_object(42).unwrap().unwrap().dict_delete("V").unwrap();
            doc.xref_object(9).unwrap().unwrap().dict_put("V", doc.new_string("OWN-SIBLING").unwrap()).unwrap();
        });
    });
    let ws = erase_basvuruno(&tmp).unwrap();
    assert!(!contains_anywhere(&pdf_of(&ws, 1), "LAST-PARENT-SECRET"), "the parent still holds the erased field's inherited value");
    assert!(contains_anywhere(&pdf_of(&ws, 1), "OWN-SIBLING"));
}

#[test]
fn last_widget_erased_inherited_value_refuses_when_sibling_inherits_it_too() {
    let tmp = modified("lastwidget2", "forms.pdf", |doc| {
        shared_parent(doc, "/V (LAST-PARENT-SECRET)", |doc| {
            doc.xref_object(42).unwrap().unwrap().dict_delete("V").unwrap();
            doc.xref_object(9).unwrap().unwrap().dict_delete("V").unwrap();
        });
    });
    assert_eq!(erase_basvuruno(&tmp).err(), Some(CoreError::RedactUnsupportedContent(0)));
}

/// `cinsiyet` seçenek düğmesi alanının düğüm numarası ve kutuları.
fn radio_group(doc: &PdfDocument) -> (i32, Vec<i32>) {
    let page = doc.load_pdf_page(0).unwrap();
    let radios: Vec<i32> = page.widgets().filter(|w| w.name().unwrap().as_deref() == Some("cinsiyet")).map(|w| w.xref().unwrap()).collect();
    let field = doc.xref_object(radios[0]).unwrap().unwrap().get_dict("Parent").unwrap().unwrap().as_indirect().unwrap();
    for x in &radios {
        let mut w = doc.xref_object(*x).unwrap().unwrap();
        w.dict_delete("AP").unwrap();
        w.dict_delete("AS").unwrap();
    }
    (field, radios)
}

fn erase_left_radio(tmp: &Temp) -> Workspace {
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    let mut radios: Vec<_> = ws.fields(0).unwrap().fields.into_iter().filter(|f| f.name.ends_with("cinsiyet")).collect();
    radios.sort_by(|a, b| a.rect.x.total_cmp(&b.rect.x));
    ws.apply_draft(DraftOp::Add(vec![(0, radios[0].rect, Fill::White)])).unwrap();
    ws.erase().unwrap();
    ws
}

fn radio_on(ws: &mut Workspace) -> String {
    let radio = ws.fields(0).unwrap().fields.into_iter().find(|f| f.name.ends_with("cinsiyet")).unwrap();
    match radio.kind {
        crate::FieldKind::Radio { on, .. } => on,
        other => panic!("not a radio: {other:?}"),
    }
}

#[test]
fn inherited_opt_is_copied_not_skipped() {
    let tmp = modified("optinh", "forms.pdf", |doc| {
        let (field, _) = radio_group(doc);
        doc.xref_object(field).unwrap().unwrap().dict_delete("Opt").unwrap();
        // Üst düğüm `/Opt`u taşır; alan onu miras alır.
        let obj = doc.new_object_from_str(&format!("<< /T (grp) /Opt [(Kadin) (Erkek)] /Kids [{field} 0 R] >>")).unwrap();
        let parent = doc.add_object(&obj).unwrap().as_indirect().unwrap();
        doc.xref_object(field).unwrap().unwrap().dict_put("Parent", doc.new_indirect(parent, 0).unwrap()).unwrap();
        let mut fields = doc.catalog().unwrap().get_dict("AcroForm").unwrap().unwrap().get_dict("Fields").unwrap().unwrap();
        for i in 0..fields.len().unwrap() as i32 {
            if fields.get_array(i).unwrap().unwrap().as_indirect().unwrap() == field {
                fields.array_put(i, doc.new_indirect(parent, 0).unwrap()).unwrap();
            }
        }
    });
    let mut ws = erase_left_radio(&tmp);
    assert_eq!(radio_on(&mut ws), "Erkek", "inherited /Opt was not realigned");
}

#[test]
fn shared_opt_array_of_another_group_is_not_edited() {
    let tmp = modified("optshared", "forms.pdf", |doc| {
        let (field, _) = radio_group(doc);
        let shared = add_obj(doc, "[(Kadin) (Erkek)]");
        doc.xref_object(field).unwrap().unwrap().dict_put("Opt", doc.new_indirect(shared, 0).unwrap()).unwrap();
        // İkinci seçenek düğmesi grubu aynı `/Opt` dizisini paylaşır.
        let w3 = add_obj(doc, "<< /Type /Annot /Subtype /Widget /Rect [400 270 418 288] /F 4 >>");
        let w4 = add_obj(doc, "<< /Type /Annot /Subtype /Widget /Rect [450 270 468 288] /F 4 >>");
        let group = add_obj(doc, &format!("<< /FT /Btn /Ff 32768 /T (grup2) /Opt {shared} 0 R /Kids [{w3} 0 R {w4} 0 R] >>"));
        for w in [w3, w4] {
            doc.xref_object(w).unwrap().unwrap().dict_put("Parent", doc.new_indirect(group, 0).unwrap()).unwrap();
            push_annot(doc, 0, w);
        }
        doc.catalog().unwrap().get_dict("AcroForm").unwrap().unwrap().get_dict("Fields").unwrap().unwrap().array_push(doc.new_indirect(group, 0).unwrap()).unwrap();
        doc.new_indirect(shared, 0).unwrap();
        // Paylaşılan dizinin numarası testte aranır.
        doc.catalog().unwrap().dict_put("SharedOptProbe", doc.new_indirect(shared, 0).unwrap()).unwrap();
    });
    let mut ws = erase_left_radio(&tmp);
    assert_eq!(radio_on(&mut ws), "Erkek");
    let copy = pdf_of(&ws, 1);
    let probe = copy.catalog().unwrap().get_dict("SharedOptProbe").unwrap().unwrap();
    assert_eq!(copy.xref_object(probe.as_indirect().unwrap()).unwrap().unwrap().len().unwrap(), 2, "the shared /Opt array was edited in place");
}

#[test]
fn output_intent_profile_shared_with_the_erased_image_is_allowed() {
    let tmp = modified("pdfa", "redact_image_text.pdf", |doc| {
        let page = doc.load_pdf_page(0).unwrap();
        let image = page.images().unwrap()[0].xref;
        let profile = doc.xref_object(image).unwrap().unwrap().get_dict("ColorSpace").unwrap().unwrap().get_array(1).unwrap().unwrap().as_indirect().unwrap();
        let intent = add_obj(doc, &format!("<< /Type /OutputIntent /S /GTS_PDFA1 /OutputConditionIdentifier (sRGB) /DestOutputProfile {profile} 0 R >>"));
        let mut array = doc.new_array().unwrap();
        array.array_push(doc.new_indirect(intent, 0).unwrap()).unwrap();
        doc.catalog().unwrap().dict_put("OutputIntents", array).unwrap();
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 100., 110., 40.), Fill::White)])).unwrap();
    assert!(ws.erase().is_ok(), "a PDF/A file was refused because of its output intent profile");
}

#[test]
fn unreadable_annotation_entry_fails_the_erase_when_marks_are_pending() {
    let tmp = modified("skipped", "redact_annot_field.pdf", |doc| {
        let broken = doc.new_object_from_str("<< /Type /Annot /Subtype 5 /Rect [400 300 410 310] >>").unwrap();
        doc.find_page(0).unwrap().get_dict("Annots").unwrap().unwrap().array_push(broken).unwrap();
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    let note = Mark::Note { at: PointPt { x: 500., y: 600. }, text: "bekleyen".into(), created: "D:20261118".into() };
    ws.apply_mark(0, MarkOp::Add(note)).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(300., 650., 100., 30.), Fill::White)])).unwrap();
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactFailed(0));
}

// ======================================================================== Codex sonrası düzeltme turu (Opus bulguları)

fn original_image() -> Vec<u8> {
    image_samples(&PdfDocument::open(fixture("redact_image_text.pdf").to_str().unwrap()).unwrap(), 0).3
}

#[test]
fn form_on_other_page_with_shared_resources_does_not_keep_the_erased_image() {
    let original = original_image();
    let tmp = modified("sharedform", "redact_image_text.pdf", |doc| {
        let resources = page_resources_xref(doc, 0);
        let form = add_stream(doc, &format!("<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources {resources} 0 R >>"), b"0 g 0 0 5 5 re f");
        second_page_with(doc, &format!("<< /XObject << /Fm0 {form} 0 R >> >>"), b"/Fm0 Do");
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 100., 110., 40.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert!(!any_stream_equals(&pdf_of(&ws, 1), &original), "a painted form with a shared /Resources keeps the erased image alive");
}

#[test]
fn nested_form_with_shared_resources_does_not_keep_the_erased_image() {
    let original = original_image();
    let tmp = modified("nestedform", "redact_image_text.pdf", |doc| {
        let resources = page_resources_xref(doc, 0);
        let inner = add_stream(doc, &format!("<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources {resources} 0 R >>"), b"0 g 0 0 5 5 re f");
        let outer = add_stream(doc, &format!("<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << /In {inner} 0 R >> >> >>"), b"/In Do");
        second_page_with(doc, &format!("<< /XObject << /Out {outer} 0 R >> >>"), b"/Out Do");
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 100., 110., 40.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert!(!any_stream_equals(&pdf_of(&ws, 1), &original));
}

#[test]
fn deeply_nested_forms_on_other_page_fail_instead_of_succeeding() {
    let tmp = modified("deepforms", "redact_image_text.pdf", |doc| {
        let image = first_image_xref(doc);
        let mut next = add_stream(doc, &format!("<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << /Im {image} 0 R >> >> >>"), b"/Im Do");
        for _ in 0..200 {
            next = add_stream(doc, &format!("<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] /Resources << /XObject << /N {next} 0 R >> >> >>"), b"/N Do");
        }
        second_page_with(doc, &format!("<< /XObject << /N {next} 0 R >> >>"), b"/N Do");
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 100., 110., 40.), Fill::White)])).unwrap();
    assert!(matches!(ws.erase(), Err(CoreError::RedactFailed(_) | CoreError::RedactUnsupportedContent(_))));
    assert_eq!(ws.sources.len(), 1);
}

#[test]
fn resourceless_type3_on_other_page_keeps_its_image() {
    let original = original_image();
    let tmp = modified("t3other", "redact_image_text.pdf", |doc| {
        let image = first_image_xref(doc);
        let procs = add_stream(doc, "<< >>", b"10 0 d0 q 10 0 0 10 0 0 cm /ImX Do Q");
        let font = add_obj(
            doc,
            &format!("<< /Type /Font /Subtype /Type3 /FontBBox [0 0 10 10] /FontMatrix [0.1 0 0 0.1 0 0] /CharProcs << /a {procs} 0 R >> /Encoding << /Type /Encoding /Differences [97 /a] >> /FirstChar 97 /LastChar 97 /Widths [10] >>"),
        );
        second_page_with(doc, &format!("<< /XObject << /ImX {image} 0 R >> /Font << /F3 {font} 0 R >> >>"), b"BT /F3 10 Tf 0 0 Td (a) Tj ET");
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 100., 110., 40.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert!(any_stream_equals(&pdf_of(&ws, 1), &original), "the glyph of a resource-less Type3 font lost the image it paints");
}

#[test]
fn vector_type3_does_not_inherit_an_unrelated_photo() {
    let tmp = modified("t3photo", "redact_personal.pdf", |doc| {
        let image = add_stream(doc, "<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 >>", &[128]);
        let mut xobjects = doc.new_dict().unwrap();
        xobjects.dict_put("Photo", doc.new_indirect(image, 0).unwrap()).unwrap();
        resources_of(doc).dict_put("XObject", xobjects).unwrap();
        let font = type3_font(doc, b"10 0 d0 0 0 10 10 re f", "");
        add_font_to_page0(doc, font);
    });
    assert!(erase_personal(&tmp).is_ok(), "a vector Type3 font must not inherit an unused photo from the page resources");
}

/// Sayfa 0'ın tek alanını (tckn, `forms.pdf` 13 numaralı kutu) kutu ve alan tek sözlükte olacak biçimde birleştirir.
fn merge_tckn(doc: &mut PdfDocument, under_parent: bool) {
    let mut w = doc.xref_object(13).unwrap().unwrap();
    w.dict_put("T", doc.new_string("tckn").unwrap()).unwrap();
    w.dict_put("FT", doc.new_name("Tx").unwrap()).unwrap();
    w.dict_put("DA", doc.new_string("0 0 0 rg /Helv 0 Tf").unwrap()).unwrap();
    w.dict_put("V", doc.new_string("MERGED-SECRET").unwrap()).unwrap();
    w.dict_delete("Parent").unwrap();
    let top = if under_parent {
        let parent = add_obj(doc, "<< /T (grp) /Kids [13 0 R] >>");
        w.dict_put("Parent", doc.new_indirect(parent, 0).unwrap()).unwrap();
        parent
    } else {
        13
    };
    let mut fields = doc.catalog().unwrap().get_dict("AcroForm").unwrap().unwrap().get_dict("Fields").unwrap().unwrap();
    for i in 0..fields.len().unwrap() as i32 {
        if fields.get_array(i).unwrap().unwrap().as_indirect().unwrap() == 15 {
            fields.array_delete(i).unwrap();
            break;
        }
    }
    fields.array_push(doc.new_indirect(top, 0).unwrap()).unwrap();
}

#[test]
fn merged_widget_field_dicts_erase_without_leaving_field_data() {
    for under_parent in [false, true] {
        let tmp = modified(&format!("merged{under_parent}"), "forms.pdf", |doc| merge_tckn(doc, under_parent));
        let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
        assert!(field_names(&pdf_of(&ws, 0)).contains(&"tckn".to_string()));
        ws.apply_draft(DraftOp::Add(vec![(0, r(72., 180., 228., 20.), Fill::White)])).unwrap();
        ws.erase().unwrap_or_else(|e| panic!("under_parent={under_parent}: {e:?}"));
        let copy = pdf_of(&ws, 1);
        assert!(!contains_anywhere(&copy, "MERGED-SECRET"), "under_parent={under_parent}");
        let names = field_names(&copy);
        assert!(!names.iter().any(|n| n == "tckn" || n == "grp"), "{names:?}");
        assert!(names.contains(&"adsoyad".to_string()));
        assert_eq!(ws.info().redacted_objects, 1);
        assert_eq!(ws.applied[0].removed, ["MERGED-SECRET"]);
    }
}

#[test]
fn button_values_are_not_recorded_as_removed_text() {
    let tmp = modified("btnvalue", "forms.pdf", |doc| {
        let mut field = doc.xref_object(23).unwrap().unwrap();
        field.dict_put("V", doc.new_name("Yes").unwrap()).unwrap();
        doc.xref_object(19).unwrap().unwrap().dict_put("AS", doc.new_name("Yes").unwrap()).unwrap();
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 240., 18., 18.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert_eq!(ws.info().redacted_objects, 1, "the checkbox is still removed and counted");
    assert!(ws.applied[0].removed.is_empty(), "{:?}", ws.applied[0].removed);
}

#[test]
fn draft_touching_a_signature_widget_is_refused() {
    let mut ws = Workspace::open(fixture("redact_signed.pdf"), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 700., 200., 60.), Fill::White)])).unwrap();
    let drafts = ws.drafts();
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactUnsupportedContent(0));
    assert_eq!((ws.sources.len(), ws.drafts()), (1, drafts));
}

#[test]
fn acroform_default_fonts_do_not_refuse_a_fully_erased_form_page() {
    let tmp = modified("dr", "redact_annot_field.pdf", |doc| {
        // Sayfa kaynaklarında listelenen ama hiçbir yerde kullanılmayan, form varsayılanlarında da duran yazı tipi.
        let unused = add_obj(doc, "<< /Type /Font /Subtype /Type1 /BaseFont /Courier >>");
        doc.xref_object(3).unwrap().unwrap().get_dict("Font").unwrap().unwrap().dict_put("Unused", doc.new_indirect(unused, 0).unwrap()).unwrap();
        let defaults = doc.new_object_from_str(&format!("<< /Font << /Helv 5 0 R /Unused {unused} 0 R >> >>")).unwrap();
        doc.catalog().unwrap().get_dict("AcroForm").unwrap().unwrap().dict_put("DR", defaults).unwrap();
    });
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(0., 0., 595., 842.), Fill::White)])).unwrap();
    ws.erase().unwrap();
    assert!(field_names(&pdf_of(&ws, 1)).is_empty());
}

#[test]
fn file_note_moved_out_of_the_area_is_kept_as_a_new_mark() {
    let mut ws = annot_ws();
    let note = ws.marks(0).unwrap().marks.into_iter().find(|m| matches!(&m.mark, Mark::Note { text, .. } if text.contains("Not: Mehmet"))).unwrap();
    let Mark::Note { text, created, .. } = note.mark.clone() else { unreachable!() };
    ws.apply_mark(0, MarkOp::Update(note.id, Mark::Note { at: PointPt { x: 400., y: 300. }, text, created })).unwrap();
    let info = ws.erase().unwrap().info;
    let copy = pdf_of(&ws, 1);
    assert!(!contains_anywhere(&copy, "Not: Mehmet Demir"), "the original note object is still in the copy");
    assert_eq!(info.redacted_objects, 3, "FreeText and the two widgets (4 with the note); the moved note and its popup are not counted");
    assert!(ws.applied[0].removed.iter().all(|t| !t.contains("Not: Mehmet Demir")), "{:?}", ws.applied[0].removed);
    let kept = ws.marks(0).unwrap().marks;
    let moved = kept.iter().find(|m| matches!(&m.mark, Mark::Note { at, .. } if at.x == 400.)).expect("the moved note was dropped");
    assert_eq!(moved.origin, crate::Origin::New);
}

#[test]
fn applied_debug_does_not_print_removed_text() {
    let mut ws = Workspace::open(fixture("redact_personal.pdf"), None).unwrap();
    mark(&mut ws, "28491057310", Fill::White);
    ws.erase().unwrap();
    assert!(!format!("{:?}", ws.applied[0]).contains("28491057310"));
}

#[test]
fn every_redact_fixture_erases_a_whole_page_without_refusal() {
    for name in ["redact_100.pdf", "redact_annot_field.pdf", "redact_hex.pdf", "redact_image_text.pdf", "redact_incremental.pdf", "redact_personal.pdf", "redact_rotated.pdf", "redact_scan_ocr.pdf", "redact_xobject.pdf"] {
        let mut ws = Workspace::open(fixture(name), None).unwrap();
        ws.apply_draft(DraftOp::Add(vec![(0, r(0., 0., 3000., 3000.), Fill::Black)])).unwrap();
        ws.erase().unwrap_or_else(|e| panic!("{name}: {e:?}"));
    }
}

// ======================================================================== Opus ikinci denetim

/// İki sayfanın paylaştığı tek kaynak sözlüğü: sayfa 0'ın kaynakları (görsel fixture'ı) ikinci sayfaya da verilir. `add` sözlüğe girdi
/// ekler, `content` sayfa 0'a eklenir.
fn shared_resources_fixture(doc: &mut PdfDocument, add: impl FnOnce(&mut PdfDocument, &mut PdfObject), content: &[u8]) {
    let resources = page_resources_xref(doc, 0);
    let mut dict = doc.xref_object(resources).unwrap().unwrap();
    add(doc, &mut dict);
    doc.load_pdf_page(0).unwrap().insert_contents(doc, content, true).unwrap();
    let page = doc.new_page((200., 200.)).unwrap();
    page.object().dict_put("Resources", doc.new_indirect(resources, 0).unwrap()).unwrap();
    let mut page = page;
    page.insert_contents(doc, b"0 g 0 0 5 5 re f", true).unwrap();
}

fn erase_in_area_and_find(tmp: &Temp, needle: &[u8]) -> bool {
    let mut ws = Workspace::open(tmp.0.clone(), None).unwrap();
    ws.apply_draft(DraftOp::Add(vec![(0, r(72., 100., 110., 40.), Fill::White)])).unwrap();
    ws.erase().unwrap_or_else(|e| panic!("{e:?}"));
    any_stream_equals(&pdf_of(&ws, 1), needle)
}

#[test]
fn shared_resources_extgstate_with_vector_smask_painted_by_no_page_is_dropped() {
    let group: &[u8] = b"0.5 g 0 0 10 10 re f % GS1-GROUP";
    let tmp = modified("sharedgs", "redact_image_text.pdf", |doc| {
        shared_resources_fixture(
            doc,
            |doc, dict| {
                let g = add_stream(doc, "<< /Type /XObject /Subtype /Form /BBox [0 0 10 10] >>", group);
                let gs = add_obj(doc, &format!("<< /Type /ExtGState /SMask << /Type /Mask /S /Luminosity /G {g} 0 R >> >>"));
                let mut egs = doc.new_dict().unwrap();
                egs.dict_put("GS1", doc.new_indirect(gs, 0).unwrap()).unwrap();
                dict.dict_put("ExtGState", egs).unwrap();
            },
            b"q Q",
        )
    });
    assert!(!erase_in_area_and_find(&tmp, group), "the soft-mask group survived through the shared resources");
}

#[test]
fn shared_resources_pattern_painted_by_no_page_is_dropped() {
    let content: &[u8] = b"0 0 4 4 re f % PX-PATTERN";
    let tmp = modified("sharedpat", "redact_image_text.pdf", |doc| {
        shared_resources_fixture(
            doc,
            |doc, dict| {
                let p = add_stream(doc, "<< /Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 10 10] /XStep 10 /YStep 10 /Resources << >> >>", content);
                let mut pats = doc.new_dict().unwrap();
                pats.dict_put("PX", doc.new_indirect(p, 0).unwrap()).unwrap();
                dict.dict_put("Pattern", pats).unwrap();
            },
            b"q Q",
        )
    });
    assert!(!erase_in_area_and_find(&tmp, content), "the pattern survived through the shared resources");
}

#[test]
fn update_fill_all_includes_textonly() {
    let mut ws = workspace();
    let areas = vec![(0, r(10., 20., 50., 30.), Fill::TextOnly), (1, r(10., 20., 50., 30.), Fill::Black)];
    let before = ws.apply_draft(DraftOp::Add(areas)).unwrap().drafts;
    let changed = ws.apply_draft(DraftOp::UpdateFill(Fill::White)).unwrap().drafts;
    assert!(changed.iter().all(|d| d.fill == Fill::White));
    ws.undo().unwrap();
    assert_eq!(ws.drafts(), before);
    let changed = ws.apply_draft(DraftOp::UpdateFill(Fill::TextOnly)).unwrap().drafts;
    assert!(changed.iter().all(|d| d.fill == Fill::TextOnly));
}

#[test]
fn textonly_empty_box_refuses_whole_batch() {
    let mut ws = Workspace::open(fixture("redact_textonly_art.pdf"), None).unwrap();
    let drafts = ws.apply_draft(DraftOp::Add(vec![
        (0, r(100., 200., 100., 30.), Fill::TextOnly),
        (0, r(65., 160., 300., 40.), Fill::Black),
    ])).unwrap().drafts;
    let lines = ws.page_text(0).unwrap();
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactRefused { draft: drafts[0].id, reason: crate::RedactRefusal::NoText });
    assert_eq!((ws.sources.len(), ws.drafts(), ws.page_text(0).unwrap()), (1, drafts, lines));
}

#[test]
fn textonly_clip_modes_refused() {
    for mode in 4..=7 {
        let mut ws = Workspace::open(fixture("redact_textonly_clip.pdf"), None).unwrap();
        let area = r(70., 40. + (mode - 4) as f32 * 140., 250., 100.);
        let drafts = ws.apply_draft(DraftOp::Add(vec![(0, area, Fill::TextOnly)])).unwrap().drafts;
        assert_eq!(ws.erase().unwrap_err(), CoreError::RedactRefused { draft: drafts[0].id, reason: crate::RedactRefusal::ClipText }, "{mode}");
        assert_eq!((ws.sources.len(), ws.drafts()), (1, drafts));
    }
}

#[test]
fn textonly_signature_widget_refused() {
    let mut ws = Workspace::open(fixture("redact_signed.pdf"), None).unwrap();
    let drafts = ws.apply_draft(DraftOp::Add(vec![(0, r(72., 700., 200., 60.), Fill::TextOnly)])).unwrap().drafts;
    assert_eq!(ws.erase().unwrap_err(), CoreError::RedactUnsupportedContent(0));
    assert_eq!((ws.sources.len(), ws.drafts()), (1, drafts));
}
